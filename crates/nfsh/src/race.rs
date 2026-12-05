//! `view --drive --race`: a race driven against the clock. The car starts on the race's
//! grid; each gate counts once it is driven through in turn, the last ends a lap, and
//! the clock stops when the last lap ends, at the finish ([`frostbite::race`] reads the
//! route, the laps and the countdown). It starts on Heat's countdown: the car held on
//! the grid while 3, 2, 1 show, the clock from GO.

use frostbite::race::Race;

use crate::drive::{Input, TICK};

/// Seconds each step of the countdown shows (3, 2, 1, then GO), as Heat's countdown
/// screen (`ui/hud/hud_eventcountdown_screen`) times them; GO comes at its end.
pub const STEP: f64 = 1.0;

/// What a tick of driving did to the race.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Passed {
    /// The gate of this index, not the finish, at this many seconds.
    Gate(usize, f64),
    /// The lap of this number (from 1) ended, not the last, at this many seconds.
    Lap(u32, f64),
    /// The finish, at this many seconds.
    Finish(f64),
}

/// One run of a race: the gate to drive through next, the laps done and the clock,
/// which runs from GO, `countdown` seconds after the first tick.
#[derive(Debug, Clone)]
pub struct Run {
    pub race: Race,
    pub next: usize,
    /// Laps ended; the one driven is the next.
    pub laps_done: u32,
    pub ticks: u64,
    pub finished: Option<f64>,
    /// Seconds from the first tick to GO; until then the car is held.
    pub countdown: f64,
    /// Where the car was at the last tick.
    last: Option<[f32; 3]>,
}

impl Run {
    pub fn new(race: Race) -> Self {
        Self {
            race,
            next: 0,
            laps_done: 0,
            ticks: 0,
            finished: None,
            countdown: 0.0,
            last: None,
        }
    }

    /// The same run, started `seconds` of countdown after its first tick (none if
    /// not a positive number).
    pub fn with_countdown(mut self, seconds: f64) -> Self {
        self.countdown = if seconds > 0.0 { seconds } else { 0.0 };
        self
    }

    /// The tick GO comes on: the countdown in whole ticks.
    fn go(&self) -> u64 {
        (self.countdown / f64::from(TICK)).round() as u64
    }

    /// Whether GO has come: the car may drive and the clock runs.
    pub fn started(&self) -> bool {
        self.ticks >= self.go()
    }

    /// Seconds on the clock: 0 until GO.
    pub fn time(&self) -> f64 {
        let since = self.ticks.saturating_sub(self.go());
        (self.finished).unwrap_or(since as f64 * f64::from(TICK))
    }

    /// The countdown's step showing: `3`, `2` and `1` for a [`STEP`] each up to GO,
    /// then `GO` for one; none before them or after.
    pub fn count(&self) -> Option<&'static str> {
        if self.countdown <= 0.0 {
            return None;
        }
        // In whole ticks, so the steps fall on ticks exactly.
        let step = step_ticks() as i64;
        let left = self.go() as i64 - self.ticks as i64;
        match left {
            l if l > 3 * step => None,
            l if l > 0 => Some(["1", "2", "3"][((l - 1) / step) as usize]),
            l if l > -step => Some("GO"),
            _ => None,
        }
    }

    /// Seconds from now to the countdown's first step (`3`), 0 once it has come.
    pub fn to_count(&self) -> f64 {
        let first = self
            .go()
            .saturating_sub((3.0 * STEP / f64::from(TICK)).round() as u64);
        first.saturating_sub(self.ticks) as f64 * f64::from(TICK)
    }

    /// `input` as the race lets it through: the pedals held out until GO (the
    /// steering free), as it is after.
    pub fn held(&self, input: Input) -> Input {
        if self.started() {
            input
        } else {
            Input {
                throttle: 0.0,
                brake: 0.0,
                ..input
            }
        }
    }

    /// The lap driven, from 1, at most the race's laps.
    pub fn lap(&self) -> u32 {
        (self.laps_done + 1).min(self.race.laps.max(1))
    }

    /// One [`TICK`] with the car at `at`: the clock runs, and after GO the next gate
    /// counts if the car went through it since the last tick; the last gate ends a
    /// lap, the last lap's the race. Nothing changes once finished.
    pub fn tick(&mut self, at: [f32; 3]) -> Option<Passed> {
        if self.finished.is_some() {
            return None;
        }
        self.ticks += 1;
        let from = self.last.replace(at)?;
        if !self.started() {
            return None;
        }
        let gate = self.race.gates.get(self.next)?;
        if !gate.crossed(from, at) {
            return None;
        }
        self.next += 1;
        let t = self.time();
        if self.next < self.race.gates.len() {
            return Some(Passed::Gate(self.next - 1, t));
        }
        self.laps_done += 1;
        if self.laps_done < self.race.laps {
            self.next = 0;
            Some(Passed::Lap(self.laps_done, t))
        } else {
            self.finished = Some(t);
            Some(Passed::Finish(t))
        }
    }

    /// The line printed for `passed`.
    pub fn line(&self, passed: Passed) -> String {
        let (n, laps) = (self.race.gates.len(), self.race.laps);
        let lap = if laps > 1 {
            format!(", lap {}/{laps}", self.lap())
        } else {
            String::new()
        };
        match passed {
            Passed::Gate(k, t) => format!("  race: gate {}/{n}{lap} at {}", k + 1, clock(t)),
            Passed::Lap(l, t) => format!("  race: lap {l}/{laps} at {}", clock(t)),
            Passed::Finish(t) => format!("  race: {} finished in {}", self.race.name, clock(t)),
        }
    }
}

