//! Heat's racing AI pacing: how a race's AI racer scales its speed and its taking of
//! bends by how far it is from the human, its catch-up ([`Pacing`], a `PacingTrait`;
//! see `docs/FORMATS.md`, "Racing AI").

use crate::ebx::{Object, Partition};
use crate::level::{elements, float, instance_object, vec3};
use crate::progression::ebx;
use crate::store::Store;
use crate::{Result, bail};

/// The pacing of a race's AI racers: the medium racer's, as the race's AI spawner
/// (`gameplay/ai/robotoeventaisetup_racer`) asks for `DifficultyLevel` 1 of easy (0),
/// medium and hard.
pub const RACER: &str = "gameplay/ai/roboto_pacingtraitmediumracer";

/// A `PacingTrait`. Its curves take a pace from 0 (the AI well ahead of where it
/// paces against, holding back) to 1 (well behind, all out) to a scale.
#[derive(Debug, Clone, PartialEq)]
pub struct Pacing {
    /// `CurveTakingSkillPacingScaleCurve`: the share of its grip it takes bends on.
    pub curve_taking: Curve,
    /// `TopSpeedPacingScaleCurve`: the share of its speed it drives at.
    pub top_speed: Curve,
    /// The speed scale while it is behind where it paces against
    /// (`AiBehindHumanAndTargetAheadOfHumanBaseSpeedScaleFactor`) and ahead of it
    /// (`AiAheadOfHumanAndTargetBehindHumanBaseSpeedScaleFactor`).
    pub behind_scale: f32,
    pub ahead_scale: f32,
    /// How fast the pace leaves 0.5 per metre from where it paces against
    /// (`AiBehindHumanAndTargetAheadOfHumanScaleFactor`).
    pub per_metre: f32,
    /// `HumanOffsetToPaceAgainst`: how far ahead of the human it paces against, metres.
    pub offset: f32,
}

/// A pacing curve: its keys' (pace, scale), in order of pace. Heat's keys carry a
/// slope too; between keys this goes straight (the slopes as written overshoot the
/// keys, which no scale is meant to).
#[derive(Debug, Clone, PartialEq)]
pub struct Curve(pub Vec<[f32; 2]>);

impl Curve {
    /// Its scale at `pace`, held at the ends; 1 with no keys.
    pub fn at(&self, pace: f32) -> f32 {
        let keys = &self.0;
        let (Some(first), Some(last)) = (keys.first(), keys.last()) else {
            return 1.0;
        };
        if pace.is_nan() || pace <= first[0] {
            return first[1];
        }
        for w in keys.windows(2) {
            let ([x0, y0], [x1, y1]) = (w[0], w[1]);
            if pace <= x1 {
                let t = if x1 > x0 {
                    (pace - x0) / (x1 - x0)
                } else {
                    1.0
                };
                return y0 + (y1 - y0) * t;
            }
        }
        last[1]
    }
}

/// What a pace makes of a racer: the share of its speed and of its grip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Paced {
    pub speed: f32,
    pub grip: f32,
}

impl Paced {
    /// All out: no pacing.
    pub const FULL: Paced = Paced {
        speed: 1.0,
        grip: 1.0,
    };
}

impl Pacing {
    /// The racers' pacing ([`RACER`]) from `store`.
    pub fn read(store: &Store) -> Result<Self> {
        let data = ebx(store, RACER)?;
        parse(&Partition::parse(&data)?)
    }

    /// The pace of a racer `behind` metres behind the human (ahead when negative):
    /// 0.5 at [`Pacing::offset`] ahead of the human, [`Pacing::per_metre`] more for
    /// each metre behind that, from 0 to 1.
    pub fn pace(&self, behind: f32) -> f32 {
        let p = 0.5 + self.per_metre * (behind + self.offset);
        if p.is_nan() { 1.0 } else { p.clamp(0.0, 1.0) }
    }

    /// What pacing makes of a racer `behind` metres behind the human.
    pub fn paced(&self, behind: f32) -> Paced {
        let pace = self.pace(behind);
        let base = if behind + self.offset > 0.0 {
            self.behind_scale
        } else {
            self.ahead_scale
        };
        Paced {
            speed: self.top_speed.at(pace) * base,
            grip: self.curve_taking.at(pace),
        }
    }
}

