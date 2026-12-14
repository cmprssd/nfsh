//! Heat's heat: the score a pursuit builds, the heat level it reaches, the rep it
//! converts to when the player gets away, and the fine by heat level when busted (see
//! `docs/FORMATS.md`, "Heat"), the heat and rep a collision with a cop scores; and the cops each escalation level sends, by day and by
//! night ([`Escalation`]), and the waves of more cops each level sends ([`Wave`]); and the
//! bonus the heat level adds to a night's rep when it is banked ([`Heat::night_bonus`]).

use crate::ebx::{Partition, Ref, Value};
use crate::level::{elements, field, instance_object};
use crate::progression::{ebx, thresholds, tweakable};
use crate::store::Store;
use crate::{Error, Result, bail};

/// The heat score each heat level starts at (`IntScoreToIntLevelAsset`, heat 1 first).
pub const LEVEL_TABLE: &str = "gameplay/scoring/heatlevelthresholdtable";
/// The heat a second of chase scores at heat 1, and its multiplier.
pub const CHASE_SCORE: &str = "gameplay/tweakables/copchasedefaultheatscore";
pub const CHASE_MULTIPLIER: &str = "gameplay/tweakables/scoring_copchasemultiplier_heat";
/// The rep an escape scores for each interval the pursuit ran, its scale, and the
/// interval in seconds.
pub const ESCAPE_REP: &str = "gameplay/tweakables/escapedcopsdefaultrepscore";
pub const ESCAPE_SCALE: &str = "gameplay/tweakables/rep_escapedchaserepscore";
pub const ESCAPE_INTERVAL: &str = "gameplay/statemachines/escapedscoretimeinterval";
/// The heat and rep a collision with a cop scores, their multipliers, and the speed
/// the player must be going for it to count, m/s
/// (`gameplay/scoring/secondtosecond/addheatoncopcollision`).
pub const COLLISION_HEAT: &str = "gameplay/tweakables/copcollisiondefaultheatscore";
pub const COLLISION_HEAT_MULTIPLIER: &str =
    "gameplay/tweakables/scoring_copcollisionheatmultiplier";
pub const COLLISION_REP: &str = "gameplay/tweakables/copcollisiondefaultrepscore";
pub const COLLISION_REP_MULTIPLIER: &str = "gameplay/tweakables/scoring_copcollisionrepmultiplier";
pub const HIT_SPEED: &str = "gameplay/cops/playerminspeedforchasestart";
/// The heat and rep a takedown (a cop wrecked by the player) scores, and their
/// multipliers (`gameplay/scoring/takedownscoringlogic`).
pub const TAKEDOWN_HEAT: &str = "gameplay/tweakables/takedowndefaultheatscore";
pub const TAKEDOWN_HEAT_MULTIPLIER: &str = "gameplay/tweakables/scoring_takedown_heatmultiplier";
pub const TAKEDOWN_REP: &str = "gameplay/tweakables/takedowndefaultrepscore";
pub const TAKEDOWN_REP_MULTIPLIER: &str = "gameplay/tweakables/scoring_takedown_repmultiplier";
/// The night's heat building, whose interface holds the bonus each heat level adds to
/// the rep banked (`FloatHubEntityData`, selected by the heat level, heat 0 first).
pub const MULTIPLIER_LOGIC: &str = "gameplay/scoring/secondtosecond/robotoheatbuildinglogic";
/// Whether the heat converts to rep at a bonus or a penalty.
pub const CONVERSION_BUFF: &str = "gameplay/tweakables/buff_heatconversion";
pub const CONVERSION_DEBUFF: &str = "gameplay/tweakables/debuff_heatconversion";

/// The power of the heat level a second of chase is scaled by
/// (`gameplay/tweakables/copchasescoringlogic`'s `MathEntityData`: `x ^ 1.75 * m`).
pub const CHASE_POWER: f32 = 1.75;
/// The power of the heat level a cop collision's heat is scaled by
/// (`addheatoncopcollision`'s `MathEntityData`: `x ^ 2.1 * m`).
pub const COLLISION_POWER: f32 = 2.1;
/// The power of the heat level a takedown's heat is scaled by
/// (`takedownscoringlogic`'s `MathEntityData`: `x ^ 2.2 * m`).
pub const TAKEDOWN_POWER: f32 = 2.2;
/// The conversion's scale with the buff on, with the debuff on, and with neither
/// (`gameplay/rewards/heatconversionmodifiers`: 1.5, 0.5, multiplied, else 1).
pub const BUFF: f32 = 1.5;
pub const DEBUFF: f32 = 0.5;
/// The highest heat level: Heat's shot lists go to heat 5 (`shotlist_get_heatlevel_5`);
/// the table's sixth value ends heat 5's bar.
pub const MAX_LEVEL: u32 = 5;

