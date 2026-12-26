//! Performance parts: Heat's part items (`items/performanceitems/…`), what each changes
//! on a car, and the parts a car comes with. What each value is read as is in
//! docs/FORMATS.md "Performance parts".

use std::collections::BTreeMap;

use crate::ebx::{Partition, Value};
use crate::level::{class_ref, elements, field, float};
use crate::nitrous::Nitrous;
use crate::powertrain::{Curve, curve, first, positive, value};
use crate::progression::int;
use crate::store::Store;
use crate::vehicle::{ebx, ebx_by_guid, imported, item_name, linked, player};
use crate::{Result, bail};

const ITEMS: &str = "items/performanceitems/";
/// What a nitrous, an engine and an induction item's index is into.
const TANKS: &str = "vehicles/tuning/defaulttuning/nosupgradesdatalist";
const ENGINES: &str = "vehicles/tuning/performanceupgrades/genericlists/engine_upgradelist";
const INDUCTIONS: &str =
    "vehicles/tuning/performanceupgrades/genericlists/forcedinduction_upgradelist";
/// Pound-feet times rpm in a horsepower.
const HP: f32 = 5252.0;

/// The slot an item goes in: a car has one of each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Engine,
    Cooling,
    Crankshaft,
    Ecu,
    Manifold,
    Induction,
    Nitrous,
    Suspension,
    Brakes,
    Tyres,
    Gearbox,
    Clutch,
    Differential,
}

impl Kind {
    pub const ALL: [Self; 13] = [
        Self::Engine,
        Self::Cooling,
        Self::Crankshaft,
        Self::Ecu,
        Self::Manifold,
        Self::Induction,
        Self::Nitrous,
        Self::Suspension,
        Self::Brakes,
        Self::Tyres,
        Self::Gearbox,
        Self::Clutch,
        Self::Differential,
    ];

    /// Its name in nfsh's save.
    pub fn key(self) -> &'static str {
        match self {
            Self::Engine => "engine",
            Self::Cooling => "cooling",
            Self::Crankshaft => "crankshaft",
            Self::Ecu => "ecu",
            Self::Manifold => "manifold",
            Self::Induction => "induction",
            Self::Nitrous => "nitrous",
            Self::Suspension => "suspension",
            Self::Brakes => "brakes",
            Self::Tyres => "tyres",
            Self::Gearbox => "gearbox",
            Self::Clutch => "clutch",
            Self::Differential => "differential",
        }
    }

    /// Whether it is part of an engine: another engine comes with its own.
    pub fn in_engine(self) -> bool {
        self.tunes_engine() || matches!(self, Self::Induction | Self::Nitrous)
    }

    /// The kind of an item of the ebx type `name`; `None` for one that is no part (a
    /// frame or drivetrain, which only hold others).
    fn of_type(name: &str) -> Option<Self> {
        Some(match name {
            "EngineStructureItemData" => Self::Engine,
            "CoolingItemData" => Self::Cooling,
            "CrankshaftItemData" => Self::Crankshaft,
            "EcuItemData" => Self::Ecu,
            "ExhaustManifoldItemData" => Self::Manifold,
            "ForcedInductionItemData" => Self::Induction,
            "NosTuningItemData" => Self::Nitrous,
            "SuspensionPerformanceItemData" => Self::Suspension,
            "BrakesItemData" => Self::Brakes,
            "TirePerformanceItemData" => Self::Tyres,
            "TransmissionItemData" => Self::Gearbox,
            "ClutchItemData" => Self::Clutch,
            "DifferentialItemData" => Self::Differential,
            _ => return None,
        })
    }

    /// Whether its level counts towards the engine's added torque ([`Engine::share`]).
    pub fn tunes_engine(self) -> bool {
        matches!(
            self,
            Self::Cooling | Self::Crankshaft | Self::Ecu | Self::Manifold
        )
    }
}

