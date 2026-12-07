//! Heat's baked sky light: each time of day's GI grid default probe, the light an open
//! spot in Palm City gets from the sky and the city around it, baked offline (see
//! `docs/FORMATS.md`, "Lighting", "GI grid").
//!
//! The level's `GiGridLevelEntityData` lists the grids (one per time of day, a few
//! more for interiors), each with its `GridGuid`; its `GiGridProbesLevelCustomData`
//! gives each grid, by the same index, a `DefaultProbe`: first-order spherical
//! harmonics of the incoming light, red, green and blue, in cd/m² with the sun's
//! direct light left out. A zone's `_<time>` variant (`worldart_zs_494_midday`) names
//! its time's grid in its `GiGridAssetSelectorData`. The cells' own probes (in each
//! variant's `GiGridStreamingGroupAsset`) are [`crate::giprobes`].

use crate::ebx::{Object, Partition, Value};
use crate::level::{elements, field, float, instance_object};
use crate::progression::ebx;
use crate::store::Store;
use crate::{Result, bail};

/// The level partition that holds the GI grids.
pub const LEVEL: &str = "levels/mainlevel/mainlevel";

/// The zone variant of each of [`crate::lighting::TIMES`], in its order: the bake each
/// time-of-day database imports (`tod_day4` the `_midday` radiosity, `tod_night3`
/// `_tealnight`, `tod_day8` `_sunset`, `tod_day9` `_overcast`).
pub const VARIANTS: [&str; 4] = ["midday", "tealnight", "sunset", "overcast"];

/// First-order spherical harmonics of the light arriving at a point: the constant
/// term, then the x, y and z terms (Frostbite's axes, y up), each red, green, blue, in
/// cd/m², with the real orthonormal basis (Y00 = 0.282095, Y1 = 0.488603 times the
/// direction).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Probe {
    pub sh: [[f32; 3]; 4],
}

/// Y00, the constant basis function.
const Y0: f32 = 0.282_095;
/// Y1's factor on each component of the direction.
const Y1: f32 = 0.488_603;

impl Probe {
    /// The illuminance (lux) on a surface facing the unit normal `n`, per channel:
    /// the light convolved with the cosine lobe (π for the constant term, 2π/3 for
    /// the linear ones), at least 0.
    pub fn irradiance(&self, n: [f32; 3]) -> [f32; 3] {
        let [c, x, y, z] = self.sh;
        let pi = std::f32::consts::PI;
        std::array::from_fn(|k| {
            let linear = x[k] * n[0] + y[k] * n[1] + z[k] * n[2];
            (pi * Y0 * c[k] + 2.0 * pi / 3.0 * Y1 * linear).max(0.0)
        })
    }

    /// The terms as the shader takes them: what each term adds to a white diffuse
    /// surface's luminance (E / π) at `exposure`, so the light is
    /// `t0 + t1 * n.x + t2 * n.y + t3 * n.z`, times `scale`.
    pub fn shader_terms(&self, exposure: f32, scale: f32) -> [[f32; 3]; 4] {
        let f = exposure * scale;
        let [c, x, y, z] = self.sh;
        let lin = |v: [f32; 3]| v.map(|v| v * 2.0 / 3.0 * Y1 * f);
        [c.map(|v| v * Y0 * f), lin(x), lin(y), lin(z)]
    }

    /// The probe of a `DefaultProbe` array of `Vec`s (x, y, z the colour; w a term
    /// not read): the first four, the rest (zero in the data) dropped; an error for
    /// fewer than four or a value that isn't finite.
    pub fn of(terms: &[[f32; 4]]) -> Result<Self> {
        if terms.len() < 4 {
            bail!("a probe of {} terms", terms.len());
        }
        if terms[..4].iter().flatten().any(|v| !v.is_finite()) {
            bail!("a probe with a value that isn't a number");
        }
        Ok(Self {
            sh: std::array::from_fn(|i| [terms[i][0], terms[i][1], terms[i][2]]),
        })
    }
}

/// Each time of day's default probe, in [`VARIANTS`]' order, as `zone`'s variants
/// name their grids (`zone` a zone's bundle name, `levels/mainlevel/worldart_zs_494`):
/// `None` for a time whose grid can't be found, with why.
pub fn probes(store: &Store, zone: &str) -> Result<[std::result::Result<Probe, String>; 4]> {
    let data = ebx(store, LEVEL)?;
    let level = defaults(&Partition::parse(&data)?)?;
    Ok(VARIANTS.map(|v| {
        let name = format!("{zone}_{v}");
        let grid = ebx(store, &name)
            .and_then(|d| selected_grid(&Partition::parse(&d)?))
            .map_err(|e| e.to_string())?;
        (level.iter())
            .find(|(g, _)| *g == grid)
            .map(|&(_, p)| p)
            .ok_or_else(|| format!("{name}'s grid isn't in {LEVEL}"))
    }))
}

