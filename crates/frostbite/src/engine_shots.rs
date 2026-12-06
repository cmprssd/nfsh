//! The engine's one-shots, from its sound patch: overrun pops, backfires and burble on
//! a lift, pops and a click at the rev limiter, the ignition. The shared graph's wiring
//! for each was read once and is written out here (`docs/FORMATS.md`, "Engine sound:
//! the one-shots"); the numbers, curves and recordings come from the car's
//! configuration over it (`engine_patch`).

use std::collections::HashMap;

use crate::ebx::name_hash;
use crate::engine_patch::{RaceCurve, guid};

/// Which one-shot an event plays: pops at the limiter's cuts, and on a lift backfires,
/// pops while the rpm falls, and burble.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    LimiterPop,
    Backfire,
    FallingPop,
    Burble,
}

/// The one-shots of a car's patch. `custom` below is Heat's exhaust customisation
/// (`IN_ExhaustCustomOverrun`, 0 to 1; 0 on a stock car), `rpm` the normalised rpm.
#[derive(Debug, Clone, PartialEq)]
pub struct Shots {
    /// The chance every pop and backfire is scaled by, the decibels added to each and
    /// the overrun level added, by `custom`.
    pub custom_chance: RaceCurve,
    pub custom_db: RaceCurve,
    pub custom_level: RaceCurve,
    /// The decibels each band of overrun level adds.
    pub band_db: [f32; 3],
    /// Each kind's chance by overrun level, and by rpm (none for the limiter's).
    pub limiter_level: RaceCurve,
    pub backfire_level: RaceCurve,
    pub backfire_rpm: RaceCurve,
    pub falling_level: RaceCurve,
    pub falling_rpm: RaceCurve,
    pub burble_level: RaceCurve,
    pub burble_rpm: RaceCurve,
    /// Each kind's decibels: the limiter's pops, the falling pops' by rpm, burble's.
    pub limiter_db: f32,
    pub falling_db: RaceCurve,
    pub burble_db: f32,
    /// The limiter's click and the ignition, in decibels.
    pub click_db: f32,
    pub ignition_db: f32,
    /// The recordings: the limiter's pops, the backfires and the overrun pops (one per
    /// band of overrun level), the click and the ignition.
    pub limiter_pops: Vec<String>,
    pub backfires: Vec<String>,
    pub overrun_pops: Vec<String>,
    pub click: Option<String>,
    pub ignition: Option<String>,
}

impl Default for Shots {
    /// No one-shots: every chance 0.
    fn default() -> Self {
        let zero = RaceCurve::constant(0.0);
        Self {
            custom_chance: zero.clone(),
            custom_db: zero.clone(),
            custom_level: zero.clone(),
            band_db: [0.0; 3],
            limiter_level: zero.clone(),
            backfire_level: zero.clone(),
            backfire_rpm: zero.clone(),
            falling_level: zero.clone(),
            falling_rpm: zero.clone(),
            burble_level: zero.clone(),
            burble_rpm: zero.clone(),
            limiter_db: 0.0,
            falling_db: zero,
            burble_db: 0.0,
            click_db: 0.0,
            ignition_db: 0.0,
            limiter_pops: Vec::new(),
            backfires: Vec::new(),
            overrun_pops: Vec::new(),
            click: None,
            ignition: None,
        }
    }
}

/// The overrun level's bands: below the first, between, above the second.
const BANDS: [f32; 2] = [0.35, 0.65];

impl Shots {
    /// The overrun level: the car's upgrade (`IN_UpgradeLevelOverrun`, 0: nfsh has
    /// no upgrades) plus what the customisation adds.
    pub fn level(&self, custom: f32) -> f32 {
        self.custom_level.at(custom)
    }

    /// The band of overrun level `custom` gives: which recording each kind plays.
    pub fn band(&self, custom: f32) -> usize {
        let level = self.level(custom);
        BANDS.iter().filter(|&&b| level >= b).count()
    }