/// Heat's heat values.
#[derive(Debug, Clone, PartialEq)]
pub struct Heat {
    /// The heat score each level starts at, heat 1 first (at 0).
    pub thresholds: Vec<i64>,
    pub chase_score: i64,
    pub chase_multiplier: f32,
    pub escape_rep: i64,
    pub escape_scale: f32,
    /// Seconds of pursuit per [`Heat::escape_rep`].
    pub escape_interval: f32,
    /// Rep per point of heat score when it is converted.
    pub conversion: f32,
    pub collision_heat: i64,
    pub collision_heat_multiplier: f32,
    pub collision_rep: i64,
    pub collision_rep_multiplier: f32,
    /// The speed above which the player's collision with a cop counts, m/s.
    pub hit_speed: f32,
    pub takedown_heat: i64,
    pub takedown_heat_multiplier: f32,
    pub takedown_rep: i64,
    pub takedown_rep_multiplier: f32,
    /// The bonus each heat level adds to the night's rep when it is banked, heat 0
    /// first: Heat shows it as the multiplier `1 + bonus` (×1.5 at heat 1).
    pub night_bonus: Vec<f32>,
}

/// The largest bonus a heat level may add: more is read as a broken table.
const MOST_BONUS: f32 = 100.0;

impl Heat {
    /// Reads every value from `store`.
    pub fn read(store: &Store) -> Result<Self> {
        let num = |name: &str| -> Result<f32> {
            let s = tweakable(store, name)?;
            match s.parse::<f32>() {
                Ok(v) if v.is_finite() => Ok(v),
                _ => Err(Error(format!("{name}: {s:?} is not a number"))),
            }
        };
        let on = |name: &str| -> Result<bool> {
            let s = tweakable(store, name)?;
            s.parse::<bool>()
                .map_err(|_| Error(format!("{name}: {s:?} is not true or false")))
        };
        let mut conversion = 1.0;
        if on(CONVERSION_BUFF)? {
            conversion *= BUFF;
        }
        if on(CONVERSION_DEBUFF)? {
            conversion *= DEBUFF;
        }
        Ok(Self {
            thresholds: thresholds(store, LEVEL_TABLE)?,
            chase_score: num(CHASE_SCORE)?.round() as i64,
            chase_multiplier: num(CHASE_MULTIPLIER)?,
            escape_rep: num(ESCAPE_REP)?.round() as i64,
            escape_scale: num(ESCAPE_SCALE)?,
            escape_interval: num(ESCAPE_INTERVAL)?,
            conversion,
            collision_heat: num(COLLISION_HEAT)?.round() as i64,
            collision_heat_multiplier: num(COLLISION_HEAT_MULTIPLIER)?,
            collision_rep: num(COLLISION_REP)?.round() as i64,
            collision_rep_multiplier: num(COLLISION_REP_MULTIPLIER)?,
            hit_speed: num(HIT_SPEED)?,
            takedown_heat: num(TAKEDOWN_HEAT)?.round() as i64,
            takedown_heat_multiplier: num(TAKEDOWN_HEAT_MULTIPLIER)?,
            takedown_rep: num(TAKEDOWN_REP)?.round() as i64,
            takedown_rep_multiplier: num(TAKEDOWN_REP_MULTIPLIER)?,
            night_bonus: night_bonus(store)?,
        })
    }

    /// The bonus heat `level` adds to the rep banked at night: the table's entry for
    /// it, the last for a level past it, none without a table.
    pub fn bonus(&self, level: u32) -> f32 {
        let i = (level as usize).min(self.night_bonus.len().saturating_sub(1));
        self.night_bonus.get(i).copied().unwrap_or(0.0)
    }

    /// The rep a night's `unbanked` rep banks for at heat `level`: itself and its bonus
    /// (`sec2sec_scorebanking`: the bonus, `unbanked × bonus` rounded, is the
    /// `ConvertedHeatReward`).
    pub fn banked(&self, unbanked: i64, level: u32) -> i64 {
        let unbanked = unbanked.max(0);
        let bonus = (unbanked as f64 * f64::from(self.bonus(level))).round();
        let bonus = if bonus.is_finite() { bonus as i64 } else { 0 };
        unbanked.saturating_add(bonus.max(0))
    }

