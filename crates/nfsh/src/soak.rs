//! `view --drive --soak MINUTES`: a long unattended drive, headless, to find crashes,
//! hangs and memory that grows. A seeded [`Pilot`] holds the pedals and steering: it
//! drives toward places on Heat's roads, enters the races it meets and drives them on
//! their path, backs off what it is stuck on, is put back on a road when it can't, and
//! every [`JUMP_EVERY`] is put somewhere else in the city, so the zones keep streaming.
//! A pursuit over starts another [`REARM_AFTER`] later, and a `--race` race finished is
//! raced again from its grid [`RACE_GAP`] later, so a chase or race soak does so throughout.
//! [`Log`] says each minute how long the longest frame and car step took and how much
//! memory the process holds; [`watchdog`] ends the process when no frame comes.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::drive::{Driving, Input, StepTimes};
use crate::pursuit::{distance, toward};
use crate::race::{Follower, Unstick};
use crate::traffic::Place;

/// Seconds between jumps to another part of the city.
pub const JUMP_EVERY: f32 = 180.0;
/// How far a jump goes, metres: far enough for other zones, near enough to keep some.
const JUMP: (f32, f32) = (400.0, 1500.0);
/// Seconds the car stays within [`STUCK_WITHIN`] metres, Unstick's backing and filling
/// included, before it is put on the nearest road at least [`RESCUE`] metres away.
const STILL_FOR: f32 = 20.0;
const STUCK_WITHIN: f32 = 10.0;
const RESCUE: f32 = 30.0;
/// Seconds a race is driven at most before it is left.
const RACE_AT_MOST: f32 = 480.0;
/// Seconds after a race before another is entered.
const RACE_GAP: f32 = 60.0;
/// Seconds after a pursuit ends, busted or escaped, before the next starts: long
/// enough for its cops to pull up and the helicopter to leave.
pub const REARM_AFTER: f32 = 30.0;
/// The speed driven between places, m/s.
const CRUISE: f32 = 22.0;
/// How near a place counts as reached, and how far the next is looked for, metres.
const REACHED: f32 = 25.0;
const NEXT: (f32, f32) = (80.0, 400.0);
/// Seconds a car put somewhere is held still at most, waiting for its zones.
const SETTLE_AT_MOST: f32 = 60.0;

/// The scripted driver, deterministic for its seed given the same frames.
pub struct Pilot {
    rng: u64,
    target: Option<[f32; 3]>,
    follow: Option<Follower>,
    unstick: Unstick,
    /// Where the car has stayed near and for how long; seconds since the last jump,
    /// in this race, since the last race.
    still: ([f32; 3], f32),
    since_jump: f32,
    racing: f32,
    since_race: f32,
    /// Where the car was put and how long it has been held there for its zones.
    settling: Option<([f32; 3], f32, f32)>,
    /// Whether the finished race is gridded again once the car has settled at its start.
    regrid: bool,
    /// Seconds since the pursuit ended.
    over_for: f32,
    pub jumps: u32,
    /// Pursuits started again after one ended; races gridded again after a finish.
    pub pursuits: u32,
    pub regrids: u32,
    pub races: u32,
    pub rescues: u32,
}

impl Pilot {
    pub fn new(seed: u64) -> Self {
        Self {
            // xorshift's state must not be 0.
            rng: seed ^ 0x9E37_79B9_7F4A_7C15 | 1,
            target: None,
            follow: None,
            unstick: Unstick::default(),
            still: ([0.0; 3], 0.0),
            since_jump: 0.0,
            racing: 0.0,
            since_race: 0.0,
            settling: None,
            regrid: false,
            over_for: 0.0,
            jumps: 0,
            pursuits: 0,
            regrids: 0,
            races: 0,
            rescues: 0,
        }
    }

