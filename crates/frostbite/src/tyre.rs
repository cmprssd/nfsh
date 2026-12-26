//! A tyre's grip, read from a car's `<car>_analyticaltireconfigfront` and `…rear`
//! (`RaceVehicleAnalyticalTireConfigData`): how much of its load it can push with,
//! along its rolling direction (by spin ratio, how much faster or slower it turns
//! than the road passes) and across it (by slip angle, how far its rolling direction
//! is from where it goes), and how each eats into the other.
//!
//! How the curves' numbers make a curve is our reading of their names, settled on
//! the data's values (DECISIONS "2026-12-04: The driven car's tyres and body",
//! decided by Claude): see [`LongCurve`] and [`LateralCurve`].

use crate::ebx::{Partition, Value};
use crate::level::{field, float};
use crate::{Result, bail};

/// A `LongGripCurve`: grip along the tyre by spin ratio. It rises in a line from 0 to
/// `peak` at `peak_at`, goes in a line to `last` at `last_at`, and holds there.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct LongCurve {
    /// `PeakGrip`, `SpinRatioForPeakGrip`.
    pub peak: f32,
    pub peak_at: f32,
    /// `FinalGrip`, `SpinRatioForFinalGrip`.
    pub last: f32,
    pub last_at: f32,
}

impl LongCurve {
    /// Its grip at spin ratio `s` (0 rolling, 1 spinning or locked).
    pub fn at(&self, s: f32) -> f32 {
        let s = s.abs();
        if s.is_nan() {
            return 0.0;
        }
        if s < self.peak_at {
            return self.peak * s / self.peak_at;
        }
        if s < self.last_at {
            let t = (s - self.peak_at) / (self.last_at - self.peak_at);
            return self.peak + (self.last - self.peak) * t;
        }
        self.last
    }
}

/// A `LateralGripCurve`: grip across the tyre by slip angle. From 0 it rises to
/// `peak` at `peak_at` degrees, leaving 0 at `initial` times the straight line's
/// slope and reaching the peak flat (a cubic), and holds there.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct LateralCurve {
    /// `PeakGrip`, `SlipAngleForPeakGrip` (degrees), `InitialGripRate`.
    pub peak: f32,
    pub peak_at: f32,
    pub initial: f32,
}

impl LateralCurve {
    /// Its grip at slip angle `degrees`.
    pub fn at(&self, degrees: f32) -> f32 {
        let x = degrees.abs() / self.peak_at;
        if x.is_nan() {
            return 0.0;
        }
        if x >= 1.0 {
            return self.peak;
        }
        // Past 3 the cubic would rise above the peak before it.
        let m = self.initial.min(3.0);
        self.peak * (x * x * (3.0 - 2.0 * x) + m * x * (1.0 - x) * (1.0 - x))
    }
}

/// How much one slip takes a tyre's grip in the other direction over to its large-slip
/// curve: none up to `minimum`, rising to `most` at `large`, as a power `power` of the
/// way between (`SpinRatioInfluenceOnLateralGrips`, `SlipAngleInfluenceOnLongGrips`).
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Influence {
    pub minimum: f32,
    pub large: f32,
    pub power: f32,
    pub most: f32,
}

impl Influence {
    /// Its share at slip `x`, 0 to `most`.
    pub fn at(&self, x: f32) -> f32 {
        let span = self.large - self.minimum;
        let t = if span > 0.0 {
            (x.abs() - self.minimum) / span
        } else {
            f32::from(u8::from(x.abs() >= self.large))
        };
        if t.is_nan() {
            return 0.0;
        }
        t.clamp(0.0, 1.0).powf(self.power) * self.most
    }
}

/// One way of using a tyre, driving or braking: its curves for that.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Use {
    /// Along the tyre with no slip angle and with a large one.
    pub long: [LongCurve; 2],
    /// Across the tyre with a large spin ratio (with none it is [`Tyre::lateral`]).
    pub lateral: LateralCurve,
    /// How the spin ratio takes the lateral grip to its large-spin curve.
    pub spin: Influence,
    /// How the slip angle takes the longitudinal grip to its large-angle curve.
    pub angle: Influence,
}

/// A tyre's grip, as a multiple of the load on it.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Tyre {
    /// Across the tyre with no spin ratio (`LateralGripforZeroSpinRatio`).
    pub lateral: LateralCurve,
    pub traction: Use,
    pub braking: Use,
    /// `TorqueRatioToSlipRatioConstant`: past its peak, how fast the spin ratio grows
    /// with the share of torque the tyre can't take (one more spin ratio per this).
    pub spin_up: f32,
}

