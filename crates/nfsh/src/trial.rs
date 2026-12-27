//! A drift trial driven: a [`crate::race::Run`]'s score, by Heat's rules
//! ([`frostbite::drift`]; `docs/FORMATS.md`, "Drift trials"). Every tenth of a second the
//! car's drift scores while it gets on along the route; the drift's sum is banked once it
//! ends, a crash takes the multiplier back to its start, and the trial is won with more
//! banked than its target at the finish. It is driven alone.

use std::sync::Arc;

use frostbite::drift::{self, HOLD, MIN_ANGLE, MIN_SPEED, Scoring};
use frostbite::events::Kind;
use frostbite::race::Race;
use frostbite::store::Store;

use crate::drive::{Car, TICK};
use crate::race::Follower;

/// Seconds the car may be no further along the route than before and still score.
pub const GRACE: f32 = 0.5;
/// Seconds after a crash in which another counts as the same.
pub const CRASH_GAP: f32 = 1.0;

/// `seconds` in the scoring's ticks.
fn steps(seconds: f32) -> u32 {
    (seconds / drift::TICK).round() as u32
}

/// `seconds` in the physics' ticks.
fn ticks(seconds: f32) -> u32 {
    (seconds / TICK).round() as u32
}

/// A trial's score so far.
#[derive(Debug, Clone)]
pub struct Trial {
    scoring: Arc<Scoring>,
    /// The score to beat.
    pub target: u32,
    /// What the drifts ended scored, and the one going on has so far.
    banked: f32,
    pub sum: f32,
    /// What a drift scores by now, and its progression.
    pub multiplier: f32,
    progression: f32,
    /// How long the drift going on has lasted, and how long it has failed to be one, in
    /// the scoring's ticks.
    drift: Option<u32>,
    failed: u32,
    /// Where it is along the route, the furthest it has been, in metres, and for how many
    /// of the scoring's ticks it has got no further.
    along: Follower,
    furthest: f32,
    stalled: u32,
    /// The physics' ticks since GO, and those left until a crash counts again.
    ticks: u32,
    crashed: u32,
}

impl Trial {
    /// The trial of `race`, whose event asks for `target`, not begun.
    pub fn new(scoring: Arc<Scoring>, race: &Race, target: u32) -> Self {
        Self {
            target: scoring.target(target),
            multiplier: scoring.multiplier.at(0.0),
            scoring,
            banked: 0.0,
            sum: 0.0,
            progression: 0.0,
            drift: None,
            failed: 0,
            along: Follower::new(race),
            furthest: f32::NEG_INFINITY,
            stalled: 0,
            ticks: 0,
            crashed: 0,
        }
    }

    /// The trial `race` is, read from `store`; none if it is another kind of event.
    pub fn read(store: &Store, race: &Race) -> Result<Option<Self>, String> {
        // Every trial is named one; the events take 0.3 s to read.
        if !race.name.contains("drifttrial") {
            return Ok(None);
        }
        let events = frostbite::events::read(store, None).map_err(|e| e.to_string())?;
        let event = (events.iter()).find(|e| e.race == race.name && e.kind == Kind::Drift);
        let Some(event) = event else {
            return Ok(None);
        };
        let target = (event.target).ok_or_else(|| format!("{}: no target score", race.name))?;
        let scoring = Scoring::read(store).map_err(|e| e.to_string())?;
        Ok(Some(Self::new(Arc::new(scoring), race, target)))
    }

    /// The same trial of `race`, not begun.
    pub fn again(&self, race: &Race) -> Self {
        Self {
            target: self.target,
            ..Self::new(Arc::clone(&self.scoring), race, 0)
        }
    }

    /// The score banked.
    pub fn score(&self) -> u32 {
        self.banked as u32
    }

    /// Whether the score banked is above the target.
    pub fn won(&self) -> bool {
        self.score() > self.target
    }

    /// Banks what the drift going on has scored: it ended, or the trial did.
    pub fn bank(&mut self) {
        self.banked += std::mem::take(&mut self.sum);
        self.drift = None;
    }

