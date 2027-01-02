//! `view --drive --race`: a race driven against the clock. The car starts on the race's
//! grid; each gate counts once it is driven through in turn, the last ends a lap, and
//! the clock stops when the last lap ends, at the finish ([`frostbite::race`] reads the
//! route, the laps and the countdown). It starts on Heat's countdown: the car held on
//! the grid while 3, 2, 1 show, the clock from GO. Rivals start on the grid's other
//! slots and drive the race's path through the gates ([`Follower`]); the player's place among them
//! ([`place`]) shows on the HUD and is what a finish pays.

use frostbite::race::Race;
use frostbite::vehicle::Handling;

use crate::drive::{Car, Driving, G, Input, STOPPED, TICK};
use crate::pursuit::{distance, toward};
use frostbite::pacing::Paced;

/// The share of its tyres' peak grip a rival plans on, sideways through a bend and
/// braking for one, before Heat's pacing scales its bends
/// ([`frostbite::pacing::Paced::grip`]): the car's own tyres, as Heat's racers drive
/// their own cars' physics (decided by Claude: what Heat's AI counts
/// on isn't in its data; the tyres' peak isn't held through a bend by pure pursuit,
/// which steers late and loads one side).
pub const GRIP_SHARE: f32 = 0.7;
/// The least a rival plans on cornering or braking at, m/s², whatever its tyres read.
pub const LEAST_PLANNED: f32 = 4.0;
/// How far ahead along its path a rival aims: at least [`LOOK_MIN`] metres, else as
/// far as it goes in [`LOOK_TIME`] seconds.
pub const LOOK_MIN: f32 = 8.0;
pub const LOOK_TIME: f32 = 0.6;
/// How many path points ahead a rival looks for where it is now.
pub const SEARCH: usize = 40;
/// Seconds pressing on at a crawl before a rival counts as stuck, and seconds it
/// then backs away for, steering the other way, at most [`BACK_SPEED`] m/s.
pub const STUCK_TIME: f32 = 1.5;
pub const BACK_TIME: f32 = 1.5;
pub const BACK_SPEED: f32 = 4.0;
/// Below this speed, m/s, a rival pressing on is getting nowhere.
pub const CRAWL: f32 = 1.0;
/// Seconds of racing without reaching a new path point before a rival is put back
/// on its path, [`RECOVER_AHEAD`] points on from the last it reached, facing along
/// it (decided by Claude: Heat's AI recovery isn't read; backing
/// away alone can leave a car wedged between props for good).
pub const RECOVER_TIME: f32 = 10.0;
pub const RECOVER_AHEAD: usize = 2;
/// How many path points past its next gate a car may be before the gate counts as
/// missed (it fell off a bridge, say) and it is put back before it: about 50 m.
pub const MISSED: usize = 10;

/// A rival: its car, driven along the race's path ([`Follower`], unstuck by
/// [`Unstick`]), and its own run of the race.
pub struct Rival {
    pub d: Driving,
    pub run: Run,
    pub follow: Follower,
    pub unstick: Unstick,
    pub recover: Recover,
    /// Whether it rides its path's own height, no ground there ([`Rival::ride`]).
    pub riding: bool,
}

/// How far from the player a rival may ride its path over ground that isn't its road's, in
/// metres: the zones round the player are in by then, their roads whole.
const RIDE_FROM: f32 = 300.0;
/// How far under its path the ground may be and still be its road's, in metres.
const PATH_OVER: f32 = 3.0;

impl Rival {
    /// The car `d` at the start of its `run`.
    pub fn new(d: Driving, run: Run) -> Self {
        Self {
            d,
            follow: Follower::new(&run.race),
            run,
            unstick: Unstick::default(),
            recover: Recover::default(),
            riding: false,
        }
    }

    /// Holds it at its path's height where the zones streamed in round the player at
    /// `player` have no ground for it, and sets it down on its road once they do. At the
    /// edge of those zones there may be ground with no road yet, under a bridge say: there,
    /// [`RIDE_FROM`] from the player, it rides on.
    pub fn ride(&mut self, player: [f32; 3]) {
        let at = self.d.car.position;
        let [x, _, z] = at;
        let Some(path) = self.follow.height(at, self.run.race.laps > 1) else {
            return;
        };
        let surface = &self.d.surface;
        let road = || surface.height(x, z, path + PATH_OVER);
        let off = !surface.covers(x, z)
            || (distance(at, player) > RIDE_FROM && road().is_none_or(|y| y < path - PATH_OVER));
        if off {
            self.d.car.position[1] = path;
            self.d.car.climb = 0.0;
        } else if self.riding {
            self.d.car.position = crate::drive::grounded(surface, [x, path + PATH_OVER, z]);
        }
        self.riding = off;
    }

    /// What it holds this tick.
    pub fn input(&mut self) -> Input {
        let raw = self.follow.input(&self.d.car, &self.d.handling, &self.run);
        self.unstick.input(&self.d.car, raw)
    }