/// Where a tyre is, for its grip: the result of [`Tyre::along`].
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Slip {
    /// Its spin ratio, 0 to 1.
    pub spin: f32,
    /// The longitudinal grip it gives, a multiple of its load.
    pub grip: f32,
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

impl Tyre {
    /// The grip of an analytical tyre partition, read from its first instance.
    pub fn parse(p: &Partition) -> Result<Self> {
        let Some(i) = p.instances.first() else {
            bail!("{}: no instances", p.name);
        };
        let o = p.object(i);
        // The struct `name`'s floats, each a number not below 0.
        let inner = |name: &'static str| -> Result<_> {
            let Some(Value::Struct(s)) = field(p, o, name)? else {
                bail!("{}: no struct {name}", p.name);
            };
            Ok(move |n: &str| -> Result<f32> {
                let v = float(p, s, n)?;
                if !v.is_finite() || v < 0.0 {
                    bail!("{}: {name}.{n} is {v}", p.name);
                }
                Ok(v)
            })
        };
        let long = |name: &'static str| -> Result<LongCurve> {
            let f = inner(name)?;
            let c = LongCurve {
                peak: f("PeakGrip")?,
                peak_at: f("SpinRatioForPeakGrip")?,
                last: f("FinalGrip")?,
                last_at: f("SpinRatioForFinalGrip")?,
            };
            if c.peak_at <= 0.0 || c.last_at <= c.peak_at {
                bail!("{}: {name}'s spin ratios out of order", p.name);
            }
            Ok(c)
        };
        let lateral = |name: &'static str| -> Result<LateralCurve> {
            let f = inner(name)?;
            let c = LateralCurve {
                peak: f("PeakGrip")?,
                peak_at: f("SlipAngleForPeakGrip")?,
                initial: f("InitialGripRate")?,
            };
            if c.peak_at <= 0.0 {
                bail!("{}: {name} peaks at no slip angle", p.name);
            }
            Ok(c)
        };
        let spin = |name: &'static str| -> Result<Influence> {
            let f = inner(name)?;
            Ok(Influence {
                minimum: f("MinimumSpinRatio")?,
                large: f("LargeSpinRatio")?,
                power: f("LongInfluencePower")?,
                most: f("MaximumLongInfluence")?.min(1.0),
            })
        };
        let angle = |name: &'static str| -> Result<Influence> {
            let f = inner(name)?;
            Ok(Influence {
                minimum: f("MinimumSlipAngle")?,
                large: f("LargeSlipAngle")?,
                power: f("LateralInfluencePower")?,
                most: f("MaximumLateralInfluence")?.min(1.0),
            })
        };
        let spin_up = float(p, o, "TorqueRatioToSlipRatioConstant")?;
        Ok(Self {
            lateral: lateral("LateralGripforZeroSpinRatio")?,
            traction: Use {
                long: [
                    long("LongGripforZeroSlipAngle")?,
                    long("LongGripforLargeSlipAngles")?,
                ],
                lateral: lateral("LateralGripforLargeSpinRatio")?,
                spin: spin("TractionSpinRatioInfluenceOnLateralGrips")?,
                angle: angle("TractionSlipAngleInfluenceOnLongGrips")?,
            },
            braking: Use {
                long: [
                    long("BrakingLongGripforZeroSlipAngle")?,
                    long("BrakingLongGripforLargeSlipAngles")?,
                ],
                lateral: lateral("BrakingLateralGripforLargeSpinRatio")?,
                spin: spin("BrakingSpinRatioInfluenceOnLateralGrips")?,
                angle: angle("BrakingSlipAngleInfluenceOnLongGrips")?,
            },
            spin_up: if spin_up.is_finite() && spin_up > 0.0 {
                spin_up
            } else {
                bail!("{}: TorqueRatioToSlipRatioConstant is {spin_up}", p.name)
            },
        })
    }

    /// It with `long` times the grip along itself and `lateral` times the grip across.
    pub fn scaled(mut self, long: f32, lateral: f32) -> Self {
        self.lateral.peak *= lateral;
        for u in [&mut self.traction, &mut self.braking] {
            u.lateral.peak *= lateral;
            for c in &mut u.long {
                c.peak *= long;
                c.last *= long;
            }
        }
        self
    }

    fn used(&self, braking: bool) -> &Use {
        if braking {
            &self.braking
        } else {
            &self.traction
        }
    }

    /// Its longitudinal grip at spin ratio `spin` and slip angle `angle` (degrees),
    /// driving or `braking`.
    pub fn long(&self, spin: f32, angle: f32, braking: bool) -> f32 {
        let u = self.used(braking);
        lerp(u.long[0].at(spin), u.long[1].at(spin), u.angle.at(angle))
    }

    /// Its lateral grip at slip angle `angle` (degrees) and spin ratio `spin`, driving
    /// or `braking`.
    pub fn across(&self, angle: f32, spin: f32, braking: bool) -> f32 {
        let u = self.used(braking);
        lerp(self.lateral.at(angle), u.lateral.at(angle), u.spin.at(spin))
    }

    /// The spin ratios between which its longitudinal grip is straight, in order.
    fn corners(&self, braking: bool) -> [f32; 6] {
        let u = self.used(braking);
        let mut at = [
            0.0,
            u.long[0].peak_at,
            u.long[0].last_at,
            u.long[1].peak_at,
            u.long[1].last_at,
            1.0,
        ]
        .map(|s| s.min(1.0));
        at.sort_by(f32::total_cmp);
        at
    }

    /// Its most longitudinal grip at slip angle `angle`, and the least spin ratio
    /// giving it.
    fn best(&self, angle: f32, braking: bool) -> (f32, f32) {
        let (mut best, mut best_at) = (0.0, 0.0);
        for s in self.corners(braking) {
            let g = self.long(s, angle, braking);
            if g > best {
                (best, best_at) = (g, s);
            }
        }
        (best, best_at)
    }

    /// Its most longitudinal grip at slip angle `angle` (degrees).
    pub fn most(&self, angle: f32, braking: bool) -> f32 {
        self.best(angle, braking).0
    }

    /// Where the tyre settles when asked to push `wanted` times its load along itself
    /// (as a wheel's torque over its radius asks) at slip angle `angle`: the least
    /// spin ratio giving that grip, or past the most it can give, spinning (or
    /// locking) up from where it peaks, by [`Tyre::spin_up`] per share it can't take.
    pub fn along(&self, wanted: f32, angle: f32, braking: bool) -> Slip {
        let wanted = if wanted.is_nan() { 0.0 } else { wanted.abs() };
        let (best, best_at) = self.best(angle, braking);
        if wanted <= best {
            let grip = |s: f32| self.long(s, angle, braking);
            for w in self.corners(braking).windows(2) {
                let (a, b) = (w[0], w[1]);
                let (ga, gb) = (grip(a), grip(b));
                if gb >= wanted && ga < wanted {
                    let s = a + (b - a) * (wanted - ga) / (gb - ga);
                    return Slip {
                        spin: s,
                        grip: wanted,
                    };
                }
            }
            // Asked for nothing.
            return Slip {
                spin: 0.0,
                grip: wanted,
            };
        }
        let over = if best > 0.0 { wanted / best - 1.0 } else { 1.0 };
        let spin = (best_at + over / self.spin_up).min(1.0);
        Slip {
            spin,
            grip: self.long(spin, angle, braking),
        }
    }

    /// The 2017 Nissan GT-R's rear tyre, its tuning's numbers: for tests.
    pub fn gtr_rear() -> Self {
        let long = |peak, peak_at, last, last_at| LongCurve {
            peak,
            peak_at,
            last,
            last_at,
        };
        let lateral = |peak, peak_at, initial| LateralCurve {
            peak,
            peak_at,
            initial,
        };
        let spin = |large, power| Influence {
            minimum: 0.1,
            large,
            power,
            most: 1.0,
        };
        let angle = |minimum, large, power| Influence {
            minimum,
            large,
            power,
            most: 1.0,
        };
        Self {
            lateral: lateral(2.25, 10.0, 0.85),
            traction: Use {
                long: [long(1.7, 0.05, 1.55, 0.7), long(0.7, 0.1, 1.4, 0.7)],
                lateral: lateral(1.9, 65.0, 0.1832),
                spin: spin(0.96, 0.9),
                angle: angle(3.0, 15.0, 1.0),
            },
            braking: Use {
                long: [long(1.8, 0.05, 1.65, 0.7), long(0.8, 0.25, 1.1, 0.7)],
                lateral: lateral(2.0, 50.0, 0.1),
                spin: spin(1.0, 1.5),
                angle: angle(2.0, 10.0, 1.25),
            },
            spin_up: 0.47,
        }
    }

    /// The GT-R's front tyre: for tests.
    pub fn gtr_front() -> Self {
        let r = Self::gtr_rear();
        let lateral = |peak, peak_at, initial| LateralCurve {
            peak,
            peak_at,
            initial,
        };
        let long = |peak, peak_at, last, last_at| LongCurve {
            peak,
            peak_at,
            last,
            last_at,
        };
        Self {
            lateral: lateral(2.15, 20.0, 0.225),
            traction: Use {
                long: [r.traction.long[0], long(0.8, 0.15, 1.4, 0.7)],
                lateral: lateral(1.85, 45.0, 0.23),
                ..r.traction
            },
            braking: Use {
                long: [long(1.8, 0.05, 1.65, 0.6), long(0.8, 0.2, 1.5, 0.8)],
                lateral: lateral(2.5, 45.0, 0.43),
                ..r.braking
            },
            spin_up: 0.5,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_curves_rise_to_their_peaks_and_hold() {
        let t = Tyre::gtr_rear();
        let long = t.traction.long[0];
        assert_eq!(long.at(0.0), 0.0);
        assert!((long.at(0.025) - 0.85).abs() < 1e-6);
        assert_eq!(long.at(0.05), 1.7);
        assert!((long.at(0.375) - 1.625).abs() < 1e-5);
        assert_eq!((long.at(0.7), long.at(1.0)), (1.55, 1.55));
        assert_eq!(long.at(-0.05), 1.7);
        assert_eq!(long.at(f32::NAN), 0.0);
        let lat = t.lateral;
        assert_eq!(lat.at(0.0), 0.0);
        assert_eq!(
            (lat.at(10.0), lat.at(40.0), lat.at(-10.0)),
            (2.25, 2.25, 2.25)
        );
        // Leaving 0 at 0.85 of the straight line's slope, rising all the way.
        let slope = lat.at(0.01) / 0.01;
        assert!((slope - 0.85 * 0.225).abs() < 1e-3, "{slope}");
        let mut last = 0.0;
        for d in 1..=20 {
            let g = lat.at(d as f32 * 0.5);
            assert!(g > last, "{d}");
            last = g;
        }
        // A steep start is held to the cubic that stays under its peak.
        let steep = LateralCurve {
            initial: 9.0,
            ..lat
        };
        assert!((1..100).all(|d| steep.at(d as f32 * 0.1) <= 2.25 + 1e-6));
    }

    #[test]
    fn influences_grow_between_their_ends() {
        let i = Tyre::gtr_rear().braking.angle;
        assert_eq!(
            (i.at(0.0), i.at(2.0), i.at(10.0), i.at(30.0)),
            (0.0, 0.0, 1.0, 1.0)
        );
        assert!((i.at(6.0) - 0.5_f32.powf(1.25)).abs() < 1e-6);
        assert_eq!(i.at(f32::NAN), 0.0);
    }

    #[test]
    fn spin_and_slip_take_from_each_other() {
        let t = Tyre::gtr_rear();
        // Rolling straight: the full curves.
        assert_eq!(t.long(0.05, 0.0, false), 1.7);
        assert_eq!(t.across(10.0, 0.0, false), 2.25);
        // Spinning, the lateral grip is the large-spin curve's, low at 10°.
        let spinning = t.across(10.0, 1.0, false);
        assert!(spinning < 1.2, "{spinning}");
        // Sliding at 15° and more, the longitudinal is the large-angle curve's.
        assert!((t.long(0.1, 20.0, false) - 0.7).abs() < 1e-6);
    }

    #[test]
    fn a_tyre_settles_where_it_gives_what_is_asked() {
        let t = Tyre::gtr_rear();
        // Within its grip, on the rising line.
        let s = t.along(0.85, 0.0, false);
        assert!((s.spin - 0.025).abs() < 1e-6 && s.grip == 0.85);
        assert_eq!(t.along(0.0, 0.0, false), Slip::default());
        // At its peak, the peak's spin ratio.
        let s = t.along(1.7, 0.0, false);
        assert!((s.spin - 0.05).abs() < 1e-6);
        // Asked for more, it spins up from there and gives less.
        let s = t.along(1.7 * 1.1, 0.0, false);
        assert!((s.spin - (0.05 + 0.1 / 0.47)).abs() < 1e-5, "{s:?}");
        assert!(s.grip < 1.7 && s.grip > 1.55);
        let s = t.along(100.0, 0.0, false);
        assert_eq!((s.spin, s.grip), (1.0, 1.55));
        // Sliding sideways, less is there to give.
        let s = t.along(1.5, 20.0, false);
        assert!(s.grip < 1.5 && s.spin > 0.1, "{s:?}");
        assert_eq!(t.along(f32::NAN, 0.0, true), Slip::default());
    }

    /// The GT-R's rear tyre as the store `NFSH_STORE` points at holds it.
    #[test]
    fn reads_the_gtrs_tyres_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = crate::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let car = crate::vehicle::read(&store, crate::vehicle::DEFAULT_CAR).unwrap();
        let [front, rear] = car.handling.powertrain.tyres;
        assert_eq!(rear, Tyre::gtr_rear());
        assert_eq!(front, Tyre::gtr_front());
    }
}