    /// One of the physics' ticks after GO, of a route driven round again on a `circuit`:
    /// `car` as it is, whether it stands on its `wheels` and if it `crashed` since the
    /// last; how far the `nearest` other car is, in metres, is asked for only when it
    /// scores.
    pub fn tick(
        &mut self,
        car: &Car,
        wheels: bool,
        crashed: bool,
        circuit: bool,
        nearest: impl FnOnce() -> f32,
    ) {
        self.crashed = self.crashed.saturating_sub(1);
        if crashed && self.crashed == 0 {
            self.progression = 0.0;
            self.multiplier = self.scoring.multiplier.at(0.0);
            self.crashed = ticks(CRASH_GAP);
        }
        self.ticks += 1;
        if !self.ticks.is_multiple_of(ticks(drift::TICK)) {
            return;
        }

        self.along.advance(car.position, circuit);
        let along = self.along.progress(car.position, circuit);
        if along > self.furthest {
            self.furthest = along;
            self.stalled = 0;
        } else {
            self.stalled = self.stalled.saturating_add(1);
        }

        let speed = car.speed.hypot(car.slide);
        let angle = car.slide.atan2(car.speed);
        if wheels && speed > MIN_SPEED && angle.abs() > MIN_ANGLE {
            self.failed = 0;
            self.drift = Some(self.drift.map_or(0, |n| n + 1));
        } else if let Some(n) = &mut self.drift {
            *n += 1;
            self.failed += 1;
            if self.failed >= steps(HOLD) {
                self.bank();
            }
        }

        let scored = self.drift.filter(|_| self.stalled < steps(GRACE));
        let tick = self.scoring.tick(
            drift::Car {
                speed,
                angle,
                nearest: nearest(),
                drift: scored.map(|n| n as f32 * drift::TICK),
            },
            self.progression,
        );
        self.sum += tick.score;
        self.multiplier = tick.multiplier;
        self.progression = tick.progression;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::race::tests::sprint;
    use frostbite::siren::FloatCurve;

    /// `y` everywhere.
    fn flat(y: f32) -> FloatCurve {
        FloatCurve {
            points: vec![[0.0, y, 0.0, 0.0, 0.0, 0.0]],
        }
    }

    /// 10 points a tick at x1, the multiplier 1 to 2 as its progression goes 0 to 1 in 20
    /// ticks of drifting.
    pub(crate) fn trial(target: u32) -> Trial {
        let third = 1.0 / 3.0;
        let scoring = Scoring {
            speed: flat(1.0),
            angle: flat(1.0),
            proximity: flat(1.0),
            duration: flat(1.0),
            multiplier: FloatCurve {
                points: vec![
                    [0.0, 1.0, 0.0, 0.0, third, third],
                    [1.0, 2.0, -third, -third, 0.0, 0.0],
                ],
            },
            gain: flat(1.0),
            loss: flat(0.0),
            gain_rate: 0.05,
            loss_rate: 1.0,
            scale: 10.0,
            target_scale: 1.0,
        };
        Trial::new(Arc::new(scoring), &sprint(), target)
    }

    /// Up the sprint at `z`, 20 m/s along it and `slide` across.
    fn at(z: f32, slide: f32) -> Car {
        let mut car = Car::new([0.0, 0.0, z], 0.0);
        (car.speed, car.slide) = (20.0, slide);
        car
    }

    /// `seconds` from `z` at `v` m/s along the route, `slide` across the car.
    fn go(t: &mut Trial, z: &mut f32, v: f32, slide: f32, seconds: f32) {
        for _ in 0..ticks(seconds) {
            *z += v * TICK;
            t.tick(&at(*z, slide), true, false, false, || f32::INFINITY);
        }
    }

    #[test]
    fn a_drift_is_banked_half_a_second_after_it_ends() {
        let (mut t, mut z) = (trial(100), 0.0);
        go(&mut t, &mut z, 20.0, 0.0, 1.0);
        assert_eq!((t.score(), t.sum), (0, 0.0));
        go(&mut t, &mut z, 20.0, -10.0, 1.0);
        assert!(t.sum > 100.0 && t.multiplier > 1.4, "{t:?}");
        assert_eq!(t.score(), 0);
        go(&mut t, &mut z, 20.0, 0.0, 0.4);
        assert_eq!(t.score(), 0);
        let sum = t.sum;
        go(&mut t, &mut z, 20.0, 0.0, 0.1);
        assert_eq!((t.score(), t.sum), (sum as u32, 0.0));
        assert!(t.won());
    }

    #[test]
    fn the_target_has_to_be_beaten() {
        let mut t = trial(100);
        t.sum = 100.0;
        t.bank();
        assert_eq!((t.score(), t.won()), (100, false));
        t.sum = 1.0;
        t.bank();
        assert!(t.won());
        let again = t.again(&sprint());
        assert_eq!((again.score(), again.target), (0, 100));
    }

    #[test]
    fn a_drift_going_nowhere_or_off_its_wheels_scores_nothing() {
        let (mut t, mut z) = (trial(100), 50.0);
        go(&mut t, &mut z, 20.0, 10.0, 1.0);
        let sum = t.sum;
        // Back along the route: the grace's few ticks, then none, till past where it was.
        go(&mut t, &mut z, -20.0, 10.0, 1.0);
        let back = t.sum - sum;
        assert!(back > 0.0 && back < 80.0, "{back}");
        let sum = t.sum;
        go(&mut t, &mut z, 20.0, 10.0, 0.9);
        assert_eq!(t.sum, sum);
        go(&mut t, &mut z, 20.0, 10.0, 0.5);
        assert!(t.sum > sum);

        let mut t = trial(100);
        for _ in 0..ticks(1.0) {
            z += 20.0 * TICK;
            t.tick(&at(z, 10.0), false, false, false, || f32::INFINITY);
        }
        assert_eq!(t.sum, 0.0);
    }

    #[test]
    fn a_crash_takes_the_multiplier_not_the_score_once_a_second() {
        let (mut t, mut z) = (trial(100), 0.0);
        let crash = |t: &mut Trial, z: f32| {
            t.tick(&at(z, 10.0), true, true, false, || f32::INFINITY);
        };
        go(&mut t, &mut z, 20.0, 10.0, 1.0);
        let sum = t.sum;
        crash(&mut t, z);
        assert_eq!((t.multiplier, t.sum), (1.0, sum));
        go(&mut t, &mut z, 20.0, 10.0, 0.5);
        let grown = t.multiplier;
        assert!(grown > 1.2);
        crash(&mut t, z);
        assert_eq!(t.multiplier, grown);
        go(&mut t, &mut z, 20.0, 10.0, 0.6);
        crash(&mut t, z);
        assert_eq!(t.multiplier, 1.0);
    }
}