    /// Puts the car back on its path when [`Recover`] says it is stuck; where, if so.
    pub fn recovered(&mut self) -> Option<Put> {
        let from = self.d.car.position;
        let (along, idle) = (self.follow.along, self.recover.idle + TICK);
        let (at, heading) = self.recover.tick(&mut self.follow, &self.run)?;
        self.d.put(at, heading);
        self.run.moved();
        self.unstick = Unstick::default();
        let stuck = idle >= RECOVER_TIME;
        Some(Put {
            at,
            from,
            along,
            gate: self.run.next,
            stuck,
        })
    }
}

/// A rival put back on its path ([`Rival::recovered`]): where to, where from, the path
/// point it had reached there, the gate it was to go through next, and whether it was
/// stuck ([`RECOVER_TIME`] without a new point) rather than past that gate unpassed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Put {
    pub at: [f32; 3],
    pub from: [f32; 3],
    pub along: usize,
    pub gate: usize,
    pub stuck: bool,
}

impl std::fmt::Display for Put {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let [x, y, z] = self.at;
        let [fx, fy, fz] = self.from;
        let why = if self.stuck {
            "stuck"
        } else {
            "past it unpassed"
        };
        write!(
            f,
            "put back on its path at [{x:.1}, {y:.1}, {z:.1}] from [{fx:.1}, {fy:.1}, {fz:.1}] \
             (point {}, gate {} next: {why})",
            self.along,
            self.gate + 1
        )
    }
}

/// Heat's pacing of the rivals: how far each is behind the player along the race's
/// path sets its pace ([`frostbite::pacing::Pacing::paced`]).
pub struct Pacer {
    pub pacing: frostbite::pacing::Pacing,
    /// The player's progress along the same path.
    pub player: Follower,
}

impl Pacer {
    pub fn new(pacing: frostbite::pacing::Pacing, race: &Race) -> Self {
        Self {
            pacing,
            player: Follower::new(race),
        }
    }

    /// Paces each of `rivals` by the player, at `at`, this tick.
    pub fn tick(&mut self, at: [f32; 3], circuit: bool, rivals: &mut [Rival]) {
        self.player.advance(at, circuit);
        let player = self.player.travelled();
        for r in rivals {
            if r.run.finished.is_some() {
                continue;
            }
            r.follow.paced = self.pacing.paced(player - r.follow.travelled());
        }
    }
}

/// Watches a car's progress along its path: after [`RECOVER_TIME`] racing without
/// reaching a new point, or once [`MISSED`] points past a gate it didn't go through,
/// where to put it back and its heading.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Recover {
    along: usize,
    idle: f32,
}

impl Recover {
    pub fn tick(&mut self, f: &mut Follower, run: &Run) -> Option<([f32; 3], f32)> {
        let n = f.path.len();
        if !run.started() || run.finished.is_some() || n < 2 {
            self.along = f.along;
            self.idle = 0.0;
            return None;
        }
        if f.along == self.along {
            self.idle += TICK;
        } else {
            self.along = f.along;
            self.idle = 0.0;
        }
        let circuit = run.race.laps > 1;
        let gate = f.gate(run);
        let come = f.rounds as usize * n + f.along;
        let missed = gate.is_some_and(|g| come > g + MISSED);
        if !missed && self.idle < RECOVER_TIME {
            return None;
        }
        // Never past the gate it has yet to go through, but a point before it.
        let before = gate.map_or(usize::MAX, |g| g.saturating_sub(1));
        let to = (come + RECOVER_AHEAD).min(before);
        let to = if circuit { to } else { to.min(n - 2) };
        (f.rounds, f.along) = ((to / n) as u32, to % n);
        self.along = f.along;
        self.idle = 0.0;
        let (a, b) = (f.path[f.along], f.path[f.ahead(f.along, 1, circuit)]);
        let heading = (b[0] - a[0]).atan2(b[2] - a[2]).to_degrees();
        Some((a, heading))
    }
}

/// Backing away from what a car is stuck on: pressing on at a crawl for
/// [`STUCK_TIME`], it reverses for [`BACK_TIME`] with the steering turned round.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Unstick {
    pressing: f32,
    backing: f32,
}

impl Unstick {
    /// `raw` (what the car would hold), or backing away when it is stuck.
    pub fn input(&mut self, car: &Car, raw: Input) -> Input {
        if self.backing > 0.0 {
            self.backing -= TICK;
            // From a stop the brake reverses it, up to BACK_SPEED.
            return Input {
                throttle: 0.0,
                brake: if car.speed > -BACK_SPEED { 1.0 } else { 0.0 },
                steer: -raw.steer.signum(),
                nitrous: false,
            };
        }
        if raw.throttle > 0.5 && car.speed.abs() < CRAWL {
            self.pressing += TICK;
        } else {
            self.pressing = 0.0;
        }
        if self.pressing >= STUCK_TIME {
            self.pressing = 0.0;
            self.backing = BACK_TIME;
        }
        raw
    }
}

