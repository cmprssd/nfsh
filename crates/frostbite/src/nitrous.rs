//! A nitrous tank's tuning (`vehicles/tuning/performanceupgrades/nos/nos_<n>_<kind>_config`):
//! how hard it pushes, how fast it empties and refills. What each value is read as is in
//! docs/FORMATS.md "Nitrous".

use crate::ebx::{Partition, Value};
use crate::level::field;
use crate::powertrain::{Curve, curve, first, positive, value};
use crate::store::Store;
use crate::{Result, bail};

/// The first tank sold, which every car the player drives carries until the garage sells
/// them (DECISIONS "Nitrous").
pub const FIRST: &str = "vehicles/tuning/performanceupgrades/nos/nos_1_balanced_config";

/// The most tanks a car carries; Heat's go to 5.
const MAX_TANKS: i64 = 16;

/// A `RaceVehicleNOSConfigData`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Nitrous {
    /// `Capacity`: what one tank holds.
    pub capacity: f32,
    /// `NumberOfTanks`.
    pub tanks: f32,
    /// `RechargeRate`: how much comes back a second while not burning, by mph.
    pub recharge: Curve,
    /// `FlowRate`: how much burns a second, by seconds since it was fired.
    pub flow: Curve,
    /// `ForceVsSpeed`: its push while it burns, newtons, by mph.
    pub force: Curve,
    /// `TorqueBoost`: the share it adds to the engine's torque.
    pub torque: f32,
    /// `OneShotNOS`: fired, a tank burns out; else it burns while held.
    pub one_shot: bool,
}

impl Nitrous {
    /// The tank `name` of `store`.
    pub fn read(store: &Store, name: &str) -> Result<Self> {
        let Some(asset) = store.ebx(name) else {
            bail!("no ebx named {name} in the store");
        };
        Self::parse(&Partition::parse(&store.entries()?.read(asset.location)?)?)
    }

    pub fn parse(p: &Partition) -> Result<Self> {
        let Some(Value::Int(tanks)) = field(p, first(p)?, "NumberOfTanks")? else {
            bail!("{}: no NumberOfTanks", p.name);
        };
        let n = Self {
            capacity: positive(p, "Capacity")?,
            tanks: tanks.clamp(1, MAX_TANKS) as f32,
            recharge: curve(p, "RechargeRate")?,
            flow: curve(p, "FlowRate")?,
            force: curve(p, "ForceVsSpeed")?,
            torque: value(p, "TorqueBoost")?.max(0.0),
            one_shot: matches!(field(p, first(p)?, "OneShotNOS")?, Some(Value::Bool(true))),
        };
        // Held past its curve it burns at the curve's last rate: at none it never ends.
        if n.flow.at(f32::INFINITY) <= 0.0 {
            bail!("{}: a tank that never empties", p.name);
        }
        Ok(n)
    }

    /// All its tanks hold.
    pub fn full(&self) -> f32 {
        self.capacity * self.tanks
    }

    /// `nos_1_balanced`, its tuning's numbers: for tests.
    pub fn first() -> Self {
        let curve = |hi: [f32; 2], p: &[[f32; 3]]| {
            let mut e = vec![[0.0, 0.0, 1.0], [hi[0], hi[1], p.len() as f32]];
            e.extend_from_slice(p);
            Curve::new(&e).expect("a curve")
        };
        let flat = |hi: [f32; 2]| curve(hi, &[[0.0, 1.0, 0.0], [1.0, 1.0, 0.0]]);
        Self {
            capacity: 3.5,
            tanks: 1.0,
            recharge: flat([250.0, 0.14]),
            flow: curve(
                [2.0, 2.0],
                &[
                    [0.0, 0.655, 78.4752],
                    [0.071_666_665, 0.763_333_3, -30.395_481],
                    [0.22, 0.815, 5.191_519_7],
                    [0.478_333_32, 0.87, -2.037_063_1],
                    [0.738_333_34, 0.906_666_7, 1.305_182_8],
                    [0.85, 0.931_666_7, 0.506_669_3],
                    [0.933_333_34, 0.965, 8.560_44],
                    [1.0, 1.0, -27.905_243],
                ],
            ),
            force: flat([1.0, 20_000.0]),
            torque: 0.2,
            one_shot: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first tank as the store `NFSH_STORE` points at holds it, and every other sold.
    #[test]
    fn reads_the_tanks_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let (read, first) = (Nitrous::read(&store, FIRST).unwrap(), Nitrous::first());
        assert_eq!((read.full(), read.torque), (first.full(), first.torque));
        assert!(read.one_shot && read.flow == first.flow);
        for x in [0.0, 60.0, 200.0] {
            assert!((read.force.at(x) - 20_000.0).abs() < 1e-2);
            assert!((read.recharge.at(x) - 0.14).abs() < 1e-6);
        }
        let folder = FIRST.rsplit_once('/').unwrap().0;
        let mut sold = 0;
        for n in 1..=6 {
            for kind in ["balanced", "power", "duration", "oneshot", "adjustable"] {
                let name = format!("{folder}/nos_{n}_{kind}_config");
                if store.ebx(&name).is_some() {
                    Nitrous::read(&store, &name).unwrap();
                    sold += 1;
                }
            }
        }
        assert!(sold > 20, "{sold}");
    }
}
