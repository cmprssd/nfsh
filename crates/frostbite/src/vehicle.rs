//! A car's ebx: its body mesh and the handling values driving it takes. Each car has
//! a folder of player assets (`vehicles/player/<car>/`, its `<car>_mesh` the body,
//! less the parts a player swaps: bumpers, wheels, spoilers) and one of tuning
//! assets (`vehicles/tuning/<car>/`, a partition per system: chassis, engine,
//! aerodynamics, steering and so on), which its `RaceVehicleConfig` brings together.

use crate::ebx::Partition;
use crate::level::{Mesh, float};
use crate::store::Store;
use crate::{Result, bail};

/// The car `nfsh view --drive` drives: a Nissan GT-R (2017), the first of the player
/// cars whose body mesh, tuning and textures the store was seen to hold whole.
pub const DEFAULT_CAR: &str = "car_nissan_gtr_2017";

/// What the arcade driving takes from a car's tuning.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Handling {
    /// `ChassisConfig.Mass`, in kilograms.
    pub mass: f32,
    /// `ChassisConfig.WheelBase`, from front axle to rear, in metres.
    pub wheelbase: f32,
    /// `AerodynamicsConfig.TopSpeed`, read as km/h and given in m/s.
    pub top_speed: f32,
    /// `SteeringConfig.MaxSteeringAngle`, the front wheels' furthest turn, in degrees.
    pub max_steer: f32,
}

/// A drivable car: its name (`car_nissan_gtr_2017`), body mesh and handling.
#[derive(Debug, Clone, PartialEq)]
pub struct Car {
    pub name: String,
    pub mesh: Mesh,
    pub handling: Handling,
}

impl Handling {
    /// The handling in a car's chassis, aerodynamics and steering partitions, each
    /// read from its first instance.
    pub fn parse(chassis: &Partition, aero: &Partition, steering: &Partition) -> Result<Self> {
        let value = |p: &Partition, name: &str| -> Result<f32> {
            let Some(i) = p.instances.first() else {
                bail!("{}: no instances", p.name);
            };
            let v = float(p, p.object(i), name)?;
            if !v.is_finite() || v <= 0.0 {
                bail!("{}: {name} is {v}", p.name);
            }
            Ok(v)
        };
        Ok(Self {
            mass: value(chassis, "Mass")?,
            wheelbase: value(chassis, "WheelBase")?,
            top_speed: value(aero, "TopSpeed")? / 3.6,
            max_steer: value(steering, "MaxSteeringAngle")?,
        })
    }
}

/// The ebx `name` of `store`, decompressed.
fn ebx(store: &Store, name: &str) -> Result<Vec<u8>> {
    let Some(asset) = store.ebx(name) else {
        bail!("no ebx named {name} in the store");
    };
    store
        .entries()?
        .read(asset.location)
        .map_err(|e| crate::Error(format!("{name}: {e}")))
}

/// The mesh asset in the partition `p`: its first instance whose type is a mesh
/// asset's.
fn mesh_of(p: &Partition) -> Result<Mesh> {
    for i in &p.instances {
        let kind = p.type_name(i.type_index);
        if kind.ends_with("MeshAsset") {
            return Ok(Mesh {
                name: p.name.to_lowercase(),
                kind,
                partition: p.header.guid,
            });
        }
    }
    bail!("{}: no mesh asset", p.name)
}

/// Reads the car `car` (e.g. [`DEFAULT_CAR`]) from `store`.
pub fn read(store: &Store, car: &str) -> Result<Car> {
    let car = car.to_lowercase();
    let mesh_data = ebx(store, &format!("vehicles/player/{car}/{car}_mesh"))?;
    let mesh = mesh_of(&Partition::parse(&mesh_data)?)?;
    let tuning = |system: &str| {
        ebx(
            store,
            &format!("vehicles/tuning/{car}/{car}_{system}config"),
        )
    };
    let (chassis, aero, steering) = (
        tuning("chassis")?,
        tuning("aerodynamics")?,
        tuning("steering")?,
    );
    let handling = Handling::parse(
        &Partition::parse(&chassis)?,
        &Partition::parse(&aero)?,
        &Partition::parse(&steering)?,
    )?;
    Ok(Car {
        name: car,
        mesh,
        handling,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ebx::tests::{Builder, F, V};

    fn partition(ty: &'static str, fields: &[(&'static str, f32)], name: &str) -> Vec<u8> {
        let types: Vec<(&'static str, F)> = fields.iter().map(|&(n, _)| (n, F::F32)).collect();
        // The builder's shared empty array names type 2: two structs come first.
        Builder::default()
            .ty("Vec2", false, &[("x", F::F32), ("y", F::F32)])
            .ty(
                "Vec3",
                false,
                &[("x", F::F32), ("y", F::F32), ("z", F::F32)],
            )
            .ty(ty, true, &types)
            .instance(
                ty,
                [1; 16],
                fields.iter().map(|&(_, v)| V::F32(v)).collect(),
            )
            .build(name, [2; 16])
    }

    #[test]
    fn reads_the_handling_from_the_tuning() {
        let chassis = partition(
            "RaceVehicleChassisConfigData",
            &[("Mass", 1740.0), ("WheelBase", 2.782)],
            "tuning/chassis",
        );
        let aero = partition(
            "RaceVehicleAerodynamicsConfigData",
            &[("TopSpeed", 230.0)],
            "a",
        );
        let steering = partition(
            "RaceVehicleSteeringConfigData",
            &[("MaxSteeringAngle", 35.0)],
            "s",
        );
        let parse = |c: &[u8], a: &[u8], s: &[u8]| {
            Handling::parse(
                &Partition::parse(c).unwrap(),
                &Partition::parse(a).unwrap(),
                &Partition::parse(s).unwrap(),
            )
        };
        let h = parse(&chassis, &aero, &steering).unwrap();
        assert_eq!(h.mass, 1740.0);
        assert_eq!(h.wheelbase, 2.782);
        assert!((h.top_speed - 63.89).abs() < 0.01);
        assert_eq!(h.max_steer, 35.0);
        // A missing or nonsensical value is an error, not a car that can't move.
        let still = partition(
            "RaceVehicleAerodynamicsConfigData",
            &[("TopSpeed", 0.0)],
            "a",
        );
        assert!(parse(&chassis, &still, &steering).is_err());
        assert!(parse(&chassis, &steering, &steering).is_err());
    }
}