    /// The heat level `score` has reached: 1 at none, up to [`MAX_LEVEL`].
    pub fn level(&self, score: i64) -> u32 {
        let reached = self.thresholds.iter().filter(|&&t| score >= t).count();
        (reached as u32).clamp(1, MAX_LEVEL)
    }

    /// The least heat score at heat `level` (clamped to 1..=[`MAX_LEVEL`]): the score
    /// [`Heat::level`] reaches it at; 0 where the table has no such row.
    pub fn least(&self, level: u32) -> i64 {
        let i = level.clamp(1, MAX_LEVEL) as usize - 1;
        self.thresholds.get(i).copied().unwrap_or(0).max(0)
    }

    /// The heat score a second of chase adds at heat `level`: the chase score times
    /// the level to the [`CHASE_POWER`] times its multiplier, rounded.
    pub fn chase(&self, level: u32) -> i64 {
        let x = level.clamp(1, MAX_LEVEL) as f32;
        let v = self.chase_score as f32 * x.powf(CHASE_POWER) * self.chase_multiplier;
        if v.is_finite() { v.round() as i64 } else { 0 }
    }

    /// The heat score a collision with a cop adds at heat `level`: the collision's heat
    /// times the level to the [`COLLISION_POWER`] times its multiplier, rounded.
    pub fn collision(&self, level: u32) -> i64 {
        let x = level.clamp(1, MAX_LEVEL) as f32;
        let v =
            self.collision_heat as f32 * x.powf(COLLISION_POWER) * self.collision_heat_multiplier;
        if v.is_finite() { v.round() as i64 } else { 0 }
    }

    /// The rep a collision with a cop scores: its rep times its multiplier, rounded.
    pub fn collision_rep(&self) -> i64 {
        let v = self.collision_rep as f32 * self.collision_rep_multiplier;
        if v.is_finite() { v.round() as i64 } else { 0 }
    }

    /// The heat score a takedown adds at heat `level`: the takedown's heat times the
    /// level to the [`TAKEDOWN_POWER`] times its multiplier, rounded.
    pub fn takedown(&self, level: u32) -> i64 {
        let x = level.clamp(1, MAX_LEVEL) as f32;
        let v = self.takedown_heat as f32 * x.powf(TAKEDOWN_POWER) * self.takedown_heat_multiplier;
        if v.is_finite() { v.round() as i64 } else { 0 }
    }

    /// The rep a takedown scores: its rep times its multiplier, rounded.
    pub fn takedown_rep(&self) -> i64 {
        let v = self.takedown_rep as f32 * self.takedown_rep_multiplier;
        if v.is_finite() { v.round() as i64 } else { 0 }
    }

    /// The rep an escape earns from a pursuit that ran `seconds`: the escape rep, scaled,
    /// for each whole interval run.
    pub fn escape(&self, seconds: f32) -> i64 {
        if !(seconds.is_finite() && self.escape_interval > 0.0) {
            return 0;
        }
        let intervals = (seconds.max(0.0) / self.escape_interval).floor();
        (self.escape_rep as f32 * self.escape_scale * intervals).round() as i64
    }

    /// The rep a heat `score` converts to.
    pub fn converted(&self, score: i64) -> i64 {
        (score.max(0) as f64 * f64::from(self.conversion)).round() as i64
    }

    /// The fine for a bust at heat `level`: the base fine times the level.
    pub fn fine(base_fine: i64, level: u32) -> i64 {
        base_fine.saturating_mul(i64::from(level.clamp(1, MAX_LEVEL)))
    }
}

