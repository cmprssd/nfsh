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
    Ok(Some(Light {
        position: t.trans,
        model: t.trans,
        direction,
        colour,
        candela,
        radius,
        cos_inner,
        cos_outer,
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

impl Light {
    /// This light moved by `t` (given in the space `t` is placed in).
    pub fn then(&self, t: &Transform) -> Self {
        let d = t.rotate(self.direction);
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        Self {
            position: t.apply(self.position),
            model: t.apply(self.model),
            direction: if len > 0.0 {
                d.map(|x| x / len)
            } else {
                self.direction
            },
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
    }
}
