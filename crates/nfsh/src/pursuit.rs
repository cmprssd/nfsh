//! `view --drive --cop`: a police car chasing the driven car. The cop drives on the same
//! physics as the player ([`crate::drive::Car::step`]), its pedals and steering set
//! each tick by a simple pursuit controller ([`chase`]): steer toward the target, and
//! hold a speed that closes the gap down to [`FOLLOW`] metres behind it. Heat's own
//! pursuit AI (`gameplay/cops/aichaseprefab`) is read in a later step; see DECISIONS
//! "2026-12-04: The first police car". How many cops chase comes from Heat's escalation
//! tables (`crate::drive::Cops`, DECISIONS "2026-12-05: More cops by heat"). The chase builds
//! heat by Heat's values ([`frostbite::heat`]), banked as rep on an escape, fined on a
//! bust; see DECISIONS "2026-12-05: Heat level".

use frostbite::heat::Heat;
use frostbite::vehicle::Handling;

use crate::drive::{Car, Input, STOPPED, TICK};

/// How far behind the target the cop settles, metres.
pub const FOLLOW: f32 = 8.0;
/// Metres per second of speed asked for each metre the cop is past [`FOLLOW`].
pub const CLOSING: f32 = 0.5;
/// Degrees off its heading at which the cop steers to full lock.
pub const FULL_LOCK_AT: f32 = 20.0;
/// Off its heading by more than this many degrees, the cop slows to [`TURNING`] to
/// come round.
pub const WIDE: f32 = 45.0;
/// The speed the cop turns round at, m/s.
pub const TURNING: f32 = 15.0;
/// m/s of speed error per full pedal.
pub const PEDAL: f32 = 5.0;
/// Seconds between the distance lines on stderr.
pub const REPORT_EVERY: f64 = 5.0;

/// `a` wrapped into -180..180 degrees.
fn wrapped(a: f32) -> f32 {
    (a + 180.0).rem_euclid(360.0) - 180.0
}

/// The horizontal distance from `a` to `b`, metres.
pub fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (b[0] - a[0]).hypot(b[2] - a[2])
}

/// What the cop holds this tick to chase `target`: [`toward`] it, at the target's
/// speed plus [`CLOSING`] for each metre past [`FOLLOW`].
pub fn chase(cop: &Car, h: &Handling, target: &Car) -> Input {
    let gap = distance(cop.position, target.position);
    let wanted = target.speed.max(0.0) + CLOSING * (gap - FOLLOW);
    toward(cop, h, target.position, wanted)
}

/// What a car holds this tick to drive to `point` at `wanted` m/s: steering toward
/// it, the throttle or brake to reach that speed (at most its top speed), slower where
/// it must turn round or where the point lies inside the circle it can turn at speed. It never brakes from a stop (that would put it in reverse).
/// The cops' controller ([`chase`]), and the rivals' ([`crate::race::Follower`]).
pub fn toward(car: &Car, h: &Handling, point: [f32; 3], wanted: f32) -> Input {
    let (dx, dz) = (point[0] - car.position[0], point[2] - car.position[2]);
    // As the heading: degrees from +z towards +x, to the left; steering right turns
    // the other way.
    let off = wrapped(dx.atan2(dz).to_degrees() - car.heading);
    let steer = (-off / FULL_LOCK_AT).clamp(-1.0, 1.0);
    let mut wanted = wanted.clamp(0.0, h.top_speed);
    if off.abs() > WIDE {
        wanted = wanted.min(TURNING);
    }
    // Steering at full lock, no faster than it turns the circle from here, along its
    // heading, through the point (a point behind it: the half turn round to it); faster,
    // it circles the point. Short of full lock it is still closing on its line.
    if off.abs() >= FULL_LOCK_AT {
        let circle = dx.hypot(dz) / (2.0 * off.abs().min(90.0).to_radians().sin());
        wanted = wanted.min(turns_within(h, circle));
    }
    let error = wanted - car.speed;
    let brake = if car.speed.abs() < STOPPED {
        0.0
    } else {
        (-error / PEDAL).clamp(0.0, 1.0)
    };
    let input = Input {
        throttle: (error / PEDAL).clamp(0.0, 1.0),
        brake,
        steer,
        nitrous: false,
    };
    if input.steer.is_finite() && input.throttle.is_finite() && input.brake.is_finite() {
        input
    } else {
        Input::default()
    }
}

