//! Heat's weather: whether it rains, how hard, and how wet the roads are, as the
//! open world's weather controller runs it (`AllDriveWeatherController`, a logic
//! prefab), read into [`Rules`] and run by [`Weather`]. See `docs/FORMATS.md`,
//! "Weather".
//!
//! The controller drives two state machines. Rain (`Weather/RainStateMachine`) goes
//! NoRain, Drizzle, Rain, DownPour: each time a delay fires a random event either
//! removes the rain or raises it by a step or straight to a downpour; the delay is a
//! random 60 to 300 s while it is dry and 30 s while it rains. Wetness
//! (`Weather/WetnessStateMachine`) goes Dry, LightWet, MediumWet, Soaked: each change of
//! rain adds that rain's water at once and again after a delay by the rain (a
//! drizzle's 10 s, a downpour's 10 s, rain's 20 s), and no rain dries it a step at
//! once and another after 180 s. Each state's amount (0, 0.3, 0.7, 1 for both) is
//! eased in, the rain over 5 s, the wetness over 10 s.

use crate::ebx::{Object, Partition, Ref, Value, name_hash};
use crate::level::{class_ref, elements, field, instance_object};
use crate::progression::ebx;
use crate::store::Store;
use crate::{Result, bail};

/// The open world's weather controller.
pub const CONTROLLER: &str = "gameplay/daynight/presentation/alldriveweathercontroller";
/// Its tweakables: the shortest and longest wait for a change while dry, and the wait
/// while it rains.
pub const DRY_MIN: &str = "gameplay/daynight/weather_changeratesecondsmin";
pub const DRY_MAX: &str = "gameplay/daynight/weather_changeratesecondsmax";
pub const RAINING: &str = "gameplay/daynight/weather_rainchangerate";

/// How hard it rains, the rain state machine's states in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rain {
    None,
    Drizzle,
    Rain,
    DownPour,
}

impl Rain {
    pub const ALL: [Rain; 4] = [Rain::None, Rain::Drizzle, Rain::Rain, Rain::DownPour];

    /// Its name as `--weather` takes it.
    pub fn name(self) -> &'static str {
        match self {
            Rain::None => "dry",
            Rain::Drizzle => "drizzle",
            Rain::Rain => "rain",
            Rain::DownPour => "downpour",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.name() == s)
    }

    fn up(self) -> Self {
        Self::ALL[(self as usize + 1).min(3)]
    }
}

/// What the controller's data says.
#[derive(Debug, Clone, PartialEq)]
pub struct Rules {
    /// Seconds between changes while dry: a random wait between these.
    pub dry_wait: [f32; 2],
    /// Seconds between changes while it rains.
    pub rain_wait: f32,
    /// The chances, at each change, that the rain stops, goes up a step, or goes
    /// straight to a downpour (summing to 1).
    pub stop: f32,
    pub increase: f32,
    pub max_increase: f32,
    /// How much it rains in each [`Rain`] state, 0 to 1.
    pub amount: [f32; 4],
    /// How wet each wetness state is, Dry to Soaked, 0 to 1.
    pub wetness: [f32; 4],
    /// Seconds after a change of rain before its water is added again (or, dry, the
    /// roads dry again), by [`Rain`] state.
    pub wet_wait: [f32; 4],
    /// Seconds the rain's and the wetness's amounts take to ease to a new state's.
    pub rain_ease: f32,
    pub wet_ease: f32,
}

impl Rules {
    /// Heat's rules as its data had them when read, for tests and a store without
    /// the controller.
    pub const HEAT: Rules = Rules {
        dry_wait: [60.0, 300.0],
        rain_wait: 30.0,
        stop: 0.5,
        increase: 0.5 / 3.0,
        max_increase: 1.0 / 3.0,
        amount: [0.0, 0.3, 0.7, 1.0],
        wetness: [0.0, 0.3, 0.7, 1.0],
        wet_wait: [180.0, 10.0, 20.0, 10.0],
        rain_ease: 5.0,
        wet_ease: 10.0,
    };

    /// The controller's rules from `store`.
    pub fn read(store: &Store) -> Result<Self> {
        let tweak = |name: &str| -> Result<f32> {
            let data = ebx(store, name)?;
            crate::daynight::default_value(&Partition::parse(&data)?)
        };
        let dry_wait = [tweak(DRY_MIN)?, tweak(DRY_MAX)?];
        let rain_wait = tweak(RAINING)?;
        let data = ebx(store, CONTROLLER)?;
        let p = Partition::parse(&data)?;
        let mut rules = controller(&p)?;
        rules.dry_wait = dry_wait;
        rules.rain_wait = rain_wait;
        rules.check()?;
        Ok(rules)
    }

