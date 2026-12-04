//! `view --drive --race`: a race driven against the clock. The car starts on the race's
//! grid; each gate counts once it is driven through in turn, and the clock stops at the
//! last, the finish ([`frostbite::race`] reads the route).

use frostbite::race::Race;

use crate::drive::TICK;

/// What a tick of driving did to the race.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Passed {
    /// The gate of this index, not the finish, at this many seconds.
    Gate(usize, f64),
    /// The finish, at this many seconds.
    Finish(f64),
}

/// One run of a race: the gate to drive through next and the clock, which runs from
/// the first tick.
#[derive(Debug, Clone)]
pub struct Run {
    pub race: Race,
    pub next: usize,
    pub ticks: u64,
    pub finished: Option<f64>,
    /// Where the car was at the last tick.
    last: Option<[f32; 3]>,
}

impl Run {
    pub fn new(race: Race) -> Self {
        Self {
            race,
            next: 0,
            ticks: 0,
            finished: None,
            last: None,
        }
    }

    /// Seconds on the clock.
    pub fn time(&self) -> f64 {
        self.finished.unwrap_or(self.ticks as f64 * f64::from(TICK))
    }

    /// One [`TICK`] with the car at `at`: the clock runs, and the next gate counts if
    /// the car went through it since the last tick. Nothing changes once finished.
    pub fn tick(&mut self, at: [f32; 3]) -> Option<Passed> {
        if self.finished.is_some() {
            return None;
        }
        self.ticks += 1;
        let from = self.last.replace(at)?;
        let gate = self.race.gates.get(self.next)?;
        if !gate.crossed(from, at) {
            return None;
        }
        self.next += 1;
        let t = self.time();
        if self.next == self.race.gates.len() {
            self.finished = Some(t);
            Some(Passed::Finish(t))
        } else {
            Some(Passed::Gate(self.next - 1, t))
        }
    }

    /// The line printed for `passed`.
    pub fn line(&self, passed: Passed) -> String {
        let n = self.race.gates.len();
        match passed {
            Passed::Gate(k, t) => format!("  race: gate {}/{n} at {}", k + 1, clock(t)),
            Passed::Finish(t) => format!("  race: {} finished in {}", self.race.name, clock(t)),
        }
    }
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
                Passed::Gate(_, t) | Passed::Finish(t) => t,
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

    #[test]
    fn the_clock_reads_minutes_seconds_and_hundredths() {
        assert_eq!(clock(0.0), "0:00.00");
        assert_eq!(clock(61.239), "1:01.24");
        assert_eq!(clock(599.996), "10:00.00");
        assert_eq!(clock(-1.0), "0:00.00");
    }
}