/// The handling styles, in the order of [`Item::styles`] and [`Buckets`]: the item's
/// share field and the `RaceVehicleConfig`'s bucket.
const STYLES: [(&str, &str); 5] = [
    ("GripUpgradePercent", "GripUpgrades"),
    ("DriftUpgradePercent", "DriftUpgrades"),
    ("OnroadUpgradePercent", "OnroadUpgrades"),
    ("OffroadUpgradePercent", "OffroadUpgrades"),
    ("DragUpgradePercent", "DragUpgrades"),
];

/// How a [`Modification`] changes its attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Add,
    Scale,
    Set,
}

/// One change to a car's tuning.
#[derive(Debug, Clone, PartialEq)]
pub struct Modification {
    /// What it changes: the `ATM_…` name without its prefix (`EngineTorque`).
    pub attribute: String,
    pub change: Change,
    pub value: f32,
}

/// A part item.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// Its ebx name, lower case.
    pub name: String,
    pub id: i64,
    pub kind: Kind,
    pub buy: i64,
    pub sell: i64,
    /// `UnlocksAtRepLevel`: 100 and above, no career gets there.
    pub unlocks_at: i64,
    /// `Grade`: its level.
    pub grade: i64,
    /// `Purchasable`: false for stock parts.
    pub sold: bool,
    /// What it changes by itself.
    pub changes: Vec<Modification>,
    /// How far it takes each style's [`Buckets`], 0 to 1, in their order.
    pub styles: [f32; 5],
    /// `SortedScope`: the IDs of the parts that fit it (an engine's own).
    pub fits: Vec<i64>,
    /// An engine's, induction's or nitrous's place in its list of tunings.
    pub tuning: Option<usize>,
}

impl Item {
    /// The part named `name`.
    pub fn read(store: &Store, name: &str) -> Result<Self> {
        match Self::parse(store, &Partition::parse(&ebx(store, name)?)?)? {
            Some(i) => Ok(i),
            None => bail!("{name}: no performance part"),
        }
    }

    /// The part in `p`; `None` if it holds something else.
    pub fn parse(store: &Store, p: &Partition) -> Result<Option<Self>> {
        let Some(i) = p.instances.first() else {
            return Ok(None);
        };
        let Some(kind) = Kind::of_type(&p.type_name(i.type_index)) else {
            return Ok(None);
        };
        let o = p.object(i);
        let Some(Value::Struct(id)) = field(p, o, "Id")? else {
            bail!("{}: no Id", p.name);
        };
        let mut styles = [0.0; 5];
        for (share, (name, _)) in styles.iter_mut().zip(STYLES) {
            *share = value(p, name)?.clamp(0.0, 1.0);
        }
        let index = match kind {
            Kind::Engine => Some("EngineUpgradeIndex"),
            Kind::Induction => Some("ForcedInductionUpgradeIndex"),
            Kind::Nitrous => Some("NOSUpgradeIndex"),
            _ => None,
        };
        let tuning = match index {
            Some(name) => usize::try_from(int(p, 0, name)?).ok(),
            None => None,
        };
        // A nitrous's names a dummy: its tuning is its list's.
        let changes = match imported(p, class_ref(p, o, "PerformanceModifier")?) {
            Some(g) if kind != Kind::Nitrous => {
                modifications(&Partition::parse(&ebx_by_guid(store, &g)?.1)?)?
            }
            _ => Vec::new(),
        };
        Ok(Some(Self {
            name: p.name.to_ascii_lowercase(),
            id: id_of(p, Value::Struct(id))?,
            kind,
            buy: int(p, 0, "BuyPrice")?,
            sell: int(p, 0, "SellPrice")?,
            unlocks_at: int(p, 0, "UnlocksAtRepLevel")?,
            grade: int(p, 0, "Grade")?,
            sold: matches!(field(p, o, "Purchasable")?, Some(Value::Bool(true))),
            changes,
            styles,
            fits: scope(p)?,
            tuning,
        }))
    }
}

