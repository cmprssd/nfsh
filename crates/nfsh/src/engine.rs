//! The driven car's engine sound, made from its recordings (frostbite::audio): each
//! Octane layer plays the grain (one engine cycle) recorded nearest the engine's rpm,
//! pitched to it exactly, cycle after cycle; the throttle blends the layers recorded
//! accelerating with those recorded off the throttle, and near idle the idle recordings
//! take over. Rendered into a buffer, so a test can listen without a sound device.

use frostbite::audio::{EngineSound, Octane, Pedal, Wave};

/// Seconds a jump between grains, or an idle recording's loop, crossfades over.
pub(crate) const CROSSFADE: f32 = 0.004;
/// Seconds the throttle and rpm take to move about two thirds of the way to a new
/// value: the car steps at 120 Hz, the sound at the device's rate.
const SMOOTHING: f32 = 0.03;
/// How far a layer is pitched beyond the rpm its recordings cover, at most.
const MAX_STRETCH: f32 = 2.0;
/// The level of the mix before it is limited: each layer at full scale is 1.
const LEVEL: f32 = 0.35;

/// A read position in a recording, with the crossfade that follows a jump.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Voice {
    /// Samples into the recording.
    pub(crate) pos: f64,
    /// Where the voice it replaces was, and how far it has faded (1 = gone).
    pub(crate) old: f64,
    pub(crate) fade: f32,
}

impl Voice {
    /// The sample at the voice, crossfaded with the one it replaced.
    pub(crate) fn sample(&self, w: &[i16]) -> f32 {
        let new = at(w, self.pos);
        if self.fade >= 1.0 {
            return new;
        }
        new * self.fade + at(w, self.old) * (1.0 - self.fade)
    }

    /// Moves both positions on by `step` and the fade by `fade_step`.
    pub(crate) fn advance(&mut self, step: f64, fade_step: f32) {
        self.pos += step;
        if self.fade < 1.0 {
            self.old += step;
            self.fade = (self.fade + fade_step).min(1.0);
        }
    }

    /// Jumps to `to`, fading out of where the voice was.
    pub(crate) fn jump(&mut self, to: f64) {
        (self.old, self.pos, self.fade) = (self.pos, to, 0.0);
    }
}

/// Sample `pos` of `w`, between two samples linearly; silence outside it.
pub(crate) fn at(w: &[i16], pos: f64) -> f32 {
    if pos.is_nan() || pos < 0.0 {
        return 0.0;
    }
    let i = pos as usize;
    let frac = (pos - i as f64) as f32;
    let a = w.get(i).copied().unwrap_or(0) as f32;
    let b = w.get(i + 1).copied().unwrap_or(0) as f32;
    (a + (b - a) * frac) / 32768.0
}

/// One Octane layer playing.
struct Layer {
    pedal: Pedal,
    octane: Octane,
    /// Each grain's rpm.
    rpms: Vec<f32>,
    grain: usize,
    voice: Voice,
}

impl Layer {
    fn new(pedal: Pedal, octane: Octane) -> Self {
        let rpms = (0..octane.grains.len() - 1)
            .map(|k| octane.grain_rpm(k))
            .collect();
        let mut layer = Self {
            pedal,
            octane,
            rpms,
            grain: 0,
            voice: Voice {
                fade: 1.0,
                ..Voice::default()
            },
        };
        layer.grain = layer.nearest(0.0);
        layer.voice.pos = f64::from(layer.octane.grains[layer.grain]);
        layer
    }

    /// The grain recorded nearest `rpm`.
    fn nearest(&self, rpm: f32) -> usize {
        (0..self.rpms.len())
            .min_by(|&a, &b| {
                (self.rpms[a] - rpm)
                    .abs()
                    .total_cmp(&(self.rpms[b] - rpm).abs())
            })
            .unwrap_or(0)
    }

    /// The next sample at `rpm`, `out_rate` samples a second: at the end of a grain the
    /// next one is the grain nearest `rpm`, carried on into where it follows, jumped to
    /// where it doesn't.
    fn next(&mut self, rpm: f32, out_rate: f32, fade_step: f32) -> f32 {
        let s = self.voice.sample(&self.octane.wave.samples);
        let stretch = (rpm / self.rpms[self.grain]).clamp(1.0 / MAX_STRETCH, MAX_STRETCH);
        let step = f64::from(stretch * self.octane.wave.rate as f32 / out_rate);
        self.voice.advance(step, fade_step);
        let end = f64::from(self.octane.grains[self.grain + 1]);
        if self.voice.pos >= end {
            let over = self.voice.pos - end;
            let next = self.nearest(rpm);
            if next != self.grain + 1 {
                self.voice.jump(f64::from(self.octane.grains[next]) + over);
            }
            self.grain = next;
        }
        s
    }
}

/// An idle recording looping.
struct Idle {
    wave: Wave,
    voice: Voice,
}

