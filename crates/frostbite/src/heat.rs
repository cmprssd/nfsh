//! Heat's heat: the score a pursuit builds, the heat level it reaches, the rep it
//! converts to when the player gets away, and the fine by heat level when busted (see
//! `docs/FORMATS.md`, "Heat").

use crate::progression::{thresholds, tweakable};
use crate::store::Store;
use crate::{Error, Result};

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
/// Whether the heat converts to rep at a bonus or a penalty.
pub const CONVERSION_BUFF: &str = "gameplay/tweakables/buff_heatconversion";
pub const CONVERSION_DEBUFF: &str = "gameplay/tweakables/debuff_heatconversion";

/// The power of the heat level a second of chase is scaled by
/// (`gameplay/tweakables/copchasescoringlogic`'s `MathEntityData`: `x ^ 1.75 * m`).
pub const CHASE_POWER: f32 = 1.75;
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
}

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
        })
    }

    /// The heat level `score` has reached: 1 at none, up to [`MAX_LEVEL`].
    pub fn level(&self, score: i64) -> u32 {
        let reached = self.thresholds.iter().filter(|&&t| score >= t).count();
        (reached as u32).clamp(1, MAX_LEVEL)
    }

    /// The heat score a second of chase adds at heat `level`: the chase score times
    /// the level to the [`CHASE_POWER`] times its multiplier, rounded.
    pub fn chase(&self, level: u32) -> i64 {
        let x = level.clamp(1, MAX_LEVEL) as f32;
        let v = self.chase_score as f32 * x.powf(CHASE_POWER) * self.chase_multiplier;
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
        }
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

    /// Reads the heat values from the store `NFSH_STORE` points at, checked by hand
    /// against its partitions (2026-12-05).
    #[test]
    fn reads_heats_heat() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        assert_eq!(Heat::read(&store).unwrap(), sample());
    }
}