/// A [`STEP`] in whole ticks.
fn step_ticks() -> u64 {
    (STEP / f64::from(TICK)).round() as u64
}

/// `m:ss.cc`.
pub fn clock(seconds: f64) -> String {
    let cs = (seconds.max(0.0) * 100.0).round() as u64;
    format!("{}:{:02}.{:02}", cs / 6000, cs / 100 % 60, cs % 100)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::{Car, Input};
    use frostbite::level::Transform;
    use frostbite::race::Gate;

    fn gtr() -> frostbite::vehicle::Handling {
        frostbite::vehicle::Handling {
            mass: 1740.0,
            wheelbase: 2.782,
            top_speed: 230.0 * frostbite::powertrain::MPH,
            max_steer: 35.0,
            half_track: 0.79,
            powertrain: frostbite::powertrain::Powertrain::gtr(),
            suspension: frostbite::suspension::Suspension::gtr(),
        }
    }

    /// A gate at `z` metres up the +z axis, driven through northwards.
    fn gate(z: f32) -> Gate {
        Gate {
            at: Transform {
                right: [0.0, 0.0, 1.0],
                up: [0.0, 1.0, 0.0],
                forward: [-1.0, 0.0, 0.0],
                trans: [0.0, 0.0, z],
            },
        }
    }

    /// A straight sprint up +z: gates at 100, 200 and 400 m.
    fn sprint() -> Race {
        Race {
            name: "test".into(),
            grid: Transform::IDENTITY,
            gates: vec![gate(100.0), gate(200.0), gate(400.0)],
            laps: 1,
        }
    }

    #[test]
    fn a_recorded_drive_passes_the_gates_in_turn_and_stops_the_clock() {
        // Full throttle up the road from the grid, as the keys would hold it, ticked
        // as view's drive ticks it.
        let (h, mut car) = (gtr(), Car::new([0.0; 3], 0.0));
        let mut run = Run::new(sprint());
        let mut passed = Vec::new();
        for _ in 0..(60.0 / TICK) as usize {
            car.step(&h, Input::keys(true, false, false, false), TICK);
            if let Some(p) = run.tick(car.position) {
                passed.push(p);
            }
        }
        assert_eq!(passed.len(), 3, "{passed:?}");
        let times: Vec<f64> = (passed.iter())
            .map(|p| match *p {
                Passed::Gate(_, t) | Passed::Lap(_, t) | Passed::Finish(t) => t,
            })
            .collect();
        assert!(matches!(passed[0], Passed::Gate(0, _)) && matches!(passed[1], Passed::Gate(1, _)));
        assert!(matches!(passed[2], Passed::Finish(_)));
        // 400 m from rest in a GT-R takes about 12 s; each gate later than the last.
        assert!(times[0] < times[1] && times[1] < times[2], "{times:?}");
        assert!(times[2] > 10.0 && times[2] < 14.0, "{times:?}");
        // The clock stopped at the finish, though the car drove on.
        assert_eq!(run.time(), times[2]);
        assert_eq!(run.finished, Some(times[2]));
        assert!(
            run.line(passed[2])
                .ends_with(&format!("finished in {}", clock(times[2])))
        );
    }

    #[test]
    fn gates_count_only_in_turn() {
        let mut run = Run::new(sprint());
        // Going round the first gate (beside it) and through the second doesn't count.
        let path = [
            [40.0, 0.0, 90.0],
            [40.0, 0.0, 110.0],
            [0.0, 0.0, 190.0],
            [0.0, 0.0, 210.0],
        ];
        assert!(path.iter().all(|&p| run.tick(p).is_none()));
        assert_eq!(run.next, 0);
        // Back through the first (either way counts), then the second.
        assert_eq!(
            run.tick([0.0, 0.0, 99.0]),
            Some(Passed::Gate(0, 5.0 * f64::from(TICK)))
        );
        assert_eq!(run.tick([0.0, 0.0, 150.0]), None);
        assert_eq!(run.next, 1);
        assert_eq!(
            run.tick([0.0, 0.0, 201.0]),
            Some(Passed::Gate(1, 7.0 * f64::from(TICK)))
        );
    }

    /// Out from the grid through gates at 100 and 200 m up +z and back down to the
    /// line at 0 (the gates crossed either way), `laps` times round.
    fn circuit(laps: u32) -> Race {
        Race {
            name: "loop".into(),
            grid: Transform::IDENTITY,
            gates: vec![gate(100.0), gate(200.0), gate(0.0)],
            laps,
        }
    }

    #[test]
    fn a_circuit_finishes_after_its_laps() {
        let mut run = Run::new(circuit(3));
        let mut passed = Vec::new();
        run.tick([0.0, 0.0, 10.0]);
        for _ in 0..3 {
            for z in [150.0, 250.0, 150.0, -10.0, 10.0] {
                passed.extend(run.tick([0.0, 0.0, z]));
            }
        }
        let kinds: Vec<String> = passed
            .iter()
            .map(|p| match p {
                Passed::Gate(k, _) => format!("g{k}"),
                Passed::Lap(l, _) => format!("l{l}"),
                Passed::Finish(_) => "f".into(),
            })
            .collect();
        assert_eq!(kinds, ["g0", "g1", "l1", "g0", "g1", "l2", "g0", "g1", "f"]);
        assert_eq!(run.laps_done, 3);
        assert_eq!(run.lap(), 3);
        let Passed::Finish(t) = passed[8] else {
            unreachable!()
        };
        assert_eq!(run.finished, Some(t));
        assert_eq!(t, 15.0 * f64::from(TICK));
        // The lines say which lap, and nothing counts once finished.
        let lap1 = 5.0 * f64::from(TICK);
        assert_eq!(passed[2], Passed::Lap(1, lap1));
        assert_eq!(
            run.line(passed[2]),
            format!("  race: lap 1/3 at {}", clock(lap1))
        );
        assert!(run.tick([0.0, 0.0, 150.0]).is_none());

        // Partway: the second lap's first gate, said with its lap.
        let mut run = Run::new(circuit(2));
        for z in [10.0, 150.0, 250.0, 150.0, -10.0, 150.0] {
            run.tick([0.0, 0.0, z]);
        }
        assert_eq!((run.laps_done, run.lap(), run.next), (1, 2, 1));
        assert_eq!(
            run.line(Passed::Gate(0, 1.0)),
            "  race: gate 1/3, lap 2/2 at 0:01.00"
        );
        // A one-lap race ends at its last gate.
        let mut run = Run::new(circuit(1));
        for z in [10.0, 150.0, 250.0, 150.0] {
            run.tick([0.0, 0.0, z]);
        }
        assert!(matches!(
            run.tick([0.0, 0.0, -10.0]),
            Some(Passed::Finish(_))
        ));
    }

    #[test]
    fn nothing_moves_or_times_before_go() {
        // Heat's 4.5 s: full throttle held from the first tick, through a gate set
        // on the grid's line.
        let (h, mut car) = (gtr(), Car::new([0.0; 3], 0.0));
        let mut race = sprint();
        race.gates.insert(0, gate(0.5));
        let mut run = Run::new(race).with_countdown(4.5);
        let go = (4.5 / f64::from(TICK)).round() as u64;
        let mut counts = Vec::new();
        while run.ticks < go {
            let held = run.held(Input::keys(true, false, true, false));
            assert_eq!((held.throttle, held.brake, held.steer), (0.0, 0.0, -1.0));
            car.step(&h, held, TICK);
            assert_eq!(run.tick(car.position), None);
            assert_eq!(run.time(), 0.0);
            counts.push(run.count());
        }
        // Still on the grid, the clock at 0, the 3-2-1 shown a second each.
        assert!(
            car.position.iter().all(|c| c.abs() < 0.01),
            "{:?}",
            car.position
        );
        assert_eq!(run.next, 0);
        let shown = |s: &str| counts.iter().filter(|c| **c == Some(s)).count() as f64;
        let per = STEP / f64::from(TICK);
        assert_eq!(counts[0], None);
        assert_eq!(Run::new(sprint()).to_count(), 0.0);
        assert!((Run::new(sprint()).with_countdown(4.5).to_count() - 1.5).abs() < 1e-6);
        assert_eq!(run.to_count(), 0.0);
        for s in ["3", "2", "1"] {
            assert!((shown(s) - per).abs() <= 1.0, "{s}: {}", shown(s));
        }
        // GO: it drives, the clock runs from 0 and the gate counts.
        assert!(run.started());
        assert_eq!(run.count(), Some("GO"));
        let mut passed = None;
        for _ in 0..(10.0 / TICK) as usize {
            car.step(&h, run.held(Input::keys(true, false, false, false)), TICK);
            passed = passed.or(run.tick(car.position));
        }
        let Some(Passed::Gate(0, t)) = passed else {
            panic!("{passed:?}")
        };
        assert!(t > 0.0 && t < 1.0, "{t}");
        assert_eq!(run.count(), None);
        assert!((run.time() - 10.0).abs() < 0.01, "{}", run.time());
        // No countdown, no count; a bad one is none.
        assert_eq!(Run::new(sprint()).count(), None);
        assert_eq!(Run::new(sprint()).with_countdown(f64::NAN).countdown, 0.0);
    }

    #[test]
    fn the_clock_reads_minutes_seconds_and_hundredths() {
        assert_eq!(clock(0.0), "0:00.00");
        assert_eq!(clock(61.239), "1:01.24");
        assert_eq!(clock(599.996), "10:00.00");
        assert_eq!(clock(-1.0), "0:00.00");
    }
}
