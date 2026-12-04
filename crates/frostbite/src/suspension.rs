//! How a car's body rides on its wheels: its springs, dampers and anti-roll bars,
//! read from its suspension tuning (`vehicles/tuning/<car>/<car>_suspensionconfig`,
//! one `RaceVehicleSuspensionConfigData`), and the height of its centre of mass from
//! its chassis tuning.
//!
//! The units are our reading of the numbers (DECISIONS "2026-12-04: The driven car's
//! suspension"): springs and anti-roll bars in lb/in, dampers in lb·s/in, as a car's
//! setup sheet gives them; the dampers' knee in mm/s, the travel in cm.

use crate::ebx::Partition;
use crate::powertrain::{Curve, curve, inner, positive, value};
use crate::{Result, bail};

/// Newtons per metre in a pound per inch (and N·s/m in a lb·s/in).
pub const LB_IN: f32 = 175.126_8;
/// Metres in an inch.
pub const INCH: f32 = 0.0254;

/// A car's suspension, front axle first in each pair.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Suspension {
    /// `SpringSpecsFront`, `…Rear`: each wheel's spring, lb/in.
    pub spring: [f32; 2],
    /// `SpringProgressionFront`, `…Rear`: how much stiffer the spring grows per inch
    /// it is compressed past where it stands at rest (0.07: 7 % per inch).
    pub progression: [f32; 2],
    /// `ShockSpecsFront`, `…Rear`: each damper compressing (bump), lb·s/in, by mph.
    pub bump: [Curve; 2],
    /// `ShockExtSpecsFront`, `…Rear`: each damper extending (rebound), lb·s/in, by mph.
    pub rebound: [Curve; 2],
    /// `ShockValvingFront`, `…Rear`: the damper's knee, mm/s: faster than this its
    /// force grows as the speed to the power `digression`.
    pub valving: [f32; 2],
    /// `ShockDigressionFront`, `…Rear`: below 1, a damper softer past its knee.
    pub digression: [f32; 2],
    /// `SwaySpecsFront`, `…Rear`: each axle's anti-roll bar, lb/in of one wheel's rise
    /// against the other's, by mph.
    pub sway: [Curve; 2],
    /// `TravelSpecsFront`, `…Rear`: each wheel's travel, cm, half of it either side
    /// of where it stands at rest.
    pub travel: [f32; 2],
    /// `TumbleLocalCOG`'s height: the centre of mass above the car's origin, metres.
    pub cog: f32,
}

impl Suspension {
    /// The suspension in a car's suspension partition, with its centre of mass's
    /// height from its chassis partition, each read from its first instance.
    pub fn parse(suspension: &Partition, chassis: &Partition) -> Result<Self> {
        let p = suspension;
        let pair = |front: &str, rear: &str| -> Result<[f32; 2]> {
            Ok([positive(p, front)?, positive(p, rear)?])
        };
        let curves = |front: &str, rear: &str| -> Result<[Curve; 2]> {
            Ok([curve(p, front)?, curve(p, rear)?])
        };
        let progression = [
            value(p, "SpringProgressionFront")?,
            value(p, "SpringProgressionRear")?,
        ];
        let digression = pair("ShockDigressionFront", "ShockDigressionRear")?;
        if progression.iter().any(|v| *v < 0.0) || digression.iter().any(|v| *v > 1.0) {
            bail!(
                "{}: spring progression {progression:?}, damper digression {digression:?}",
                p.name
            );
        }
        let s = Self {
            spring: pair("SpringSpecsFront", "SpringSpecsRear")?,
            progression,
            bump: curves("ShockSpecsFront", "ShockSpecsRear")?,
            rebound: curves("ShockExtSpecsFront", "ShockExtSpecsRear")?,
            valving: pair("ShockValvingFront", "ShockValvingRear")?,
            digression,
            sway: curves("SwaySpecsFront", "SwaySpecsRear")?,
            travel: pair("TravelSpecsFront", "TravelSpecsRear")?,
            // A centre of mass on the origin rolls the body by nothing: allowed.
            cog: inner(chassis, "TumbleLocalCOG", "y").unwrap_or(0.0),
        };
        let all =
            (s.bump.iter().chain(&s.rebound).chain(&s.sway)).flat_map(|c| [c.at(0.0), c.at(250.0)]);
        if all.into_iter().any(|v| !(0.0..1e4).contains(&v)) {
            bail!("{}: a damper or anti-roll bar out of range", p.name);
        }
        Ok(s)
    }

