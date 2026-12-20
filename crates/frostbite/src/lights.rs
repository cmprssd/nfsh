//! The lights a zone places: street lamps, wall lights and floodlights, each a
//! `PbrSpotLightEntityData` or `PbrSphereLightEntityData` in world space, with what
//! lights a surface worked out from Heat's values. See `docs/FORMATS.md`, "Lights".
//!
//! A lamp is an `ObjectBlueprint` whose model (`StaticModelEntityData`) has, among its
//! components, a part whose intact health state (the first) lists the light, and a
//! `LightControllerEntityData` that sets the light's intensity, reach, cone and colour.
//! The controller takes those from the blueprint's interface (`InterfaceDescriptorData`
//! fields, by the hash of the field's name) where it routes them, else from its own
//! fields: a 10 m street lamp's light says 1,500 lm and 10 m, its interface 13,000 lm
//! and 40 m. A light placed on its own in a layer is read as it stands.

use std::collections::HashMap;

use crate::ebx::{Object, Partition, Value, name_hash};
use crate::level::{Transform, field, float, transform, vec3};
use crate::{Result, bail};

/// The light entities read.
pub const KINDS: &[&str] = &[
    "PbrSpotLightEntityData",
    "PbrSphereLightEntityData",
    "PbrPointLightEntityData",
];

/// A light in the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    pub position: [f32; 3],
    /// Where a spot light's beam points (unit length): its transform's `forward`
    /// turned around, as every lamp's light has `forward` straight up.
    pub direction: [f32; 3],
    /// Linear, as Heat gives it (white for most lamps).
    pub colour: [f32; 3],
    /// Luminous intensity in candela along the beam: luminous power over π for a
    /// spot light and over 4π for a sphere, as Frostbite's lights convert it, so the
    /// cone doesn't change how bright the light is.
    pub candela: f32,
    /// `AttenuationRadius`: where the light has faded to nothing, in metres.
    pub radius: f32,
    /// A spot light's cosines of half its inner and outer cone angles (Heat gives
    /// whole angles in degrees); -1 for both for a sphere, lighting all round.
    pub cos_inner: f32,
    pub cos_outer: f32,
    /// The origin of the model it is part of, where that is placed: broken, its light
    /// goes out. Its own place for a light of no model.
    pub model: [f32; 3],
    /// Its transform's `right` (unit length, square to `direction`): where its IES
    /// profile's horizontal angle 0 is.
    pub right: [f32; 3],
    /// The partition of the IES profile that masks it ([`Ies`]), if any.
    pub profile: Option<[u8; 16]>,
}

/// An IES profile (`IesProfileAsset`): a light's intensity by direction, as a share of
/// its brightest, which masks the light (`UseIESProfileAsMask`, true for every profile
/// a light names). Its resource: a 32-byte header (the table's columns, the source
/// profile's lumens and peak candela as `f32`, the header's size), then rows of
/// half floats, `columns` a row: the vertical angle from the beam's axis, 0 to 180°
/// down the rows; the horizontal angle round it, 0 to 360° along a row (see
/// `docs/FORMATS.md`, "Lights").
#[derive(Debug, Clone, PartialEq)]
pub struct Ies {
    pub columns: usize,
    pub rows: usize,
    /// The source profile's lumens and peak candela.
    pub lumens: f32,
    pub peak: f32,
    /// Row by row, each value a share of the peak (0 to about 1).
    pub values: Vec<f32>,
}

impl Ies {
    /// The profile in the resource `data`.
    pub fn parse(data: &[u8]) -> Result<Self> {
        let word = |at: usize| -> Option<[u8; 4]> { data.get(at..at + 4)?.try_into().ok() };
        let (Some(c), Some(lm), Some(pk), Some(h)) = (word(0), word(4), word(8), word(12)) else {
            bail!("an IES profile of {} bytes", data.len());
        };
        let columns = u32::from_le_bytes(c) as usize;
        let header = u32::from_le_bytes(h) as usize;
        if !(1..=4096).contains(&columns) || !(16..=data.len()).contains(&header) {
            bail!("an IES profile of {columns} columns after {header} bytes");
        }
        let rows = (data.len() - header) / 2 / columns;
        if rows < 2 {
            bail!("an IES profile of {columns} columns and {rows} rows");
        }
        let values: Vec<f32> = data[header..header + rows * columns * 2]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| half(u16::from_le_bytes(b)))
            .map(|x| if x.is_finite() { x.max(0.0) } else { 0.0 })
            .collect();
        Ok(Self {
            columns,
            rows,
            lumens: f32::from_le_bytes(lm),
            peak: f32::from_le_bytes(pk),
            values,
        })
    }

    /// The share of the peak at `vertical` radians from the beam's axis and
    /// `horizontal` round it, bilinear between the table's points (rows from 0 to π,
    /// both included; columns round the circle, wrapping).
    pub fn at(&self, vertical: f32, horizontal: f32) -> f32 {
        use std::f32::consts::{PI, TAU};
        let v = (vertical / PI).clamp(0.0, 1.0) * (self.rows - 1) as f32;
        let h = (horizontal / TAU).rem_euclid(1.0) * self.columns as f32;
        let (r, c) = (v.floor() as usize, h.floor() as usize);
        let (fv, fh) = (v - r as f32, h - c as f32);
        let r1 = (r + 1).min(self.rows - 1);
        let c1 = (c + 1) % self.columns;
        let c = c % self.columns;
        let x = |r: usize, c: usize| self.values[r * self.columns + c];
        let top = x(r, c) + (x(r, c1) - x(r, c)) * fh;
        let bottom = x(r1, c) + (x(r1, c1) - x(r1, c)) * fh;
        top + (bottom - top) * fv
    }
}