/// A car driven along a race's path: the event's ([`Race::path`]), else the line from
/// the grid through the gates. It keeps the point it has reached.
#[derive(Debug, Clone, PartialEq)]
pub struct Follower {
    pub path: std::sync::Arc<[[f32; 3]]>,
    /// The path point before each gate, counted on past the path's end where a
    /// circuit's line comes after it; none for a gate the path doesn't cross.
    gates: std::sync::Arc<[Option<usize>]>,
    /// The path point it is nearest, as far as it has come.
    pub along: usize,
    /// How many times it has come round the path again (a circuit's laps).
    pub rounds: u32,
    /// What Heat's pacing makes of it this tick ([`Paced::FULL`] unpaced).
    pub paced: Paced,
}

impl Follower {
    pub fn new(race: &Race) -> Self {
        let path = if race.path.len() >= 2 {
            race.path.clone()
        } else {
            let line: Vec<[f32; 3]> = std::iter::once(race.grid.trans)
                .chain(race.gates.iter().map(|g| g.at.trans))
                .collect();
            frostbite::race::resample(&line, frostbite::race::PATH_STEP)
        };
        // A few races start their grid along the path from its first point (up to
        // 209 m): from the nearest point to the start in its first half.
        let start = race.start().trans;
        let along = (0..path.len().div_ceil(2))
            .min_by(|&a, &b| distance(start, path[a]).total_cmp(&distance(start, path[b])))
            .unwrap_or(0);
        Self {
            gates: gates_along(&path, race).into(),
            path: path.into(),
            along,
            rounds: 0,
            paced: Paced::FULL,
        }
    }

    /// The path point before `run`'s next gate, counted from the first lap's start.
    fn gate(&self, run: &Run) -> Option<usize> {
        let at = (*self.gates.get(run.next)?)?;
        Some(run.laps_done as usize * self.path.len() + at)
    }

    /// The point `k` past `from`: round from the start again on a `circuit`,
    /// else the last.
    fn ahead(&self, from: usize, k: usize, circuit: bool) -> usize {
        let n = self.path.len();
        if circuit {
            (from + k) % n
        } else {
            (from + k).min(n - 1)
        }
    }

    /// Moves on to the nearest point within [`SEARCH`] ahead of `at`; near the path's
    /// end with `circuit`, to one as near its start if nearer (the path runs a
    /// lap and on, so the next lap picks it up there).
    pub fn advance(&mut self, at: [f32; 3], circuit: bool) {
        let n = self.path.len();
        let d = |j: usize| distance(at, self.path[j]);
        let from = self.along.min(n - 1);
        let mut best = from;
        for j in from..(from + SEARCH).min(n) {
            if d(j) < d(best) {
                best = j;
            }
        }
        if circuit && best + SEARCH >= n {
            for j in 0..SEARCH.min(n) {
                if d(j) < d(best) {
                    best = j;
                }
            }
        }
        if best + SEARCH < from {
            self.rounds += 1;
        }
        self.along = best;
    }

    /// The path's height beside `at`, between the points about the one it has reached;
    /// none with no path.
    pub fn height(&self, at: [f32; 3], circuit: bool) -> Option<f32> {
        let a = *self.path.get(self.along)?;
        let b = self.path[self.ahead(self.along, 1, circuit)];
        let (dx, dz) = (b[0] - a[0], b[2] - a[2]);
        let t = ((at[0] - a[0]) * dx + (at[2] - a[2]) * dz) / (dx * dx + dz * dz);
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        Some(a[1] + t * (b[1] - a[1]))
    }

    /// How far along the path `at` is, in metres, laps and all: [`Follower::travelled`]
    /// and on along the road there.
    pub fn progress(&self, at: [f32; 3], circuit: bool) -> f32 {
        let Some(a) = self.path.get(self.along) else {
            return 0.0;
        };
        let b = self.path[self.ahead(self.along, 1, circuit)];
        let (dx, dz) = (b[0] - a[0], b[2] - a[2]);
        let on = ((at[0] - a[0]) * dx + (at[2] - a[2]) * dz) / dx.hypot(dz);
        self.travelled() + if on.is_finite() { on } else { 0.0 }
    }

    /// How far along the path it has come, metres (laps and all).
    pub fn travelled(&self) -> f32 {
        (self.rounds as usize * self.path.len() + self.along) as f32 * frostbite::race::PATH_STEP
    }

    /// The speed it can take the path at, from where it is: no faster than it can
    /// brake (at [`stopping`]) to each bend ahead's speed (by [`cornering`] on its
    /// radius) by that bend, looking as far as it would need to stop from its top
    /// speed; then scaled by its pacing.
    fn speed(&self, h: &Handling, circuit: bool) -> f32 {
        let step = frostbite::race::PATH_STEP;
        let grip = cornering(h) * self.paced.grip;
        let braking = stopping(h) * self.paced.grip;
        let reach = h.top_speed * h.top_speed / (2.0 * braking) + 30.0;
        let points = (reach / step).ceil() as usize;
        let mut wanted = h.top_speed;
        for k in 1..points {
            let j = self.ahead(self.along, k, circuit);
            let (a, b) = (self.ahead(j, 0, circuit), self.ahead(j, 2, circuit));
            let before = if circuit || j >= 2 {
                (j + self.path.len() - 2) % self.path.len()
            } else {
                0
            };
            let r = radius(self.path[before], self.path[a], self.path[b]);
            let bend = (grip * r).sqrt();
            let s = k as f32 * step;
            wanted = wanted.min((bend * bend + 2.0 * braking * s).sqrt());
            if j == self.path.len() - 1 && !circuit {
                break;
            }
        }
        wanted * self.paced.speed
    }