    fn next(&mut self) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng
    }

    /// A place between `near` and `far` metres from `from`, else any place; none when
    /// there are none.
    fn pick<'a>(
        &mut self,
        places: &'a [Place],
        from: [f32; 3],
        (near, far): (f32, f32),
    ) -> Option<&'a Place> {
        if places.is_empty() {
            return None;
        }
        let mut any = None;
        for _ in 0..256 {
            let p = &places[(self.next() % places.len() as u64) as usize];
            any = Some(p);
            if (near..=far).contains(&distance(p.at, from)) {
                return Some(p);
            }
        }
        any
    }

    /// Puts the car at `at`, facing `p`'s way, and holds it there till its zones come.
    fn put(&mut self, d: &mut Driving, at: [f32; 3], p: &Place) {
        let heading = p.way[0].atan2(p.way[2]).to_degrees();
        d.put(at, heading);
        self.settling = Some((at, heading, 0.0));
        (self.target, self.still, self.unstick) = (None, (at, 0.0), Unstick::default());
    }

    /// What the car holds this frame, `dt` seconds after the last, among `places`.
    pub fn drive(&mut self, d: &mut Driving, places: &[Place], dt: f32) -> Input {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        if let Some((at, heading, held)) = &mut self.settling {
            *held += dt;
            let reading = d.streaming.as_ref().is_some_and(|s| s.reading());
            // Put again each frame: at rest, on the ground as it comes in.
            d.put(*at, *heading);
            if !reading || *held > SETTLE_AT_MOST {
                self.settling = None;
                if std::mem::take(&mut self.regrid) && d.regrid() {
                    self.regrids += 1;
                    let name = d.race.as_ref().map_or("", |r| r.race.name.as_str());
                    eprintln!("soak: gridded again for {name}");
                }
            }
            return Input::default();
        }
        self.since_jump += dt;
        let at = d.car.position;
        self.rearm(d, dt);
        self.still = if distance(at, self.still.0) < STUCK_WITHIN {
            (self.still.0, self.still.1 + dt)
        } else {
            (at, 0.0)
        };
        // A race run till it finishes or is given up; a `--race` drive's, finished or
        // given up, stays (only a met one is left), and is roamed on from.
        let racing = (d.race.as_ref()).is_some_and(|r| r.finished.is_none());
        if racing && self.racing <= RACE_AT_MOST {
            self.racing += dt;
            if self.racing > RACE_AT_MOST {
                d.leave_race();
                self.follow = None;
                return Input::default();
            }
            if let Some(run) = &d.race {
                let f = self.follow.get_or_insert_with(|| Follower::new(&run.race));
                let raw = f.input(&d.car, &d.handling, run);
                // Held on the grid before GO is not stuck.
                if raw.throttle == 0.0 {
                    self.still.1 = 0.0;
                }
                return self.unstick.input(&d.car, raw);
            }
        }
        if !racing && (self.racing > 0.0 || self.follow.is_some()) {
            (self.racing, self.since_race, self.follow) = (0.0, 0.0, None);
        }
        self.since_race += dt;
        // A `--race` race finished: back to its start, gridded once the zones are in.
        if self.since_race > RACE_GAP
            && let Some(run) = d.race.as_ref().filter(|r| r.finished.is_some())
        {
            let (start, heading) = (run.race.start().trans, run.race.heading());
            d.put(start, heading);
            self.settling = Some((start, heading, 0.0));
            (self.target, self.still, self.unstick) = (None, (start, 0.0), Unstick::default());
            (self.regrid, self.since_race) = (true, 0.0);
            return Input::default();
        }
        if self.since_race > RACE_GAP && d.offered().is_some() {
            d.start_race();
            self.races += 1;
            self.since_race = 0.0;
        }
        if self.since_jump > JUMP_EVERY {
            self.since_jump = 0.0;
            // Every other jump goes to a race's start, to drive it.
            let starts = d.race_starts();
            let to = match self.jumps % 2 {
                1 if !starts.is_empty() => {
                    let start = starts[(self.next() % starts.len() as u64) as usize];
                    nearest(places, start, 0.0).map(|p| (start, p))
                }
                _ => self.pick(places, at, JUMP).map(|p| (p.at, p)),
            };
            if let Some((to, p)) = to {
                self.jumps += 1;
                self.put(d, to, p);
                return Input::default();
            }
        }
        if self.still.1 > STILL_FOR
            && let Some(p) = nearest(places, at, RESCUE)
        {
            self.rescues += 1;
            self.put(d, p.at, p);
            return Input::default();
        }
        if self.target.is_none_or(|t| distance(t, at) < REACHED) {
            self.target = self.pick(places, at, NEXT).map(|p| p.at);
        }
        match self.target {
            Some(t) => {
                let raw = toward(&d.car, &d.handling, t, CRUISE);
                self.unstick.input(&d.car, raw)
            }
            None => Input::default(),
        }
    }
}