/// An IEEE half float's value.
fn half(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((h >> 10) & 0x1f);
    let frac = f32::from(h & 0x3ff);
    sign * match exp {
        0 => frac * (-24f32).exp2(),
        31 if frac == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        e => (1.0 + frac / 1024.0) * ((e - 15) as f32).exp2(),
    }
}

/// Every IES profile in `store` (the `iesprofile/` partitions: 25 in Heat), by
/// partition, as lights name them; one that can't be read is left out (its lights
/// then unmasked), with why on stderr.
pub fn profiles(store: &crate::store::Store) -> Vec<([u8; 16], Ies)> {
    let mut names: Vec<&str> = (store.superbundles.iter())
        .flat_map(|sb| &sb.bundles)
        .flat_map(|b| &b.bundle.ebx)
        .map(|e| e.name.as_str())
        .filter(|n| {
            n.get(..11)
                .is_some_and(|p| p.eq_ignore_ascii_case("iesprofile/"))
        })
        .collect();
    names.sort_unstable();
    names.dedup();
    let read = |name: &str| -> Result<([u8; 16], Ies)> {
        let data = crate::progression::ebx(store, name)?;
        let p = Partition::parse(&data)?;
        let id = p.resource("SourceResource")?;
        let Some(at) = store.res_by_id(id) else {
            bail!("{name}: its resource {id:016x} isn't in the store");
        };
        Ok((p.header.guid, Ies::parse(&store.entries()?.read(at)?)?))
    };
    let mut out = Vec::new();
    for name in names {
        match read(name) {
            Ok(x) => out.push(x),
            Err(e) => eprintln!("  IES profile {name} left out: {e}"),
        }
    }
    out
}

/// A blueprint's interface: each field's value as Heat writes it ("13000",
/// "(1,1,1)", "True"), by the field's id.
pub type Interface = HashMap<u32, String>;

/// The fields of the `InterfaceDescriptorData` the `ObjectBlueprint` `o` names.
/// Empty where it names none, or anything in it can't be read.
pub(crate) fn interface(p: &Partition, o: Object) -> Interface {
    let mut out = Interface::new();
    let Ok(Some(Value::Class(crate::ebx::Ref::Internal(i)))) = field(p, o, "Interface") else {
        return out;
    };
    let Some(desc) = p.instances.get(i).map(|x| p.object(x)) else {
        return out;
    };
    for f in crate::level::elements(p, desc, "Fields").unwrap_or_default() {
        let Value::Struct(f) = f else { continue };
        let id = match field(p, f, "Id") {
            Ok(Some(Value::Int(id))) => id as u32,
            Ok(Some(Value::UInt(id))) => id as u32,
            _ => continue,
        };
        if let Ok(Some(Value::String(Some(v)))) = field(p, f, "Value") {
            out.insert(id, v.to_owned());
        }
    }
    out
}

/// What a `LightControllerEntityData` sets on its lights; `None` where it sets nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Controller {
    intensity: Option<f32>,
    radius: Option<f32>,
    outer: Option<f32>,
    colour: Option<[f32; 3]>,
}

/// The controller `o`, its fields as `interface` sets them where it does.
pub(crate) fn controller(p: &Partition, o: Object, interface: &Interface) -> Controller {
    let routed = |name: &str| interface.get(&name_hash(name)).map(String::as_str);
    let number = |name: &str| {
        routed(name)
            .and_then(|v| v.trim().parse::<f32>().ok())
            .or_else(|| float(p, o, name).ok())
            .filter(|x| x.is_finite())
    };
    let colour = routed("Color")
        .and_then(parse_vec3)
        .or_else(|| field(p, o, "Color").ok().and_then(|v| vec3(p, v).ok()));
    Controller {
        intensity: number("Intensity"),
        radius: number("AttenuationRadius"),
        outer: number("OuterAngle"),
        colour,
    }
}