/// The least a car slows to for a tight turn, m/s: a point it can't turn to at all
/// is circled slowly (until [`crate::race::Recover`] puts a rival back).
pub const TIGHTEST: f32 = 4.0;
/// How much wider than its steering's geometry a car turns at full lock: it understeers
/// (about 1.35 times at 7 m/s, measured).
const UNDERSTEER: f32 = 1.5;

/// The fastest `h` turns a circle of `r` metres at, m/s: within its tyres' grip
/// ([`crate::race::cornering`]) and within its lock, which narrows with speed
/// ([`crate::drive::STEER_HALVED_AT`]); at least [`TIGHTEST`].
pub fn turns_within(h: &Handling, r: f32) -> f32 {
    let grip = (crate::race::cornering(h) * r).sqrt();
    // Lock at speed v: max_steer / (1 + v / STEER_HALVED_AT); the circle it steers,
    // the wheelbase over that angle's tangent, UNDERSTEER times wider.
    let lock = (UNDERSTEER * h.wheelbase.max(0.5) / r).atan().to_degrees();
    let steer = crate::drive::STEER_HALVED_AT * (h.max_steer / lock - 1.0);
    let v = grip.min(steer).max(TIGHTEST);
    if v.is_nan() { f32::INFINITY } else { v }
}

/// The player is being busted once within this many metres of the cop and slower
/// than [`START_BUST_SPEED`] (`Gameplay/Tweakables/Chase_StartBustDistance`).
pub const START_BUST_DISTANCE: f32 = 7.0;
/// m/s (`Chase_StartBustSpeed`).
pub const START_BUST_SPEED: f32 = 9.0;
/// Busting goes on while within this many metres and slower than [`END_BUST_SPEED`]
/// (`Chase_EndBustDistance`, `Chase_EndBustSpeed`).
pub const END_BUST_DISTANCE: f32 = 10.0;
pub const END_BUST_SPEED: f32 = 13.0;
/// Seconds of busting to be busted (`Chase_BustingTime`).
pub const BUSTING_TIME: f32 = 5.2;
/// How fast the busting runs back down out of it, against the time it fills in
/// (`Gameplay/GameModes/AcceleratingTimeToEscapeBusting`).
pub const ESCAPE_BUSTING_RATE: f32 = 1.0;
/// Further from the cop than this many metres, the player is out of its range
/// (decided by Claude: no distance was found in the data; about
/// three times `ChaseFarBustDistance`, 50 m).
pub const RANGE: f32 = 150.0;
/// Seconds out of range before the cop loses the player and searches
/// (`Gameplay/Cops/PursuitOutOfRangeTimeLimit`).
pub const OUT_OF_RANGE_TIME: f32 = 5.0;
/// Seconds the cop searches before the player has escaped
/// (`Gameplay/Cops/CopSearchDuration`).
pub const SEARCH_TIME: f32 = 30.0;

/// Where a pursuit stands.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Phase {
    /// The cop has the player in range.
    #[default]
    Chase,
    /// Out of range this many seconds.
    OutOfRange(f32),
    /// Lost, the cop searching this many seconds.
    Search(f32),
    Busted,
    Escaped,
}

/// The highest heat score still at heat `level` (`view --heat`): just under the next
/// level's threshold, or at the top level the last of the `escalation` thresholds (where
/// its last cops and the helicopter come), so a pursuit started there meets all that
/// heat sends at once. Never under the level's own threshold.
pub fn top_of(heat: &Heat, escalation: &[i64], level: u32) -> i64 {
    let level = level.clamp(1, frostbite::heat::MAX_LEVEL);
    let top = if level < frostbite::heat::MAX_LEVEL {
        heat.least(level + 1) - 1
    } else {
        escalation.last().copied().unwrap_or(0)
    };
    top.max(heat.least(level))
}