/// The number in an `ItemDataId`.
fn id_of(p: &Partition, v: Value) -> Result<i64> {
    let Value::Struct(o) = v else {
        bail!("{}: an ID that isn't an ItemDataId", p.name);
    };
    match field(p, o, "Id")? {
        Some(Value::Int(v)) => Ok(v),
        Some(Value::UInt(v)) if i64::try_from(v).is_ok() => Ok(v as i64),
        other => bail!("{}: an item ID is {other:?}", p.name),
    }
}

/// The IDs of the items `p` says fit it.
fn scope(p: &Partition) -> Result<Vec<i64>> {
    (elements(p, first(p)?, "SortedScope")?.into_iter())
        .map(|v| id_of(p, v))
        .collect()
}

/// The changes a `RaceVehiclePerformanceModifierData` lists.
fn modifications(p: &Partition) -> Result<Vec<Modification>> {
    let mut out = Vec::new();
    for v in elements(p, first(p)?, "PerformanceModifications")? {
        let Value::Struct(o) = v else {
            bail!("{}: a modification that isn't a struct", p.name);
        };
        let member = |name: &str| match field(p, o, name)? {
            Some(Value::Enum(v, ty)) => match p.enum_member(ty, v) {
                Some(m) => Ok(m),
                None => bail!("{}: {name} is {v}, not one of its members", p.name),
            },
            other => bail!("{}: {name} is {other:?}, not an enum", p.name),
        };
        let attribute = member("AttributeToModify")?;
        let change = match member("ModificationType")? {
            "ModificationType_Addition" => Change::Add,
            "ModificationType_Scalar" => Change::Scale,
            "ModificationType_Override" => Change::Set,
            other => bail!("{}: a modification of type {other}", p.name),
        };
        let value = float(p, o, "Value")?;
        if !value.is_finite() {
            bail!("{}: {attribute} changed by {value}", p.name);
        }
        out.push(Modification {
            attribute: attribute.trim_start_matches("ATM_").to_string(),
            change,
            value,
        });
    }
    Ok(out)
}

/// The changes of a `RaceVehiclePerformanceUpgradeData`, which only names their list.
fn upgrade(store: &Store, p: &Partition) -> Result<Vec<Modification>> {
    modifications(&Partition::parse(&linked(
        store,
        p,
        "PerformanceModifierData",
    )?)?)
}

/// Every part the store's `items/performanceitems/` holds, by name, the ones not sold
/// too. One that can't be read is left out, and listed in the second value.
pub fn catalog(store: &Store) -> Result<(Vec<Item>, Vec<String>)> {
    let named: BTreeMap<String, _> = (store.superbundles.iter())
        .flat_map(|sb| &sb.bundles)
        .flat_map(|b| &b.bundle.ebx)
        .filter(|e| {
            (e.name.get(..ITEMS.len())).is_some_and(|start| start.eq_ignore_ascii_case(ITEMS))
        })
        .map(|e| (e.name.to_ascii_lowercase(), e.location))
        .collect();
    let mut entries = store.entries()?;
    let (mut items, mut bad) = (Vec::new(), Vec::new());
    for (name, location) in named {
        let item =
            (entries.read(location)).and_then(|data| Item::parse(store, &Partition::parse(&data)?));
        match item {
            Ok(i) => items.extend(i),
            Err(e) => bad.push(format!("{name}: {e}")),
        }
    }
    Ok((items, bad))
}

/// The parts a car comes with, and what else fits it.
#[derive(Debug, Clone, PartialEq)]
pub struct Stock {
    /// One of each [`Kind`] its item names.
    pub parts: Vec<Item>,
    /// The name of the engine it left the factory with, whichever it has.
    pub engine: Option<String>,
    /// The IDs of the parts its engine, frame and drivetrain take and of the engines
    /// its item does, in order.
    pub fits: Vec<i64>,
}