/// A `PacingTrait` partition's pacing.
pub fn parse(p: &Partition) -> Result<Pacing> {
    let o = instance_object(p, 0)?;
    Ok(Pacing {
        curve_taking: curve(p, o, "CurveTakingSkillPacingScaleCurve")?,
        top_speed: curve(p, o, "TopSpeedPacingScaleCurve")?,
        behind_scale: float(
            p,
            o,
            "AiBehindHumanAndTargetAheadOfHumanBaseSpeedScaleFactor",
        )?,
        ahead_scale: float(
            p,
            o,
            "AiAheadOfHumanAndTargetBehindHumanBaseSpeedScaleFactor",
        )?,
        per_metre: float(p, o, "AiBehindHumanAndTargetAheadOfHumanScaleFactor")?,
        offset: float(p, o, "HumanOffsetToPaceAgainst")?,
    })
}

/// A pacing curve's `Vec3` array: two header entries (the second's z the key count),
/// then the keys, each (pace, scale, slope). Empty, as the plain `PacingTrait`'s are,
/// it is no curve (a scale of 1).
fn curve(p: &Partition, o: Object, name: &str) -> Result<Curve> {
    let values = elements(p, o, name)?;
    if values.is_empty() {
        return Ok(Curve(Vec::new()));
    }
    let v: Vec<[f32; 3]> = (values.into_iter())
        .map(|v| vec3(p, Some(v)))
        .collect::<Result<_>>()?;
    let count = v.get(1).map_or(0.0, |h| h[2]);
    if v.len() < 2 || count != (v.len() - 2) as f32 {
        bail!(
            "{}: {name} has {} entries for {count} keys",
            p.name,
            v.len()
        );
    }
    let keys: Vec<[f32; 2]> = v[2..].iter().map(|k| [k[0], k[1]]).collect();
    if keys.iter().flatten().any(|x| !x.is_finite()) || keys.windows(2).any(|w| w[1][0] < w[0][0]) {
        bail!("{}: {name}'s keys are not in order: {keys:?}", p.name);
    }
    Ok(Curve(keys))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn medium() -> Pacing {
        Pacing {
            curve_taking: Curve(vec![[0.0, 0.8], [1.0, 0.95]]),
            top_speed: Curve(vec![[0.0, 0.8], [1.0, 1.0]]),
            behind_scale: 1.02,
            ahead_scale: 0.98,
            per_metre: 0.1,
            offset: 15.0,
        }
    }

    #[test]
    fn a_curve_goes_straight_between_its_keys_and_holds_at_its_ends() {
        let c = Curve(vec![[0.0, 0.8], [1.0, 0.95]]);
        assert_eq!(c.at(0.0), 0.8);
        assert!((c.at(0.5) - 0.875).abs() < 1e-6);
        assert_eq!(c.at(1.0), 0.95);
        assert_eq!(c.at(-3.0), 0.8);
        assert_eq!(c.at(7.0), 0.95);
        assert_eq!(c.at(f32::NAN), 0.8);
        assert_eq!(Curve(Vec::new()).at(0.3), 1.0);
    }

    #[test]
    fn a_racer_behind_the_human_goes_all_out_and_one_ahead_holds_back() {
        let p = medium();
        // 15 m ahead of the human is where it paces against: pace 0.5.
        assert_eq!(p.pace(-15.0), 0.5);
        // 5 m or more behind that, all out; 5 m or more ahead of it, held back.
        assert_eq!(p.pace(-10.0), 1.0);
        assert_eq!(p.pace(40.0), 1.0);
        assert_eq!(p.pace(-20.0), 0.0);
        assert_eq!(p.pace(-200.0), 0.0);
        let behind = p.paced(40.0);
        assert!((behind.speed - 1.02).abs() < 1e-6, "{behind:?}");
        assert!((behind.grip - 0.95).abs() < 1e-6);
        let ahead = p.paced(-100.0);
        assert!((ahead.speed - 0.8 * 0.98).abs() < 1e-6, "{ahead:?}");
        assert!((ahead.grip - 0.8).abs() < 1e-6);
    }

    /// Reads the racers' pacing from the store `NFSH_STORE` points at, checked by
    /// hand against `nfsh ebx STORE gameplay/ai/roboto_pacingtraitmediumracer`.
    #[test]
    fn the_racers_pacing_reads_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let p = Pacing::read(&store).unwrap();
        assert_eq!(p.curve_taking.0, [[0.0, 0.8], [1.0, 0.95]]);
        assert_eq!(p.top_speed.0, [[0.0, 0.8], [1.0, 1.0]]);
        assert_eq!((p.behind_scale, p.ahead_scale), (1.02, 0.98));
        assert_eq!((p.per_metre, p.offset), (0.1, 15.0));
    }
}
