//! Heat's drift scoring: what each tick of a drift is worth and what it does to the
//! multiplier ([`Scoring`], the expression `gameplay/scoring/driftscoring`; see
//! `docs/FORMATS.md`, "Drift trials"). The expression's steps were read once and are
//! written out in [`Scoring::tick`]; its curves and constants come from the store.

use crate::ebx::{Partition, Ref, Value};
use crate::level::{class_ref, elements, field, instance_object};
use crate::progression::{ebx, tweakable};
use crate::siren::{FloatCurve, curve_points};
use crate::store::Store;
use crate::{Result, bail};

/// The scoring expression, and the scale of a trial's target at medium difficulty.
pub const SCORING: &str = "gameplay/scoring/driftscoring";
pub const TARGET_SCALE: &str = "gameplay/scoretargetoffsetmedium";

/// Seconds between two ticks of the scoring.
pub const TICK: f32 = 0.1;
/// What a drift is (`gameplay/scoring/driftscorestateevaluation`): faster than this, in
/// m/s, at more than this side slip either way, in radians, until it has failed one
/// for this long, in seconds.
pub const MIN_SPEED: f32 = 5.0;
pub const MIN_ANGLE: f32 = 0.16;
pub const HOLD: f32 = 0.5;

/// The scoring expression's curves and constants.
#[derive(Debug, Clone, PartialEq)]
pub struct Scoring {
    /// Points by speed in m/s, and by side slip in radians.
    pub speed: FloatCurve,
    pub angle: FloatCurve,
    /// Bonuses by the nearest car's distance in metres, and by the drift's seconds so far.
    pub proximity: FloatCurve,
    pub duration: FloatCurve,
    /// The multiplier by its progression, 0 to 1.
    pub multiplier: FloatCurve,
    /// How fast the progression grows and is lost, by itself; per tick once times
    /// `gain_rate` (and the tick's points) and `loss_rate`.
    pub gain: FloatCurve,
    pub loss: FloatCurve,
    pub gain_rate: f32,
    pub loss_rate: f32,
    /// What a tick at full points and x1 scores.
    pub scale: f32,
    /// What a trial's target is times.
    pub target_scale: f32,
}

/// A car at a tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Car {
    /// m/s.
    pub speed: f32,
    /// Its side slip, radians.
    pub angle: f32,
    /// The nearest other car's distance, metres; infinite with none.
    pub nearest: f32,
    /// How long its drift has lasted, seconds; none when it isn't in one.
    pub drift: Option<f32>,
}

/// What a tick gives.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tick {
    /// What it adds to the drift's sum.
    pub score: f32,
    /// The multiplier it was scored at, and its progression for the next tick.
    pub multiplier: f32,
    pub progression: f32,
}

impl Scoring {
    /// The scoring from `store`.
    pub fn read(store: &Store) -> Result<Self> {
        let data = ebx(store, SCORING)?;
        let p = Partition::parse(&data)?;
        let graph = p
            .instances
            .iter()
            .find(|i| p.type_name(i.type_index) == "ExpressionNodeGraphData");
        let Some(graph) = graph.map(|i| p.object(i)) else {
            bail!("{SCORING}: no graph");
        };
        // The graph's constants that are curves, by where the program finds them.
        let patches = elements(&p, graph, "ConstantReferencePatches")?;
        let curve = |register: i64| -> Result<FloatCurve> {
            for v in &patches {
                let &Value::Struct(o) = v else { continue };
                let at = match field(&p, o, "RegisterOffset")? {
                    Some(Value::Int(n)) => n,
                    Some(Value::UInt(n)) => n as i64,
                    _ => continue,
                };
                if at == register {
                    let Ref::Internal(i) = class_ref(&p, o, "Value")? else {
                        break;
                    };
                    return straightened(&p, i);
                }
            }
            bail!("{SCORING}: no curve at {register}");
        };
        let id = p.resource("Resource")?;
        let Some(at) = store.res_by_id(id) else {
            bail!("{SCORING}: res {id:016x} is not in the store");
        };
        let [gain_rate, loss_rate, scale] = constants(&store.entries()?.read(at)?)?;
        let target_scale = match tweakable(store, TARGET_SCALE)?.parse::<f32>() {
            Ok(v) if v.is_finite() && v > 0.0 => v,
            other => bail!("{TARGET_SCALE}: {other:?}"),
        };
        Ok(Self {
            speed: curve(0)?,
            angle: curve(8)?,
            proximity: curve(16)?,
            duration: curve(24)?,
            multiplier: curve(48)?,
            gain: curve(32)?,
            loss: curve(40)?,
            gain_rate,
            loss_rate,
            scale,
            target_scale,
        })
    }

