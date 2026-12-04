//! Heat's progression values: the rep a level needs, what an event pays by level and
//! place, the fine for a bust, the bank a career starts with and the cars the
//! dealerships sell (see `docs/FORMATS.md`, "Progression").

use crate::ebx::{Partition, Ref, Value};
use crate::level::{elements, field, instance_object};
use crate::store::Store;
use crate::{Result, bail};

/// The rep each level starts at (`IntScoreToIntLevelAsset`, level 1 first).
pub const REP_TABLE: &str = "gameplay/rewards/mainreptable";
/// What an event pays in bank and in rep at each level (index 1 is level 1).
pub const BANK_TABLE: &str = "gameplay/rewards/levelbasedbankrewardtable";
pub const REP_REWARD_TABLE: &str = "gameplay/rewards/levelbasedreprewardtable";
/// The scales of the places after the first (2nd to 6th, then 7th and on).
pub const PLACE_SCALES: [&str; 6] = [
    "gameplay/rewards/2ndplacerewardscale",
    "gameplay/rewards/3rdplacerewardscale",
    "gameplay/rewards/4thplacerewardscale",
    "gameplay/rewards/5thplacerewardscale",
    "gameplay/rewards/6thplacerewardscale",
    "gameplay/rewards/7thplaceandonwardsrewardscale",
];
pub const BASE_FINE: &str = "gameplay/cops/basefine";
pub const BANK_CURRENCY: &str = "items/currencies/bankcurrency";
pub const DEALERSHIP: &str = "items/itemcatalogs/dealershippurchasablevehiclescatalog";

/// A car a dealership sells: its item's name (`car_ford_mustang_1965`), the folder its
/// model is read from (the same, or the model a variant shares:
/// `car_ferrari_458italia_2014` for `car_ferrari_458spider_2011`), the model in that
/// folder it drives as (the item's `vehicles/player/<folder>/<model>_reference`: the
/// car's own name, or `car_porsche_991turbos_2018` for `car_porsche_991turbos_2018_icon`),
/// what it costs, what it sells back for, and the rep level it unlocks at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub car: String,
    pub folder: String,
    pub model: String,
    pub buy: i64,
    pub sell: i64,
    pub unlocks_at: u32,
}

/// What an event pays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Payout {
    pub bank: i64,
    pub rep: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Progression {
    /// The rep each level starts at, level 1 first (at 0).
    pub rep_thresholds: Vec<i64>,
    /// An event's bank and rep at each level; index 0 is no level.
    pub bank_by_level: Vec<i64>,
    pub rep_by_level: Vec<i64>,
    /// The scale of 2nd place to 6th, then 7th and on; 1st is 1.
    pub place_scales: Vec<f32>,
    pub base_fine: i64,
    pub initial_bank: i64,
    pub cars: Vec<Offer>,
}

impl Progression {
    /// Reads every value from `store`.
    pub fn read(store: &Store) -> Result<Self> {
        let place_scales = PLACE_SCALES
            .iter()
            .map(|n| {
                tweakable(store, n)?
                    .parse::<f32>()
                    .map_err(|e| crate::Error(format!("{n}: {e}")))
            })
            .collect::<Result<Vec<f32>>>()?;
        let base_fine = tweakable(store, BASE_FINE)?;
        let base_fine = base_fine
            .parse::<i64>()
            .map_err(|e| crate::Error(format!("{BASE_FINE}: {e}")))?;
        let data = ebx(store, BANK_CURRENCY)?;
        let p = Partition::parse(&data)?;
        let initial_bank = int(&p, 0, "InitialBalance")?;
        Ok(Self {
            rep_thresholds: thresholds(store, REP_TABLE)?,
            bank_by_level: thresholds(store, BANK_TABLE)?,
            rep_by_level: thresholds(store, REP_REWARD_TABLE)?,
            place_scales,
            base_fine,
            initial_bank,
            cars: dealership(store)?,
        })
    }

    /// The level `rep` has reached: 1 at none, up to the table's last.
    pub fn level(&self, rep: i64) -> u32 {
        let reached = self.rep_thresholds.iter().filter(|&&t| rep >= t).count();
        reached.max(1) as u32
    }