/// "(1,0.5,0)" as three numbers.
fn parse_vec3(s: &str) -> Option<[f32; 3]> {
    let inner = s.trim().strip_prefix('(')?.strip_suffix(')')?;
    let mut it = inner.split(',').map(|x| x.trim().parse::<f32>().ok());
    let v = [it.next()??, it.next()??, it.next()??];
    (it.next().is_none() && v.iter().all(|x| x.is_finite())).then_some(v)
}

/// The light `o` (one of [`KINDS`]), as `controller` sets it, placed at `at`; `None`
/// for one disabled or giving no light.
pub(crate) fn light(
    p: &Partition,
    o: Object,
    controller: Option<&Controller>,
    at: &Transform,
) -> Result<Option<Light>> {
    let ty = p.type_name(o.type_index);
    let c = controller.copied().unwrap_or_default();
    if let Ok(Some(Value::Bool(false))) = field(p, o, "Enabled") {
        return Ok(None);
    }
    let local = transform(p, field(p, o, "Transform")?)?;
    let t = local.then(at);
    let intensity = match c.intensity {
        Some(x) => x,
        None => float(p, o, "Intensity")?,
    };
    let radius = match c.radius {
        Some(x) => x,
        None => float(p, o, "AttenuationRadius")?,
    };
    let colour = match c.colour {
        Some(x) => x,
        None => vec3(p, field(p, o, "Color")?)?,
    };
    let dimmer = float(p, o, "Dimmer").unwrap_or(1.0);
    let spot = ty == "PbrSpotLightEntityData";
    // Luminous power unless it says otherwise (then candela as it stands).
    let power = match field(p, o, "LightUnit")? {
        Some(Value::Enum(v, e)) => p
            .enum_member(e, v)
            .is_none_or(|n| n.ends_with("LuminousPower")),
        _ => true,
    };
    let solid = if spot {
        std::f32::consts::PI
    } else {
        4.0 * std::f32::consts::PI
    };
    let candela = intensity * dimmer / if power { solid } else { 1.0 };
    let (cos_inner, cos_outer) = if spot {
        let outer = match c.outer {
            Some(x) => x,
            None => float(p, o, "OuterAngle")?,
        };
        let inner = float(p, o, "InnerAngle")?.min(outer);
        let half_cos = |deg: f32| (deg.clamp(0.0, 360.0).to_radians() / 2.0).cos();
        (half_cos(inner), half_cos(outer))
    } else {
        (-1.0, -1.0)
    };
    let f = t.forward;
    let len = (f[0] * f[0] + f[1] * f[1] + f[2] * f[2]).sqrt();
    if !(candela > 0.0 && radius > 0.0 && candela.is_finite() && radius.is_finite()) {
        return Ok(None);
    }
    if spot && (len.is_nan() || len <= 0.0) {
        bail!("{}: a spot light with no direction", p.name);
    }
    let direction = if len > 0.0 {
        f.map(|x| -x / len)
    } else {
        [0.0, -1.0, 0.0]
    };
    // Every light naming a profile uses it as a mask; one that didn't would set its
    // intensity from the profile's own candela, which isn't read: it is left unmasked.
    let mask = !matches!(
        field(p, o, "UseIESProfileAsMask")?,
        Some(Value::Bool(false))
    );
    let profile = match field(p, o, "IESProfile")? {
        Some(Value::Class(crate::ebx::Ref::Import(i))) if mask => {
            p.imports.get(i).map(|i| i.partition)
        }
        _ => None,
    };
    Ok(Some(Light {
        position: t.trans,
        model: t.trans,
        direction,
        colour,
        candela,
        radius,
        cos_inner,
        cos_outer,
        right: square_to(t.right, direction),
        profile,
    }))
}