    /// The tick of `car` whose multiplier's progression was `progression` after the last.
    pub fn tick(&self, car: Car, progression: f32) -> Tick {
        let was = if progression.is_nan() {
            0.0
        } else {
            progression.clamp(0.0, 1.0)
        };
        // Out of a drift there are no points, and the progression only falls.
        let (points, lasted) = match car.drift {
            Some(t) => (self.speed.at(car.speed) * self.angle.at(car.angle), t),
            None => (0.0, 0.0),
        };
        let gained = self.gain.at(was) * points * self.gain_rate;
        let lost = self.loss.at(was) * self.loss_rate;
        let progression = (was + gained - lost).clamp(0.0, 1.0);
        let multiplier = self.multiplier.at(progression);
        let bonus = self.proximity.at(car.nearest) * self.duration.at(lasted);
        Tick {
            score: points * bonus * multiplier * self.scale,
            multiplier,
            progression,
        }
    }

    /// The score to beat in a trial whose event's target is `target`.
    pub fn target(&self, target: u32) -> u32 {
        (target as f32 * self.target_scale) as u32
    }
}

/// The `FloatCurve` at `index`, its straight segments (a point's `CurveType` says how it
/// goes on to the next) given handles that keep them straight.
fn straightened(p: &Partition, index: usize) -> Result<FloatCurve> {
    let o = instance_object(p, index)?;
    let mut linear = Vec::new();
    for v in elements(p, o, "Points")? {
        let Value::Struct(s) = v else { continue };
        let kind = match field(p, s, "CurveType")? {
            Some(Value::Enum(v, ty)) => p.enum_member(ty, v),
            _ => None,
        };
        linear.push(match kind {
            Some("FloatCurveType_Linear") => true,
            Some("FloatCurveType_Spline") => false,
            other => bail!("{}: a curve's point is {other:?}", p.name),
        });
    }
    let mut curve = curve_points(p, o)?;
    if curve.points.len() != linear.len() {
        bail!("{}: a curve's point isn't finite", p.name);
    }
    straighten(&mut curve, &linear);
    Ok(curve)
}

fn straighten(curve: &mut FloatCurve, linear: &[bool]) {
    for (k, _) in linear.iter().enumerate().filter(|(_, l)| **l) {
        let Some([a, b]) = curve.points.get_mut(k..k + 2) else {
            continue;
        };
        let third = [(b[0] - a[0]) / 3.0, (b[1] - a[1]) / 3.0];
        (a[4], a[5]) = (third[0], third[1]);
        (b[2], b[3]) = (-third[0], -third[1]);
    }
}

