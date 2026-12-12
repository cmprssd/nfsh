//! The rain heard, as Heat's weather patches play it (frostbite::rain_sound): the
//! world's rain bed, its light recording crossfaded into its medium one and its level
//! following half the rain, eased; and the rain hitting the car, light into medium by
//! how hard it rains, louder the harder and quieter the faster the car goes, silent
//! while dry. Both follow the weather's eased amount, so they fade in and out with it.
//! Rendered into a buffer beside the engine, so a test can listen without a device.

use frostbite::engine_patch::db_to_gain;
use frostbite::rain_sound::{BED_RATE, RainSound};

use crate::effects::{Loop, SMOOTHING};
use crate::engine::CROSSFADE;
use crate::sirens::{ENGINE_LEVEL, ENGINE_LOUDNESS};

/// The rain's two patches, playing.
pub struct Rain {
    sound: RainSound,
    bed: [Loop; 2],
    hits: Vec<Loop>,
    /// The bed's level as eased toward half the rain, 0 to 1.
    level: f32,
    /// Each patch's level at 0 dB: its loudness against the engine's.
    bed_gain: f32,
    hit_gain: f32,
    /// The hits' gains for this buffer, one a recording, kept between buffers (no
    /// allocation on the sound thread).
    gains: Vec<f32>,
    out_rate: f32,
}

impl Rain {
    pub fn new(mut sound: RainSound, out_rate: u32) -> Self {
        let empty = || frostbite::audio::Wave {
            rate: 1,
            samples: Vec::new(),
        };
        let bed = std::mem::replace(&mut sound.bed, [empty(), empty()]).map(Loop::new);
        let hits: Vec<Loop> = std::mem::take(&mut sound.hits)
            .into_iter()
            .map(Loop::new)
            .collect();
        let finite = |g: f32| if g.is_finite() { g } else { 0.0 };
        Self {
            bed_gain: finite(ENGINE_LEVEL * db_to_gain(sound.bed_loudness - ENGINE_LOUDNESS)),
            hit_gain: finite(ENGINE_LEVEL * db_to_gain(sound.hit_loudness - ENGINE_LOUDNESS)),
            gains: vec![0.0; hits.len()],
            sound,
            bed,
            hits,
            level: 0.0,
            out_rate: out_rate.max(1) as f32,
        }
    }

    /// Adds into `out` (mono) the rain at `rain` (the weather's eased amount, 0 to 1)
    /// heard from a car at `speed` m/s.
    pub fn render(&mut self, rain: f32, speed: f32, out: &mut [f32]) {
        let r = self.out_rate;
        let rain = if rain.is_finite() {
            rain.clamp(0.0, 1.0)
        } else {
            0.0
        };
        // The bed's level moves toward its target at the graph's filter's rate.
        let step = BED_RATE * out.len() as f32 / r;
        let target = RainSound::bed_level(rain);
        self.level += (target - self.level).clamp(-step, step);
        let [light, medium] = self.sound.bed_gains(rain).map(|g| g * self.level);
        self.sound.hit_gains(rain, speed, &mut self.gains);
        let follow = 1.0 - (-1.0 / (SMOOTHING * r)).exp();
        let fade = 1.0 / (CROSSFADE * r);
        for o in out.iter_mut() {
            let [a, b] = &mut self.bed;
            let mut mix =
                a.next(light, 1.0, r, follow, fade) + b.next(medium, 1.0, r, follow, fade);
            mix *= self.bed_gain;
            let mut hit = 0.0;
            for (l, &g) in self.hits.iter_mut().zip(&self.gains) {
                hit += l.next(g, 1.0, r, follow, fade);
            }
            *o += mix + self.hit_gain * hit;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frostbite::audio::Wave;
    use frostbite::engine_patch::Fade;

    /// A second of noise-like tone at 24 kHz, full scale.
    fn tone(hz: f32) -> Wave {
        let rate = 24_000;
        let samples = (0..rate)
            .map(|i| {
                ((i as f32 * hz / rate as f32 * std::f32::consts::TAU).sin() * 32_000.0) as i16
            })
            .collect();
        Wave { rate, samples }
    }

    fn rain() -> Rain {
        let fade = |begin, end| Fade {
            begin,
            end,
            amplitude: 1.0,
        };
        let sound = RainSound {
            bed: [tone(200.0), tone(300.0)],
            bed_fade: [0.0, 0.5],
            hits: vec![tone(500.0), tone(700.0)],
            group_wave: vec![0, 1, 1],
            fades: vec![fade(0.0, 0.5), fade(0.5, 1.0), fade(2.0, 3.0)],
            group_db: vec![0.0; 3],
            amount_db: [0.0, 1.0, -12.0, 0.0],
            speed_db: [20.0, 100.0, 0.0, -18.0],
            bed_loudness: 70.0,
            hit_loudness: 75.0,
        };
        Rain::new(sound, 48_000)
    }

    fn rms(s: &[f32]) -> f32 {
        (s.iter().map(|x| x * x).sum::<f32>() / s.len().max(1) as f32).sqrt()
    }

    /// The rain at `amount` and `speed` for `seconds`, the last half second's level.
    fn heard(r: &mut Rain, amount: f32, speed: f32, seconds: f32) -> f32 {
        let buffers = (seconds * 48_000.0 / 480.0) as usize;
        let mut all = Vec::new();
        for _ in 0..buffers {
            let mut b = vec![0.0; 480];
            r.render(amount, speed, &mut b);
            all.extend(b);
        }
        rms(&all[all.len().saturating_sub(24_000)..])
    }

    #[test]
    fn dry_is_silent_and_the_rain_rises_with_its_amount() {
        let mut r = rain();
        assert_eq!(heard(&mut r, 0.0, 0.0, 1.0), 0.0);
        let drizzle = heard(&mut r, 0.3, 0.0, 2.0);
        let downpour = heard(&mut r, 1.0, 0.0, 2.0);
        assert!(
            drizzle > 0.0 && downpour > 1.5 * drizzle,
            "{drizzle} {downpour}"
        );
        // Stopped, it fades out.
        assert!(heard(&mut r, 0.0, 0.0, 2.0) < 1e-4);
    }

    #[test]
    fn the_hits_are_quieter_at_speed_and_nothing_breaks_it() {
        let mut r = rain();
        let still = heard(&mut r, 1.0, 0.0, 2.0);
        let fast = heard(&mut r, 1.0, 100.0 / 2.236_936_3, 2.0);
        assert!(fast < still, "{fast} {still}");
        for bad in [f32::NAN, f32::INFINITY, -1.0, 5.0] {
            let mut b = vec![0.0; 480];
            r.render(bad, bad, &mut b);
            assert!(b.iter().all(|x| x.is_finite() && x.abs() < 1.0));
        }
    }
}