/// The lights of the model `o` (a `StaticModelEntityData` placed at `at`, in a
/// blueprint with `interface`): its intact part's, as its light controller sets them.
pub(crate) fn of_model(
    p: &Partition,
    o: Object,
    at: &Transform,
    interface: &Interface,
) -> Result<Vec<Light>> {
    let components = crate::level::elements(p, o, "Components").unwrap_or_default();
    let internal = |v: &Value| match v {
        Value::Class(crate::ebx::Ref::Internal(i)) => p.instances.get(*i).map(|x| p.object(x)),
        _ => None,
    };
    let mut ctrl = None;
    let mut parts = Vec::new();
    for c in components.iter().filter_map(internal) {
        match p.type_name(c.type_index).as_str() {
            "LightControllerEntityData" => ctrl = Some(controller(p, c, interface)),
            "PartComponentData" => parts.push(c),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for part in parts {
        let part_at = match field(p, part, "Transform")? {
            Some(v) => transform(p, Some(v))?.then(at),
            None => *at,
        };
        // The first health state is the part intact; the later ones, broken.
        let states = crate::level::elements(p, part, "HealthStates").unwrap_or_default();
        let Some(intact) = states.first().and_then(internal) else {
            continue;
        };
        for obj in crate::level::elements(p, intact, "Objects")
            .unwrap_or_default()
            .iter()
            .filter_map(internal)
        {
            if KINDS.contains(&p.type_name(obj.type_index).as_str())
                && let Some(l) = light(p, obj, ctrl.as_ref(), &part_at)?
            {
                let model = at.trans;
                out.push(Light { model, ..l });
            }
        }
    }
    Ok(out)
}

/// A vehicle's searchlight: where its blueprint `p` has a `SearchLightComponentData`,
/// the spot light its `LightComponentData` names, in the vehicle's own space (the
/// police helicopter's: 550,000 lm in a 40° cone, reaching 100 m). `None` where it has
/// no searchlight, or its light gives none.
pub fn searchlight(p: &Partition) -> Result<Option<Light>> {
    let objects: Vec<Object> = p.instances.iter().map(|i| p.object(i)).collect();
    let is = |o: &Object, ty: &str| p.type_name(o.type_index) == ty;
    if !objects.iter().any(|o| is(o, "SearchLightComponentData")) {
        return Ok(None);
    }
    for c in objects.iter().filter(|o| is(o, "LightComponentData")) {
        let Ok(Some(Value::Class(crate::ebx::Ref::Internal(i)))) = field(p, *c, "Light") else {
            continue;
        };
        let Some(o) = p.instances.get(i).map(|x| p.object(x)) else {
            continue;
        };
        if p.type_name(o.type_index) != "PbrSpotLightEntityData" {
            continue;
        }
        let at = match field(p, *c, "Transform")? {
            Some(v) => transform(p, Some(v))?,
            None => Transform::IDENTITY,
        };
        return light(p, o, None, &at);
    }
    Ok(None)
}

/// `v` less its part along the unit `axis`, at unit length; some unit vector square
/// to `axis` where nothing of `v` is left.
fn square_to(v: [f32; 3], axis: [f32; 3]) -> [f32; 3] {
    let along = v[0] * axis[0] + v[1] * axis[1] + v[2] * axis[2];
    let w = [0, 1, 2].map(|k| v[k] - along * axis[k]);
    let len = (w[0] * w[0] + w[1] * w[1] + w[2] * w[2]).sqrt();
    if len > 1e-6 && len.is_finite() {
        return w.map(|x| x / len);
    }
    let other = if axis[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let along = other[0] * axis[0] + other[1] * axis[1] + other[2] * axis[2];
    let w = [0, 1, 2].map(|k| other[k] - along * axis[k]);
    let len = (w[0] * w[0] + w[1] * w[1] + w[2] * w[2]).sqrt().max(1e-6);
    w.map(|x| x / len)
}

impl Light {
    /// This light moved by `t` (given in the space `t` is placed in).
    pub fn then(&self, t: &Transform) -> Self {
        let d = t.rotate(self.direction);
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let direction = if len > 0.0 {
            d.map(|x| x / len)
        } else {
            self.direction
        };
        Self {
            position: t.apply(self.position),
            model: t.apply(self.model),
            direction,
            right: square_to(t.rotate(self.right), direction),
            ..*self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_values_parse_as_heat_writes_them() {
        assert_eq!(parse_vec3("(1,1,1)"), Some([1.0; 3]));
        assert_eq!(parse_vec3(" (10, 0.5,-2) "), Some([10.0, 0.5, -2.0]));
        assert_eq!(parse_vec3("(1,1)"), None);
        assert_eq!(parse_vec3("(1,1,1,1)"), None);
        assert_eq!(parse_vec3("1,1,1"), None);
        assert_eq!(parse_vec3("(nan,1,1)"), None);
    }

    #[test]
    fn field_ids_are_their_names_hashes() {
        // As a 10 m street lamp's interface lists them (signed in the ebx).
        assert_eq!(name_hash("Intensity") as i32, -458_572_566);
        assert_eq!(name_hash("AttenuationRadius") as i32, -1_981_905_441);
        assert_eq!(name_hash("OuterAngle") as i32, -5_987_843);
        assert_eq!(name_hash("Color") as i32, 212_387_320);
    }

    #[test]
    fn a_moved_light_keeps_a_unit_direction() {
        let l = Light {
            position: [0.0, 10.0, 2.0],
            direction: [0.0, -1.0, 0.0],
            colour: [1.0; 3],
            candela: 1.0,
            radius: 40.0,
            cos_inner: 0.0,
            cos_outer: 0.0,
            model: [0.0; 3],
            right: [1.0, 0.0, 0.0],
            profile: None,
        };
        let t = Transform {
            right: [0.0, 0.0, -2.0],
            up: [0.0, 2.0, 0.0],
            forward: [2.0, 0.0, 0.0],
            trans: [100.0, 0.0, 0.0],
        };
        let m = l.then(&t);
        assert_eq!(m.position, [104.0, 20.0, 0.0]);
        assert_eq!(m.direction, [0.0, -1.0, 0.0]);
        assert_eq!(m.right, [0.0, 0.0, -1.0]);
    }

    /// A profile's resource: `columns` × `rows` halves after a 32-byte header.
    fn resource(columns: u32, rows: usize, value: impl Fn(usize, usize) -> u16) -> Vec<u8> {
        let mut d = Vec::new();
        d.extend(columns.to_le_bytes());
        d.extend(14_584f32.to_le_bytes());
        d.extend(21_538f32.to_le_bytes());
        d.extend(32u32.to_le_bytes());
        d.resize(32, 0);
        for r in 0..rows {
            for c in 0..columns as usize {
                d.extend(value(r, c).to_le_bytes());
            }
        }
        // Heat's end with four bytes more.
        d.extend(12u32.to_le_bytes());
        d
    }

    #[test]
    fn reads_an_ies_profile() {
        // 0x3c00 is 1, 0x3800 0.5, 0x34ea about 0.307 (the 250 W lamp's nadir).
        let data = resource(4, 3, |r, c| match (r, c) {
            (0, _) => 0x34ea,
            (1, 1) => 0x3c00,
            (1, _) => 0x3800,
            _ => 0,
        });
        let ies = Ies::parse(&data).unwrap();
        assert_eq!(
            (ies.columns, ies.rows, ies.lumens, ies.peak),
            (4, 3, 14_584.0, 21_538.0)
        );
        assert!((ies.values[0] - 0.307).abs() < 1e-3);
        use std::f32::consts::{FRAC_PI_2, PI};
        // Rows 0, 90 and 180 degrees; columns 0, 90, 180 and 270, wrapping.
        assert!((ies.at(0.0, 1.0) - ies.values[0]).abs() < 1e-6);
        assert_eq!(ies.at(FRAC_PI_2, FRAC_PI_2), 1.0);
        assert_eq!(ies.at(FRAC_PI_2, PI), 0.5);
        assert_eq!(ies.at(FRAC_PI_2, 3.0 * FRAC_PI_2 + FRAC_PI_2 / 2.0), 0.5);
        assert_eq!(ies.at(FRAC_PI_2, FRAC_PI_2 / 2.0), 0.75);
        assert_eq!(ies.at(3.0 * FRAC_PI_2 / 2.0, FRAC_PI_2), 0.5);
        assert_eq!(ies.at(PI, 0.0), 0.0);
        assert_eq!(ies.at(-1.0, -FRAC_PI_2), ies.at(0.0, 3.0 * FRAC_PI_2));
    }

    #[test]
    fn a_short_or_odd_profile_is_an_error() {
        assert!(Ies::parse(&[0; 8]).is_err());
        assert!(Ies::parse(&resource(0, 2, |_, _| 0)).is_err());
        assert!(Ies::parse(&resource(4, 1, |_, _| 0)).is_err());
        let nan = Ies::parse(&resource(4, 2, |_, _| 0x7e00)).unwrap();
        assert_eq!(nan.rows, 2);
        assert!(nan.values.iter().all(|&x| x == 0.0));
    }

    #[test]
    fn right_is_kept_square_to_the_beam() {
        let r = square_to([0.0, -0.5, -1.0], [0.0, -1.0, 0.0]);
        assert_eq!(r, [0.0, 0.0, -1.0]);
        let r = square_to([0.0, -1.0, 0.0], [0.0, -1.0, 0.0]);
        assert!((r[0] * r[0] + r[1] * r[1] + r[2] * r[2] - 1.0).abs() < 1e-6 && r[1] == 0.0);
    }
}
