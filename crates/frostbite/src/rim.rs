//! A burst tyre's wheel on the road: the material grid's relation between the wheels'
//! rim and the asphalt, a `RaceTirePropertyRelationPhysicsData` ([`Rim::read`]); see
//! `docs/FORMATS.md`, "Burst tyres".

use crate::ebx::{Partition, Ref, Value};
use crate::level::{elements, field, float, instance_object};
use crate::progression::ebx;
use crate::store::Store;
use crate::terrain::{material, property};
use crate::{Result, bail};

/// Palm City's material grid.
pub const GRID: &str = "levels/mainlevel/mainlevel/materialgrid_win32";
/// The wheel config every car's front wheels take, naming the rim's material.
pub const WHEEL: &str = "vehicles/tuning/defaulttuning/defaultwheelconfigfront";
/// The asphalt's modifier in the material grid (the surface map's asphalt, damaged
/// asphalt and quarry carry it; FORMATS "Terrain"): the row the wheels relate to.
pub const ASPHALT: u16 = 97;

/// How a wheel rolling on its rim meets the asphalt.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rim {
    /// The rim's material, as the wheel config packs it.
    pub packed: u32,
    /// Its grip along and across, of a tyre's (`SurfaceGripLong`, `SurfaceGripLat`).
    pub grip: [f32; 2],
    /// Its rolling resistance, of the load.
    pub rolling: f32,
    /// Its drag (`MinDrag` to `MaxDrag`) as its slip angle goes from
    /// `SlipAngleForMinDrag` to `SlipAngleForMaxDrag` degrees: drag, then angle.
    pub drag: [[f32; 2]; 2],
}

impl Rim {
    /// Reads the rim's material from [`WHEEL`] and its relation with [`ASPHALT`] from
    /// [`GRID`].
    pub fn read(store: &Store) -> Result<Self> {
        let wheel = ebx(store, WHEEL)?;
        let p = Partition::parse(&wheel)?;
        let packed = (p.instances.iter().map(|i| p.object(i))).find_map(|o| {
            match field(&p, o, "RimMaterialPair").ok()? {
                Some(Value::Struct(pair)) => match field(&p, pair, "Packed").ok()? {
                    Some(Value::UInt(v)) => u32::try_from(v).ok(),
                    _ => None,
                },
                _ => None,
            }
        });
        let Some(packed) = packed else {
            bail!("{WHEEL}: no RimMaterialPair");
        };
        let grid = ebx(store, GRID)?;
        relation(&Partition::parse(&grid)?, packed)
    }
}

/// The relation between the rim `packed` (its modifier, as a tyre's wheel relates by
/// its modifier) and [`ASPHALT`] in the grid `p`.
fn relation(p: &Partition, packed: u32) -> Result<Rim> {
    let Some(grid) = (p.instances.iter().map(|i| p.object(i)))
        .find(|o| p.type_name(o.type_index) == "MaterialGridData")
    else {
        bail!("{}: no MaterialGridData", p.name);
    };
    let map: Vec<usize> = elements(p, grid, "MaterialIndexMap")?
        .iter()
        .filter_map(|v| match v {
            Value::UInt(v) => usize::try_from(*v).ok(),
            _ => None,
        })
        .collect();
    let row = |index: u16| match map.get(usize::from(index)) {
        Some(&r) => Ok(r),
        None => bail!("{}: material {index} is out of the index map", p.name),
    };
    let modifier = property(packed);
    // A rim with no modifier relates by its material.
    let wheel = row(if modifier == 0 {
        u16::from(material(packed))
    } else {
        modifier
    })?;
    let ground = row(ASPHALT)?;
    let rows = elements(p, grid, "InteractionGrid")?;
    let Some(Value::Struct(r)) = rows.get(wheel) else {
        bail!("{}: no grid row {wheel}", p.name);
    };
    let items = elements(p, *r, "Items")?;
    let Some(Value::Struct(pair)) = items.get(ground) else {
        bail!("{}: no grid item {wheel}, {ground}", p.name);
    };
    for v in elements(p, *pair, "PhysicsPropertyProperties")? {
        let Value::Class(Ref::Internal(i)) = v else {
            continue;
        };
        let o = instance_object(p, i)?;
        if p.type_name(o.type_index) != "RaceTirePropertyRelationPhysicsData" {
            continue;
        }
        let f = |name| float(p, o, name);
        return Ok(Rim {
            packed,
            grip: [f("SurfaceGripLong")?, f("SurfaceGripLat")?],
            rolling: f("RollingResistance")?,
            drag: [
                [f("MinDrag")?, f("SlipAngleForMinDrag")?],
                [f("MaxDrag")?, f("SlipAngleForMaxDrag")?],
            ],
        });
    }
    bail!(
        "{}: no tyre relation between rows {wheel} and {ground}",
        p.name
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_rims_grip_on_asphalt() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let rim = Rim::read(&store).unwrap();
        // Material 52, modifier 7, flag 0x08.
        assert_eq!(rim.packed, 0x0070_3488);
        assert_eq!(rim.grip, [0.2, 0.3]);
        assert_eq!(rim.rolling, 0.01);
        assert_eq!(rim.drag, [[9.0, 0.0], [12.0, 15.0]]);
    }
}
