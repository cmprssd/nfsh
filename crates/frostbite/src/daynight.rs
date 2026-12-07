//! Heat's day: which look Palm City wears by day and how long it holds it, read from
//! the game's day and night logic ([`Day`]; see `docs/FORMATS.md`, "Day and night").
//!
//! Heat runs no 24-hour clock. Night is a mode the player enters; by day a selector
//! (`DayNightTimeSelector`) picks one of three time-of-day databases at random, holds it
//! for `TimeOfDay_ChangeRateMinutes` real minutes, then picks again, and doesn't repeat
//! one until all three have been shown (its random event disables each output once
//! fired and resets when all have). Each database is a sublevel (`ToD_DayN`) laying a
//! visual environment over the city.

use crate::ebx::{Partition, Ref, Value, name_hash};
use crate::level::{class_ref, elements, field, instance_object};
use crate::progression::ebx;
use crate::store::Store;
use crate::{Result, bail};

/// The day's look selector, a logic prefab.
pub const SELECTOR: &str = "gameplay/daynight/presentation/daynighttimeselector";
/// The schematic that turns the selector's index into a time-of-day database by name.
pub const DATABASES: &str = "levels/mainlevel/timeofday_databases_schematic";
/// Seconds a change of look takes, eased (decided by Claude, pending review: Heat
/// streams the new database's sublevel in and its blend time isn't in the data read).
pub const CHANGE_SECONDS: f64 = 30.0;

/// One of the looks the day is picked from.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    /// The time-of-day database's name (`Day4`).
    pub database: String,
    /// Its neutral visual environment, the partition that lights it.
    pub environment: String,
    /// Its weight in the pick.
    pub weight: f32,
}

/// Heat's day: the looks picked from and how long each is held.
#[derive(Debug, Clone, PartialEq)]
pub struct Day {
    /// Real minutes a look is held (`TimeOfDay_ChangeRateMinutes`).
    pub minutes: f32,
    pub looks: Vec<Look>,
}

impl Day {
    /// Heat's day from `store`.
    pub fn read(store: &Store) -> Result<Self> {
        let data = ebx(store, SELECTOR)?;
        let p = Partition::parse(&data)?;
        let s = selector(&p)?;
        let tweak = store
            .partition_name(&s.rate)
            .ok_or_else(|| crate::Error(format!("{SELECTOR}: its change rate isn't in the store")))?
            .to_string();
        let data = ebx(store, &tweak)?;
        let minutes = default_value(&Partition::parse(&data)?)?;
        let data = ebx(store, DATABASES)?;
        let names = databases(&Partition::parse(&data)?)?;
        let mut looks = Vec::new();
        for (weight, index) in s.picks {
            let Some(database) = names.get(index) else {
                bail!(
                    "{SELECTOR}: index {index} names no database of {}",
                    names.len()
                );
            };
            let bundle = format!("levels/mainlevel/tod_{}", database.to_ascii_lowercase());
            let data = ebx(store, &bundle)?;
            let p = Partition::parse(&data)?;
            let environment = (p.imports.iter())
                .filter_map(|i| store.partition_name(&i.partition))
                .find(|n| n.ends_with("_neutral_ve"))
                .ok_or_else(|| crate::Error(format!("{bundle}: no neutral visual environment")))?
                .to_string();
            looks.push(Look {
                database: database.clone(),
                environment,
                weight,
            });
        }
        Day::new(minutes, looks)
    }

    /// A day of `looks` held `minutes` each; an error for none, or a hold or weight
    /// that isn't a positive number.
    pub fn new(minutes: f32, looks: Vec<Look>) -> Result<Self> {
        if looks.is_empty() {
            bail!("a day of no looks");
        }
        if !(minutes.is_finite() && minutes > 0.0) {
            bail!("a look held {minutes} minutes");
        }
        if let Some(l) = looks
            .iter()
            .find(|l| !(l.weight.is_finite() && l.weight > 0.0))
        {
            bail!("{} weighs {}", l.database, l.weight);
        }
        Ok(Self { minutes, looks })
    }

    /// Which of [`Day::looks`] the `n`th hold of a day seeded `seed` shows: the looks
    /// drawn by weight without putting back, a new draw each time all have been shown.
    pub fn pick(&self, seed: u64, n: u64) -> usize {
        let count = self.looks.len() as u64;
        let (round, at) = (n / count, n % count);
        let mut rng = seed ^ round.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut left: Vec<usize> = (0..self.looks.len()).collect();
        loop {
            let total: f32 = left.iter().map(|&i| self.looks[i].weight).sum();
            let mut r = unit(&mut rng) * total;
            let mut chosen = left.len() - 1;
            for (k, &i) in left.iter().enumerate() {
                if r < self.looks[i].weight {
                    chosen = k;
                    break;
                }
                r -= self.looks[i].weight;
            }
            let i = left.remove(chosen);
            if left.len() as u64 == count - 1 - at {
                return i;
            }
        }
    }