/// The night's bonus by heat level, read from [`MULTIPLIER_LOGIC`]: its
/// `FloatHubEntityData`'s inputs, in its `HashedInput` order, each fed by an interface
/// field (a `PropertyConnection` from the `InterfaceDescriptorData`) whose default is a
/// boxed float.
fn night_bonus(store: &Store) -> Result<Vec<f32>> {
    let data = ebx(store, MULTIPLIER_LOGIC)?;
    let p = Partition::parse(&data)?;
    let of_type = |name: &str| -> Result<usize> {
        let found: Vec<usize> = (p.instances.iter().enumerate())
            .filter(|(_, i)| p.type_name(i.type_index) == name)
            .map(|(k, _)| k)
            .collect();
        match found[..] {
            [k] => Ok(k),
            _ => bail!("{}: {} {name}s, not one", p.name, found.len()),
        }
    };
    let int = |v: Option<Value>| -> Option<u32> {
        match v? {
            Value::Int(n) => Some(n as u32),
            Value::UInt(n) => Some(n as u32),
            _ => None,
        }
    };
    let (hub, face) = (
        of_type("FloatHubEntityData")?,
        of_type("InterfaceDescriptorData")?,
    );
    let hub_object = instance_object(&p, hub)?;
    let inputs: Vec<u32> = elements(&p, hub_object, "HashedInput")?
        .into_iter()
        .map(|v| int(Some(v)).ok_or_else(|| Error(format!("{}: a hub input is {v:?}", p.name))))
        .collect::<Result<_>>()?;
    let count = int(field(&p, hub_object, "InputCount")?).unwrap_or(0) as usize;
    if count == 0 || count > inputs.len() {
        bail!("{}: the hub has {count} of {} inputs", p.name, inputs.len());
    }
    // The interface's fields: id and default.
    let mut defaults = Vec::new();
    for f in elements(&p, instance_object(&p, face)?, "Fields")? {
        let Value::Struct(f) = f else { continue };
        let (Some(id), Some(Value::BoxedValue(b))) =
            (int(field(&p, f, "Id")?), field(&p, f, "BoxedValue")?)
        else {
            continue;
        };
        defaults.push((id, b));
    }
    let connections = elements(&p, instance_object(&p, 0)?, "PropertyConnections")?;
    let mut out = Vec::with_capacity(count);
    for &input in &inputs[..count] {
        let mut fed = None;
        for c in &connections {
            let Value::Struct(c) = *c else { continue };
            let ends = (field(&p, c, "Target")?, field(&p, c, "Source")?);
            if ends
                != (
                    Some(Value::Class(Ref::Internal(hub))),
                    Some(Value::Class(Ref::Internal(face))),
                )
            {
                continue;
            }
            if int(field(&p, c, "TargetFieldId")?) == Some(input) {
                fed = int(field(&p, c, "SourceFieldId")?);
            }
        }
        let Some(source) = fed else {
            bail!("{}: no interface field feeds hub input {input}", p.name);
        };
        let Some((_, boxed)) = defaults.iter().find(|(id, _)| *id == source) else {
            bail!("{}: interface field {source} has no default", p.name);
        };
        let bonus = match p.boxed(boxed)? {
            Some(Value::Float32(x)) if (0.0..=MOST_BONUS).contains(&x) => x,
            None => 0.0,
            other => bail!("{}: interface field {source} holds {other:?}", p.name),
        };
        out.push(bonus);
    }
    Ok(out)
}

/// The heat score each cop escalation level starts at: the heat levels' thresholds
/// with the half-steps between them (`IntScoreToIntLevelAsset`).
pub const ESCALATION_TABLE: &str = "gameplay/scoring/copescalationlevelthresholdtable";
/// The cops each escalation level sends by day and by night (`HeatEscalationTableAsset`).
pub const DAY_TABLE: &str = "gameplay/cops/dayheatescalationtable";
pub const NIGHT_TABLE: &str = "gameplay/cops/nightheatescalationtable";
/// The folder the cops' vehicle tags are in, left off their names.
pub const TAG_FOLDER: &str = "vehicles/vehicletags/";

/// So many vehicles of one tag chasing (a `CopEntry`): `tag` is its vehicle tag's name
/// without [`TAG_FOLDER`] (`cop_crownvic_night_vehicletag`).
#[derive(Debug, Clone, PartialEq)]
pub struct Chaser {
    pub tag: String,
    pub count: u32,
}

impl Chaser {
    /// Whether the tag is a car's, not the helicopter's.
    pub fn is_car(&self) -> bool {
        !self.tag.contains("helicopter")
    }
}

/// An escalation entry's reinforcements: `cops` more cars every `every` seconds of
/// chase (`NumberOfWaveCops`, `TimeBetweenWaves`); none when either is 0.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Wave {
    pub cops: u32,
    pub every: f32,
}

impl Wave {
    /// Whether this entry sends waves at all.
    pub fn sends(&self) -> bool {
        self.cops > 0 && self.every > 0.0
    }
}