impl Pilot {
    /// Starts another pursuit [`REARM_AFTER`] seconds after the last ended, not while a
    /// race is driven (its entry takes the cops off the grid).
    fn rearm(&mut self, d: &mut Driving, dt: f32) {
        let racing = (d.race.as_ref()).is_some_and(|r| r.finished.is_none());
        let Some(cops) = d.cops.as_mut().filter(|_| !racing) else {
            return;
        };
        if !cops.pursuit.over() {
            self.over_for = 0.0;
            return;
        }
        self.over_for += dt;
        if self.over_for > REARM_AFTER
            && let Some(line) = cops.rearm(&d.car)
        {
            self.pursuits += 1;
            self.over_for = 0.0;
            eprintln!("{line}");
        }
    }
}

/// The nearest of `places` at least `clear` metres from `at`, else the nearest.
fn nearest(places: &[Place], at: [f32; 3], clear: f32) -> Option<&Place> {
    let gap = |p: &&Place| distance(p.at, at);
    let away = |p: &&Place| gap(p) >= clear;
    let nearest = |a: &&Place, b: &&Place| gap(a).total_cmp(&gap(b));
    (places.iter().filter(away).min_by(nearest)).or_else(|| places.iter().min_by(nearest))
}

/// The process's resident and peak memory, bytes, from `/proc/self/status` (0 where it
/// can't be read).
pub fn memory() -> (u64, u64) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kib = |key: &str| {
        (status.lines())
            .find_map(|l| l.strip_prefix(key))
            .and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
            .map_or(0, |k| k * 1024)
    };
    (kib("VmRSS:"), kib("VmHWM:"))
}

fn mib(bytes: u64) -> u64 {
    bytes >> 20
}

/// The soak's record: each minute's longest frame and step, and the memory then; every
/// frame's time, for the summary's statistics.
#[derive(Default)]
pub struct Log {
    frames: u64,
    /// Each frame's time, ms: 8 bytes a frame, under 4 MiB for a 2-hour soak at 60 FPS.
    times_ms: Vec<f64>,
    minute: (u64, Duration, Duration),
    longest: (Duration, Duration),
    /// Where the minute's longest step and the soak's spent their time.
    minute_parts: StepTimes,
    longest_parts: StepTimes,
    /// Resident memory at each minute's end, bytes.
    pub resident: Vec<u64>,
}

impl Log {
    /// Counts a frame that took `frame`, its car step `step`, spent as `parts` says.
    pub fn frame(&mut self, frame: Duration, step: Duration, parts: StepTimes) {
        self.frames += 1;
        self.times_ms.push(frame.as_secs_f64() * 1000.0);
        self.minute.0 += 1;
        self.minute.1 = self.minute.1.max(frame);
        if step > self.minute.2 {
            (self.minute.2, self.minute_parts) = (step, parts);
        }
        self.longest.0 = self.longest.0.max(frame);
        if step > self.longest.1 {
            (self.longest.1, self.longest_parts) = (step, parts);
        }
    }

    /// The frames counted so far.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// The line for the minute ended, with `about` (where the car is and what it does),
    /// and starts the next.
    pub fn minute(&mut self, about: &str) -> String {
        let (rss, peak) = memory();
        self.resident.push(rss);
        let (frames, frame, step) = std::mem::take(&mut self.minute);
        let parts = std::mem::take(&mut self.minute_parts);
        format!(
            "soak: minute {}, {frames} frames, longest frame {:.0} ms, step {:.1} ms, resident {} MiB, peak {} MiB, {about}\nsoak:   that step: {}",
            self.resident.len(),
            frame.as_secs_f64() * 1000.0,
            step.as_secs_f64() * 1000.0,
            mib(rss),
            mib(peak),
            parts.line(),
        )
    }