impl Stock {
    /// Those of the car `car` in its model's `folder`: its item's engine, frame and
    /// drivetrain, and the parts each of them holds. With another `engine` in it (an
    /// engine item's name), that one's parts and what fits it.
    pub fn read(store: &Store, folder: &str, car: &str, engine: Option<&str>) -> Result<Self> {
        let mut stock = Self {
            parts: Vec::new(),
            engine: None,
            fits: Vec::new(),
        };
        let item = ebx(store, &item_name(store, folder, car))?;
        let item = Partition::parse(&item)?;
        stock.fits.extend(scope(&item)?);
        for mut data in subs(store, &item)? {
            let own = Item::parse(store, &Partition::parse(&data)?)?;
            if let Some(own) = own.filter(|i| i.kind == Kind::Engine) {
                stock.engine = Some(own.name);
                if let Some(other) = engine {
                    data = ebx(store, other)?;
                }
            }
            let holder = Partition::parse(&data)?;
            stock.fits.extend(scope(&holder)?);
            stock.parts.extend(Item::parse(store, &holder)?);
            for data in subs(store, &holder)? {
                stock
                    .parts
                    .extend(Item::parse(store, &Partition::parse(&data)?)?);
            }
        }
        if stock.parts.is_empty() {
            bail!("{car}: its item names no performance parts");
        }
        stock.fits.sort_unstable();
        stock.fits.dedup();
        Ok(stock)
    }

    pub fn part(&self, kind: Kind) -> Option<&Item> {
        self.parts.iter().find(|i| i.kind == kind)
    }

    /// Whether `item` goes on this car.
    pub fn takes(&self, item: &Item) -> bool {
        self.fits.binary_search(&item.id).is_ok()
    }
}

/// The performance items among `p`'s `SubItems`, decompressed.
fn subs(store: &Store, p: &Partition) -> Result<Vec<Vec<u8>>> {
    let mut out = Vec::new();
    for v in elements(p, first(p)?, "SubItems")? {
        let Value::Class(r) = v else { continue };
        let Some(guid) = imported(p, r) else { continue };
        let ours = store.partition_name(&guid).is_some_and(|n| {
            (n.get(..ITEMS.len())).is_some_and(|start| start.eq_ignore_ascii_case(ITEMS))
        });
        if ours {
            out.push(ebx_by_guid(store, &guid)?.1);
        }
    }
    Ok(out)
}

/// What each style does to one car at its full share, in the order of
/// [`Item::styles`]: the buckets its `RaceVehicleConfig` names.
#[derive(Debug, Clone, PartialEq)]
pub struct Buckets(pub [Vec<Modification>; 5]);

impl Buckets {
    /// None for a car without that config (the Polestar 1).
    pub fn read(store: &Store, folder: &str, car: &str) -> Result<Self> {
        let Ok(config) = player(store, folder, car, "_racevehicleconfig") else {
            return Ok(Self(Default::default()));
        };
        let config = Partition::parse(&config)?;
        let mut out: [Vec<Modification>; 5] = Default::default();
        for (bucket, (_, name)) in out.iter_mut().zip(STYLES) {
            for v in elements(&config, first(&config)?, name)? {
                let Value::Class(r) = v else { continue };
                let Some(guid) = imported(&config, r) else {
                    continue;
                };
                let data = ebx_by_guid(store, &guid)?.1;
                bucket.extend(upgrade(store, &Partition::parse(&data)?)?);
            }
        }
        Ok(Self(out))
    }
}

/// The partition at `index` of the list `field` of `list`, decompressed.
fn listed(store: &Store, list: &str, field: &str, index: usize) -> Result<Vec<u8>> {
    let data = ebx(store, list)?;
    let p = Partition::parse(&data)?;
    let guid = match elements(&p, first(&p)?, field)?.get(index) {
        Some(Value::Class(r)) => imported(&p, *r),
        _ => None,
    };
    let Some(guid) = guid else {
        bail!("{list}: nothing at {index}");
    };
    Ok(ebx_by_guid(store, &guid)?.1)
}