    /// An error for a wait or ease that isn't a positive number, chances that don't
    /// sum to 1, or an amount outside 0 to 1.
    pub fn check(&self) -> Result<()> {
        let waits = (self.dry_wait.iter()).chain(&self.wet_wait).chain([
            &self.rain_wait,
            &self.rain_ease,
            &self.wet_ease,
        ]);
        if let Some(w) = waits.into_iter().find(|w| !(w.is_finite() && **w > 0.0)) {
            bail!("weather: a wait of {w} s");
        }
        if self.dry_wait[0] > self.dry_wait[1] {
            bail!("weather: dry waits {:?}", self.dry_wait);
        }
        let chances = [self.stop, self.increase, self.max_increase];
        let sum: f32 = chances.iter().sum();
        if chances.iter().any(|c| c.is_nan() || *c < 0.0) || (sum - 1.0).abs() > 1e-3 {
            bail!("weather: chances {chances:?}");
        }
        let amounts = self.amount.iter().chain(&self.wetness);
        if let Some(a) = amounts.into_iter().find(|a| !(0.0..=1.0).contains(*a)) {
            bail!("weather: an amount of {a}");
        }
        Ok(())
    }
}

/// The controller `p`'s rules, but for its tweakables' waits (left as Heat's).
pub fn controller(p: &Partition) -> Result<Rules> {
    let types = |ty: &str| -> Vec<usize> {
        (0..p.instances.len())
            .filter(|&i| p.type_name(p.instances[i].type_index) == ty)
            .collect()
    };
    let Some(&face) = types("InterfaceDescriptorData").first() else {
        bail!("{}: no interface", p.name);
    };
    let int = |v: Option<Value>| -> Option<u32> {
        match v? {
            Value::Int(n) => Some(n as u32),
            Value::UInt(n) => Some(n as u32),
            _ => None,
        }
    };
    // The interface's fields: id and default.
    let mut defaults = Vec::new();
    for f in elements(p, instance_object(p, face)?, "Fields")? {
        let Value::Struct(f) = f else { continue };
        if let (Some(id), Some(Value::BoxedValue(b))) =
            (int(field(p, f, "Id")?), field(p, f, "BoxedValue")?)
            && let Some(Value::Float32(x)) = p.boxed(&b)?
        {
            defaults.push((id, x));
        }
    }
    let properties: Vec<(Ref, u32, Ref, u32)> =
        (elements(p, instance_object(p, 0)?, "PropertyConnections")?.into_iter())
            .filter_map(|c| match c {
                Value::Struct(c) => Some(c),
                _ => None,
            })
            .map(|c| -> Result<_> {
                Ok((
                    class_ref(p, c, "Source")?,
                    int(field(p, c, "SourceFieldId")?).unwrap_or(0),
                    class_ref(p, c, "Target")?,
                    int(field(p, c, "TargetFieldId")?).unwrap_or(0),
                ))
            })
            .collect::<Result<_>>()?;
    // A float selector by its inputs' names: each input's value, the interface field
    // that feeds it.
    let select = |names: &[&str]| -> Result<(usize, Vec<f32>)> {
        let found = types("SelectFloatEntityData").into_iter().find(|&i| {
            let inputs = instance_object(p, i).and_then(|o| elements(p, o, "Inputs"));
            let inputs: Vec<String> = (inputs.unwrap_or_default().into_iter())
                .filter_map(|v| match v {
                    Value::String(Some(s)) => Some(s.to_string()),
                    _ => None,
                })
                .collect();
            inputs.len() == names.len() && names.iter().zip(&inputs).all(|(a, b)| a == b)
        });
        let Some(i) = found else {
            bail!("{}: no selector of {names:?}", p.name);
        };
        let mut values = Vec::new();
        for name in names {
            let input = name_hash(name);
            let fed = (properties.iter())
                .find(|(s, _, t, f)| {
                    *s == Ref::Internal(face) && *t == Ref::Internal(i) && *f == input
                })
                .map(|&(_, sf, _, _)| sf);
            let value = fed.and_then(|f| defaults.iter().find(|(id, _)| *id == f));
            let Some(&(_, v)) = value else {
                bail!("{}: nothing feeds {name}", p.name);
            };
            values.push(v);
        }
        Ok((i, values))
    };
    let four = |v: Vec<f32>| -> [f32; 4] { [v[0], v[1], v[2], v[3]] };
    let (rain_select, amount) = select(&["Dry", "Drizzle", "Rain", "Downpour"])?;
    let (wet_select, wetness) = select(&["Dry", "LightWet", "MediumWet", "Soaked"])?;
    // The wetness delays' selector: the rain's names and a fifth, DryNight, unused.
    let (_, wet_wait) = select(&["Dry", "Drizzle", "Rain", "Downpour", "DryNight"])?;
    // What a selector's output eases through: the interpolator it feeds (through a
    // synced float), its duration.
    let out = name_hash("Out");
    let fed_by = |from: usize| -> Option<usize> {
        properties.iter().find_map(|(s, sf, t, _)| match (s, t) {
            (Ref::Internal(s), Ref::Internal(t)) if *s == from && *sf == out => Some(*t),
            _ => None,
        })
    };
    let ease = |from: usize| -> Result<f32> {
        let mut at = from;
        for _ in 0..3 {
            let Some(next) = fed_by(at) else { break };
            if p.type_name(p.instances[next].type_index) == "FloatInterpolatorEntityData" {
                return crate::level::float(p, instance_object(p, next)?, "Duration");
            }
            at = next;
        }
        bail!("{}: selector {from} eases through no interpolator", p.name)
    };
    let (rain_ease, wet_ease) = (ease(rain_select)?, ease(wet_select)?);
    // The random events: the outer one stops the rain or fires the inner one, which
    // raises it a step or to the top.
    let randoms: Vec<(usize, Vec<f32>)> = (types("RandomMultiEventEntityData").into_iter())
        .filter_map(|i| {
            let w = instance_object(p, i).and_then(|o| elements(p, o, "RandomEventWeight"));
            let w: Vec<f32> = (w.ok()?.into_iter())
                .filter_map(|v| match v {
                    Value::Float32(x) => Some(x),
                    _ => None,
                })
                .collect();
            (w.len() == 2).then_some((i, w))
        })
        .collect();
    let events = events(p)?;
    let pair = (randoms.iter()).find_map(|(a, wa)| {
        let (b, wb) = randoms.iter().find(|(b, _)| {
            events.iter().any(|e| {
                e.0 == Ref::Internal(*a) && e.1 == name_hash("Out1") && e.2 == Ref::Internal(*b)
            })
        })?;
        Some((*a, wa.clone(), *b, wb.clone()))
    });
    let Some((_, outer, _, inner)) = pair else {
        bail!("{}: no random event firing another", p.name);
    };
    let (o, i) = (outer[0] + outer[1], inner[0] + inner[1]);
    if o.is_nan() || i.is_nan() || o <= 0.0 || i <= 0.0 {
        bail!("{}: weights {outer:?} {inner:?}", p.name);
    }
    // Out0 of the outer event removes the rain; of the inner, raises it a step.
    let stop = outer[0] / o;
    Ok(Rules {
        dry_wait: Rules::HEAT.dry_wait,
        rain_wait: Rules::HEAT.rain_wait,
        stop,
        increase: (1.0 - stop) * inner[0] / i,
        max_increase: (1.0 - stop) * inner[1] / i,
        amount: four(amount),
        wetness: four(wetness),
        wet_wait: [wet_wait[0], wet_wait[1], wet_wait[2], wet_wait[3]],
        rain_ease,
        wet_ease,
    })
}