    /// The summary: frames, the longest frame and step, and the memory's trend; a
    /// minute begun counts as one. Then every frame's times as the baseline gives a
    /// path's (`soak: frame times: ...`, read by bench/game.sh).
    pub fn summary(&mut self) -> String {
        let (rss, peak) = memory();
        if std::mem::take(&mut self.minute).0 > 0 {
            self.resident.push(rss);
        }
        format!(
            "soak: {} minutes, {} frames, longest frame {:.0} ms, step {:.1} ms, peak {} MiB, {}\nsoak:   the longest step: {}\n",
            self.resident.len(),
            self.frames,
            self.longest.0.as_secs_f64() * 1000.0,
            self.longest.1.as_secs_f64() * 1000.0,
            mib(peak),
            trend(&self.resident),
            self.longest_parts.line(),
        ) + &frame_times(&self.times_ms)
    }
}

/// The line of `times_ms`' statistics, [`crate::path::Stats`]' line under the soak's name;
/// empty without frames.
fn frame_times(times_ms: &[f64]) -> String {
    crate::path::Stats::of(times_ms).map_or(String::new(), |s| {
        let line = s.line();
        let body = line.strip_prefix("path: ").unwrap_or(&line);
        format!("soak: frame times: {body}\n")
    })
}

/// The resident memory's trend over a soak: the least of its first and last quarters
/// (the floor each settles to, past what a moment's zones hold), and the growth per hour
/// between them.
pub fn trend(resident: &[u64]) -> String {
    let n = resident.len();
    if n < 8 {
        return "too short for a memory trend".into();
    }
    let floor = |s: &[u64]| s.iter().copied().min().unwrap_or(0);
    let (first, last) = (floor(&resident[..n / 4]), floor(&resident[n - n / 4..]));
    // The quarters' middles are 3n/4 minutes apart.
    let hours = (3 * n) as f64 / 4.0 / 60.0;
    let per_hour = (last as f64 - first as f64) / hours / f64::from(1 << 20);
    format!(
        "resident floor {} MiB in the first quarter, {} MiB in the last ({per_hour:+.0} MiB an hour)",
        mib(first),
        mib(last)
    )
}

/// The time now, ms since `epoch`, as the watchdog reads it.
pub fn beat(heart: &AtomicU64, epoch: Instant) {
    heart.store(epoch.elapsed().as_millis() as u64, Ordering::Relaxed);
}