/// The numbers in the compiled expression's constants: the progression's gain and loss
/// rates, and the score's scale. The constants end where the program starts.
fn constants(res: &[u8]) -> Result<[f32; 3]> {
    let word = |at: usize| -> Option<[u8; 4]> { res.get(at..at.checked_add(4)?)?.try_into().ok() };
    let offset = |at| word(at).map(|b| u32::from_le_bytes(b) as usize);
    let read = || {
        let start = offset(28)?.checked_sub(offset(32)?)?;
        let at = |register: usize| word(start.checked_add(register)?).map(f32::from_le_bytes);
        Some([at(0x3c)?, at(0x40)?, at(0x48)?])
    };
    match read() {
        Some(c) if c.iter().all(|x| x.is_finite() && *x > 0.0) => Ok(c),
        other => bail!("{SCORING}: its constants are {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn straight(points: &[[f32; 2]]) -> FloatCurve {
        let points = points.iter().map(|p| [p[0], p[1], 0.0, 0.0, 0.0, 0.0]);
        let mut c = FloatCurve {
            points: points.collect(),
        };
        let linear = vec![true; c.points.len()];
        straighten(&mut c, &linear);
        c
    }

    /// Round numbers of Heat's shape.
    fn scoring() -> Scoring {
        Scoring {
            speed: straight(&[[0.0, 0.0], [30.0, 1.0]]),
            angle: straight(&[[-0.8, 1.0], [0.0, 0.0], [0.8, 1.0]]),
            proximity: straight(&[[6.0, 1.5], [6.0, 1.0]]),
            duration: straight(&[[1.0, 1.0], [2.0, 1.5]]),
            multiplier: straight(&[[0.0, 1.0], [0.5, 1.0], [0.5, 3.0]]),
            gain: straight(&[[0.0, 1.0]]),
            loss: straight(&[[0.0, 1.0]]),
            gain_rate: 0.2,
            loss_rate: 0.1,
            scale: 200.0,
            target_scale: 1.0,
        }
    }

    const FULL: Car = Car {
        speed: 30.0,
        angle: 0.8,
        nearest: f32::INFINITY,
        drift: Some(0.0),
    };

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-2, "{a}, not {b}");
    }

    #[test]
    fn a_tick_scores_speed_by_angle_and_its_bonuses() {
        let s = scoring();
        near(s.tick(FULL, 0.0).score, 200.0);
        near(
            s.tick(
                Car {
                    speed: 15.0,
                    ..FULL
                },
                0.0,
            )
            .score,
            100.0,
        );
        // Either way alike; nothing going straight.
        near(
            s.tick(
                Car {
                    angle: -0.4,
                    ..FULL
                },
                0.0,
            )
            .score,
            100.0,
        );
        near(s.tick(Car { angle: 0.0, ..FULL }, 0.0).score, 0.0);
        near(
            s.tick(
                Car {
                    nearest: 5.0,
                    ..FULL
                },
                0.0,
            )
            .score,
            300.0,
        );
        let long = Car {
            drift: Some(9.0),
            ..FULL
        };
        near(s.tick(long, 0.0).score, 300.0);
    }

    #[test]
    fn the_multiplier_grows_in_a_drift_and_is_lost_out_of_one() {
        let s = scoring();
        let t = s.tick(FULL, 0.2);
        near(t.progression, 0.3);
        near(t.multiplier, 1.0);
        // The tick that reaches a step is scored at it.
        let t = s.tick(FULL, 0.45);
        assert_eq!(t.multiplier, 3.0);
        near(t.score, 600.0);
        let out = Car {
            drift: None,
            ..FULL
        };
        let t = s.tick(out, 0.55);
        assert_eq!(t.score, 0.0);
        near(t.multiplier, 1.0);
        near(t.progression, 0.45);
        // Kept from 0 to 1, whatever comes in.
        assert_eq!(s.tick(out, 0.0).progression, 0.0);
        assert_eq!(s.tick(FULL, 7.0).progression, 1.0);
        assert!(s.tick(FULL, f32::NAN).score.is_finite());
    }

    #[test]
    fn a_program_cut_short_has_no_constants() {
        let mut res = vec![0; 0x90];
        res[28] = 0x90;
        res[32] = 0x50;
        for (at, v) in [(0x7c, 0.5f32), (0x80, 0.25), (0x88, 100.0)] {
            res[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        assert_eq!(constants(&res).unwrap(), [0.5, 0.25, 100.0]);
        assert!(constants(&res[..0x88]).is_err());
        assert!(constants(&[]).is_err());
        res[32] = 0xff;
        assert!(constants(&res).is_err());
    }

    /// The scoring from the store `NFSH_STORE` points at, checked by hand against
    /// `nfsh ebx STORE gameplay/scoring/driftscoring` and its program's constants.
    #[test]
    fn the_scoring_reads_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let s = Scoring::read(&store).unwrap();
        assert_eq!((s.gain_rate, s.loss_rate, s.scale), (0.075, 0.05, 200.0));
        assert_eq!(s.target(40_000), 40_000);
        near(s.speed.at(5.0), 0.0);
        near(s.speed.at(30.0), 1.0);
        near(s.angle.at(0.785), 1.0);
        near(s.angle.at(0.3925), 0.5);
        near(s.angle.at(-1.57), 0.5);
        near(s.proximity.at(5.9), 1.5);
        near(s.proximity.at(6.1), 1.0);
        near(s.duration.at(1.5), 1.25);
        let x = [0.0, 0.2, 0.3, 0.6, 0.8].map(|p| s.multiplier.at(p));
        for (x, want) in x.into_iter().zip([1.0, 1.0, 2.0, 3.0, 4.0]) {
            near(x, want);
        }
        near(s.gain.at(0.5), 0.596);
        near(100.0 * s.loss.at(0.0), 5.926);
        near(100.0 * s.loss.at(1.0), 19.259);
    }
}