/// The nitrous tank at `index` of Heat's list ([`Item::tuning`]); `None` for the one
/// that holds nothing.
pub fn tank(store: &Store, index: usize) -> Result<Option<Nitrous>> {
    let data = listed(store, TANKS, "NOSUpgrades", index)?;
    let p = Partition::parse(&data)?;
    if value(&p, "Capacity")? <= 0.0 {
        return Ok(None);
    }
    Nitrous::parse(&p).map(Some)
}

/// What an engine item runs as.
#[derive(Debug, Clone, PartialEq)]
pub struct Engine {
    /// The ebx name of its `RaceVehicleEngineConfigData`, the engine partition
    /// [`crate::powertrain::Tuning`] takes.
    pub config: String,
    /// That config's torque, lb-ft by rpm, and its rev limit.
    pub torque: Curve,
    pub max_rpm: f32,
    /// That config's friction, how much of it brakes by gear, and its idle, as
    /// [`crate::powertrain::Powertrain`] has them.
    pub friction: Curve,
    pub braking: Curve,
    pub idle: f32,
    /// `EngineTorque`'s addition with every part at its best, lb-ft.
    pub added: f32,
    /// The upgrade's other changes.
    pub changes: Vec<Modification>,
    /// `MinLevelOfSubItems` and `MaxLevelOfSubItems`: the part levels that add none
    /// and all of it.
    pub levels: [i64; 2],
    /// `MaxPotentialHP`; -1 for the cops' and a few others.
    pub potential: i64,
}

impl Engine {
    /// The engine of the item `name`.
    pub fn read(store: &Store, name: &str) -> Result<Self> {
        let item = ebx(store, name)?;
        let item = Partition::parse(&item)?;
        let index = int(&item, 0, "EngineUpgradeIndex")?;
        let Ok(index) = usize::try_from(index) else {
            bail!("{name}: an engine at {index}");
        };
        let data = listed(store, ENGINES, "EngineUpgrades", index)?;
        let data = Partition::parse(&data)?;
        let config = linked(store, &data, "EngineConfig")?;
        let config = Partition::parse(&config)?;
        // The semi truck's has no upgrades.
        let mut changes = match imported(&data, class_ref(&data, first(&data)?, "EngineUpgrades")?)
        {
            Some(g) => upgrade(store, &Partition::parse(&ebx_by_guid(store, &g)?.1)?)?,
            None => Vec::new(),
        };
        let mut added = 0.0;
        changes.retain(|m| {
            let torque = m.attribute == "EngineTorque" && m.change == Change::Add;
            if torque {
                added += m.value;
            }
            !torque
        });
        Ok(Self {
            config: config.name.to_ascii_lowercase(),
            torque: curve(&config, "Torque")?,
            max_rpm: positive(&config, "MaxRpm")?,
            friction: curve(&config, "EngineFrictionTorque")?,
            braking: curve(&config, "EngineBrakingVsGear")?,
            idle: positive(&config, "Idle")?,
            added,
            changes,
            levels: [
                int(&item, 0, "MinLevelOfSubItems")?,
                int(&item, 0, "MaxLevelOfSubItems")?,
            ],
            potential: int(&item, 0, "MaxPotentialHP")?,
        })
    }

    /// How much of `added` its cooling, crankshaft, ECU and manifold bring, 0 to 1:
    /// the mean, over the four `grades`, of how far each is from the least level to
    /// the most. That they count alike is a reading.
    pub fn share(&self, grades: [i64; 4]) -> f32 {
        let [least, most] = self.levels;
        if most <= least {
            return if grades.iter().all(|g| *g >= most) {
                1.0
            } else {
                0.0
            };
        }
        let of = |g: i64| (g.clamp(least, most) - least) as f32 / (most - least) as f32;
        grades.into_iter().map(of).sum::<f32>() / 4.0
    }