/// The prefab's event connections: source, its event, target, by hash.
fn events(p: &Partition) -> Result<Vec<(Ref, u32, Ref)>> {
    let id = |c: Object, name: &str| -> Result<u32> {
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
    for c in elements(p, instance_object(p, 0)?, "EventConnections")? {
        let Value::Struct(c) = c else { continue };
        out.push((
            class_ref(p, c, "Source")?,
            id(c, "SourceEvent")?,
            class_ref(p, c, "Target")?,
        ));
    }
    Ok(out)
}

/// The weather as it runs: the rain's and the wetness's states, the waits to their
/// next changes, and their amounts easing to their states'.
#[derive(Debug, Clone, PartialEq)]
pub struct Weather {
    pub rules: Rules,
    pub rain: Rain,
    /// Dry, LightWet, MediumWet, Soaked: 0 to 3.
    pub wet_state: usize,
    /// Seconds to the next change of rain, and to the wetness's second step (none
    /// once taken).
    next_rain: f32,
    next_wet: Option<f32>,
    /// How much it rains and how wet the roads are now, eased, 0 to 1.
    pub amount: f32,
    pub wetness: f32,
    /// The rain look's visibility, 0 to 1 ([`crate::lighting::RAIN_LOOKS`]), and how
    /// long it has rained towards its onset.
    pub look: f32,
    look_wait: f32,
    /// The water on the world, Heat's `WaterCycle` x: 0 dry, 1 in rain, and
    /// [`WATER_AFTER`] once it has stopped, where it stays till the next rain; the
    /// shaders make the film and the puddles of it (see `docs/FORMATS.md`, "Water on
    /// the roads").
    pub water: f32,
    /// Seconds since the rain was last above [`LOOK_RAIN`].
    dry_for: f32,
    seed: u64,
    /// Held as it is: no changes (a shot's `--weather`).
    pub held: bool,
}

impl Weather {
    /// The weather starting dry, as Heat's does, its waits drawn from `seed`.
    pub fn new(rules: Rules, seed: u64) -> Self {
        let mut w = Self {
            rules,
            rain: Rain::None,
            wet_state: 0,
            next_rain: 0.0,
            next_wet: None,
            amount: 0.0,
            wetness: 0.0,
            look: 0.0,
            look_wait: 0.0,
            water: 0.0,
            dry_for: 0.0,
            seed,
            held: false,
        };
        w.next_rain = w.wait();
        w
    }

    /// The weather held at `rain`, the roads as wet as that rain leaves them after a
    /// while, already eased in.
    pub fn held(rules: Rules, rain: Rain) -> Self {
        let mut w = Self::new(rules, 0);
        w.rain = rain;
        w.wet_state = match rain {
            Rain::None => 0,
            Rain::Drizzle => 2,
            Rain::Rain | Rain::DownPour => 3,
        };
        w.amount = w.rules.amount[rain as usize];
        w.wetness = w.rules.wetness[w.wet_state];
        if w.amount > LOOK_RAIN {
            (w.look, w.look_wait, w.water) = (1.0, LOOK_ONSET, 1.0);
        }
        w.held = true;
        w
    }

    /// The weather held dry after rain: the roads as it leaves them.
    pub fn held_after(rules: Rules) -> Self {
        let mut w = Self::held(rules, Rain::None);
        w.wet_state = 2;
        w.wetness = w.rules.wetness[2];
        w.water = WATER_AFTER;
        w
    }

    /// A share of 1 from the seed (splitmix64).
    fn unit(&mut self) -> f32 {
        self.seed = self.seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 40) as f32 / (1u64 << 24) as f32
    }

    /// The wait to the next change of rain: random while dry.
    fn wait(&mut self) -> f32 {
        if self.rain == Rain::None {
            let [lo, hi] = self.rules.dry_wait;
            lo + (hi - lo) * self.unit()
        } else {
            self.rules.rain_wait
        }
    }

    /// The wetness machine's step for the rain now: water added, or dried.
    fn wet_step(&mut self) {
        self.wet_state = match self.rain {
            Rain::None => self.wet_state.saturating_sub(1),
            Rain::Drizzle => match self.wet_state {
                0 => 1,
                1 | 2 => 2,
                s => s,
            },
            Rain::Rain => match self.wet_state {
                0 => 2,
                _ => 3,
            },
            Rain::DownPour => 3,
        };
    }

    /// Runs the weather `dt` seconds on.
    pub fn tick(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let mut left = dt.min(3600.0);
        while !self.held && left > 0.0 {
            let step = left
                .min(self.next_rain)
                .min(self.next_wet.unwrap_or(f32::INFINITY));
            left -= step;
            self.next_rain -= step;
            if let Some(w) = &mut self.next_wet {
                *w -= step;
                if *w <= 0.0 {
                    self.next_wet = None;
                    self.wet_step();
                }
            }
            if self.next_rain <= 0.0 {
                let r = self.unit();
                let was = self.rain;
                self.rain = if r < self.rules.stop {
                    Rain::None
                } else if r < self.rules.stop + self.rules.increase {
                    self.rain.up()
                } else {
                    Rain::DownPour
                };
                if self.rain != was {
                    // A change of rain: its water at once, again after its wait.
                    self.wet_step();
                    self.next_wet = Some(self.rules.wet_wait[self.rain as usize]);
                }
                self.next_rain = self.wait();
            }
        }
        let ease = |now: f32, to: f32, secs: f32| {
            let step = dt / secs.max(1e-3);
            if (to - now).abs() <= step {
                to
            } else {
                now + step * (to - now).signum()
            }
        };
        self.amount = ease(
            self.amount,
            self.rules.amount[self.rain as usize],
            self.rules.rain_ease,
        );
        self.wetness = ease(
            self.wetness,
            self.rules.wetness[self.wet_state.min(3)],
            self.rules.wet_ease,
        );
        if self.amount > LOOK_RAIN {
            self.dry_for = 0.0;
            self.look_wait = (self.look_wait + dt).min(LOOK_ONSET);
            if self.look_wait >= LOOK_ONSET {
                self.look = (self.look + dt / LOOK_RISE).min(1.0);
                self.water = ease(self.water, 1.0, LOOK_RISE);
            }
        } else {
            self.dry_for += dt;
            if !self.held && self.water > 0.0 && self.dry_for > DRYING[0] {
                self.water = ease(self.water, WATER_AFTER, DRYING[1] / (WATER_AFTER - 1.0));
            }
            self.look_wait = 0.0;
            self.look = (self.look - dt / LOOK_FALL).max(0.0);
        }
    }
}