    /// What the car holds this tick on `run`: toward the point [`LOOK_MIN`] or
    /// [`LOOK_TIME`] ahead along the path, at [`Follower::speed`]. Once finished, it
    /// pulls up; before GO, [`Run::held`] holds it.
    pub fn input(&mut self, car: &Car, h: &Handling, run: &Run) -> Input {
        if run.finished.is_some() || self.path.is_empty() {
            let v = car.speed;
            return Input {
                brake: if v >= STOPPED { 1.0 } else { 0.0 },
                throttle: if v <= -STOPPED { 1.0 } else { 0.0 },
                steer: 0.0,
                nitrous: false,
            };
        }
        // A circuit's path goes round again: its end may come before the line (the
        // line from the grid through the gates ends on it) or after (the event's runs
        // on to the first gate), so even the last lap may pass it.
        let circuit = run.race.laps > 1;
        self.advance(car.position, circuit);
        let look = LOOK_MIN.max(car.speed * LOOK_TIME);
        let k = (look / frostbite::race::PATH_STEP).ceil() as usize;
        let aim = self.path[self.ahead(self.along, k, circuit)];
        run.held(toward(car, h, aim, self.speed(h, circuit)))
    }
}

/// Where `path` first crosses each of `race`'s gates after the one before, as a [`Run`]
/// counts them ([`Follower::gates`]).
fn gates_along(path: &[[f32; 3]], race: &Race) -> Vec<Option<usize>> {
    let n = path.len();
    // A circuit's last lap ends at most one round past the path's end.
    let steps = if race.laps > 1 {
        2 * n
    } else {
        n.saturating_sub(1)
    };
    let mut from = 0;
    (race.gates.iter())
        .map(|g| {
            let at = (from..steps).find(|&k| g.crossed(path[k % n], path[(k + 1) % n]))?;
            from = at;
            Some(at)
        })
        .collect()
}

/// The sideways acceleration a car plans on through a bend, m/s²: [`GRIP_SHARE`] of
/// its weaker axle's peak lateral grip.
pub fn cornering(h: &Handling) -> f32 {
    let [front, rear] = h.powertrain.tyres;
    planned(GRIP_SHARE * front.lateral.peak.min(rear.lateral.peak) * G)
}

/// The deceleration a car plans on braking for a bend, m/s²: [`GRIP_SHARE`] of its
/// tyres' peak braking grip.
pub fn stopping(h: &Handling) -> f32 {
    planned(GRIP_SHARE * h.powertrain.braking * G)
}

/// `a`, or [`LEAST_PLANNED`] for a car whose tyres give no grip to plan on.
fn planned(a: f32) -> f32 {
    if a.is_finite() {
        a.max(LEAST_PLANNED)
    } else {
        LEAST_PLANNED
    }
}

/// The radius of the circle through `a`, `b` and `c` in x and z, metres (infinite on a
/// line).
fn radius(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> f32 {
    let (ab, bc, ca) = (distance(a, b), distance(b, c), distance(c, a));
    let cross = (b[0] - a[0]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[0] - a[0]);
    let r = ab * bc * ca / (2.0 * cross.abs());
    if r.is_nan() { f32::INFINITY } else { r }
}

/// How far along the race a car is: finished, at what time, else the gates it has
/// passed (laps and all) and how far it is from the next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Standing {
    pub finished: Option<f64>,
    pub passed: usize,
    pub to_next: f32,
}

impl Standing {
    /// `run`'s standing with its car at `at`.
    pub fn of(run: &Run, at: [f32; 3]) -> Self {
        let gates = &run.race.gates;
        Self {
            finished: run.finished,
            passed: run.laps_done as usize * gates.len() + run.next,
            to_next: gates
                .get(run.next)
                .map_or(0.0, |g| distance(at, g.at.trans)),
        }
    }

    /// Whether it is ahead of `other`: finished sooner, or not finished and further
    /// on (more gates passed, else nearer the next).
    pub fn ahead_of(&self, other: &Standing) -> bool {
        match (self.finished, other.finished) {
            (Some(a), Some(b)) => a < b,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => {
                self.passed > other.passed
                    || (self.passed == other.passed && self.to_next < other.to_next)
            }
        }
    }
}

/// The place, from 1, of `me` among `others`.
pub fn place(me: &Standing, others: &[Standing]) -> usize {
    1 + others.iter().filter(|o| o.ahead_of(me)).count()
}

