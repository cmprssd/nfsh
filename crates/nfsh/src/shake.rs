//! The chase camera's shake on a burst tyre, as Heat's `ChaseCamera_BurstTiresShake`
//! prefab wires it (`frostbite::camera_shake`, FORMATS "The chase camera's shake"):
//! a burst holds the shake on for [`BurstShake::hold`] seconds (another burst restarts
//! the hold), its scale eased to and from full by the damper's time, and the scale
//! sizes a smooth noise on the camera's target, which turns the camera that way.

use frostbite::camera_shake::BurstShake;
use nfsh_render::Camera;

/// The noise repeats after this many of its cycles, so its clock stays small.
const PERIOD: u32 = 1024;

/// The shake's state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shake {
    pub of: BurstShake,
    /// Seconds the shake is still held on.
    held: f32,
    /// The noise's scale now, 0 to 1.
    pub scale: f32,
    /// The noise's clock, seconds, wrapped every [`PERIOD`] cycles.
    time: f32,
}

impl Shake {
    pub fn new(of: BurstShake) -> Self {
        Self {
            of,
            held: 0.0,
            scale: 0.0,
            time: 0.0,
        }
    }

    /// A tyre burst: the shake is held on from now (the prefab's flag set true and its
    /// delay restarted).
    pub fn burst(&mut self) {
        self.held = self.of.hold;
    }

    /// `dt` seconds on: the scale eases towards 1 while held, else towards 0.
    pub fn step(&mut self, dt: f32) {
        if !(dt.is_finite() && dt > 0.0) {
            return;
        }
        let target = if self.held > 0.0 { 1.0 } else { 0.0 };
        self.held = (self.held - dt).max(0.0);
        let ease = if self.of.damp > 0.0 {
            1.0 - (-dt / self.of.damp).exp()
        } else {
            1.0
        };
        self.scale += (target - self.scale) * ease;
        // Settled: exactly still, so a camera without a burst is never moved.
        if target == 0.0 && self.scale < 1e-4 {
            self.scale = 0.0;
        }
        let period = PERIOD as f32 / self.of.frequency;
        self.time = (self.time + dt) % period;
    }

    /// Where the camera's target is moved now, metres along the camera's right, up and
    /// forward (each axis its own noise).
    pub fn offset(&self) -> [f32; 3] {
        if self.scale == 0.0 {
            return [0.0; 3];
        }
        let x = self.time * self.of.frequency;
        [0u32, 1, 2].map(|axis| {
            let n = octaves(x, axis, self.of.octaves, self.of.roughness);
            self.of.magnitude[axis as usize] * self.scale * n
        })
    }

    /// Turns `camera`, looking at a target `distance` metres away, towards where the
    /// target is moved; the move along the view changes nothing.
    pub fn aim(&self, camera: &mut Camera, distance: f32) {
        let [right, up, _] = self.offset();
        if distance > 0.0 {
            camera.yaw = (camera.yaw + right.atan2(distance).to_degrees()).rem_euclid(360.0);
            camera.pitch += up.atan2(distance).to_degrees();
        }
    }
}

/// `octaves` of [`noise`] at `x` cycles on `axis`, each twice the frequency of the one
/// before and `roughness` of its weight, scaled back to -1 to 1.
fn octaves(x: f32, axis: u32, octaves: u32, roughness: f32) -> f32 {
    let (mut sum, mut weight, mut total, mut f) = (0.0, 1.0, 0.0, 1.0);
    for o in 0..octaves.max(1) {
        sum += weight * noise(x * f, axis * 8 + o);
        total += weight;
        weight *= roughness;
        f *= 2.0;
    }
    if total > 0.0 { sum / total } else { 0.0 }
}