impl Idle {
    fn next(&mut self, stretch: f32, out_rate: f32, fade_step: f32) -> f32 {
        let s = self.voice.sample(&self.wave.samples);
        let step = f64::from(stretch * self.wave.rate as f32 / out_rate);
        self.voice.advance(step, fade_step);
        // Loops back before the end, so the fade reads only the recording.
        let fade_len = f64::from(CROSSFADE * self.wave.rate as f32 * MAX_STRETCH);
        let len = self.wave.samples.len() as f64;
        if self.voice.pos >= len - fade_len && len > 2.0 * fade_len {
            self.voice.jump(self.voice.pos - (len - fade_len));
        }
        s
    }
}

/// The engine sound, rendered at a rate.
pub struct Engine {
    layers: Vec<Layer>,
    idle: Vec<Idle>,
    /// The engine's idle rpm, which the idle recordings are taken to be at, and the
    /// lowest the Octane layers reach: between the two, idle gives way to them.
    idle_rpm: f32,
    octane_rpm: f32,
    out_rate: f32,
    /// The rpm and throttle as smoothed, starting at idle and closed.
    rpm: f32,
    throttle: f32,
}

impl Engine {
    /// The engine of `sound`, idling at `idle_rpm`, rendered `out_rate` samples a
    /// second.
    pub fn new(sound: EngineSound, idle_rpm: f32, out_rate: u32) -> Self {
        let layers: Vec<Layer> = (sound.layers.into_iter())
            .filter(|(_, _, o)| o.grains.len() > 1)
            .map(|(_, pedal, o)| Layer::new(pedal, o))
            .collect();
        let octane_rpm = layers
            .iter()
            .map(|l| l.octane.min_rpm)
            .fold(f32::INFINITY, f32::min);
        let idle = (sound.idle.into_iter())
            .filter(|(_, w)| !w.samples.is_empty())
            .map(|(_, wave)| Idle {
                wave,
                voice: Voice {
                    fade: 1.0,
                    ..Voice::default()
                },
            })
            .collect();
        let idle_rpm = idle_rpm.max(1.0);
        Self {
            layers,
            idle,
            idle_rpm,
            octane_rpm: if octane_rpm.is_finite() {
                octane_rpm.max(idle_rpm + 1.0)
            } else {
                idle_rpm + 1.0
            },
            out_rate: out_rate.max(1) as f32,
            rpm: idle_rpm,
            throttle: 0.0,
        }
    }