/// The cops a pursuit escalates through: the score each escalation level starts at,
/// and the chasers and waves each level sends, by day and by night (entry 0 is no
/// pursuit's).
#[derive(Debug, Clone, PartialEq)]
pub struct Escalation {
    pub thresholds: Vec<i64>,
    pub day: Vec<Vec<Chaser>>,
    pub night: Vec<Vec<Chaser>>,
    /// Each entry's waves, as the tables are ordered (missing ones send none).
    pub day_waves: Vec<Wave>,
    pub night_waves: Vec<Wave>,
}

impl Escalation {
    /// Reads the thresholds and both tables from `store`.
    pub fn read(store: &Store) -> Result<Self> {
        let table = |name: &str| -> Result<(Vec<Vec<Chaser>>, Vec<Wave>)> {
            let data = ebx(store, name)?;
            let p = Partition::parse(&data)?;
            parse_table(store, &p)
        };
        let (day, day_waves) = table(DAY_TABLE)?;
        let (night, night_waves) = table(NIGHT_TABLE)?;
        Ok(Self {
            thresholds: thresholds(store, ESCALATION_TABLE)?,
            day,
            night,
            day_waves,
            night_waves,
        })
    }

    /// The escalation level `score` has reached: how many thresholds it is at or past
    /// (1 from the start, as the first is 0), held to the table's last entry. Entry 0,
    /// no pursuit's, sends no one.
    pub fn level(&self, score: i64) -> usize {
        let reached = self.thresholds.iter().filter(|&&t| score >= t).count();
        let last = self.day.len().min(self.night.len()).saturating_sub(1);
        reached.clamp(1.min(last), last)
    }

    /// The cars chasing at `score`, by day or by night, one tag each, in the table's
    /// order (the helicopter left out: it isn't a car).
    pub fn cars(&self, score: i64, night: bool) -> Vec<&str> {
        let table = if night { &self.night } else { &self.day };
        let Some(entry) = table.get(self.level(score)) else {
            return Vec::new();
        };
        (entry.iter().filter(|c| c.is_car()))
            .flat_map(|c| std::iter::repeat_n(c.tag.as_str(), c.count as usize))
            .collect()
    }

    /// The wave the level `score` has reached sends, by day or by night.
    pub fn wave(&self, score: i64, night: bool) -> Wave {
        let waves = if night {
            &self.night_waves
        } else {
            &self.day_waves
        };
        waves.get(self.level(score)).copied().unwrap_or_default()
    }

    /// The cars a wave at `score` brings: `cops` of them, taking the level's car tags
    /// in turn (no ebx names a wave's cars; decided by Claude, pending review).
    pub fn wave_cars(&self, score: i64, night: bool) -> Vec<&str> {
        let cars = self.cars(score, night);
        let wave = self.wave(score, night);
        if cars.is_empty() || !wave.sends() {
            return Vec::new();
        }
        (0..wave.cops as usize)
            .map(|k| cars[k % cars.len()])
            .collect()
    }

    /// Whether the level `score` has reached sends the helicopter, by day or by night.
    pub fn helicopter(&self, score: i64, night: bool) -> bool {
        let table = if night { &self.night } else { &self.day };
        (table.get(self.level(score))).is_some_and(|e| e.iter().any(|c| !c.is_car() && c.count > 0))
    }

    /// Whether any level sends the helicopter, by day or by night.
    pub fn sends_helicopter(&self, night: bool) -> bool {
        let table = if night { &self.night } else { &self.day };
        (table.iter()).any(|e| e.iter().any(|c| !c.is_car() && c.count > 0))
    }

    /// The most cars any level sends, by day or by night.
    pub fn most(&self, night: bool) -> usize {
        let table = if night { &self.night } else { &self.day };
        (table.iter())
            .map(|e| {
                e.iter()
                    .filter(|c| c.is_car())
                    .map(|c| c.count as usize)
                    .sum()
            })
            .max()
            .unwrap_or(0)
    }
}

/// The most of one tag an entry may send: more is read as a broken table.
const MOST_OF_A_TAG: i64 = 16;

/// The most cops one wave may bring: more is read as a broken table.
const MOST_IN_A_WAVE: i64 = 16;