    /// What an event pays at `level` for finishing in `place` (1 first): the level's
    /// bank and rep, scaled by the place's scale. A level past the tables pays as
    /// their last.
    pub fn payout(&self, level: u32, place: u32) -> Payout {
        let at = |t: &[i64]| {
            let i = (level as usize).min(t.len().saturating_sub(1));
            t.get(i).copied().unwrap_or(0)
        };
        let scale = match place {
            0 | 1 => 1.0,
            n => (self.place_scales.get(n as usize - 2))
                .or(self.place_scales.last())
                .copied()
                .unwrap_or(1.0),
        };
        let scaled = |v: i64| (v as f64 * f64::from(scale)).round() as i64;
        Payout {
            bank: scaled(at(&self.bank_by_level)),
            rep: scaled(at(&self.rep_by_level)),
        }
    }

    /// The dealership's offer of `car`, if it sells it.
    pub fn offer(&self, car: &str) -> Option<&Offer> {
        self.cars.iter().find(|o| o.car.eq_ignore_ascii_case(car))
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

/// The whole-number field `name` of instance `index` of `p`.
fn int(p: &Partition, index: usize, name: &str) -> Result<i64> {
    match field(p, instance_object(p, index)?, name)? {
        Some(Value::Int(v)) => Ok(v),
        Some(Value::UInt(v)) => {
            i64::try_from(v).map_err(|e| crate::Error(format!("{}: {name}: {e}", p.name)))
        }
        other => bail!("{}: {name} is {other:?}, not a whole number", p.name),
    }
}

/// A `TweakableVarAsset`'s default value, as written.
fn tweakable(store: &Store, name: &str) -> Result<String> {
    let data = ebx(store, name)?;
    let p = Partition::parse(&data)?;
    match field(&p, instance_object(&p, 0)?, "DefaultValue")? {
        Some(Value::String(Some(s))) => Ok(s.trim().to_string()),
        other => bail!("{name}: DefaultValue is {other:?}"),
    }
}

/// An `IntScoreToIntLevelAsset`'s thresholds.
fn thresholds(store: &Store, name: &str) -> Result<Vec<i64>> {
    let data = ebx(store, name)?;
    let p = Partition::parse(&data)?;
    parse_thresholds(&p)
}

pub fn parse_thresholds(p: &Partition) -> Result<Vec<i64>> {
    let values = elements(p, instance_object(p, 0)?, "LevelThresholds")?;
    let t = values
        .into_iter()
        .map(|v| match v {
            Value::Int(x) => Ok(x),
            other => bail!("{}: a threshold is {other:?}", p.name),
        })
        .collect::<Result<Vec<i64>>>()?;
    if t.is_empty() || t.windows(2).any(|w| w[1] < w[0]) {
        bail!("{}: thresholds empty or falling: {t:?}", p.name);
    }
    Ok(t)
}

/// The cars the dealership catalog lists, each item read for its prices; an item
/// that isn't a car's (`items/<folder>/<car>`) or can't be read is left out.
fn dealership(store: &Store) -> Result<Vec<Offer>> {
    let data = ebx(store, DEALERSHIP)?;
    let p = Partition::parse(&data)?;
    let mut cars = Vec::new();
    for v in elements(&p, instance_object(&p, 0)?, "Items")? {
        let Value::Class(Ref::Import(i)) = v else {
            continue;
        };
        let Some(import) = p.imports.get(i) else {
            continue;
        };
        let Some(name) = store.partition_name(&import.partition) else {
            continue;
        };
        let name = name.to_ascii_lowercase();
        let Some((folder, car)) = car_of(&name) else {
            continue;
        };
        let Ok(item) = ebx(store, &name) else {
            continue;
        };
        let Ok(q) = Partition::parse(&item) else {
            continue;
        };
        let (Ok(buy), Ok(sell), Ok(level)) = (
            int(&q, 0, "BuyPrice"),
            int(&q, 0, "SellPrice"),
            int(&q, 0, "UnlocksAtRepLevel"),
        ) else {
            continue;
        };
        let model = model_of(store, &q, folder).unwrap_or_else(|| car.to_string());
        cars.push(Offer {
            car: car.to_string(),
            folder: folder.to_string(),
            model,
            buy,
            sell,
            unlocks_at: u32::try_from(level).unwrap_or(0),
        });
    }
    if cars.is_empty() {
        bail!("{DEALERSHIP}: no cars read");
    }
    Ok(cars)
}

/// The model a car item drives as: the `<model>` of the
/// `vehicles/player/<folder>/<model>_reference` it imports.
fn model_of(store: &Store, item: &Partition, folder: &str) -> Option<String> {
    let prefix = format!("vehicles/player/{folder}/");
    item.imports.iter().find_map(|i| {
        let name = store.partition_name(&i.partition)?.to_ascii_lowercase();
        let model = name.strip_prefix(&prefix)?.strip_suffix("_reference")?;
        (model.starts_with("car_") && !model.contains('/')).then(|| model.to_string())
    })
}

/// The folder and the car of an item named `items/<folder>/<car>`.
pub fn car_of(item: &str) -> Option<(&str, &str)> {
    let rest = item.strip_prefix("items/")?;
    let (folder, file) = rest.split_once('/')?;
    let car = |n: &str| n.starts_with("car_") && !n.contains('/');
    (car(folder) && car(file)).then_some((folder, file))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Progression {
        Progression {
            rep_thresholds: vec![0, 300, 2950, 5150],
            bank_by_level: vec![0, 11000, 11750, 12250, 13000],
            rep_by_level: vec![0, 1000, 1250, 1500, 1500],
            place_scales: vec![0.9, 0.8, 0.7, 0.6, 0.5, 0.4],
            base_fine: 10000,
            initial_bank: 0,
            cars: vec![],
        }
    }

    #[test]
    fn levels_by_rep() {
        let p = sample();
        assert_eq!(p.level(-5), 1);
        assert_eq!(p.level(0), 1);
        assert_eq!(p.level(299), 1);
        assert_eq!(p.level(300), 2);
        assert_eq!(p.level(1_000_000), 4);
    }

    #[test]
    fn payouts_by_level_and_place() {
        let p = sample();
        assert_eq!(
            p.payout(1, 1),
            Payout {
                bank: 11000,
                rep: 1000
            }
        );
        assert_eq!(
            p.payout(2, 2),
            Payout {
                bank: 10575,
                rep: 1125
            }
        );
        assert_eq!(p.payout(1, 12).bank, 4400);
        // Past the table, its last.
        assert_eq!(p.payout(99, 1).bank, 13000);
    }

    #[test]
    fn car_items() {
        let gtr = "car_nissan_gtr_2017";
        assert_eq!(car_of(&format!("items/{gtr}/{gtr}")), Some((gtr, gtr)));
        assert_eq!(car_of("items/car_a/car_b"), Some(("car_a", "car_b")));
        assert_eq!(car_of("items/car_a/b/car_c"), None);
        assert_eq!(car_of("items/currencies/bankcurrency"), None);
    }

    /// Reads the progression from the store `NFSH_STORE` points at, checked by hand
    /// against its partitions (2026-12-04).
    #[test]
    fn reads_heats_progression() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let p = Progression::read(&store).unwrap();
        assert_eq!(p.rep_thresholds.len(), 50);
        assert_eq!(p.rep_thresholds[..3], [0, 300, 2950]);
        assert_eq!(p.rep_thresholds[49], 3_150_650);
        assert_eq!(p.bank_by_level.len(), 51);
        assert_eq!(p.bank_by_level[1], 11000);
        assert_eq!(p.bank_by_level[50], 44000);
        assert_eq!(p.rep_by_level[1], 1000);
        assert_eq!(p.rep_by_level[50], 33750);
        assert_eq!(p.place_scales[0], 0.9);
        assert_eq!(p.place_scales[5], 0.4);
        assert_eq!(p.base_fine, 10000);
        assert_eq!(p.initial_bank, 0);
        let mustang = p.offer("car_ford_mustang_1965").unwrap();
        assert_eq!(
            (mustang.buy, mustang.sell, mustang.unlocks_at),
            (23500, 15500, 12)
        );
        eprintln!("{} cars on offer", p.cars.len());
        assert_eq!(p.cars.len(), 115);
        let spider = p.offer("car_ferrari_458spider_2011").unwrap();
        assert_eq!(spider.folder, "car_ferrari_458italia_2014");
        let icon = p.offer("car_porsche_991turbos_2018_icon").unwrap();
        assert_eq!(
            (icon.folder.as_str(), icon.model.as_str()),
            ("car_porsche_carreras_2014", "car_porsche_991turbos_2018")
        );
        assert!(p.offer(crate::vehicle::DEFAULT_CAR).is_some());
        assert!(p.cars.iter().all(|o| o.buy > 0 && o.unlocks_at <= 50));
    }
}