    /// The look `seconds` of real time into a day seeded `seed`, as (shown, next, how
    /// far the change to the next has gone, 0 to 1 and eased): each hold ends with a
    /// change of [`CHANGE_SECONDS`] to the next hold's look.
    pub fn at(&self, seed: u64, seconds: f64) -> (usize, usize, f32) {
        let hold = f64::from(self.minutes) * 60.0;
        let s = if seconds.is_finite() {
            seconds.max(0.0)
        } else {
            0.0
        };
        let n = (s / hold) as u64;
        let (now, next) = (self.pick(seed, n), self.pick(seed, n + 1));
        let left = hold * (n + 1) as f64 - s;
        let change = CHANGE_SECONDS.min(hold);
        let t = (1.0 - left / change).clamp(0.0, 1.0) as f32;
        if now == next || t <= 0.0 {
            (now, now, 0.0)
        } else {
            (now, next, t * t * (3.0 - 2.0 * t))
        }
    }
}

/// splitmix64's next number as a share in [0, 1).
fn unit(state: &mut u64) -> f32 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 40) as f32 / (1u64 << 24) as f32
}

/// What the selector prefab says: each pick's weight and the database index it
/// selects, and the change rate's tweakable (its partition's GUID).
#[derive(Debug, Clone, PartialEq)]
pub struct Selector {
    pub picks: Vec<(f32, usize)>,
    pub rate: [u8; 16],
}

/// The selector prefab `p`: its random event's outputs `Out<k>`, each weighted by its
/// `RandomEventWeight`, wired to a `Select<i>` of an int selector; its tweakable.
pub fn selector(p: &Partition) -> Result<Selector> {
    let of_type =
        |ty: &str| (0..p.instances.len()).find(|&i| p.type_name(p.instances[i].type_index) == ty);
    let (Some(random), Some(tweak)) = (
        of_type("RandomMultiEventEntityData"),
        of_type("TweakableVarEntityData"),
    ) else {
        bail!("{}: no random event or no tweakable", p.name);
    };
    let r = instance_object(p, random)?;
    let weights: Vec<f32> = (elements(p, r, "RandomEventWeight")?.into_iter())
        .map(|v| match v {
            Value::Float32(w) => Ok(w),
            v => Err(crate::Error(format!("{}: a weight {v:?}", p.name))),
        })
        .collect::<Result<_>>()?;
    let mut picks = Vec::new();
    for (k, &w) in weights.iter().enumerate() {
        let out = name_hash(&format!("Out{k}"));
        let target = connections(p)?
            .into_iter()
            .find(|c| c.source == Ref::Internal(random) && c.source_event == out)
            .and_then(|c| (0..64).find(|i| name_hash(&format!("Select{i}")) == c.target_event));
        let Some(index) = target else {
            bail!("{}: the random event's Out{k} selects nothing", p.name);
        };
        picks.push((w, index));
    }
    let t = instance_object(p, tweak)?;
    let Ref::Import(i) = class_ref(p, t, "Asset")? else {
        bail!("{}: the tweakable names no asset", p.name);
    };
    let Some(import) = p.imports.get(i) else {
        bail!("{}: the tweakable's import {i} is missing", p.name);
    };
    Ok(Selector {
        picks,
        rate: import.partition,
    })
}

/// An event connection's ends and events, by hash.
struct Connection {
    source: Ref,
    source_event: u32,
    target_event: u32,
}

fn connections(p: &Partition) -> Result<Vec<Connection>> {
    let o = instance_object(p, 0)?;
    let event = |c, name| -> Result<u32> {
        match field(p, c, name)? {
            Some(Value::Struct(e)) => match field(p, e, "Id")? {
                Some(Value::Int(id)) => Ok(id as u32),
                Some(Value::UInt(id)) => Ok(id as u32),
                v => bail!("{}: {name}'s Id is {v:?}", p.name),
            },
            v => bail!("{}: {name} is {v:?}", p.name),
        }
    };
    let mut out = Vec::new();
    for c in elements(p, o, "EventConnections")? {
        let Value::Struct(c) = c else { continue };
        out.push(Connection {
            source: class_ref(p, c, "Source")?,
            source_event: event(c, "SourceEvent")?,
            target_event: event(c, "TargetEvent")?,
        });
    }
    Ok(out)
}

/// A `TweakableVarAsset`'s `DefaultValue`, a number written as text.
pub fn default_value(p: &Partition) -> Result<f32> {
    let o = instance_object(p, 0)?;
    match field(p, o, "DefaultValue")? {
        Some(Value::String(Some(s))) => s
            .trim()
            .parse()
            .map_err(|_| crate::Error(format!("{}: DefaultValue {s:?}", p.name))),
        v => bail!("{}: DefaultValue is {v:?}", p.name),
    }
}