/// The pursuit's clock, where it stands, how far the busting has run, the heat it has
/// built, and when it last said how far the cop is.
#[derive(Debug, Clone, Default)]
pub struct Pursuit {
    pub ticks: u64,
    pub phase: Phase,
    /// Seconds of busting run, up to [`BUSTING_TIME`].
    pub busting: f32,
    /// Heat's heat values, if read: the pursuit builds heat by them, none without.
    pub rules: Option<Heat>,
    /// The heat score built: each whole second the cop has the player (in range, or
    /// out of it but not yet searching) adds [`Heat::chase`] at the heat level reached.
    /// Starts at the night's heat carried ([`Pursuit::carry`]).
    pub score: i64,
    /// The heat score it started at: the night's carried heat, converted to rep by the
    /// pursuit that built it, not again.
    pub carried: i64,
    /// The least heat score each pursuit starts at (`view --heat`): a carried heat
    /// under it is raised to it ([`Pursuit::carry`]). 0: none.
    pub least: i64,
    /// The rep the player's hits on cops and takedowns have scored ([`Pursuit::hit`],
    /// [`Pursuit::takedown`]), banked with the escape's.
    pub hit_rep: i64,
    /// Cops the player has wrecked.
    pub takedowns: u32,
    /// Ticks the cop has had the player.
    chased: u64,
    /// Whether the player is in the busting band now.
    held: bool,
    reported: u64,
}

impl Pursuit {
    /// The line that says the pursuit has started, the cop `gap` metres off.
    pub fn start_line(&self, car: &str, gap: f32) -> String {
        format!("pursuit: started, {car} {gap:.0} m behind")
    }

    /// A pursuit that builds heat by `rules`.
    pub fn with(rules: Option<Heat>) -> Self {
        Self {
            rules,
            ..Self::default()
        }
    }

    /// Starts the pursuit at the night's carried heat `score` (none below 0, nor below
    /// [`Pursuit::least`]): its level and cops from there. The line to say, if there
    /// was heat to carry.
    pub fn carry(&mut self, score: i64) -> Option<String> {
        let score = score.max(self.least).max(0);
        self.score = self.score.saturating_add(score - self.carried);
        self.carried = score;
        (score > 0).then(|| {
            format!(
                "pursuit: the night's heat carried, {score} (heat {})",
                self.level()
            )
        })
    }

    /// The heat level reached: 1 until the score climbs Heat's table.
    pub fn level(&self) -> u32 {
        self.rules.as_ref().map_or(1, |h| h.level(self.score))
    }

    /// Seconds the cop has had the player.
    pub fn chased(&self) -> f32 {
        self.chased as f32 * TICK
    }

    /// The rep an escape earns: the escape's rep for the time chased and the heat score
    /// this pursuit built converted (not the heat carried in; none without Heat's
    /// values).
    pub fn escape_rep(&self) -> i64 {
        self.rules.as_ref().map_or(0, |h| {
            h.escape(self.chased())
                .saturating_add(h.converted(self.score.saturating_sub(self.carried)))
                .saturating_add(self.hit_rep)
        })
    }

    /// The player, going `speed` m/s, has just hit a cop: faster than Heat's
    /// [`Heat::hit_speed`] and while the pursuit runs, it adds [`Heat::collision`] at
    /// the heat level reached to the score and [`Heat::collision_rep`] to the rep to
    /// bank. Called once per contact (the caller tells a new one from a cop still
    /// touching). The line to say, if it counted.
    pub fn hit(&mut self, speed: f32) -> Option<String> {
        let h = self.rules.as_ref()?;
        // NaN is no speed: it fails the test.
        let fast = speed.abs() > h.hit_speed;
        if self.over() || !fast {
            return None;
        }
        let (heat, rep) = (h.collision(h.level(self.score)), h.collision_rep());
        self.score = self.score.saturating_add(heat);
        self.hit_rep = self.hit_rep.saturating_add(rep);
        Some(format!("pursuit: cop hit, heat +{heat}, rep +{rep}"))
    }