    /// The chance, 0 to 1, that one event plays `kind`.
    pub fn chance(&self, kind: Kind, rpm: f32, custom: f32) -> f32 {
        let level = self.level(custom);
        let c = match kind {
            Kind::LimiterPop => self.limiter_level.at(level),
            Kind::Backfire => self.backfire_rpm.at(rpm) * self.backfire_level.at(level),
            Kind::FallingPop => self.falling_rpm.at(rpm) * self.falling_level.at(level),
            Kind::Burble => self.burble_rpm.at(rpm) * self.burble_level.at(level),
        } * self.custom_chance.at(custom);
        if c.is_finite() {
            c.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// How loud `kind` plays, in decibels.
    pub fn db(&self, kind: Kind, rpm: f32, custom: f32) -> f32 {
        let own = match kind {
            Kind::LimiterPop => self.limiter_db,
            Kind::Backfire => 0.0,
            Kind::FallingPop => self.falling_db.at(rpm),
            Kind::Burble => self.burble_db,
        };
        own + self.band_db[self.band(custom)] + self.custom_db.at(custom)
    }

    /// The recording `kind` plays at `custom`, if the patch names one.
    pub fn recording(&self, kind: Kind, custom: f32) -> Option<&str> {
        let list = match kind {
            Kind::LimiterPop => &self.limiter_pops,
            Kind::Backfire => &self.backfires,
            Kind::FallingPop | Kind::Burble => &self.overrun_pops,
        };
        list.get(self.band(custom)).map(String::as_str)
    }

    /// Every recording named, once each.
    pub fn recordings(&self) -> Vec<&str> {
        let mut all: Vec<&str> = (self.limiter_pops.iter())
            .chain(&self.backfires)
            .chain(&self.overrun_pops)
            .chain(&self.click)
            .chain(&self.ignition)
            .map(String::as_str)
            .collect();
        all.sort_unstable();
        all.dedup();
        all
    }
}

/// The shared graph's nodes the one-shots read (FORMATS "Engine sound: the one-shots").
mod node {
    use super::guid;
    /// Scale-clamps of the customisation: the chance factor, decibels, level.
    pub const CUSTOM_CHANCE: [u8; 16] = guid("29f1f8892b0667449b2382bd3179a834");
    pub const CUSTOM_DB: [u8; 16] = guid("9c9b2360ea9f624d9add7698594a379a");
    pub const CUSTOM_LEVEL: [u8; 16] = guid("7d52da0fbedbee46a376f204e7283e87");
    /// Chance curves.
    pub const LIMITER_LEVEL: [u8; 16] = guid("1a8eb344ac94ae43a7f5c44faa466aa1");
    pub const BACKFIRE_LEVEL: [u8; 16] = guid("00369df0cc9e084eadd471b552c86fa5");
    pub const BACKFIRE_RPM: [u8; 16] = guid("de161419043d8c45b6c95b39f7c427d2");
    pub const FALLING_LEVEL: [u8; 16] = guid("d8d15250d2c8224c944f205b1a8218cd");
    pub const FALLING_RPM: [u8; 16] = guid("210c50dbae07f64a8e869c7f6b81b44c");
    pub const BURBLE_LEVEL: [u8; 16] = guid("f675db5b74fb5940a033aecbc4006a31");
    pub const BURBLE_RPM: [u8; 16] = guid("01094c34d9a8434b9eb4eaaecba8e711");
    /// The falling pops' decibels by rpm.
    pub const FALLING_DB: [u8; 16] = guid("8a3a5e6c151e2840ae687b399338bd35");
    /// The wave switchers: the limiter's pops, the backfires, the overrun pops.
    pub const LIMITER_POPS: [u8; 16] = guid("c809273059efb24f9949b74336e5b578");
    pub const BACKFIRES: [u8; 16] = guid("83564343b7c0324fa5a9ee20d6e65314");
    pub const OVERRUN_POPS: [u8; 16] = guid("6ec483544efa694ab2f4635d51628d89");
}

/// Parameters without a known name, by hash.
mod param {
    /// The customisation level scale's top (`custom_level`'s output at 1).
    pub const CUSTOM_LEVEL: u32 = 2_149_282_104;
    /// Decibels by band of overrun level.
    pub const BAND_DB: [u32; 3] = [3_057_890_367, 2_412_056_086, 3_441_838_312];
    pub const CLICK_DB: u32 = 71_462_701;
    pub const CLICK: u32 = 3_843_076_979;
}

/// The one-shots from the graph's values and curves and the configured recordings
/// (asset parameters by name hash, wave switchers by node), as configured.
pub(crate) fn build(
    values: &HashMap<u32, f32>,
    curves: &HashMap<[u8; 16], RaceCurve>,
    assets: &HashMap<u32, String>,
    waves: &HashMap<[u8; 16], Vec<String>>,
) -> Shots {
    let value = |h: u32| {
        values
            .get(&h)
            .copied()
            .filter(|v| v.is_finite())
            .unwrap_or(0.0)
    };
    let named = |n: &str| value(name_hash(n));
    // A curve the graph lacks gives no chance at all.
    let curve = |g: [u8; 16]| curves.get(&g).cloned().unwrap_or(RaceCurve::constant(0.0));
    let wave = |g: [u8; 16]| waves.get(&g).cloned().unwrap_or_default();
    let mut custom_level = curve(node::CUSTOM_LEVEL);
    custom_level.output[1] = value(param::CUSTOM_LEVEL);
    Shots {
        custom_chance: curve(node::CUSTOM_CHANCE),
        custom_db: curve(node::CUSTOM_DB),
        custom_level,
        band_db: param::BAND_DB.map(value),
        limiter_level: curve(node::LIMITER_LEVEL),
        backfire_level: curve(node::BACKFIRE_LEVEL),
        backfire_rpm: curve(node::BACKFIRE_RPM),
        falling_level: curve(node::FALLING_LEVEL),
        falling_rpm: curve(node::FALLING_RPM),
        burble_level: curve(node::BURBLE_LEVEL),
        burble_rpm: curve(node::BURBLE_RPM),
        limiter_db: named("TRIM_Backfire_RevLimiter"),
        falling_db: curve(node::FALLING_DB),
        burble_db: named("TRIM_Burble"),
        click_db: value(param::CLICK_DB),
        ignition_db: named("GAIN_Ignition"),
        limiter_pops: wave(node::LIMITER_POPS),
        backfires: wave(node::BACKFIRES),
        overrun_pops: wave(node::OVERRUN_POPS),
        click: assets.get(&param::CLICK).cloned(),
        ignition: assets.get(&name_hash("Ignition")).cloned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heats_names_hash_as_the_patch_stores_them() {
        assert_eq!(name_hash("IN_RevLimiterActive"), 964_606_226);
        assert_eq!(name_hash("IN_RevLimiterThrottleCut"), 1_331_421_012);
        assert_eq!(name_hash("IN_ExhaustCustomOverrun"), 791_384_943);
        assert_eq!(name_hash("TRIM_Burble"), 1_697_522_102);
        assert_eq!(name_hash("GAIN_Ignition"), 4_245_864_430);
    }

    /// Shots whose chances are all 1 at full customisation, 0 stock.
    fn certain() -> Shots {
        let one = RaceCurve::constant(1.0);
        Shots {
            custom_chance: RaceCurve::line([0.0, 1.0], 0.0, 1.75),
            custom_level: RaceCurve::line([0.0, 1.0], 0.0, 0.0),
            band_db: [-5.0, -5.0, -2.0],
            limiter_level: one.clone(),
            backfire_level: one.clone(),
            backfire_rpm: RaceCurve::line([0.3, 1.0], 0.0, 1.0),
            ..Shots::default()
        }
    }

    #[test]
    fn chances_follow_the_customisation_and_rpm() {
        let s = certain();
        // Stock: none.
        assert_eq!(s.chance(Kind::LimiterPop, 1.0, 0.0), 0.0);
        // Customised: clamped to 1.
        assert_eq!(s.chance(Kind::LimiterPop, 1.0, 1.0), 1.0);
        assert!((s.chance(Kind::Backfire, 0.65, 0.5) - 0.4375).abs() < 1e-3);
        assert_eq!(s.chance(Kind::Backfire, 0.2, 1.0), 0.0);
        assert_eq!(s.chance(Kind::Burble, 1.0, f32::NAN), 0.0);
        assert_eq!(s.band(1.0), 0);
        assert_eq!(s.db(Kind::Backfire, 1.0, 1.0), -5.0);
    }
}
