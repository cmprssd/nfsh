//! `view --drive --cop`: a police car chasing the driven car. The cop drives on the same
//! physics as the player ([`crate::drive::Car::step`]), its pedals and steering set
//! each tick by a simple pursuit controller ([`chase`]): steer toward the target, and
//! hold a speed that closes the gap down to [`FOLLOW`] metres behind it. Heat's own
//! pursuit AI (`gameplay/cops/aichaseprefab` and the heat escalation tables) is read in
//! a later step; see DECISIONS "2026-12-04: The first police car".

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

/// What the cop holds this tick to chase `target`: steering toward it, the throttle or
/// brake to reach the target's speed plus [`CLOSING`] for each metre past [`FOLLOW`],
/// slower where it must turn round. It never brakes from a stop (that would put it in
/// reverse).
pub fn chase(cop: &Car, h: &Handling, target: &Car) -> Input {
    let (dx, dz) = (
        target.position[0] - cop.position[0],
        target.position[2] - cop.position[2],
    );
    let gap = dx.hypot(dz);
    // As the heading: degrees from +z towards +x; steering right turns that way.
    let off = wrapped(dx.atan2(dz).to_degrees() - cop.heading);
    let steer = (off / FULL_LOCK_AT).clamp(-1.0, 1.0);
    let mut wanted = (target.speed.max(0.0) + CLOSING * (gap - FOLLOW)).clamp(0.0, h.top_speed);
    if off.abs() > WIDE {
        wanted = wanted.min(TURNING);
    }
    let error = wanted - cop.speed;
    let brake = if cop.speed.abs() < STOPPED {
        0.0
    } else {
        (-error / PEDAL).clamp(0.0, 1.0)
    };
    let input = Input {
        throttle: (error / PEDAL).clamp(0.0, 1.0),
        brake,
        steer,
    };
    if input.steer.is_finite() && input.throttle.is_finite() && input.brake.is_finite() {
        input
    } else {
        Input::default()
    }
}

/// The pursuit's clock and when it last said how far the cop is.
#[derive(Debug, Clone, Default)]
pub struct Pursuit {
    pub ticks: u64,
    reported: u64,
}

impl Pursuit {
    /// The line that says the pursuit has started, the cop `gap` metres off.
    pub fn start_line(&self, car: &str, gap: f32) -> String {
        format!("pursuit: started, {car} {gap:.0} m behind")
    }

    /// One [`TICK`] with the cop `gap` metres from the target: a line every
    /// [`REPORT_EVERY`] seconds saying how far.
    pub fn tick(&mut self, gap: f32) -> Option<String> {
        self.ticks += 1;
        let every = (REPORT_EVERY / f64::from(TICK)).round() as u64;
        if self.ticks - self.reported < every {
            return None;
        }
        self.reported = self.ticks;
        let t = self.ticks as f64 * f64::from(TICK);
        Some(format!("pursuit: {t:.0} s, cop {gap:.1} m away"))
    }
}

#[cfg(test)]
mod tests {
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
    fn the_pedals_stay_in_range_and_a_stopped_cop_never_brakes() {
        let h = handling();
        let cop = Car::new([0.0, 0.0, 0.0], 0.0);
        // Right on top of it: it wants to be slower than standing still.
        let target = Car::new([0.0, 0.0, 1.0], 180.0);
        let i = chase(&cop, &h, &target);
        assert_eq!(i.brake, 0.0);
        let far = Car::new([500.0, 0.0, 0.0], 0.0);
        let i = chase(&cop, &h, &far);
        // Off to its right: full lock, and off at no more than turning speed.
        assert_eq!((i.throttle, i.steer), (1.0, 1.0));
        let mut nan = Car::new([f32::NAN, 0.0, 0.0], 0.0);
        nan.speed = f32::NAN;
        assert_eq!(chase(&cop, &h, &nan), Input::default());
    }

    #[test]
    fn the_distance_is_said_every_few_seconds() {
        let mut p = Pursuit::default();
        let every = (REPORT_EVERY / f64::from(TICK)).round() as usize;
        let lines: Vec<String> = (0..every * 2 + 1).filter_map(|_| p.tick(12.34)).collect();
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
}