/// Smooth gradient noise at `x` cycles from `seed`'s gradients, -1 to 1, 0 at every
/// whole cycle and repeating every [`PERIOD`] cycles.
fn noise(x: f32, seed: u32) -> f32 {
    let i = x.floor();
    let t = x - i;
    let i = i as i64;
    let g = |k: i64| {
        let k = k.rem_euclid(i64::from(PERIOD)) as u32;
        let h = (k ^ seed.wrapping_mul(0x9e37_79b9)).wrapping_mul(0x85eb_ca6b);
        let h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
        let h = h ^ (h >> 16);
        // -1 to 1.
        (h as f32 / u32::MAX as f32) * 2.0 - 1.0
    };
    let (a, b) = (g(i) * t, g(i + 1) * (t - 1.0));
    let fade = t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    // A 1D gradient noise reaches at most half its gradient.
    2.0 * (a + (b - a) * fade)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The prefab's values (`camera_shake`'s store test reads them).
    const HEAT: BurstShake = BurstShake {
        magnitude: [0.2; 3],
        frequency: 30.0,
        octaves: 1,
        roughness: 0.01,
        hold: 0.1,
        damp: 0.05,
    };

    #[test]
    fn a_burst_shakes_briefly_then_the_camera_is_still() {
        let dt = 1.0 / 120.0;
        let mut s = Shake::new(HEAT);
        for _ in 0..240 {
            s.step(dt);
        }
        assert_eq!((s.scale, s.offset()), (0.0, [0.0; 3]));
        s.burst();
        let (mut peak, mut moved) = (0.0f32, 0.0f32);
        let mut shaking = 0;
        for _ in 0..120 {
            s.step(dt);
            peak = peak.max(s.scale);
            moved = moved.max(s.offset().iter().fold(0.0, |m, v| m.max(v.abs())));
            shaking += usize::from(s.scale > 0.0);
        }
        // Held 0.1 s, eased in 0.05 s: near full, then still within a second.
        assert!(peak > 0.8 && peak < 1.0, "{peak}");
        assert!(moved > 0.05 && moved <= 0.2, "{moved}");
        assert!(shaking > 24 && shaking < 120, "{shaking}");
        assert_eq!(s.offset(), [0.0; 3]);
    }

    #[test]
    fn another_burst_holds_the_shake_on() {
        let dt = 1.0 / 120.0;
        let mut s = Shake::new(HEAT);
        s.burst();
        for k in 0..60 {
            // The rear tyres meet the strip a moment after the front.
            if k == 10 {
                s.burst();
            }
            s.step(dt);
        }
        let mut once = Shake::new(HEAT);
        once.burst();
        for _ in 0..60 {
            once.step(dt);
        }
        assert!(s.scale > once.scale);
    }

    #[test]
    fn the_noise_is_smooth_and_within_its_reach() {
        let mut last = noise(0.0, 0);
        assert_eq!(last, 0.0);
        for k in 1..20_000 {
            let x = k as f32 / 1000.0;
            for seed in 0..3 {
                let n = noise(x, seed);
                assert!((-1.0..=1.0).contains(&n), "{x} {n}");
            }
            let n = noise(x, 0);
            assert!((n - last).abs() < 0.01, "{x}");
            last = n;
        }
        // Repeats every PERIOD cycles.
        assert!((noise(3.3, 1) - noise(3.3 + PERIOD as f32, 1)).abs() < 1e-3);
    }

    #[test]
    fn the_camera_turns_towards_the_moved_target() {
        let mut s = Shake::new(HEAT);
        let mut camera = Camera::new([0.0; 3], 10.0, -10.0, 64, 64);
        s.aim(&mut camera, 7.4);
        assert_eq!((camera.yaw, camera.pitch), (10.0, -10.0));
        s.burst();
        for _ in 0..7 {
            s.step(1.0 / 120.0);
        }
        let [right, up, _] = s.offset();
        s.aim(&mut camera, 7.4);
        assert!((camera.yaw - 10.0 - right.atan2(7.4).to_degrees()).abs() < 1e-4);
        assert!((camera.pitch + 10.0 - up.atan2(7.4).to_degrees()).abs() < 1e-4);
        // At most 0.2 m at 7.4 m: under 2 degrees.
        assert!((camera.yaw - 10.0).abs() < 2.0 && (camera.pitch + 10.0).abs() < 2.0);
    }
}