/// The time-of-day databases by index: the `Events` of the schematic's
/// `SelectEventEntityData`.
pub fn databases(p: &Partition) -> Result<Vec<String>> {
    let Some(i) = (0..p.instances.len())
        .find(|&i| p.type_name(p.instances[i].type_index) == "SelectEventEntityData")
    else {
        bail!("{}: no event selector", p.name);
    };
    (elements(p, instance_object(p, i)?, "Events")?.into_iter())
        .map(|v| match v {
            Value::String(Some(s)) => Ok(s.to_string()),
            v => Err(crate::Error(format!("{}: an event {v:?}", p.name))),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heat() -> Day {
        let look = |d: &str, w| Look {
            database: d.into(),
            environment: format!("{d}_neutral_ve"),
            weight: w,
        };
        Day::new(
            120.0,
            vec![look("Day4", 33.0), look("Day8", 33.0), look("Day9", 34.0)],
        )
        .unwrap()
    }

    #[test]
    fn a_day_needs_looks_held_a_while_and_weighed() {
        let l = heat().looks;
        assert!(Day::new(120.0, Vec::new()).is_err());
        for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(Day::new(bad, l.clone()).is_err(), "{bad}");
        }
        let mut weightless = l.clone();
        weightless[1].weight = 0.0;
        assert!(Day::new(120.0, weightless).is_err());
    }

    #[test]
    fn every_look_is_shown_once_before_any_is_shown_again() {
        let day = heat();
        for seed in 0..200 {
            for round in 0..20 {
                let mut shown: Vec<usize> = (0..3).map(|k| day.pick(seed, round * 3 + k)).collect();
                shown.sort();
                assert_eq!(shown, [0, 1, 2], "seed {seed} round {round}");
            }
        }
        // The same seed, the same day.
        assert_eq!(day.pick(7, 41), day.pick(7, 41));
    }

    #[test]
    fn each_look_comes_first_about_as_often_as_its_weight() {
        let day = heat();
        let mut first = [0u32; 3];
        for seed in 0..3000 {
            first[day.pick(seed, 0)] += 1;
        }
        for (i, n) in first.iter().enumerate() {
            assert!((850..1150).contains(n), "look {i} first {n} times of 3000");
        }
    }

    #[test]
    fn a_look_holds_its_minutes_then_eases_into_the_next() {
        let day = heat();
        let hold = 120.0 * 60.0;
        for seed in 0..50 {
            let (a, b) = (day.pick(seed, 0), day.pick(seed, 1));
            assert_eq!(day.at(seed, 0.0), (a, a, 0.0));
            assert_eq!(day.at(seed, hold - CHANGE_SECONDS - 1.0), (a, a, 0.0));
            let (x, y, t) = day.at(seed, hold - CHANGE_SECONDS / 2.0);
            if a != b {
                assert_eq!((x, y), (a, b));
                assert!((t - 0.5).abs() < 1e-6, "{t}");
            }
            assert_eq!(day.at(seed, hold).0, b);
            // Before the start, or at a time that isn't one, the first look.
            for odd in [-5.0, f64::NAN, f64::INFINITY] {
                assert_eq!(day.at(seed, odd), (a, a, 0.0));
            }
        }
        // The change runs from 0 to 1, never back.
        let seed = (0..).find(|&s| day.pick(s, 0) != day.pick(s, 1)).unwrap();
        let mut last = 0.0;
        for s in 0..300 {
            let (_, _, t) = day.at(seed, hold - CHANGE_SECONDS + f64::from(s) * 0.1);
            assert!((0.0..=1.0).contains(&t) && t >= last, "{t} after {last}");
            last = t;
        }
        assert!(last > 0.99, "{last}");
    }

    /// Heat's day from the store `NFSH_STORE` points at, checked by hand against
    /// `nfsh ebx STORE gameplay/daynight/presentation/daynighttimeselector`,
    /// `gameplay/daynight/timeofday_changerateminutes`, `levels/mainlevel/
    /// timeofday_databases_schematic` and `levels/mainlevel/tod_day4`, `_day8`, `_day9`.
    #[test]
    fn heats_day_reads_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let day = Day::read(&store).unwrap();
        assert_eq!(day.minutes, 120.0);
        let v = "levels/mainlevel/lighting/visualenvironments/lighting_mainlevel_";
        let got: Vec<(&str, &str, f32)> = (day.looks.iter())
            .map(|l| (l.database.as_str(), l.environment.as_str(), l.weight))
            .collect();
        assert_eq!(
            got,
            [
                ("Day4", &*format!("{v}day_02v03_neutral_ve"), 33.0),
                ("Day8", &*format!("{v}day_05_morning_neutral_ve"), 33.0),
                ("Day9", &*format!("{v}day_04_overcast_neutral_ve"), 34.0),
            ]
        );
    }
}