/// Ends the process (exit 3) when no frame has beaten `heart` for `quiet`: a hang.
pub fn watchdog(heart: Arc<AtomicU64>, epoch: Instant, quiet: Duration) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(5));
            let last = Duration::from_millis(heart.load(Ordering::Relaxed));
            let since = epoch.elapsed().saturating_sub(last);
            if since > quiet {
                eprintln!(
                    "soak: hang: no frame for {:.0} s, {:.1} minutes in",
                    since.as_secs_f64(),
                    epoch.elapsed().as_secs_f64() / 60.0
                );
                std::process::exit(3);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_steady_soak_has_no_growth_and_a_leak_shows() {
        let steady: Vec<u64> = (0..60).map(|m| (2000 + (m % 7) * 50) << 20).collect();
        assert!(
            trend(&steady).contains("(+0 MiB an hour)"),
            "{}",
            trend(&steady)
        );
        // 10 MiB a minute: 600 an hour.
        let leak: Vec<u64> = (0..60).map(|m| (2000 + m * 10) << 20).collect();
        assert!(
            trend(&leak).contains("(+600 MiB an hour)"),
            "{}",
            trend(&leak)
        );
        assert_eq!(trend(&leak[..3]), "too short for a memory trend");
    }

    #[test]
    fn memory_is_read() {
        let (rss, peak) = memory();
        assert!(rss > 0 && peak >= rss, "{rss} {peak}");
    }

    #[test]
    fn a_minute_line_says_its_longest_and_restarts() {
        let mut log = Log::default();
        let ticks = |ticks| StepTimes {
            ticks,
            ..StepTimes::default()
        };
        log.frame(
            Duration::from_millis(20),
            Duration::from_millis(2),
            ticks(3),
        );
        log.frame(
            Duration::from_millis(90),
            Duration::from_millis(1),
            ticks(11),
        );
        let line = log.minute("here");
        assert!(
            line.contains("minute 1, 2 frames, longest frame 90 ms, step 2.0 ms"),
            "{line}"
        );
        // The longest step's parts, not the longest frame's.
        assert!(
            line.contains("\nsoak:   that step: 3 ticks: stream 0.00"),
            "{line}"
        );
        assert!(
            log.minute("")
                .contains("minute 2, 0 frames, longest frame 0 ms")
        );
        assert!(
            log.summary()
                .starts_with("soak: 2 minutes, 2 frames, longest frame 90 ms")
        );
        log.frame(
            Duration::from_millis(5),
            Duration::ZERO,
            StepTimes::default(),
        );
        let summary = log.summary();
        assert!(summary.starts_with("soak: 3 minutes, 3 frames"));
        assert!(
            summary.contains(
                "\nsoak: frame times: 3 frames, mean 38.33 ms (26.1 FPS), median 20.00 ms"
            ),
            "{summary}"
        );
        assert!(summary.ends_with("max 90.00 ms\n"), "{summary}");
    }

    fn places(xs: &[f32]) -> Vec<Place> {
        let on = crate::traffic::OnLane {
            edge: 0,
            lane: 0,
            segment: 0,
            along: 0.0,
        };
        (xs.iter())
            .map(|&x| Place {
                on,
                at: [x, 0.0, 0.0],
                way: [0.0, 0.0, 1.0],
                density: 1.0,
            })
            .collect()
    }

    #[test]
    fn a_stuck_car_is_put_on_the_nearest_road_clear_of_where_it_is() {
        let roads = places(&[5.0, 40.0, 300.0, -35.0]);
        assert_eq!(nearest(&roads, [0.0; 3], RESCUE).unwrap().at[0], -35.0);
        // None clear: the nearest.
        assert_eq!(
            nearest(&places(&[5.0, -8.0]), [0.0; 3], RESCUE).unwrap().at[0],
            5.0
        );
        assert!(nearest(&[], [0.0; 3], RESCUE).is_none());
    }

    #[test]
    fn a_jump_lands_in_its_band_when_one_is_there() {
        let roads = places(&[0.0, 10.0, 600.0, 5000.0]);
        let mut p = Pilot::new(3);
        for _ in 0..20 {
            assert_eq!(p.pick(&roads, [0.0; 3], JUMP).unwrap().at[0], 600.0);
        }
        assert!(p.pick(&[], [0.0; 3], JUMP).is_none());
    }

    #[test]
    fn a_pursuit_over_starts_again_after_a_pause() {
        let mut d = crate::drive::tests::still();
        let mut cops = crate::drive::tests::lone_cops(1);
        cops.reinforce(&d.car, true);
        cops.pursuit.phase = crate::pursuit::Phase::Busted;
        d.cops = Some(Box::new(cops));
        let mut p = Pilot::new(1);
        p.rearm(&mut d, REARM_AFTER - 1.0);
        assert!(d.cops.as_ref().unwrap().pursuit.over());
        p.rearm(&mut d, 2.0);
        assert!(!d.cops.as_ref().unwrap().pursuit.over());
        assert_eq!(p.pursuits, 1);
        // Running, it waits for the next end.
        p.rearm(&mut d, REARM_AFTER * 2.0);
        assert_eq!((p.pursuits, p.over_for), (1, 0.0));
    }

    #[test]
    fn the_pilot_is_seeded() {
        let draws = |seed| {
            let mut p = Pilot::new(seed);
            (0..8).map(|_| p.next()).collect::<Vec<_>>()
        };
        assert_eq!(draws(7), draws(7));
        assert_ne!(draws(7), draws(8));
        assert!(draws(0).iter().all(|&n| n != 0));
    }
}