    /// Its peak power, hp, with `share` of the added torque and `boost`.
    pub fn power(&self, share: f32, boost: &Induction) -> f32 {
        (1..=200)
            .map(|i| {
                let rpm = self.max_rpm * i as f32 / 200.0;
                let torque = self.torque.at(rpm) + self.added * share;
                torque * (1.0 + boost.boost(rpm / self.max_rpm)) * rpm / HP
            })
            .fold(0.0, f32::max)
    }
}

/// What a forced induction adds (`RaceVehicleForcedInductionConfigData`).
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Induction {
    /// `LowBoost` and `HighBoost`: shares of the engine's torque.
    pub low: f32,
    pub high: f32,
    /// `BoostStartRpm`: the share of the rev limit the boost grows from.
    pub start: f32,
    /// `LagTime` and `SpinDownTime`: seconds to build up and to die away.
    pub lag: f32,
    pub spin_down: f32,
}

impl Induction {
    /// The induction at `index` of Heat's list ([`Item::tuning`]).
    pub fn read(store: &Store, index: usize) -> Result<Self> {
        let data = listed(store, INDUCTIONS, "ForcedInductionUpgrades", index)?;
        let p = Partition::parse(&data)?;
        let at_least_none = |name: &str| Ok::<_, crate::Error>(value(&p, name)?.max(0.0));
        Ok(Self {
            low: at_least_none("LowBoost")?,
            high: at_least_none("HighBoost")?,
            start: value(&p, "BoostStartRpm")?.clamp(0.0, 1.0),
            lag: at_least_none("LagTime")?,
            spin_down: at_least_none("SpinDownTime")?,
        })
    }