/// The level partition's grids: each `GridGuid` with its default probe.
pub fn defaults(p: &Partition) -> Result<Vec<([u8; 16], Probe)>> {
    let Some(i) = of_type(p, "GiGridLevelEntityData") else {
        bail!("{}: no GiGridLevelEntityData", p.name);
    };
    let level = instance_object(p, i)?;
    let mut guids = Vec::new();
    for g in elements(p, level, "Grids")? {
        let Value::Struct(g) = g else {
            bail!("{}: a grid {g:?}", p.name);
        };
        match field(p, g, "GridGuid")? {
            Some(Value::Guid(guid)) => guids.push(guid),
            v => bail!("{}: a GridGuid {v:?}", p.name),
        }
    }
    let Some(c) = of_type(p, "GiGridProbesLevelCustomData") else {
        bail!("{}: no GiGridProbesLevelCustomData", p.name);
    };
    let custom = elements(p, instance_object(p, c)?, "GiGridAssetData")?;
    if custom.len() != guids.len() {
        bail!(
            "{}: {} grids but {} probes",
            p.name,
            guids.len(),
            custom.len()
        );
    }
    let mut out = Vec::new();
    for (guid, a) in guids.into_iter().zip(custom) {
        let Value::Struct(a) = a else {
            bail!("{}: grid data {a:?}", p.name);
        };
        let terms = (elements(p, a, "DefaultProbe")?.into_iter())
            .map(|v| vec4(p, v))
            .collect::<Result<Vec<_>>>()?;
        out.push((
            guid,
            Probe::of(&terms).map_err(|e| crate::Error(format!("{}: {e}", p.name)))?,
        ));
    }
    Ok(out)
}

/// The grid a zone variant `p` selects: its `GiGridAssetSelectorData`'s first
/// selection event's `AssetGuid`.
pub fn selected_grid(p: &Partition) -> Result<[u8; 16]> {
    let Some(i) = of_type(p, "GiGridAssetSelectorData") else {
        bail!("{}: no GiGridAssetSelectorData", p.name);
    };
    let s = instance_object(p, i)?;
    let Some(Value::Struct(e)) = elements(p, s, "SelectionEvents")?.into_iter().next() else {
        bail!("{}: no selection event", p.name);
    };
    match field(p, e, "AssetGuid")? {
        Some(Value::Guid(g)) => Ok(g),
        v => bail!("{}: an AssetGuid {v:?}", p.name),
    }
}

/// How much of the sun's light the ground sends back up to what it lights, as
/// [`bounce`] reckons it: an 18% grey ground (the grey card the exposure meters),
/// decided by Claude, pending review: the default probe is open sky, while Heat
/// bounces the sun off the city in its Enlighten lightmaps, which aren't read, and
/// the cells' probes, of which only the average is ([`crate::giprobes`]); this stands
/// in for the rest.
pub const GROUND_ALBEDO: f32 = 0.18;

/// The share of the sun's illuminance on level ground that reaches a surface from
/// below, halved on a wall and nothing on a roof: [`GROUND_ALBEDO`] times the visual
/// environment `p`'s `EnlightenComponentData` `BounceScale` (0.65 at midday, 1 at
/// night); 0 for one that isn't a number from 0 to 10.
pub fn bounce(p: &Partition) -> Result<f32> {
    let Some(i) = of_type(p, "EnlightenComponentData") else {
        bail!("{}: no EnlightenComponentData", p.name);
    };
    let b = float(p, instance_object(p, i)?, "BounceScale")?;
    Ok(if (0.0..=10.0).contains(&b) {
        GROUND_ALBEDO * b
    } else {
        0.0
    })
}

/// [`bounce`] of the visual environment `name` in `store`.
pub fn read_bounce(store: &Store, name: &str) -> Result<f32> {
    let data = ebx(store, name)?;
    bounce(&Partition::parse(&data)?)
}

fn of_type(p: &Partition, ty: &str) -> Option<usize> {
    (0..p.instances.len()).find(|&i| p.type_name(p.instances[i].type_index) == ty)
}