    /// The spring's force on axle `axle` (0 front, 1 rear), N, `compression` metres
    /// past where it stands at rest (negative extended): stiffer as it compresses, by
    /// its progression. The weight it carries at rest is not in it.
    pub fn spring_force(&self, axle: usize, compression: f32) -> f32 {
        let k = self.spring[axle] * LB_IN;
        let gain = 1.0 + self.progression[axle] * compression.max(0.0) / INCH / 2.0;
        k * compression * gain
    }

    /// The damper's force on axle `axle` at `mph`, N, against `rate` (m/s, positive
    /// compressing): its bump or rebound rate up to its knee, then growing as the
    /// speed to its digression.
    pub fn damper_force(&self, axle: usize, mph: f32, rate: f32) -> f32 {
        let c = if rate > 0.0 {
            self.bump[axle].at(mph)
        } else {
            self.rebound[axle].at(mph)
        } * LB_IN;
        let knee = (self.valving[axle] / 1000.0).max(1e-3);
        let v = rate.abs();
        let f = if v <= knee {
            c * v
        } else {
            c * knee * (v / knee).powf(self.digression[axle])
        };
        f * rate.signum()
    }

    /// The anti-roll bar's rate on axle `axle` at `mph`, N/m of one wheel's
    /// compression past the other's.
    pub fn sway_rate(&self, axle: usize, mph: f32) -> f32 {
        self.sway[axle].at(mph) * LB_IN
    }

    /// How far a wheel on axle `axle` moves either side of where it stands at rest
    /// before it bottoms out (compressing) or hangs (extending), metres.
    pub fn reach(&self, axle: usize) -> f32 {
        self.travel[axle] / 100.0 / 2.0
    }

    /// A 2017 Nissan GT-R's suspension, its tuning's numbers: for tests.
    pub fn gtr() -> Self {
        let flat = |y: f32| {
            Curve::new(&[
                [0.0, 0.0, 1.0],
                [250.0, y, 2.0],
                [0.0, 1.0, 0.0],
                [1.0, 1.0, 0.0],
            ])
            .expect("a curve")
        };
        Self {
            spring: [360.0, 340.0],
            progression: [0.07, 0.07],
            bump: [flat(28.6), flat(26.4)],
            rebound: [flat(51.5), flat(43.3)],
            valving: [175.0, 175.0],
            digression: [0.8, 0.8],
            sway: [flat(35.0), flat(40.0)],
            travel: [30.0, 30.0],
            cog: 0.236,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn springs_dampers_and_bars_in_newtons() {
        let s = Suspension::gtr();
        // 360 lb/in, 1 cm: 630 N; extended, no progression.
        assert!((s.spring_force(0, -0.01) + 630.46).abs() < 0.01);
        // Compressed 2 inches: 7 % per inch, averaged over the way, 7 % more.
        let f = s.spring_force(0, 2.0 * INCH);
        assert!((f - 360.0 * LB_IN * 2.0 * INCH * 1.07).abs() < 0.1, "{f}");
        // Bump 28.6 lb·s/in at 0.1 m/s, below the knee; rebound 51.5.
        assert!((s.damper_force(0, 50.0, 0.1) - 28.6 * LB_IN * 0.1).abs() < 0.01);
        assert!((s.damper_force(0, 50.0, -0.1) + 51.5 * LB_IN * 0.1).abs() < 0.01);
        // Past the knee, softer: four times the knee's speed, 4^0.8 its force.
        let knee = 28.6 * LB_IN * 0.175;
        let f = s.damper_force(0, 50.0, 0.7);
        assert!((f - knee * 4f32.powf(0.8)).abs() < 0.1, "{f}");
        assert_eq!(s.damper_force(1, 0.0, 0.0), 0.0);
        assert!((s.sway_rate(1, 100.0) - 40.0 * LB_IN).abs() < 0.01);
        assert!((s.reach(0) - 0.15).abs() < 1e-6);
    }

    /// The GT-R's suspension as the store `NFSH_STORE` points at holds it.
    #[test]
    fn reads_the_gtrs_suspension_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = crate::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let car = crate::vehicle::read(&store, crate::vehicle::DEFAULT_CAR).unwrap();
        let (read, gtr) = (car.handling.suspension, Suspension::gtr());
        assert_eq!(
            (read.spring, read.progression, read.valving, read.digression),
            (gtr.spring, gtr.progression, gtr.valving, gtr.digression)
        );
        assert_eq!((read.travel, read.cog), (gtr.travel, gtr.cog));
        for mph in [0.0, 60.0, 250.0] {
            for axle in 0..2 {
                for (a, b) in [
                    (read.bump[axle], gtr.bump[axle]),
                    (read.rebound[axle], gtr.rebound[axle]),
                    (read.sway[axle], gtr.sway[axle]),
                ] {
                    assert!((a.at(mph) - b.at(mph)).abs() < 1e-3, "{axle} {mph}");
                }
            }
        }
    }
}