/// The rain above which Heat lays its rain look (`levels/mainlevel/timeofday_databases`:
/// a `CompareFloatEntityData` of the weather's `Rain` against 0.1 sets a bool each
/// database's schematic starts and stops its rain timelines by).
pub const LOOK_RAIN: f32 = 0.1;
/// The rain look's onset, rise and fall in seconds, as `levels/mainlevel/tod_day09_schematic`'s
/// timelines play its visibility: the onset (`PlaybackRate` 0.03) keeps it 0 to
/// 1.0167 and brings it to 1 by 2.2833; the drying (0.06) takes it from 1 at 6.3667
/// to 0 by 8.05. Linear here (Heat's curves ease in and out).
pub const LOOK_ONSET: f32 = 1.016_666_7 / 0.03;
pub const LOOK_RISE: f32 = (2.283_333_3 - 1.016_666_7) / 0.03;
pub const LOOK_FALL: f32 = (8.05 - 6.366_667) / 0.06;
/// The water left once the rain has stopped: the same schematic's drying timeline takes
/// `WaterCycle`'s x from 1 to 1.2 and holds it to its end.
pub const WATER_AFTER: f32 = 1.2;
/// How long after the rain it starts to, and how long it takes, in seconds: 1 at 7,
/// 1.2 by 8.9833, the timeline starting at 6.3667, at 0.06.
pub const DRYING: [f32; 2] = [(7.0 - 6.366_667) / 0.06, (8.983_334 - 7.0) / 0.06];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heats_rules_check_and_bad_ones_dont() {
        Rules::HEAT.check().unwrap();
        let bad = [
            Rules {
                rain_wait: 0.0,
                ..Rules::HEAT
            },
            Rules {
                stop: 0.9,
                ..Rules::HEAT
            },
            Rules {
                amount: [0.0, 0.3, 0.7, 1.5],
                ..Rules::HEAT
            },
            Rules {
                dry_wait: [300.0, 60.0],
                ..Rules::HEAT
            },
            Rules {
                wet_ease: f32::NAN,
                ..Rules::HEAT
            },
        ];
        for r in bad {
            assert!(r.check().is_err(), "{r:?}");
        }
    }

    #[test]
    fn it_starts_dry_and_waits_a_dry_while_before_any_rain() {
        for seed in 0..100 {
            let mut w = Weather::new(Rules::HEAT, seed);
            assert_eq!(
                (w.rain, w.wet_state, w.amount, w.wetness),
                (Rain::None, 0, 0.0, 0.0)
            );
            w.tick(59.9);
            assert_eq!(w.rain, Rain::None, "seed {seed}");
        }
    }

    #[test]
    fn rain_comes_eases_in_and_wets_the_roads() {
        // Over many runs of an hour: half the dry rolls start rain, so a dry spell is
        // some 360 s; half the wet rolls stop it, so a shower some 60 s: it rains
        // about a seventh of the time, mostly hard (two of every three raises go
        // straight to a downpour).
        let (mut raining, mut downpour, mut soaked, mut total) = (0u32, 0u32, 0u32, 0u32);
        for seed in 0..40 {
            let mut w = Weather::new(Rules::HEAT, seed);
            for _ in 0..3600 {
                let before = w.amount;
                w.tick(1.0);
                // Eased: never more than a fifth of the way a second.
                assert!((w.amount - before).abs() <= 0.2 + 1e-6);
                assert!((0.0..=1.0).contains(&w.amount) && (0.0..=1.0).contains(&w.wetness));
                total += 1;
                raining += u32::from(w.rain != Rain::None);
                downpour += u32::from(w.rain == Rain::DownPour);
                soaked += u32::from(w.wet_state == 3);
            }
        }
        let share = |n: u32| n as f32 / total as f32;
        assert!((0.09..0.22).contains(&share(raining)), "{}", share(raining));
        assert!(
            share(downpour) > share(raining) / 3.0,
            "{}",
            share(downpour)
        );
        assert!(share(soaked) > 0.03, "{}", share(soaked));
    }

    #[test]
    fn the_roads_dry_a_step_when_the_rain_stops_and_another_later() {
        let mut w = Weather::held(Rules::HEAT, Rain::DownPour);
        assert_eq!((w.wet_state, w.amount, w.wetness), (3, 1.0, 1.0));
        w.held = false;
        w.rain = Rain::None;
        w.wet_step();
        w.next_wet = Some(Rules::HEAT.wet_wait[0]);
        w.next_rain = 1e6;
        w.tick(10.0);
        assert_eq!(w.wet_state, 2);
        assert!((w.wetness - 0.7).abs() < 1e-5, "{}", w.wetness);
        w.tick(175.0);
        assert_eq!(w.wet_state, 1);
        w.tick(1000.0);
        // No more changes of rain, no more drying.
        assert_eq!(w.wet_state, 1);
        assert!((w.wetness - 0.3).abs() < 1e-5);
    }

    #[test]
    fn the_water_comes_with_the_rain_and_dries_to_puddles() {
        let mut w = Weather::new(Rules::HEAT, 1);
        (w.rain, w.next_rain) = (Rain::Rain, 1e6);
        // The rain passes 0.1 in its first seconds; the look waits 33.9 s, then 42.2.
        for _ in 0..30 {
            w.tick(1.0);
        }
        assert_eq!(w.water, 0.0);
        for _ in 0..50 {
            w.tick(1.0);
        }
        assert!((w.water - 1.0).abs() < 1e-4, "{}", w.water);
        // Stopped: as wet for 10 s more, 1.2 within 45, then no drier.
        w.rain = Rain::None;
        for _ in 0..10 {
            w.tick(1.0);
        }
        assert!((w.water - 1.0).abs() < 1e-4, "{}", w.water);
        for _ in 0..45 {
            w.tick(1.0);
        }
        assert_eq!(w.water, 1.2);
        w.tick(1000.0);
        assert_eq!(w.water, 1.2);
        // Rain again brings it back to 1.
        w.rain = Rain::DownPour;
        for _ in 0..60 {
            w.tick(1.0);
        }
        assert!((w.water - 1.0).abs() < 1e-4, "{}", w.water);
        let after = Weather::held_after(Rules::HEAT);
        assert_eq!((after.water, after.amount), (1.2, 0.0));
    }

    #[test]
    fn a_held_weather_doesnt_change() {
        let mut w = Weather::held(Rules::HEAT, Rain::Drizzle);
        w.tick(10_000.0);
        assert_eq!((w.rain, w.wet_state), (Rain::Drizzle, 2));
        assert!((w.amount - 0.3).abs() < 1e-6);
        assert_eq!(Rain::parse("downpour"), Some(Rain::DownPour));
        assert_eq!(Rain::parse("snow"), None);
    }

    #[test]
    fn heats_controller_reads_as_its_data_says() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let r = Rules::read(&store).unwrap();
        let h = Rules::HEAT;
        assert!(
            (r.increase - h.increase).abs() < 1e-6
                && (r.max_increase - h.max_increase).abs() < 1e-6,
            "{r:?}"
        );
        assert_eq!(
            Rules {
                increase: h.increase,
                max_increase: h.max_increase,
                ..r
            },
            h
        );
    }
}