fn vec4(p: &Partition, v: Value) -> Result<[f32; 4]> {
    let Value::Struct(o): Value = v else {
        bail!("{}: {v:?} is not a Vec", p.name);
    };
    let f = |n| float(p, o as Object, n);
    Ok([f("x")?, f("y")?, f("z")?, f("w")?])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Midday's default probe as the data holds it (`nfsh ebx STORE
    /// levels/mainlevel/mainlevel`, `GiGridProbesLevelCustomData`, grid 0).
    const MIDDAY: Probe = Probe {
        sh: [
            [5680.8228, 9432.732, 12020.177],
            [2204.21, 3169.2222, 3357.8057],
            [3320.6826, 6569.672, 9537.66],
            [-3626.7546, -5811.4746, -6769.966],
        ],
    };

    #[test]
    fn irradiance_is_the_cosine_lobe_of_the_light() {
        // A uniform sky of 1 cd/m² everywhere: its constant term is 1 / Y00, and any
        // surface gets π lux.
        let uniform = Probe {
            sh: [[1.0 / Y0; 3], [0.0; 3], [0.0; 3], [0.0; 3]],
        };
        for n in [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0]] {
            let e = uniform.irradiance(n);
            assert!((e[0] - std::f32::consts::PI).abs() < 1e-4, "{e:?}");
        }
        // Midday lights a road (facing up) with about 15,000 lux of green sky.
        let up = MIDDAY.irradiance([0.0, 1.0, 0.0])[1];
        assert!((14_500.0..15_500.0).contains(&up), "{up}");
        // Never below 0, even facing away from the light.
        assert!(
            MIDDAY
                .irradiance([0.0, -1.0, 0.0])
                .iter()
                .all(|&v| v >= 0.0)
        );
    }

    #[test]
    fn midday_lobe_points_at_the_sun_bearing() {
        // Midday's sun stands at bearing 153.1° (from +z towards +x): its sky's
        // green x and z terms lean the same way, within 3°.
        let [_, x, _, z] = MIDDAY.sh;
        let sky = x[1].atan2(z[1]).to_degrees();
        assert!((sky - 153.1).abs() < 3.0, "{sky}");
    }

    #[test]
    fn shader_terms_add_up_to_the_irradiance_over_pi() {
        let n = [0.6, 0.8, 0.0];
        let t = MIDDAY.shader_terms(1.0, 1.0);
        let e = MIDDAY.irradiance(n);
        for k in 0..3 {
            let l = t[0][k] + t[1][k] * n[0] + t[2][k] * n[1] + t[3][k] * n[2];
            assert!((l * std::f32::consts::PI / e[k] - 1.0).abs() < 1e-4);
        }
    }

    #[test]
    fn a_short_or_broken_probe_is_an_error() {
        assert!(Probe::of(&[[1.0; 4]; 3]).is_err());
        let mut terms = [[1.0; 4]; 9];
        terms[2][1] = f32::NAN;
        assert!(Probe::of(&terms).is_err());
        assert!(Probe::of(&[[1.0; 4]; 9]).is_ok());
    }

    /// Each time's default probe from the store `NFSH_STORE` points at, as zone 494's
    /// variants name their grids, checked by hand against `nfsh ebx STORE
    /// levels/mainlevel/mainlevel` and `levels/mainlevel/worldart_zs_494_<time>`.
    #[test]
    fn probes_read_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let [midday, night, sunset, overcast] =
            probes(&store, "levels/mainlevel/worldart_zs_494").unwrap();
        assert_eq!(midday.unwrap(), MIDDAY);
        let night = night.unwrap();
        assert_eq!(night.sh[0], [0.109_297_4, 0.244_783_82, 0.246_855_66]);
        // The night is teal, a moonlit 0.3 lux from above; sunset warm from +x.
        let e = night.irradiance([0.0, 1.0, 0.0]);
        assert!(e[1] > e[0] * 2.0 && (0.2..0.4).contains(&e[1]), "{e:?}");
        let s = sunset.unwrap();
        assert!(s.sh[1][0] > s.sh[1][2] * 3.0, "{:?}", s.sh[1]);
        assert!((overcast.unwrap().sh[0][1] - 30.5).abs() < 0.1);
        // BounceScale: 0.65 at midday, 1 at night.
        let b = read_bounce(&store, crate::lighting::MIDDAY).unwrap();
        assert!((b - 0.65 * GROUND_ALBEDO).abs() < 1e-6, "{b}");
        let b = read_bounce(&store, crate::lighting::TEALNIGHT).unwrap();
        assert!((b - GROUND_ALBEDO).abs() < 1e-6, "{b}");
    }
}