    /// Fills `out` (mono, -1 to 1) with the engine at `rpm` with the throttle at
    /// `throttle` (0 to 1).
    pub fn render(&mut self, rpm: f32, throttle: f32, out: &mut [f32]) {
        let rpm = if rpm.is_finite() {
            rpm.clamp(self.idle_rpm, 20_000.0)
        } else {
            self.idle_rpm
        };
        let throttle = if throttle.is_finite() {
            throttle.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let follow = 1.0 - (-1.0 / (SMOOTHING * self.out_rate)).exp();
        let fade_step = 1.0 / (CROSSFADE * self.out_rate);
        let has = |p: Pedal| self.layers.iter().filter(|l| l.pedal == p).count();
        let (accels, decels) = (has(Pedal::Accel), has(Pedal::Decel));
        for o in out.iter_mut() {
            self.rpm += (rpm - self.rpm) * follow;
            self.throttle += (throttle - self.throttle) * follow;
            // Idle below the Octane sweeps, giving way to them across the gap.
            let up =
                ((self.rpm - self.idle_rpm) / (self.octane_rpm - self.idle_rpm)).clamp(0.0, 1.0);
            let idle_weight = if self.idle.is_empty() {
                0.0
            } else {
                1.0 - up * up * (3.0 - 2.0 * up)
            };
            let (accel, decel) = match (accels, decels) {
                (0, _) => (0.0, 1.0),
                (_, 0) => (1.0, 0.0),
                _ => (self.throttle, 1.0 - self.throttle),
            };
            let mut mix = 0.0;
            for l in &mut self.layers {
                let w = match l.pedal {
                    Pedal::Accel => accel / (accels.max(1) as f32).sqrt(),
                    Pedal::Decel => decel / (decels.max(1) as f32).sqrt(),
                };
                mix += l.next(self.rpm, self.out_rate, fade_step) * w * (1.0 - idle_weight);
            }
            let stretch = (self.rpm / self.idle_rpm).clamp(1.0, MAX_STRETCH);
            let n = (self.idle.len().max(1) as f32).sqrt();
            for i in &mut self.idle {
                mix += i.next(stretch, self.out_rate, fade_step) * idle_weight / n;
            }
            *o = (mix * LEVEL).tanh();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An Octane layer sweeping 1,000 to 4,000 rpm at 24 kHz, each grain one cycle of
    /// a sine: one wave per cycle, so the sound's frequency is rpm / 120.
    fn sine_sweep() -> Octane {
        let rate = 24_000.0;
        let (mut grains, mut samples) = (vec![0u32], Vec::new());
        let mut rpm = 1000.0f32;
        while rpm <= 4000.0 {
            let len = (120.0 * rate / rpm).round() as usize;
            samples.extend((0..len).map(|k| {
                ((k as f32 / len as f32 * std::f32::consts::TAU).sin() * 16_000.0) as i16
            }));
            grains.push(samples.len() as u32);
            rpm *= 1.02;
        }
        Octane {
            min_rpm: 1000.0,
            max_rpm: 4000.0,
            noise: false,
            grains,
            wave: Wave {
                rate: 24_000,
                samples,
            },
        }
    }

    /// Rising zero crossings a second in `s` at `rate`.
    fn frequency(s: &[f32], rate: f32) -> f32 {
        let ups = s.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        ups as f32 * rate / s.len() as f32
    }

    /// One second of `e` at `rpm` and full throttle, after half a second to settle.
    fn listen(e: &mut Engine, rpm: f32) -> Vec<f32> {
        let mut out = vec![0.0; 48_000];
        e.render(rpm, 1.0, &mut out[..24_000]);
        e.render(rpm, 1.0, &mut out);
        out
    }

    #[test]
    fn the_sound_is_at_the_engines_rpm() {
        let sound = EngineSound {
            layers: vec![("sweep".into(), Pedal::Accel, sine_sweep())],
            idle: Vec::new(),
        };
        let mut e = Engine::new(sound, 800.0, 48_000);
        for rpm in [1500.0, 2400.0, 3600.0] {
            let f = frequency(&listen(&mut e, rpm), 48_000.0);
            assert!((f - rpm / 120.0).abs() <= 1.0, "{rpm} rpm: {f} Hz");
        }
        // Beyond its sweep, the last grain is pitched up to the rpm.
        let f = frequency(&listen(&mut e, 5000.0), 48_000.0);
        assert!((f - 5000.0 / 120.0).abs() <= 1.0, "{f} Hz");
    }

    #[test]
    fn idle_takes_over_below_the_sweep_and_the_mix_stays_in_range() {
        // An idle recording of a 50 Hz sine, the sweep's lowest grain 1,000 rpm (8.3 Hz).
        let idle = Wave {
            rate: 48_000,
            samples: (0..48_000)
                .map(|k| ((k as f32 / 960.0 * std::f32::consts::TAU).sin() * 16_000.0) as i16)
                .collect(),
        };
        let sound = EngineSound {
            layers: vec![("sweep".into(), Pedal::Accel, sine_sweep())],
            idle: vec![("idle".into(), idle)],
        };
        let mut e = Engine::new(sound, 800.0, 48_000);
        let at_idle = listen(&mut e, 800.0);
        assert!((frequency(&at_idle, 48_000.0) - 50.0).abs() <= 1.0);
        let up = listen(&mut e, 3000.0);
        assert!((frequency(&up, 48_000.0) - 25.0).abs() <= 1.0);
        assert!(at_idle.iter().chain(&up).all(|s| s.abs() <= 1.0));
        // Nonsense in is silence-safe, not a panic or a NaN.
        let mut out = vec![0.0; 100];
        e.render(f32::NAN, f32::INFINITY, &mut out);
        assert!(out.iter().all(|s| s.is_finite()));
    }

    /// The GT-R's engine from the store `NFSH_STORE` points at: its mix's cycle (two
    /// turns, the strongest repeat) shortens as the rpm rises, as long as the rpm says.
    #[test]
    fn the_gtrs_engine_rises_in_pitch_with_rpm() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = frostbite::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let sound = EngineSound::read(&store, frostbite::vehicle::DEFAULT_CAR).unwrap();
        let mut e = Engine::new(sound, 1000.0, 48_000);
        let cycle = |s: &[f32], rpm: f32| {
            let expect = 120.0 * 48_000.0 / rpm;
            let lags = (expect * 0.8) as usize..(expect * 1.25) as usize;
            let s = &s[..24_000];
            lags.max_by(|&a, &b| {
                let r = |lag: usize| s.iter().zip(&s[lag..]).map(|(x, y)| x * y).sum::<f32>();
                r(a).total_cmp(&r(b))
            })
            .unwrap() as f32
        };
        let (low, high) = (listen(&mut e, 2000.0), listen(&mut e, 5000.0));
        let (c_low, c_high) = (cycle(&low, 2000.0), cycle(&high, 5000.0));
        assert!((c_low - 2880.0).abs() < 2880.0 * 0.05, "{c_low}");
        assert!((c_high - 1152.0).abs() < 1152.0 * 0.05, "{c_high}");
        let rms = |s: &[f32]| (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt();
        assert!(
            rms(&low) > 0.02 && rms(&high) > 0.02,
            "{} {}",
            rms(&low),
            rms(&high)
        );
    }
}
