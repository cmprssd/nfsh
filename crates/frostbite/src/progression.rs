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
/// The starter cars' templates: `items/templateitems/<folder>/template_startercar_<car>`
/// (the folder is `starter_cars` or `startercar`).
pub const STARTER_FOLDER: &str = "items/templateitems/";
pub const STARTER_PREFIX: &str = "template_startercar_";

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
    /// The cars a new career may start with, by car name; each read from its own car
    /// item, whether the dealership sells it or not.
    pub starters: Vec<Offer>,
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
            starters: starters(store)?,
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

    /// The starter `car`, if it is one.
    pub fn starter(&self, car: &str) -> Option<&Offer> {
        self.starters
            .iter()
            .find(|o| o.car.eq_ignore_ascii_case(car))
    }

    /// What is known of `car`: the dealership's offer, else the starter's.
    pub fn car(&self, car: &str) -> Option<&Offer> {
        self.offer(car).or_else(|| self.starter(car))
    }
}

/// The ebx `name` of `store`, decompressed.
pub(crate) fn ebx(store: &Store, name: &str) -> Result<Vec<u8>> {
    let Some(asset) = store.ebx(name) else {
        bail!("no ebx named {name} in the store");
    };
    store
        .entries()?
        .read(asset.location)
        .map_err(|e| crate::Error(format!("{name}: {e}")))
}

/// The whole-number field `name` of instance `index` of `p`.
pub(crate) fn int(p: &Partition, index: usize, name: &str) -> Result<i64> {
    match field(p, instance_object(p, index)?, name)? {
        Some(Value::Int(v)) => Ok(v),
        Some(Value::UInt(v)) => {
            i64::try_from(v).map_err(|e| crate::Error(format!("{}: {name}: {e}", p.name)))
        }
        other => bail!("{}: {name} is {other:?}, not a whole number", p.name),
    }
}

/// A `TweakableVarAsset`'s default value, as written.
pub(crate) fn tweakable(store: &Store, name: &str) -> Result<String> {
    let data = ebx(store, name)?;
    let p = Partition::parse(&data)?;
    match field(&p, instance_object(&p, 0)?, "DefaultValue")? {
        Some(Value::String(Some(s))) => Ok(s.trim().to_string()),
        other => bail!("{name}: DefaultValue is {other:?}"),
    }
}

/// An `IntScoreToIntLevelAsset`'s thresholds.
pub(crate) fn thresholds(store: &Store, name: &str) -> Result<Vec<i64>> {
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
        if let Some(o) = car_item(store, &name.to_ascii_lowercase()) {
            cars.push(o);
        }
    }
    if cars.is_empty() {
        bail!("{DEALERSHIP}: no cars read");
    }
    Ok(cars)
}

/// The car item `name` (`items/<folder>/<car>`) read as an offer: its prices, its
/// unlock level and the model it drives as; `None` if it isn't one or can't be read.
fn car_item(store: &Store, name: &str) -> Option<Offer> {
    let (folder, car) = car_of(name)?;
    let item = ebx(store, name).ok()?;
    let q = Partition::parse(&item).ok()?;
    let buy = int(&q, 0, "BuyPrice").ok()?;
    let sell = int(&q, 0, "SellPrice").ok()?;
    let level = int(&q, 0, "UnlocksAtRepLevel").ok()?;
    let model = model_of(store, &q, folder).unwrap_or_else(|| car.to_string());
    Some(Offer {
        car: car.to_string(),
        folder: folder.to_string(),
        model,
        buy,
        sell,
        unlocks_at: u32::try_from(level).unwrap_or(0),
    })
}