    /// The share of torque it adds, wound up, at `revs` of the rev limit: low up to
    /// its start, then growing evenly to high at the limit.
    pub fn boost(&self, revs: f32) -> f32 {
        let grown = if self.start < 1.0 {
            ((revs - self.start) / (1.0 - self.start)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.low + (self.high - self.low) * grown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine(levels: [i64; 2]) -> Engine {
        let flat = [
            [0.0, 0.0, 1.0],
            [5252.0, 200.0, 2.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
        ];
        Engine {
            config: String::new(),
            torque: Curve::new(&flat).unwrap(),
            max_rpm: 5252.0,
            friction: Curve::new(&flat).unwrap(),
            braking: Curve::new(&flat).unwrap(),
            idle: 1000.0,
            added: 100.0,
            changes: Vec::new(),
            levels,
            potential: 0,
        }
    }

    #[test]
    fn the_parts_levels_share_the_added_torque() {
        let e = engine([4, 10]);
        assert_eq!(e.share([4; 4]), 0.0);
        assert_eq!(e.share([10; 4]), 1.0);
        assert_eq!(e.share([10, 4, 4, 4]), 0.25);
        assert_eq!(e.share([7; 4]), 0.5);
        // Outside the levels, the ends'.
        assert_eq!(e.share([0, 0, 20, 20]), 0.5);
        // An engine whose stock parts are its best.
        assert_eq!(engine([10, 10]).share([10; 4]), 1.0);
        assert_eq!(engine([10, 10]).share([10, 10, 10, 9]), 0.0);
    }

    #[test]
    fn boost_grows_from_its_start_and_adds_power() {
        let turbo = Induction {
            low: 0.1,
            high: 0.5,
            start: 0.5,
            ..Default::default()
        };
        assert_eq!(turbo.boost(0.2), 0.1);
        assert!((turbo.boost(0.75) - 0.3).abs() < 1e-6);
        assert_eq!(turbo.boost(1.0), 0.5);
        let e = engine([0, 10]);
        assert!((e.power(0.0, &Induction::default()) - 200.0).abs() < 0.01);
        assert!((e.power(1.0, &turbo) - 450.0).abs() < 0.01);
        let late = Induction {
            start: 1.0,
            ..turbo
        };
        assert_eq!(late.boost(1.0), 0.1);
    }

    /// Heat's parts as the store `NFSH_STORE` points at holds them.
    #[test]
    fn reads_the_parts_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let (items, bad) = catalog(&store).unwrap();
        assert!(bad.is_empty(), "{bad:?}");
        let get = |name: &str| {
            let name = format!("{ITEMS}{name}");
            items.iter().find(|i| i.name == name).expect("an item")
        };
        let scale = |attribute: &str, value: f32| Modification {
            attribute: attribute.to_string(),
            change: Change::Scale,
            value,
        };

        let brakes = get("brakes/brakes_1");
        assert_eq!(
            (brakes.kind, brakes.buy, brakes.sell, brakes.unlocks_at),
            (Kind::Brakes, 2500, 1000, 3)
        );
        assert!(brakes.sold && brakes.grade == 1);
        for end in ["Front", "Rear"] {
            let change = scale(&format!("{end}BrakeTorqueVsSpeed"), 1.025);
            assert!(brakes.changes.contains(&change), "{:?}", brakes.changes);
        }
        assert!(!get("brakes/standardbrakesitem").sold);
        assert_eq!(
            get("suspension/suspension_driftoffroad2").styles,
            [0.0, 0.4, 0.0, 0.4, 0.0]
        );
        let shift = &get("clutchitems/clutchitem_005").changes;
        assert!(
            shift.contains(&Modification {
                attribute: "GearChangeTime".to_string(),
                change: Change::Set,
                value: 0.05,
            }),
            "{shift:?}"
        );

        // The M3 E46: its stock parts, what fits it and its buckets.
        let car = "car_bmw_m3e46_2003";
        let stock = Stock::read(&store, car, car, None).unwrap();
        assert_eq!(stock.parts.len(), 13, "{:?}", stock.parts);
        for part in stock.parts.iter().filter(|i| i.kind.tunes_engine()) {
            assert_eq!(part.grade, 4, "{}", part.name);
        }
        let nitrous = stock.part(Kind::Nitrous).unwrap();
        assert!(nitrous.name.ends_with("/nos_1_balanced"));
        assert!(stock.takes(brakes) && stock.takes(get("clutchitems/clutchitem_005")));
        assert!(stock.takes(get("engineparts/cooling8")));
        let buckets = Buckets::read(&store, car, car).unwrap();
        assert!(buckets.0.iter().all(|b| !b.is_empty()));

        let e = Engine::read(&store, &stock.part(Kind::Engine).unwrap().name).unwrap();
        assert_eq!((e.added, e.levels, e.potential), (183.0, [4, 10], 861));
        assert!(e.changes.contains(&scale("RevLimiterTime", 0.7)));

        // With all of an engine's torque and a level 5 dual turbo, its peak power is the
        // most Heat says it can have.
        let turbo = get("fi_items/upgrades/induction_5_dualturbocharger");
        let turbo = Induction::read(&store, turbo.tuning.unwrap()).unwrap();
        assert_eq!((turbo.low, turbo.high, turbo.start), (0.21, 0.375, 0.45));
        let off = |e: &Engine| (e.power(1.0, &turbo) / e.potential as f32 - 1.0).abs();
        assert!(off(&e) < 0.02, "{}", e.power(1.0, &turbo));
        let engines: Vec<Engine> = (items.iter().filter(|i| i.kind == Kind::Engine))
            .map(|i| Engine::read(&store, &i.name).unwrap())
            .filter(|e| e.potential > 0)
            .collect();
        let near = engines.iter().filter(|e| off(e) < 0.03).count();
        assert!(near * 10 > engines.len() * 8, "{near} of {}", engines.len());
    }
}