    /// The player has wrecked a chasing cop: while the pursuit runs, it adds
    /// [`Heat::takedown`] at the heat level reached to the score and
    /// [`Heat::takedown_rep`] to the rep to bank, and counts it. The line to say.
    pub fn takedown(&mut self) -> Option<String> {
        if self.over() {
            return None;
        }
        self.takedowns += 1;
        let Some(h) = self.rules.as_ref() else {
            return Some(format!("pursuit: takedown {}", self.takedowns));
        };
        let (heat, rep) = (h.takedown(h.level(self.score)), h.takedown_rep());
        self.score = self.score.saturating_add(heat);
        self.hit_rep = self.hit_rep.saturating_add(rep);
        Some(format!(
            "pursuit: takedown {}, heat +{heat}, rep +{rep}",
            self.takedowns
        ))
    }

    /// Whether the player is in the busting band now.
    pub fn held(&self) -> bool {
        self.held
    }

    /// Whether the pursuit is over, busted or escaped.
    pub fn over(&self) -> bool {
        matches!(self.phase, Phase::Busted | Phase::Escaped)
    }

    /// One [`TICK`] with the cop `gap` metres from the player, who is going `speed`
    /// m/s: busting runs up while the player is held slow near the cop (started
    /// inside [`START_BUST_DISTANCE`] below [`START_BUST_SPEED`], kept inside
    /// [`END_BUST_DISTANCE`] below [`END_BUST_SPEED`]) and back down out of it; out
    /// of [`RANGE`] for [`OUT_OF_RANGE_TIME`] the cop searches, and after
    /// [`SEARCH_TIME`] more the player has escaped; back in range, the chase goes
    /// on. Says so when it ends, and how far the cop is every [`REPORT_EVERY`]
    /// seconds until then.
    pub fn tick(&mut self, gap: f32, speed: f32) -> Option<String> {
        if self.over() {
            return None;
        }
        self.ticks += 1;
        let t = self.ticks as f64 * f64::from(TICK);
        let speed = speed.abs();
        let (gap, speed) = (
            if gap.is_nan() { f32::INFINITY } else { gap },
            if speed.is_nan() { f32::INFINITY } else { speed },
        );
        self.held = if self.held {
            gap < END_BUST_DISTANCE && speed < END_BUST_SPEED
        } else {
            gap < START_BUST_DISTANCE && speed < START_BUST_SPEED
        };
        self.busting = if self.held {
            self.busting + TICK
        } else {
            self.busting - TICK * ESCAPE_BUSTING_RATE
        }
        .clamp(0.0, BUSTING_TIME);
        self.phase = match self.phase {
            _ if self.busting >= BUSTING_TIME => Phase::Busted,
            _ if gap <= RANGE => Phase::Chase,
            Phase::Chase => Phase::OutOfRange(TICK),
            Phase::OutOfRange(s) if s + TICK >= OUT_OF_RANGE_TIME => Phase::Search(0.0),
            Phase::OutOfRange(s) => Phase::OutOfRange(s + TICK),
            Phase::Search(s) if s + TICK >= SEARCH_TIME => Phase::Escaped,
            Phase::Search(s) => Phase::Search(s + TICK),
            done => done,
        };
        if matches!(self.phase, Phase::Chase | Phase::OutOfRange(_)) {
            self.chased += 1;
            let second = (1.0 / TICK).round().max(1.0) as u64;
            if self.chased.is_multiple_of(second)
                && let Some(h) = &self.rules
            {
                self.score = self.score.saturating_add(h.chase(h.level(self.score)));
            }
        }
        match self.phase {
            Phase::Busted => return Some(format!("pursuit: busted at {t:.1} s")),
            Phase::Escaped => return Some(format!("pursuit: escaped at {t:.1} s")),
            _ => {}
        }
        let every = (REPORT_EVERY / f64::from(TICK)).round() as u64;
        if self.ticks - self.reported < every {
            return None;
        }
        self.reported = self.ticks;
        let gap = if gap.is_finite() { gap } else { f32::NAN };
        Some(format!("pursuit: {t:.0} s, cop {gap:.1} m away"))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use frostbite::powertrain::{MPH, Powertrain};
    use frostbite::suspension::Suspension;

    fn handling() -> Handling {
        Handling {
            mass: 1740.0,
            wheelbase: 2.782,
            top_speed: 230.0 * MPH,
            max_steer: 35.0,
            half_track: 0.79,
            powertrain: Powertrain::gtr(),
            suspension: Suspension::gtr(),
            nitrous: None,
        }
    }

    #[test]
    fn the_cop_closes_in_on_a_moving_target_and_follows_it() {
        let h = handling();
        // The target drives off at a steady 20 m/s, 40 m ahead and to one side,
        // across the cop's heading; the cop starts still.
        let mut target = Car::new([30.0, 0.0, 30.0], 90.0);
        target.speed = 20.0;
        let mut cop = Car::new([0.0, 0.0, 0.0], 0.0);
        let start = distance(cop.position, target.position);
        let mut closest = start;
        for _ in 0..(30.0 / TICK) as usize {
            target.position[0] += target.speed * TICK;
            let input = chase(&cop, &h, &target);
            cop.step(&h, input, TICK);
            closest = closest.min(distance(cop.position, target.position));
        }
        let end = distance(cop.position, target.position);
        assert!(closest < 15.0, "closest {closest} from {start}");
        assert!(end < 20.0, "{end} m after 30 s");
        // Behind it, at about its speed.
        assert!(cop.position[0] < target.position[0], "{:?}", cop.position);
        assert!((cop.speed - 20.0).abs() < 4.0, "{}", cop.speed);
    }

    #[test]
    fn the_cop_turns_round_to_a_target_behind_it() {
        let h = handling();
        let target = Car::new([0.0, 0.0, -50.0], 0.0);
        let mut cop = Car::new([0.0, 0.0, 0.0], 0.0);
        cop.speed = 20.0;
        let start = distance(cop.position, target.position);
        for _ in 0..(20.0 / TICK) as usize {
            let input = chase(&cop, &h, &target);
            cop.step(&h, input, TICK);
        }
        let end = distance(cop.position, target.position);
        assert!(end < FOLLOW + 6.0, "{end} m from {start}");
    }

    #[test]
    fn a_car_slows_to_reach_a_point_inside_its_turning_circle() {
        // d1_circuitrace_07's 370Z, knocked 20 m off its path: the point it aimed for lay
        // beside it, nearer than it could turn at 14 m/s, and it circled it for 10 s
        // (9.5 m from it at best). Within 3 m it has come by it: the path's points are 5 m apart.
        let h = handling();
        for (point, speed) in [([10.0, 0.0, 4.0], 14.0), ([-14.0, 0.0, 2.0], 20.0)] {
            for wanted in [30.0, TURNING] {
                let mut car = Car::new([0.0, 0.0, 0.0], 0.0);
                car.speed = speed;
                let mut closest = f32::INFINITY;
                for _ in 0..(10.0 / TICK) as usize {
                    car.step(&h, toward(&car, &h, point, wanted), TICK);
                    closest = closest.min(distance(car.position, point));
                }
                assert!(
                    closest < 3.0,
                    "{point:?} at {speed} m/s: {closest} m at best"
                );
            }
        }
    }

    #[test]
    fn the_pedals_stay_in_range_and_a_stopped_cop_never_brakes() {
        let h = handling();
        let cop = Car::new([0.0, 0.0, 0.0], 0.0);
        // Right on top of it: it wants to be slower than standing still.
        let target = Car::new([0.0, 0.0, 1.0], 180.0);
        let i = chase(&cop, &h, &target);
        assert_eq!(i.brake, 0.0);
        let far = Car::new([500.0, 0.0, 0.0], 0.0);
        let i = chase(&cop, &h, &far);
        // Off to its left: full lock, and off at no more than turning speed.
        assert_eq!((i.throttle, i.steer), (1.0, -1.0));
        let mut nan = Car::new([f32::NAN, 0.0, 0.0], 0.0);
        nan.speed = f32::NAN;
        assert_eq!(chase(&cop, &h, &nan), Input::default());
    }

    #[test]
    fn the_distance_is_said_every_few_seconds() {
        let mut p = Pursuit::default();
        let every = (REPORT_EVERY / f64::from(TICK)).round() as usize;
        let lines: Vec<String> = (0..every * 2 + 1)
            .filter_map(|_| p.tick(12.34, 30.0))
            .collect();
        assert_eq!(
            lines,
            [
                "pursuit: 5 s, cop 12.3 m away",
                "pursuit: 10 s, cop 12.3 m away"
            ]
        );
        assert_eq!(
            p.start_line("car_x", 29.6),
            "pursuit: started, car_x 30 m behind"
        );
    }

    /// Heat's heat values as the store holds them.
    pub(crate) fn rules() -> Heat {
        Heat {
            thresholds: vec![0, 3000, 7600, 23700, 86300, 148800],
            chase_score: 20,
            chase_multiplier: 1.0,
            escape_rep: 100,
            escape_scale: 1.0,
            escape_interval: 30.0,
            conversion: 1.0,
            collision_heat: 120,
            collision_heat_multiplier: 1.0,
            collision_rep: 20,
            collision_rep_multiplier: 1.0,
            hit_speed: 5.0,
            takedown_heat: 600,
            takedown_heat_multiplier: 1.0,
            takedown_rep: 100,
            takedown_rep_multiplier: 0.25,
            night_bonus: vec![0.0, 0.5, 1.0, 2.0, 3.0, 4.0],
        }
    }

    #[test]
    fn hitting_a_cop_adds_heat_and_rep() {
        let mut p = Pursuit::with(Some(rules()));
        assert_eq!(
            p.hit(20.0).as_deref(),
            Some("pursuit: cop hit, heat +120, rep +20")
        );
        assert_eq!((p.score, p.hit_rep), (120, 20));
        // Banked with the escape: the heat converted and the hit's rep.
        assert_eq!(p.escape_rep(), 120 + 20);
        // Too slow (at or under 5 m/s, either way), NaN: no hit.
        assert_eq!(p.hit(5.0), None);
        assert_eq!(p.hit(-4.0), None);
        assert_eq!(p.hit(f32::NAN), None);
        // At heat 2, more heat for the same rep.
        p.score = 3000;
        p.hit(-20.0);
        assert_eq!((p.score, p.hit_rep), (3514, 40));
        // Over, or without Heat's values: nothing.
        p.phase = Phase::Busted;
        assert_eq!(p.hit(20.0), None);
        assert_eq!(Pursuit::default().hit(20.0), None);
    }

    #[test]
    fn a_heats_top_is_its_highest_score() {
        let h = rules();
        let esc = [0, 3000, 15650, 86300, 117_550, 148_800];
        assert_eq!(top_of(&h, &esc, 1), 2999);
        assert_eq!(top_of(&h, &esc, 4), 86_299);
        assert_eq!((h.level(2999), h.level(86_299)), (1, 4));
        // Heat 5: the escalation's last threshold, the helicopter's level included.
        assert_eq!(top_of(&h, &esc, 5), 148_800);
        assert_eq!(h.level(148_800), 5);
        // No escalation: the level's own threshold.
        assert_eq!(top_of(&h, &[], 5), 86_300);
        assert_eq!(top_of(&h, &esc, 0), 2999);
    }

    #[test]
    fn a_pursuit_starts_at_the_nights_heat_and_converts_only_its_own() {
        let mut p = Pursuit::with(Some(rules()));
        assert_eq!(
            p.carry(8000).as_deref(),
            Some("pursuit: the night's heat carried, 8000 (heat 3)")
        );
        assert_eq!((p.score, p.level()), (8000, 3));
        // A second at heat 3 adds 20 * 3^1.75 = 136.8.
        run(&mut p, 1.0, 20.0, 30.0);
        assert_eq!(p.score, 8137);
        assert_eq!(p.escape_rep(), 137);
        // Carried again (none, or less than 0): the heat built stays.
        assert_eq!(p.carry(-5), None);
        assert_eq!(p.score, 137);
        assert_eq!(Pursuit::with(Some(rules())).carry(0), None);
    }

    #[test]
    fn a_takedown_adds_heat_and_rep() {
        let mut p = Pursuit::with(Some(rules()));
        assert_eq!(
            p.takedown().as_deref(),
            Some("pursuit: takedown 1, heat +600, rep +25")
        );
        assert_eq!((p.score, p.hit_rep, p.takedowns), (600, 25, 1));
        assert_eq!(p.escape_rep(), 600 + 25);
        // At heat 2, more heat for the same rep.
        p.score = 3000;
        p.takedown();
        assert_eq!((p.score, p.hit_rep, p.takedowns), (5757, 50, 2));
        // Without Heat's values, counted but scoring nothing; over, nothing.
        let mut bare = Pursuit::default();
        assert_eq!(bare.takedown().as_deref(), Some("pursuit: takedown 1"));
        assert_eq!((bare.score, bare.hit_rep), (0, 0));
        p.phase = Phase::Escaped;
        assert_eq!(p.takedown(), None);
        assert_eq!(p.takedowns, 2);
    }

    /// Ticks `p` for `seconds` with the cop `gap` metres off and the player at
    /// `speed`; the lines said.
    fn run(p: &mut Pursuit, seconds: f32, gap: f32, speed: f32) -> Vec<String> {
        (0..(seconds / TICK).round() as usize)
            .filter_map(|_| p.tick(gap, speed))
            .filter(|l| !l.contains(" m away"))
            .collect()
    }

    #[test]
    fn a_player_held_still_by_the_cop_is_busted() {
        let mut p = Pursuit::default();
        assert_eq!(
            run(&mut p, BUSTING_TIME - 0.1, 5.0, 0.0),
            Vec::<String>::new()
        );
        assert_eq!(run(&mut p, 0.2, 5.0, 0.0), ["pursuit: busted at 5.2 s"]);
        assert_eq!(p.phase, Phase::Busted);
        // Over: nothing more is said, and the clock stops.
        assert_eq!(run(&mut p, 10.0, 500.0, 50.0), Vec::<String>::new());
        assert!(p.over());
    }

    #[test]
    fn busting_needs_the_player_slow_and_close_and_runs_back_down() {
        let mut p = Pursuit::default();
        // Close but fast, or slow but too far to start: no busting.
        run(&mut p, 10.0, 5.0, START_BUST_SPEED + 1.0);
        run(&mut p, 10.0, START_BUST_DISTANCE + 1.0, 0.0);
        assert_eq!(p.busting, 0.0);
        // Started, it goes on out to the end band...
        run(&mut p, 3.0, 5.0, 0.0);
        run(&mut p, 1.0, END_BUST_DISTANCE - 0.5, END_BUST_SPEED - 0.5);
        assert!((p.busting - 4.0).abs() < 0.05, "{}", p.busting);
        // ...and runs back down once the player gets away.
        run(&mut p, 2.0, 30.0, 30.0);
        assert!((p.busting - 2.0).abs() < 0.05, "{}", p.busting);
        assert_eq!(p.phase, Phase::Chase);
    }

    #[test]
    fn a_player_out_of_range_long_enough_escapes() {
        let mut p = Pursuit::default();
        let far = RANGE + 50.0;
        run(&mut p, OUT_OF_RANGE_TIME - 0.5, far, 60.0);
        assert!(matches!(p.phase, Phase::OutOfRange(_)), "{:?}", p.phase);
        // Back in range: the chase goes on, and it starts again.
        run(&mut p, 1.0, 20.0, 60.0);
        assert_eq!(p.phase, Phase::Chase);
        let lines = run(&mut p, OUT_OF_RANGE_TIME + SEARCH_TIME + 1.0, far, 60.0);
        assert_eq!(lines, ["pursuit: escaped at 40.5 s"]);
        assert_eq!(p.phase, Phase::Escaped);
        // A NaN distance counts as out of range, not as caught.
        let mut p = Pursuit::default();
        run(&mut p, 10.0, f32::NAN, f32::NAN);
        assert!(matches!(p.phase, Phase::Search(_)), "{:?}", p.phase);
    }
}