/// The starter cars, by car name. A template names its car only through the parts it
/// imports (`items/car_ford_mustang_1965/hoods/…`): the car is the `items/<car>/`
/// folder most of them sit in, read from its car item `items/<car>/<car>`.
fn starters(store: &Store) -> Result<Vec<Offer>> {
    let mut names: Vec<String> = (store.superbundles.iter())
        .flat_map(|sb| &sb.bundles)
        .flat_map(|b| &b.bundle.ebx)
        .map(|e| e.name.to_ascii_lowercase())
        .filter(|n| is_starter(n))
        .collect();
    names.sort_unstable();
    names.dedup();
    let mut cars: Vec<Offer> = Vec::new();
    for name in &names {
        let Ok(data) = ebx(store, name) else { continue };
        let Ok(p) = Partition::parse(&data) else {
            continue;
        };
        let parts = (p.imports.iter()).filter_map(|i| store.partition_name(&i.partition));
        let Some(car) = starter_car(parts) else {
            continue;
        };
        if cars.iter().any(|o| o.car == car) {
            continue;
        }
        if let Some(o) = car_item(store, &format!("items/{car}/{car}")) {
            cars.push(o);
        }
    }
    if cars.is_empty() {
        bail!("no starter cars read from {STARTER_FOLDER}*/{STARTER_PREFIX}*");
    }
    cars.sort_by(|a, b| a.car.cmp(&b.car));
    Ok(cars)
}

/// Whether `name` is a starter car's template.
fn is_starter(name: &str) -> bool {
    name.strip_prefix(STARTER_FOLDER)
        .and_then(|r| r.split_once('/'))
        .is_some_and(|(_, file)| file.starts_with(STARTER_PREFIX) && !file.contains('/'))
}

/// The car whose `items/<car>/` folder most of `imports` sit in (ignoring case); the
/// first such folder on a tie.
pub fn starter_car<'a>(imports: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for name in imports {
        let name = name.to_ascii_lowercase();
        let Some((folder, _)) = name.strip_prefix("items/").and_then(|r| r.split_once('/')) else {
            continue;
        };
        let folder = folder.to_string();
        if !folder.starts_with("car_") {
            continue;
        }
        match counts.iter_mut().find(|(f, _)| *f == folder) {
            Some((_, n)) => *n += 1,
            None => counts.push((folder, 1)),
        }
    }
    let most = counts.iter().map(|(_, n)| *n).max()?;
    counts.into_iter().find(|(_, n)| *n == most).map(|(f, _)| f)
}

/// The model a car item drives as: the `<model>` of the
/// `vehicles/player/<folder>/<model>_reference` it imports.
pub(crate) fn model_of(store: &Store, item: &Partition, folder: &str) -> Option<String> {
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
            starters: vec![],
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
    fn a_starter_names_its_car_by_its_parts() {
        let imports = [
            "items/shared_tires/shared_tire_regular_default_f",
            "items/car_ford_mustang_1965/hoods/car_ford_mustang_1965_hood_seta",
            "Items/Car_Ford_Mustang_1965/boots/x",
            "items/car_other/hoods/y",
            "items/itemtags/startercartag",
        ];
        assert_eq!(
            starter_car(imports.into_iter()).as_deref(),
            Some("car_ford_mustang_1965")
        );
        assert_eq!(starter_car(["items/itemtags/x"].into_iter()), None);
        assert!(is_starter(
            "items/templateitems/startercar/template_startercar_180sxtypex_1996"
        ));
        assert!(!is_starter(
            "items/templateitems/startercar/a/template_startercar_x"
        ));
        assert!(!is_starter("items/temporaryitems/startercardummyitems"));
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
        let starters: Vec<&str> = p.starters.iter().map(|o| o.car.as_str()).collect();
        assert_eq!(
            starters,
            [
                "car_bmw_m3e30evo2_1988",
                "car_ford_mustang_1965",
                "car_nissan_180sxtypex_1996"
            ]
        );
        let sx = p.starter("car_nissan_180sxtypex_1996").unwrap();
        assert_eq!((sx.buy, sx.sell, sx.unlocks_at), (43500, 28500, 14));
        for o in &p.starters {
            let car = crate::vehicle::read_in(&store, &o.folder, &o.model);
            assert!(car.is_ok(), "{}: {:?}", o.car, car.err());
        }
    }
}