/// A `HeatEscalationTableAsset`'s entries: each one's `ChaseCopsStructure`, its tags'
/// names read from the store's partition names, and its wave.
fn parse_table(store: &Store, p: &Partition) -> Result<(Vec<Vec<Chaser>>, Vec<Wave>)> {
    let mut table = Vec::new();
    let mut waves = Vec::new();
    for entry in elements(p, instance_object(p, 0)?, "Entries")? {
        let Value::Struct(e) = entry else {
            bail!("{}: an entry is {entry:?}", p.name);
        };
        let mut chasers = Vec::new();
        for c in elements(p, e, "ChaseCopsStructure")? {
            let Value::Struct(c) = c else {
                bail!("{}: a cop entry is {c:?}", p.name);
            };
            let count = match field(p, c, "Count")? {
                Some(Value::Int(n)) if (0..=MOST_OF_A_TAG).contains(&n) => n as u32,
                Some(Value::UInt(n)) if n <= MOST_OF_A_TAG as u64 => n as u32,
                other => bail!("{}: a cop count is {other:?}", p.name),
            };
            let tag = match field(p, c, "Tag")? {
                Some(Value::Class(Ref::Import(i))) => (p.imports.get(i))
                    .and_then(|im| store.partition_name(&im.partition))
                    .map(|n| n.to_ascii_lowercase()),
                _ => None,
            };
            let Some(tag) = tag else {
                bail!("{}: a cop entry's tag isn't a named import", p.name);
            };
            let tag = tag.strip_prefix(TAG_FOLDER).unwrap_or(&tag).to_string();
            chasers.push(Chaser { tag, count });
        }
        table.push(chasers);
        let cops = match field(p, e, "NumberOfWaveCops")? {
            Some(Value::Int(n)) if (0..=MOST_IN_A_WAVE).contains(&n) => n as u32,
            Some(Value::UInt(n)) if n <= MOST_IN_A_WAVE as u64 => n as u32,
            other => bail!("{}: NumberOfWaveCops is {other:?}", p.name),
        };
        let every = match field(p, e, "TimeBetweenWaves")? {
            Some(Value::Float32(x)) if x.is_finite() && x >= 0.0 => x,
            Some(Value::Int(n)) if n >= 0 => n as f32,
            Some(Value::UInt(n)) => n as f32,
            other => bail!("{}: TimeBetweenWaves is {other:?}", p.name),
        };
        waves.push(Wave { cops, every });
    }
    if table.len() < 2 {
        bail!("{}: {} entries, too few", p.name, table.len());
    }
    Ok((table, waves))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Heat {
        Heat {
            thresholds: vec![0, 3000, 7600, 23700, 86300, 148800],
            chase_score: 20,
            chase_multiplier: 1.0,
            escape_rep: 100,
            escape_scale: 1.0,
            escape_interval: 30.0,
            conversion: 1.0,
            collision_heat: 120,
            collision_heat_multiplier: 1.0,
            collision_rep: 20,
            collision_rep_multiplier: 1.0,
            hit_speed: 5.0,
            takedown_heat: 600,
            takedown_heat_multiplier: 1.0,
            takedown_rep: 100,
            takedown_rep_multiplier: 0.25,
            night_bonus: vec![0.0, 0.5, 1.0, 2.0, 3.0, 4.0],
        }
    }

    #[test]
    fn a_nights_rep_banks_with_its_heats_bonus() {
        let h = sample();
        assert_eq!(h.bonus(0), 0.0);
        assert_eq!(h.bonus(1), 0.5);
        assert_eq!(h.bonus(5), 4.0);
        assert_eq!(h.bonus(99), 4.0);
        assert_eq!(h.banked(1000, 1), 1500);
        assert_eq!(h.banked(1001, 1), 1502); // 500.5 rounds up
        assert_eq!(h.banked(1000, 3), 3000);
        assert_eq!(h.banked(1000, 5), 5000);
        assert_eq!(h.banked(-5, 5), 0);
        assert_eq!(h.banked(i64::MAX, 5), i64::MAX);
        let none = Heat {
            night_bonus: Vec::new(),
            ..sample()
        };
        assert_eq!(none.banked(1000, 3), 1000);
    }

    #[test]
    fn heat_levels_by_score() {
        let h = sample();
        assert_eq!(h.level(-1), 1);
        assert_eq!(h.level(0), 1);
        assert_eq!(h.level(2999), 1);
        assert_eq!(h.level(3000), 2);
        assert_eq!(h.level(23_700), 4);
        assert_eq!(h.level(86_300), 5);
        // Past the table's end, still heat 5.
        assert_eq!(h.level(10_000_000), 5);
    }

    #[test]
    fn each_heat_level_starts_at_its_threshold() {
        let h = sample();
        for level in 1..=MAX_LEVEL {
            assert_eq!(h.level(h.least(level)), level);
            assert_eq!(h.level(h.least(level) - 1), level.saturating_sub(1).max(1));
        }
        assert_eq!((h.least(0), h.least(4), h.least(99)), (0, 23_700, 86_300));
        let short = Heat {
            thresholds: vec![],
            ..sample()
        };
        assert_eq!(short.least(3), 0);
    }

    #[test]
    fn a_second_of_chase_scores_more_at_higher_heat() {
        let h = sample();
        assert_eq!(h.chase(1), 20);
        assert_eq!(h.chase(2), 67); // 20 * 2^1.75 = 67.3
        assert_eq!(h.chase(5), 334); // 20 * 5^1.75 = 334.4
        assert_eq!(h.chase(0), 20);
        assert_eq!(h.chase(99), 334);
    }

    #[test]
    fn escapes_convert_heat_to_rep_and_busts_are_fined_by_heat() {
        let h = sample();
        assert_eq!(h.escape(29.9), 0);
        assert_eq!(h.escape(95.0), 300);
        assert_eq!(h.escape(f32::NAN), 0);
        assert_eq!(h.converted(4321), 4321);
        assert_eq!(h.converted(-5), 0);
        let half = Heat {
            conversion: DEBUFF,
            ..sample()
        };
        assert_eq!(half.converted(4321), 2161);
        assert_eq!(Heat::fine(10_000, 1), 10_000);
        assert_eq!(Heat::fine(10_000, 3), 30_000);
        assert_eq!(Heat::fine(10_000, 0), 10_000);
        assert_eq!(Heat::fine(i64::MAX, 5), i64::MAX);
    }

    #[test]
    fn a_takedown_scores_more_heat_at_higher_heat() {
        let h = sample();
        assert_eq!(h.takedown(1), 600);
        assert_eq!(h.takedown(2), 2757); // 600 * 2^2.2 = 2756.9
        assert_eq!(h.takedown(5), 20696); // 600 * 5^2.2 = 20695.8
        assert_eq!(h.takedown(0), 600);
        assert_eq!(h.takedown_rep(), 25); // 100 * 0.25
        let broken = Heat {
            takedown_heat_multiplier: f32::NAN,
            ..sample()
        };
        assert_eq!(broken.takedown(3), 0);
    }

    #[test]
    fn a_cop_collision_scores_more_heat_at_higher_heat() {
        let h = sample();
        assert_eq!(h.collision(1), 120);
        assert_eq!(h.collision(2), 514); // 120 * 2^2.1 = 514.4
        assert_eq!(h.collision(5), 3524); // 120 * 5^2.1 = 3524.0
        assert_eq!(h.collision(0), 120);
        assert_eq!(h.collision_rep(), 20);
        let double = Heat {
            collision_heat_multiplier: 2.0,
            collision_rep_multiplier: 2.0,
            ..sample()
        };
        assert_eq!((double.collision(1), double.collision_rep()), (240, 40));
    }

    /// Reads the heat values from the store `NFSH_STORE` points at, checked by hand
    /// against its partitions (2026-12-05; the night bonus 2026-12-07).
    #[test]
    fn reads_heats_heat() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        assert_eq!(Heat::read(&store).unwrap(), sample());
    }

    fn chasers(list: &[(&str, u32)]) -> Vec<Chaser> {
        (list.iter())
            .map(|&(tag, count)| Chaser {
                tag: tag.to_string(),
                count,
            })
            .collect()
    }

    /// The night table's first five entries and its last, as the store has them.
    fn escalation() -> Escalation {
        let (cv, ch, vette) = (
            "cop_crownvic_night_vehicletag",
            "cop_dodgecharger_night_vehicletag",
            "cop_corvette_night_vehicletag",
        );
        let ks = "killswitchvehicletag_night";
        let night = vec![
            chasers(&[]),
            chasers(&[(cv, 2)]),
            chasers(&[(cv, 1), (cv, 1)]),
            chasers(&[(cv, 2), (ch, 1)]),
            chasers(&[(ch, 2), (cv, 1)]),
            chasers(&[("helicoptervehicletag", 1), (vette, 4), (ks, 2)]),
        ];
        let waves = [
            (0, 0.0),
            (2, 40.0),
            (2, 30.0),
            (3, 25.0),
            (3, 30.0),
            (7, 30.0),
        ]
        .map(|(cops, every)| Wave { cops, every })
        .to_vec();
        Escalation {
            thresholds: vec![
                0, 3000, 5300, 7600, 15650, 23700, 55000, 86300, 117550, 148800,
            ],
            day: night.clone(),
            night,
            day_waves: waves.clone(),
            night_waves: waves,
        }
    }

    #[test]
    fn more_cops_as_the_score_climbs() {
        let e = escalation();
        assert_eq!(e.level(0), 1);
        assert_eq!(e.level(-5), 1);
        assert_eq!(e.level(2999), 1);
        assert_eq!(e.level(3000), 2);
        assert_eq!(e.level(7600), 4);
        // Past the table's last entry, still the last.
        assert_eq!(e.level(23_700), 5);
        assert_eq!(e.level(i64::MAX), 5);
        assert_eq!(e.cars(0, true).len(), 2);
        assert_eq!(e.cars(3000, true).len(), 2);
        assert_eq!(e.cars(5300, false).len(), 3);
        assert_eq!(
            e.cars(7600, true),
            [
                "cop_dodgecharger_night_vehicletag",
                "cop_dodgecharger_night_vehicletag",
                "cop_crownvic_night_vehicletag"
            ]
        );
        // The helicopter isn't a car.
        assert_eq!(e.cars(200_000, true).len(), 6);
        assert_eq!(e.most(true), 6);
        // It comes in the last entry alone (here the sixth, from 15,650; the store's
        // tenth, at 117,550: the second half of heat 5).
        assert!(e.sends_helicopter(true));
        assert!(!e.helicopter(15_649, true));
        assert!(e.helicopter(15_650, true));
        assert!(e.helicopter(1_000_000, true));
        assert!(!e.helicopter(0, true));
    }

    #[test]
    fn each_level_sends_its_waves_of_its_own_cars() {
        let e = escalation();
        assert_eq!(
            e.wave(0, true),
            Wave {
                cops: 2,
                every: 40.0
            }
        );
        assert_eq!(
            e.wave(5300, false),
            Wave {
                cops: 3,
                every: 25.0
            }
        );
        assert_eq!(
            e.wave(7600, false),
            Wave {
                cops: 3,
                every: 30.0
            }
        );
        assert_eq!(e.wave(i64::MAX, true).cops, 7);
        // The level's tags in turn: 2 Chargers and a Crown Vic.
        assert_eq!(
            e.wave_cars(7600, true),
            [
                "cop_dodgecharger_night_vehicletag",
                "cop_dodgecharger_night_vehicletag",
                "cop_crownvic_night_vehicletag"
            ]
        );
        // Seven from six cars: the first comes round again.
        let top = e.wave_cars(i64::MAX, true);
        assert_eq!(top.len(), 7);
        assert_eq!(top[6], top[0]);
        // Entry 0 sends no wave; neither does one with no time between them.
        assert!(
            !Wave {
                cops: 3,
                every: 0.0
            }
            .sends()
        );
        assert!(!e.night_waves[0].sends());
    }

    #[test]
    fn an_empty_table_sends_no_one() {
        let e = Escalation {
            thresholds: vec![0],
            day: Vec::new(),
            night: Vec::new(),
            day_waves: Vec::new(),
            night_waves: Vec::new(),
        };
        assert_eq!(e.level(100), 0);
        assert!(e.cars(100, true).is_empty());
        assert!(!e.wave(100, true).sends());
        assert!(e.wave_cars(100, true).is_empty());
        assert_eq!(e.most(false), 0);
    }

    /// Reads the escalation from the store `NFSH_STORE` points at, checked by hand
    /// against its partitions (2026-12-05).
    #[test]
    fn reads_heats_escalation() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let e = Escalation::read(&store).unwrap();
        let want = escalation();
        assert_eq!(e.thresholds, want.thresholds);
        assert_eq!((e.day.len(), e.night.len()), (10, 10));
        assert_eq!(e.night[..5], want.night[..5]);
        assert_eq!(e.night[9], want.night[5]);
        assert_eq!(e.day[1], chasers(&[("cop_crownvic_day_vehicletag", 2)]));
        assert_eq!((e.most(true), e.most(false)), (6, 6));
        let night: Vec<_> = e.night_waves.iter().map(|w| (w.cops, w.every)).collect();
        assert_eq!(
            night,
            [
                (0, 0.0),
                (2, 40.0),
                (2, 30.0),
                (3, 25.0),
                (3, 30.0),
                (3, 30.0),
                (4, 30.0),
                (5, 30.0),
                (3, 30.0),
                (7, 30.0)
            ]
        );
        assert_eq!(
            e.day_waves[1],
            Wave {
                cops: 1,
                every: 50.0
            }
        );
    }
}