/// `1ST`, `2ND`, `3RD`, `4TH`... as Heat's HUD says a place.
pub fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "TH",
        (1, _) => "ST",
        (2, _) => "ND",
        (3, _) => "RD",
        _ => "TH",
    };
    format!("{n}{suffix}")
}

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
    /// Its score, if it is a drift trial.
    pub trial: Option<crate::trial::Trial>,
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
            trial: None,
            last: None,
        }
    }

    /// The same race and countdown, not begun.
    pub fn again(&self) -> Self {
        Self {
            trial: self.trial.as_ref().map(|t| t.again(&self.race)),
            ..Self::new(self.race.clone()).with_countdown(self.countdown)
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

    /// Seconds into the countdown's screen: 0 as its `3` comes, three [`STEP`]s before
    /// GO, whose own is its last; none before it or after.
    pub fn count(&self) -> Option<f32> {
        if self.countdown <= 0.0 {
            return None;
        }
        // In whole ticks, so the steps fall on ticks exactly.
        let step = step_ticks();
        let into = (self.ticks + 3 * step).checked_sub(self.go())?;
        (into < 4 * step).then(|| (into as f64 * f64::from(TICK)) as f32)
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
                nitrous: false,
                ..input
            }
        }
    }

    /// The lap driven, from 1, at most the race's laps.
    pub fn lap(&self) -> u32 {
        (self.laps_done + 1).min(self.race.laps.max(1))
    }

    /// How much of the race is behind a car at `at`, 0 to 1: of the way from the grid
    /// straight from gate to gate, every lap's.
    pub fn progress(&self, at: [f32; 3]) -> f32 {
        let gates: Vec<_> = self.race.gates.iter().map(|g| g.at.trans).collect();
        let Some(&last) = gates.last() else {
            return 0.0;
        };
        if self.finished.is_some() {
            return 1.0;
        }
        let leg = |lap: u32, k: usize| {
            let from = match k {
                0 if lap == 0 => self.race.grid.trans,
                0 => last,
                k => gates[k - 1],
            };
            distance(from, gates[k])
        };
        let until = |lap: u32, k: usize| (0..k).map(|k| leg(lap, k)).sum::<f32>();
        let (first, other) = (until(0, gates.len()), until(1, gates.len()));
        let laps = |n: u32| match n {
            0 => 0.0,
            n => first + (n - 1) as f32 * other,
        };
        let mut done = laps(self.laps_done) + until(self.laps_done, self.next);
        if let Some(&next) = gates.get(self.next) {
            done += (leg(self.laps_done, self.next) - distance(at, next)).max(0.0);
        }
        let all = laps(self.race.laps.max(1));
        if all > 0.0 {
            (done / all).min(1.0)
        } else {
            0.0
        }
    }

    /// The car was put somewhere else: the way there goes through no gate.
    pub fn moved(&mut self) {
        self.last = None;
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

    /// The line printed for a rival's `passed`: only its finish, with its place.
    pub fn rival_line(&self, name: &str, passed: Passed, place: usize) -> Option<String> {
        match passed {
            Passed::Finish(t) => Some(format!(
                "  race: {name} finished {} in {}",
                ordinal(place).to_lowercase(),
                clock(t)
            )),
            _ => None,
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
pub(crate) mod tests {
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
            nitrous: None,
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
            half_width: frostbite::race::HALF_WIDTH,
        }
    }

    /// A straight sprint up +z: gates at 100, 200 and 400 m.
    pub(crate) fn sprint() -> Race {
        Race {
            name: "test".into(),
            grid: Transform::IDENTITY,
            gates: vec![gate(100.0), gate(200.0), gate(400.0)],
            laps: 1,
            slots: Vec::new(),
            player: 0,
            racers: 1,
            path: Vec::new(),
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
    pub(crate) fn circuit(laps: u32) -> Race {
        Race {
            name: "loop".into(),
            grid: Transform::IDENTITY,
            gates: vec![gate(100.0), gate(200.0), gate(0.0)],
            laps,
            slots: Vec::new(),
            player: 0,
            racers: 1,
            path: Vec::new(),
        }
    }

    #[test]
    fn progress_is_the_way_driven_of_every_laps() {
        let mut run = Run::new(sprint());
        let at = |run: &Run, z: f32| (run.progress([0.0, 0.0, z]) * 1000.0).round();
        assert_eq!([at(&run, 0.0), at(&run, 50.0)], [0.0, 125.0]);
        // Driven away from the next gate, what is behind it stays.
        run.next = 2;
        assert_eq!([at(&run, 300.0), at(&run, 0.0)], [750.0, 500.0]);
        run.finished = Some(9.0);
        assert_eq!(at(&run, 0.0), 1000.0);
        // Two laps of 400 m.
        let mut run = Run::new(circuit(2));
        run.next = 1;
        assert_eq!(at(&run, 150.0), 188.0);
        (run.laps_done, run.next) = (1, 0);
        assert_eq!(at(&run, 50.0), 563.0);
        run.race.gates.clear();
        assert_eq!(at(&run, 50.0), 0.0);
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
        let shown = |step: u8| {
            let on = |c: &&Option<f32>| c.is_some_and(|c| c as u8 == step);
            counts.iter().filter(on).count() as f64
        };
        let per = STEP / f64::from(TICK);
        assert_eq!(counts[0], None);
        assert_eq!(Run::new(sprint()).to_count(), 0.0);
        assert!((Run::new(sprint()).with_countdown(4.5).to_count() - 1.5).abs() < 1e-6);
        assert_eq!(run.to_count(), 0.0);
        for step in 0..3 {
            assert!((shown(step) - per).abs() <= 1.0, "{step}: {}", shown(step));
        }
        assert_eq!(counts.iter().flatten().next(), Some(&0.0));
        // GO: it drives, the clock runs from 0 and the gate counts.
        assert!(run.started());
        assert!((run.count().unwrap() - 3.0).abs() < 1e-4);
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

    /// A gate at (x, z) driven through along `dir` (x, z), a unit vector.
    fn gate_at(x: f32, z: f32, dir: [f32; 2]) -> Gate {
        Gate {
            at: Transform {
                right: [dir[0], 0.0, dir[1]],
                up: [0.0, 1.0, 0.0],
                forward: [dir[1], 0.0, -dir[0]],
                trans: [x, 0.0, z],
            },
            half_width: frostbite::race::HALF_WIDTH,
        }
    }

    /// Runs `car` driven by a [`Follower`] on `run` for `seconds`; the passes, in
    /// order.
    fn rival_run(h: &Handling, car: &mut Car, run: &mut Run, seconds: f32) -> Vec<Passed> {
        let mut passed = Vec::new();
        let mut follow = Follower::new(&run.race);
        for _ in 0..(seconds / TICK) as usize {
            let input = follow.input(car, h, run);
            car.step(h, input, TICK);
            passed.extend(run.tick(car.position));
        }
        passed
    }

    #[test]
    fn a_rival_drives_the_gates_in_turn_round_a_corner_and_finishes_placed() {
        // 300 m up +z, a right-angle turn to +x for 300 m, then 150 m on: the rival must
        // brake for the corner gate to make the next.
        let race = Race {
            name: "corner".into(),
            grid: Transform::IDENTITY,
            gates: vec![
                gate_at(0.0, 150.0, [0.0, 1.0]),
                gate_at(0.0, 300.0, [0.0, 1.0]),
                gate_at(100.0, 330.0, [1.0, 0.0]),
                gate_at(300.0, 330.0, [1.0, 0.0]),
                gate_at(450.0, 330.0, [1.0, 0.0]),
            ],
            laps: 1,
            slots: Vec::new(),
            player: 0,
            racers: 2,
            path: Vec::new(),
        };
        let h = gtr();
        let mut car = Car::new([0.0; 3], 0.0);
        let mut run = Run::new(race.clone()).with_countdown(4.5);
        let passed = rival_run(&h, &mut car, &mut run, 60.0);
        let kinds: Vec<String> = (passed.iter())
            .map(|p| match p {
                Passed::Gate(k, _) => format!("g{k}"),
                Passed::Lap(l, _) => format!("l{l}"),
                Passed::Finish(_) => "f".into(),
            })
            .collect();
        assert_eq!(kinds, ["g0", "g1", "g2", "g3", "f"], "{passed:?}");
        let t = run.finished.unwrap();
        // About 780 m with a corner in it: slower than flat out, not a crawl.
        assert!(t > 20.0 && t < 45.0, "{t}");
        // Held through the countdown like the player: nothing passed before GO.
        let Passed::Gate(0, first) = passed[0] else {
            unreachable!()
        };
        assert!(first > 0.0 && first < t);
        // Finished, it pulls up and stays.
        assert!(car.speed.abs() < 1.0, "{}", car.speed);
        // Its standing is ahead of a player still on the road, who is placed second.
        let rival = Standing::of(&run, car.position);
        let mut me = Run::new(race);
        me.next = 3;
        let mine = Standing::of(&me, [200.0, 0.0, 330.0]);
        assert_eq!(place(&mine, &[rival]), 2);
        assert_eq!(place(&rival, &[mine]), 1);
        assert_eq!(
            run.rival_line("car_x", Passed::Finish(t), 1).unwrap(),
            format!("  race: car_x finished 1st in {}", clock(t))
        );
        assert_eq!(run.rival_line("car_x", Passed::Gate(0, 1.0), 1), None);
    }

    #[test]
    fn a_rival_runs_a_circuits_laps() {
        // The loop of gates at 100 m, 200 m and back down to the line at 0: round it
        // each lap, three laps (its gates are crossed either way).
        let h = gtr();
        let race = Race {
            gates: vec![
                gate_at(0.0, 100.0, [0.0, 1.0]),
                gate_at(60.0, 200.0, [1.0, 0.0]),
                gate_at(120.0, 100.0, [0.0, -1.0]),
                gate_at(60.0, 0.0, [-1.0, 0.0]),
            ],
            ..circuit(3)
        };
        let mut car = Car::new([0.0, 0.0, 0.0], 0.0);
        let mut run = Run::new(race);
        let passed = rival_run(&h, &mut car, &mut run, 180.0);
        let laps = passed
            .iter()
            .filter(|p| matches!(p, Passed::Lap(..)))
            .count();
        assert_eq!(laps, 2, "{passed:?}");
        assert!(
            matches!(passed.last(), Some(Passed::Finish(_))),
            "{passed:?}"
        );
        assert_eq!(passed.len(), 12);
    }

    /// A circuit whose path is a circle of `r` metres, points 5 m apart.
    fn ring(r: f32) -> Race {
        let n = (std::f32::consts::TAU * r / frostbite::race::PATH_STEP).round() as usize;
        let path = (0..n)
            .map(|i| {
                let a = std::f32::consts::TAU * i as f32 / n as f32;
                [r * a.sin(), 0.0, r - r * a.cos()]
            })
            .collect();
        Race { path, ..circuit(3) }
    }

    #[test]
    fn a_rival_takes_a_bend_at_its_tyres_grip_scaled_by_its_pace() {
        let h = gtr();
        // The GT-R's weaker axle peaks at 2.15 g across: it plans on GRIP_SHARE of it.
        assert!(
            (cornering(&h) - 0.7 * 2.15 * G).abs() < 1e-4,
            "{}",
            cornering(&h)
        );
        assert!(
            (stopping(&h) - 0.7 * 1.8 * G).abs() < 1e-4,
            "{}",
            stopping(&h)
        );
        // Round a 50 m circle all out: the speed that grip holds on it, braking to it
        // over the first point ahead, 5 m: about 29 m/s.
        let step = frostbite::race::PATH_STEP;
        let mut f = Follower::new(&ring(50.0));
        let all_out = f.speed(&h, true);
        let expected = (cornering(&h) * 50.0 + 2.0 * stopping(&h) * step).sqrt();
        assert!(
            (all_out - expected).abs() / expected < 0.03,
            "{all_out} vs {expected}"
        );
        // Held back by Heat's medium pacing well ahead of the player: 80% of its grip
        // on the bend, then 0.8 × 0.98 of that speed.
        f.paced = Paced {
            speed: 0.8 * 0.98,
            grip: 0.8,
        };
        let held = f.speed(&h, true);
        let expected = (0.8 * (cornering(&h) * 50.0 + 2.0 * stopping(&h) * step)).sqrt() * 0.784;
        assert!(
            (held - expected).abs() / expected < 0.03,
            "{held} vs {expected}"
        );
        // A car whose tyres read no grip still plans on some.
        let mut bare = gtr();
        bare.powertrain.tyres = Default::default();
        assert_eq!(cornering(&bare), LEAST_PLANNED);
    }

    #[test]
    fn a_rival_counts_the_metres_it_has_come_round_a_circuit() {
        let race = ring(50.0);
        let n = race.path.len();
        let mut f = Follower::new(&race);
        // Round the circle twice and a quarter, a point at a time.
        for i in 1..=(2 * n + n / 4) {
            f.advance(race.path[i % n], true);
        }
        assert_eq!(f.rounds, 2);
        assert_eq!(f.along, n / 4);
        let metres = (2 * n + n / 4) as f32 * frostbite::race::PATH_STEP;
        assert_eq!(f.travelled(), metres);
    }

    #[test]
    fn a_rival_rides_its_path_where_no_ground_is_in_and_comes_down_on_its_road() {
        use crate::drive::Surface;
        use crate::drive::tests::{quads, still};
        use nfsh_render::scene::Shading;
        use std::sync::Arc;
        let flat = |y: f32| {
            let e = 100.0;
            let q = [[-e, y, -e], [e, y, -e], [e, y, e], [-e, y, e]];
            Arc::new(Surface::new(
                &quads(&[(q, Shading::Ground)]),
                [0.0; 2],
                90.0,
            ))
        };
        // A bridge's path, 20 m up.
        let path = vec![[0.0, 20.0, 0.0], [0.0, 20.0, 50.0]];
        let mut r = Rival::new(still(), Run::new(Race { path, ..sprint() }));
        let (near, far) = ([0.0, 0.0, 100.0], [0.0, 0.0, 1000.0]);
        let height = |r: &mut Rival, surface: &Arc<Surface>, y: f32, player| {
            r.d.surface = surface.clone();
            r.d.car.position = [0.0, y, 10.0];
            r.ride(player);
            (r.riding, (r.d.car.position[1] * 1000.0).round() / 1000.0)
        };
        // With nothing in, on the path, however near the player.
        let none = Arc::new(Surface::default());
        assert_eq!(height(&mut r, &none, 18.0, near), (true, 20.0));
        // Only what is under the bridge in: on it still, till the player is near.
        let under = flat(0.0);
        assert_eq!(height(&mut r, &under, 18.0, far), (true, 20.0));
        // The deck in, half a metre over the path: on the deck, and then left alone.
        let deck = flat(20.5);
        assert_eq!(height(&mut r, &deck, 20.0, far), (false, 20.5));
        assert_eq!(height(&mut r, &deck, 21.5, far), (false, 21.5));
        // Off the bridge by the player, it stays down.
        assert_eq!(height(&mut r, &under, 0.0, near), (false, 0.0));
    }

    #[test]
    fn a_path_has_its_height_between_its_points() {
        let path = vec![[0.0, 10.0, 0.0], [0.0, 12.0, 5.0], [0.0, 12.0, 10.0]];
        let mut f = Follower::new(&Race { path, ..sprint() });
        // Beside it as on it; before its start, its first point's.
        assert_eq!(f.height([3.0, 0.0, 2.5], false), Some(11.0));
        assert_eq!(f.height([0.0, 0.0, -4.0], false), Some(10.0));
        // The last point of a sprint's; a circuit's goes on to its first.
        f.along = 2;
        assert_eq!(f.height([0.0, 0.0, 10.0], false), Some(12.0));
        assert_eq!(f.height([0.0, 0.0, 5.0], true), Some(11.0));
    }

    #[test]
    fn a_rival_stuck_off_its_path_is_put_back_on_it_facing_along() {
        let mut follow = Follower::new(&sprint());
        let mut r = Recover::default();
        let ticks = (RECOVER_TIME / TICK).ceil() as usize;
        // Waiting on the grid before GO never counts.
        let held = Run::new(sprint()).with_countdown(5.0);
        for _ in 0..2 * ticks {
            assert_eq!(r.tick(&mut follow, &held), None);
        }
        // Racing without reaching a new point: put back once, after RECOVER_TIME.
        let run = Run::new(sprint());
        let put: Vec<_> = (0..ticks + 1)
            .filter_map(|_| r.tick(&mut follow, &run))
            .collect();
        assert_eq!(put.len(), 1);
        let (at, heading) = put[0];
        assert_eq!(at, follow.path[RECOVER_AHEAD]);
        assert!(heading.abs() < 1e-3, "{heading}");
        // Progress resets the wait.
        for k in 0..2 * ticks {
            follow.along = k % 2;
            assert_eq!(r.tick(&mut follow, &run), None);
        }
    }

    #[test]
    fn a_car_past_a_gate_it_missed_is_put_back_before_it() {
        let mut run = Run::new(sprint());
        let mut follow = Follower::new(&run.race);
        let mut r = Recover::default();
        let gate = follow.gate(&run).unwrap();
        // Under the road, the gate never counts; 50 m on it is put back.
        follow.along = gate + MISSED;
        assert_eq!(r.tick(&mut follow, &run), None);
        follow.along = gate + MISSED + 1;
        let (at, _) = r.tick(&mut follow, &run).unwrap();
        assert_eq!((at, follow.along), (follow.path[gate - 1], gate - 1));
        // Being put there goes through no gate; driving on does.
        run.tick(follow.path[gate + 2]);
        run.moved();
        assert_eq!(run.tick(at), None);
        assert!(matches!(
            run.tick(follow.path[gate + 1]),
            Some(Passed::Gate(0, _))
        ));
    }

    #[test]
    fn a_gate_missed_on_a_circuits_next_lap_is_gone_back_to_on_that_lap() {
        // A gate half round and the line by the grid.
        let gates = vec![
            gate_at(0.0, 200.0, [-1.0, 0.0]),
            gate_at(0.0, 0.0, [1.0, 0.0]),
        ];
        let mut run = Run::new(Race {
            gates,
            ..ring(100.0)
        });
        let mut follow = Follower::new(&run.race);
        let n = follow.path.len();
        run.laps_done = 1;
        run.next = 0;
        let gate = follow.gate(&run).unwrap();
        assert!(gate >= n);
        let come = gate + MISSED + 1;
        (follow.rounds, follow.along) = ((come / n) as u32, come % n);
        Recover::default().tick(&mut follow, &run).unwrap();
        assert_eq!(follow.rounds as usize * n + follow.along, gate - 1);
    }

    /// Every race of Heat's with a path (all but 3) from the store `NFSH_STORE` points
    /// at: where each gate is on it is known, so one missed is gone back to.
    #[test]
    fn every_gate_has_its_place_on_heats_paths() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = frostbite::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let info = frostbite::race::Info::read(&store).unwrap();
        let mut unplaced = Vec::new();
        for name in frostbite::race::names(&store) {
            let race = Race::read_with(&store, &name, &info).unwrap();
            if race.path.is_empty() {
                continue;
            }
            let follow = Follower::new(&race);
            for (k, g) in follow.gates.iter().enumerate() {
                if g.is_none() {
                    unplaced.push(format!("{name} {}/{}", k + 1, race.gates.len()));
                }
            }
        }
        assert_eq!(unplaced, Vec::<String>::new());
    }

    #[test]
    fn places_go_by_finish_then_gates_then_distance() {
        let s = |finished, passed, to_next| Standing {
            finished,
            passed,
            to_next,
        };
        let field = [
            s(Some(80.0), 9, 0.0),
            s(Some(82.0), 9, 0.0),
            s(None, 8, 50.0),
            s(None, 8, 10.0),
            s(None, 3, 1.0),
        ];
        let places: Vec<usize> = (0..field.len())
            .map(|k| {
                let others: Vec<_> = (field.iter().enumerate())
                    .filter(|&(i, _)| i != k)
                    .map(|(_, o)| *o)
                    .collect();
                place(&field[k], &others)
            })
            .collect();
        assert_eq!(places, [1, 2, 4, 3, 5]);
        assert_eq!(place(&field[4], &[]), 1);
        let names: Vec<String> = [1, 2, 3, 4, 11, 12, 13, 21, 22, 101].map(ordinal).to_vec();
        assert_eq!(
            names,
            [
                "1ST", "2ND", "3RD", "4TH", "11TH", "12TH", "13TH", "21ST", "22ND", "101ST"
            ]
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
