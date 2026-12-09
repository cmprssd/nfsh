//! The driven car's engine sound, made from its recordings (frostbite::audio): each
//! Octane layer plays the grain (one engine cycle) recorded nearest the engine's rpm,
//! pitched to it exactly, cycle after cycle, as loud as the car's sound patch says at
//! that rpm and engine load (frostbite::engine_patch); near idle the idle recordings
//! take over; its one-shots play beside them (`shots`). Rendered into a buffer, so a
//! test can listen without a sound device.

use frostbite::audio::{EngineSound, Octane, Wave};
use frostbite::engine_patch::{EngineMix, ExhaustFilters, LayerMix, RaceCurve};

use crate::exhaust_fx::ExhaustFx;
use crate::shots::Player;

/// Seconds a jump between grains, or an idle recording's loop, crossfades over.
pub(crate) const CROSSFADE: f32 = 0.004;
/// Seconds the throttle and rpm take to move about two thirds of the way to a new
/// value: the car steps at 120 Hz, the sound at the device's rate.
const SMOOTHING: f32 = 0.03;
/// How far a layer is pitched beyond the rpm its recordings cover, at most.
const MAX_STRETCH: f32 = 2.0;
/// The level of the mix before it is limited: each layer at full scale and 0 dB is 1.
const LEVEL: f32 = 0.5;
/// Samples between two readings of the patch's curves; the gains slide between them.
const CONTROL: usize = 32;
/// How fast the intake follows the throttle, as the patch's low-pass (Hz).
const INTAKE_HZ: f32 = 10.0;
/// The car's speed (m/s) at which the patch's speed term is full, and that term at full:
/// half of (speed / 60) to the fourth power is added to the engine load.
const LOAD_SPEED: f32 = 60.0;
const LOAD_BY_SPEED: f32 = 0.5;

/// The engine load the patch is given, -1 to 1, before it is slewed: the throttle when
/// it is open, overrun (-1) when it is shut (decided by Claude, pending review: Heat's
/// game code sets it), plus half of the car's speed `speed` (m/s, either way) over 60,
/// held at 1, to the fourth power, as the patch adds it, so the overrun is softer at
/// speed.
fn load_target(throttle: f32, speed: f32) -> f32 {
    let pedal = if throttle > 0.0 { throttle } else { -1.0 };
    let by_speed = (speed.abs() / LOAD_SPEED).clamp(0.0, 1.0);
    let by_speed = if by_speed.is_nan() { 0.0 } else { by_speed };
    (pedal + LOAD_BY_SPEED * by_speed.powi(4)).clamp(-1.0, 1.0)
}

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

/// Which of the graph's buses a recording plays through: the exhaust's tone (the
/// tone's EQ), its noise (the timbre's shelf), both then the resonance's comb; or the
/// rest (engine and intake), untouched by the exhaust customisation.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Bus {
    Tone,
    Noise,
    Other,
}

impl Bus {
    /// The bus of the recording named `leaf` (`…_accel_exh_noise`, `…_idle_exh`).
    fn of(leaf: &str) -> Self {
        let words: Vec<&str> = leaf.split('_').collect();
        match (words.contains(&"exh"), words.contains(&"noise")) {
            (true, true) => Self::Noise,
            (true, false) => Self::Tone,
            _ => Self::Other,
        }
    }
}

/// One Octane layer playing.
struct Layer {
    mix: LayerMix,
    bus: Bus,
    /// Its exhaust noise tier's weight (1 when it is no tier's).
    weight: f32,
    /// Its gain now, and how much it moves each sample towards the next reading.
    gain: f32,
    step: f32,
    octane: Octane,
    /// Each grain's rpm.
    rpms: Vec<f32>,
    grain: usize,
    voice: Voice,
}

impl Layer {
    fn new(mix: LayerMix, bus: Bus, weight: f32, octane: Octane) -> Self {
        let rpms = (0..octane.grains.len() - 1)
            .map(|k| octane.grain_rpm(k))
            .collect();
        let mut layer = Self {
            mix,
            bus,
            weight,
            gain: 0.0,
            step: 0.0,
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
    mix: LayerMix,
    bus: Bus,
    gain: f32,
    step: f32,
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
    /// The patch's rpm range, fades, idle pitch and load rates.
    mix: EngineMix,
    /// The lowest rpm taken, the tuning's idle, and the rpm its limiter holds at.
    idle_rpm: f32,
    max_rpm: f32,
    /// The pops, backfires, limiter clicks and ignition.
    shots: Player,
    out_rate: f32,
    /// The rpm as smoothed, the engine load (-1 to 1) as it follows the throttle, the
    /// intake's throttle as low-passed, and samples left until the next reading.
    rpm: f32,
    load: f32,
    intake: f32,
    countdown: usize,
    /// The car's speed, m/s, as last set.
    speed: f32,
    /// The exhaust customisation's filters, as the patch sets them, and at the
    /// player's setting (stock until `set_custom`).
    filters: ExhaustFilters,
    fx: ExhaustFx,
}

impl Engine {
    /// The engine of `sound`, idling at `idle_rpm`, its limiter at `max_rpm`, rendered
    /// `out_rate` samples a second. A recording the patch has no mix for plays at 0 dB
    /// whatever the load.
    pub fn new(sound: EngineSound, idle_rpm: f32, max_rpm: f32, out_rate: u32) -> Self {
        let mut mix = sound.mix;
        let shots = Player::new(
            std::mem::take(&mut mix.shots),
            sound.shots,
            out_rate.max(1) as f32,
        );
        let even = LayerMix {
            db: 0.0,
            rpm_db: Vec::new(),
            load: RaceCurve::constant(1.0),
            by_throttle: false,
        };
        let of = |name: &str| mix.layer(name).cloned().unwrap_or_else(|| even.clone());
        let layers: Vec<Layer> = (sound.layers.into_iter())
            .filter(|(_, _, o)| o.grains.len() > 1)
            .map(|(name, _, o)| {
                let weight = mix.noise.weight_of(&name, mix.noise.control);
                Layer::new(of(&name), Bus::of(&name), weight, o)
            })
            .collect();
        let idle = (sound.idle.into_iter())
            .filter(|(_, w)| !w.samples.is_empty())
            .map(|(name, wave)| Idle {
                mix: of(&name),
                bus: Bus::of(&name),
                gain: 0.0,
                step: 0.0,
                wave,
                voice: Voice {
                    fade: 1.0,
                    ..Voice::default()
                },
            })
            .collect();
        let idle_rpm = if idle_rpm.is_finite() {
            idle_rpm.max(1.0)
        } else {
            1.0
        };
        let max_rpm = if max_rpm.is_finite() {
            max_rpm
        } else {
            f32::INFINITY
        };
        let filters = mix.filters.clone();
        let fx = ExhaustFx::new(&filters.stages(0.0, 0.0, 0.0), out_rate.max(1) as f32);
        Self {
            filters,
            fx,
            layers,
            idle,
            mix,
            idle_rpm,
            max_rpm,
            shots,
            out_rate: out_rate.max(1) as f32,
            rpm: idle_rpm,
            load: -1.0,
            intake: 0.0,
            countdown: 0,
            speed: 0.0,
        }
    }

    /// Starts the engine: the ignition plays.
    pub fn start(&mut self) {
        self.shots.ignite();
    }

    /// Sets the car's speed, m/s, which the engine load takes from the next render on.
    pub fn set_speed(&mut self, speed: f32) {
        self.speed = speed;
    }

    /// Sets Heat's exhaust customisation, 0 (stock, no pops) to 1: how often the car
    /// pops and backfires, and how loud.
    pub fn set_overrun(&mut self, custom: f32) {
        self.shots.custom = if custom.is_finite() {
            custom.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    /// Sets Heat's exhaust customisation's `timbre`, `tone` and `resonance` (each 0
    /// stock to 1) on the exhaust's filters: the tone's EQ, the timbre's shelf and the
    /// resonance's comb. (Which noise tiers play by the timbre is settled when the sound
    /// is read.)
    pub fn set_custom(&mut self, timbre: f32, tone: f32, resonance: f32) {
        self.fx.set(&self.filters.stages(timbre, tone, resonance));
    }

    /// The rpm as the patch counts it: 0 at its idle, 1 at its top.
    fn normalised(&self, rpm: f32) -> f32 {
        ((rpm - self.mix.idle_rpm) / (self.mix.max_rpm - self.mix.idle_rpm)).clamp(0.0, 1.0)
    }

    /// Reads the patch's curves at the rpm and load now, and sets every layer's gain
    /// sliding to them over the next `CONTROL` samples.
    fn read_gains(&mut self) {
        let rpm = self.normalised(self.rpm);
        let fade_in = self.mix.fade_in.at(rpm).max(0.0);
        let idle_fade = self.mix.idle_fade.at(rpm).max(0.0);
        let (load, intake) = (self.load, self.intake);
        let n = CONTROL as f32;
        for l in &mut self.layers {
            let to = l.mix.gain(rpm, load, intake) * fade_in * l.weight;
            l.step = (to - l.gain) / n;
        }
        for i in &mut self.idle {
            let to = i.mix.gain(rpm, 1.0, 1.0) * idle_fade;
            i.step = (to - i.gain) / n;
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
        let target = load_target(throttle, self.speed);
        let dt = 1.0 / self.out_rate;
        let follow = 1.0 - (-dt / SMOOTHING).exp();
        let intake_follow = 1.0 - (-dt * std::f32::consts::TAU * INTAKE_HZ).exp();
        let fade_step = 1.0 / (CROSSFADE * self.out_rate);
        let (up, down) = (self.mix.load_attack * dt, self.mix.load_release * dt);
        // The limiter holds when the throttle is open at its rpm (within a percent).
        let limiter = throttle > 0.0 && rpm >= self.max_rpm * 0.99;
        for o in out.iter_mut() {
            self.rpm += (rpm - self.rpm) * follow;
            self.load += (target - self.load).clamp(-down, up);
            self.intake += (throttle.min(self.load) - self.intake) * intake_follow;
            if self.countdown == 0 {
                self.read_gains();
                self.countdown = CONTROL;
            }
            self.countdown -= 1;
            // Each recording on its bus: [rest, exhaust tone, exhaust noise].
            let mut buses = [0.0f32; 3];
            let slot = |b: Bus| match b {
                Bus::Other => 0,
                Bus::Tone => 1,
                Bus::Noise => 2,
            };
            for l in &mut self.layers {
                l.gain += l.step;
                buses[slot(l.bus)] += l.next(self.rpm, self.out_rate, fade_step) * l.gain;
            }
            // An idle recording rises in pitch with the rpm, at twice the patch's
            // idle by `idle_pitch` of its own.
            let ratio = (self.rpm / self.mix.idle_rpm).clamp(1.0, 2.0);
            let stretch = (1.0 + (ratio - 1.0) * self.mix.idle_pitch).clamp(1.0, MAX_STRETCH);
            for i in &mut self.idle {
                i.gain += i.step;
                buses[slot(i.bus)] += i.next(stretch, self.out_rate, fade_step) * i.gain;
            }
            let exhaust = self.fx.tone(buses[1]) + self.fx.noise(buses[2]);
            let mut mix = buses[0] + self.fx.bus(exhaust);
            let norm = self.normalised(self.rpm);
            mix += self.shots.next(norm, target, limiter);
            *o = (mix * LEVEL).tanh();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frostbite::audio::Pedal;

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
        listen_at(e, rpm, 1.0)
    }

    fn listen_at(e: &mut Engine, rpm: f32, throttle: f32) -> Vec<f32> {
        let mut out = vec![0.0; 48_000];
        e.render(rpm, throttle, &mut out[..24_000]);
        e.render(rpm, throttle, &mut out);
        out
    }

    /// A patch for the tests: 800 to 4,000 rpm, the sweeps fading in and the idle out
    /// over the first tenth, every layer at 0 dB whatever the load.
    fn mix() -> EngineMix {
        let mut m = EngineMix::even(800.0, 4000.0);
        m.fade_in = RaceCurve::line([0.0, 0.1], 0.0, 1.0);
        m.idle_fade = RaceCurve::line([0.0, 0.1], 1.0, 0.0);
        m
    }

    /// The amplitude of the `hz` sine in `s` at `rate`.
    fn amplitude(s: &[f32], rate: f32, hz: f32) -> f32 {
        let w = std::f32::consts::TAU * hz / rate;
        let (re, im) = s
            .iter()
            .enumerate()
            .fold((0.0f64, 0.0f64), |(re, im), (k, x)| {
                let a = f64::from(w) * k as f64;
                (re + f64::from(*x) * a.cos(), im + f64::from(*x) * a.sin())
            });
        (2.0 * (re * re + im * im).sqrt() / s.len() as f64) as f32
    }

    #[test]
    fn the_sound_is_at_the_engines_rpm() {
        let sound = EngineSound {
            layers: vec![("sweep".into(), Pedal::Accel, sine_sweep())],
            idle: Vec::new(),
            mix: mix(),
            shots: Default::default(),
        };
        let mut e = Engine::new(sound, 800.0, 4000.0, 48_000);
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
            mix: mix(),
            shots: Default::default(),
        };
        let mut e = Engine::new(sound, 800.0, 4000.0, 48_000);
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

    /// The engine load follows the throttle and each layer is as loud as its load
    /// curve says: an accelerating layer (one wave a cycle) rising with the load, a
    /// decelerating one (two waves a cycle) falling.
    #[test]
    fn each_layer_follows_its_load_curve() {
        let mut twice = sine_sweep();
        for w in twice.grains.windows(2) {
            let (a, b) = (w[0] as usize, w[1] as usize);
            for (k, s) in twice.wave.samples[a..b].iter_mut().enumerate() {
                let phase = k as f32 / (b - a) as f32 * 2.0 * std::f32::consts::TAU;
                *s = (phase.sin() * 16_000.0) as i16;
            }
        }
        let mut m = mix();
        let by_load = |from: f32, to: f32| LayerMix {
            db: 0.0,
            rpm_db: Vec::new(),
            load: RaceCurve::line([-1.0, 1.0], from, to),
            by_throttle: false,
        };
        assert!(m.insert("car_accel_eng_tone", by_load(0.0, 1.0)));
        assert!(m.insert("car_decel_eng_tone", by_load(1.0, 0.0)));
        let sound = EngineSound {
            layers: vec![
                ("car_accel_eng_tone".into(), Pedal::Accel, sine_sweep()),
                ("car_decel_eng_tone".into(), Pedal::Decel, twice),
            ],
            idle: Vec::new(),
            mix: m,
            shots: Default::default(),
        };
        let mut e = Engine::new(sound, 800.0, 4000.0, 48_000);
        let rpm = 2400.0;
        let (one, two) = (rpm / 120.0, rpm / 60.0);
        let levels = |s: &[f32]| (amplitude(s, 48_000.0, one), amplitude(s, 48_000.0, two));
        // Full throttle: load 1, the accelerating layer alone.
        let (a, d) = levels(&listen_at(&mut e, rpm, 1.0));
        assert!(a > 0.05 && d < a * 0.02, "{a} {d}");
        // Half throttle: load 0.5, three quarters against a quarter.
        let (a, d) = levels(&listen_at(&mut e, rpm, 0.5));
        assert!((a / d - 3.0).abs() < 0.3, "{a} {d}");
        // Shut: overrun, load -1, the decelerating layer alone.
        let (a, d) = levels(&listen_at(&mut e, rpm, 0.0));
        assert!(d > 0.05 && a < d * 0.02, "{a} {d}");
        // Shut at 60 m/s: load -0.5, a quarter against three quarters.
        e.set_speed(60.0);
        let (a, d) = levels(&listen_at(&mut e, rpm, 0.0));
        assert!((d / a - 3.0).abs() < 0.3, "{a} {d}");
    }

    /// The exhaust customisation's filters reach the exhaust and only it: at stock the
    /// sound is as without them; the tone's peak lifts an exhaust tone on it, and an
    /// engine recording is left alone.
    #[test]
    fn the_exhaust_filters_take_the_exhaust_alone() {
        let mut m = mix();
        // The tone's fundamental onto 20..40 Hz, so 2,400 rpm (a 20 Hz grain) sits on
        // its peak at tone 0.
        m.filters.tone_hz = [20.0, 40.0];
        let sound = |name: &str| EngineSound {
            layers: vec![(name.into(), Pedal::Accel, sine_sweep())],
            idle: Vec::new(),
            mix: m.clone(),
            shots: Default::default(),
        };
        let rpm = 2400.0;
        let level = |name: &str, custom: Option<[f32; 3]>| {
            let mut e = Engine::new(sound(name), 800.0, 4000.0, 48_000);
            if let Some([t, n, r]) = custom {
                e.set_custom(t, n, r);
            }
            amplitude(&listen(&mut e, rpm), 48_000.0, rpm / 120.0)
        };
        let exh = "car_accel_exh";
        assert_eq!(level(exh, None), level(exh, Some([0.0; 3])));
        // Tone 0.1: its level on, the fundamental 20.2 Hz, 9 dB up there.
        let (stock, toned) = (level(exh, None), level(exh, Some([0.0, 0.1, 0.0])));
        assert!(toned > stock * 1.5, "{stock} {toned}");
        let eng = "car_accel_eng";
        assert_eq!(level(eng, None), level(eng, Some([1.0, 1.0, 1.0])));
    }

    /// The exhaust noise's tiers crossfade by the patch's control: a quarter of the way
    /// from the car's own (one wave a cycle) to the sport ramp (two), three to one.
    #[test]
    fn the_noise_tiers_crossfade_by_the_control() {
        use frostbite::engine_patch::{Fade, NoiseTiers};
        let mut twice = sine_sweep();
        for w in twice.grains.windows(2) {
            let (a, b) = (w[0] as usize, w[1] as usize);
            for (k, s) in twice.wave.samples[a..b].iter_mut().enumerate() {
                let phase = k as f32 / (b - a) as f32 * 2.0 * std::f32::consts::TAU;
                *s = (phase.sin() * 16_000.0) as i16;
            }
        }
        let fade = |begin: f32, end: f32| Fade {
            begin,
            end,
            amplitude: 1.0,
        };
        let mut m = mix();
        m.noise = NoiseTiers {
            accel: [
                Some("cars/car/octanedata/car_accel_exh_noise".into()),
                Some("cars/customized_noise_ramps/sport_accel_exh_noise".into()),
                Some("cars/customized_noise_ramps/race_accel_exh_noise".into()),
            ],
            decel: [None, None, None],
            fades: vec![fade(0.0, 0.5), fade(0.5, 1.0), fade(1.0, 2.0)],
            tier: 0.125,
            control: 0.125,
        };
        let sound = EngineSound {
            layers: vec![
                ("car_accel_exh_noise".into(), Pedal::Accel, sine_sweep()),
                ("sport_accel_exh_noise".into(), Pedal::Accel, twice),
            ],
            idle: Vec::new(),
            mix: m,
            shots: Default::default(),
        };
        let mut e = Engine::new(sound, 800.0, 4000.0, 48_000);
        let rpm = 2400.0;
        let s = listen(&mut e, rpm);
        let (own, sport) = (
            amplitude(&s, 48_000.0, rpm / 120.0),
            amplitude(&s, 48_000.0, rpm / 60.0),
        );
        assert!((own / sport - 3.0).abs() < 0.3, "{own} {sport}");
    }

    /// The patch's speed term: half of (speed / 60 m/s)^4, held at 60, added to the
    /// pedal's load and clamped; nothing for a speed that isn't a number.
    #[test]
    fn the_load_takes_the_cars_speed() {
        assert_eq!(load_target(0.0, 0.0), -1.0);
        assert_eq!(load_target(0.0, 60.0), -0.5);
        assert_eq!(load_target(0.0, -90.0), -0.5);
        assert!((load_target(0.0, 30.0) - (-1.0 + 0.5 / 16.0)).abs() < 1e-6);
        assert_eq!(load_target(0.5, 60.0), 1.0);
        assert_eq!(load_target(1.0, 60.0), 1.0);
        assert_eq!(load_target(0.0, f32::NAN), -1.0);
        assert_eq!(load_target(0.0, f32::INFINITY), -0.5);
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
        let sound = EngineSound::read(&store, frostbite::vehicle::DEFAULT_CAR, 0.0).unwrap();
        let mut e = Engine::new(sound, 1000.0, 7350.0, 48_000);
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

    /// The GT-R's engine at idle, mid and redline, on and off the throttle: only the
    /// idle recordings at idle, the accelerating layers alone at full throttle, the
    /// decelerating ones louder off it, and louder as the rpm rises. Its levels are
    /// printed (`--nocapture`) for DECISIONS.
    #[test]
    fn the_gtrs_mix_at_idle_mid_and_redline() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = frostbite::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let sound = EngineSound::read(&store, frostbite::vehicle::DEFAULT_CAR, 0.0).unwrap();
        let pedals: Vec<Pedal> = sound.layers.iter().map(|l| l.1).collect();
        let names: Vec<String> = sound.layers.iter().map(|l| l.0.clone()).collect();
        let mut e = Engine::new(sound, 1100.0, 7350.0, 48_000);
        let rms = |s: &[f32]| (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt();
        let level = |e: &mut Engine, rpm: f32, throttle: f32| {
            let s = listen_at(e, rpm, throttle);
            let gains: Vec<String> = (e.layers.iter().zip(&names))
                .map(|(l, n)| format!("{}={:.2}", n.trim_start_matches("nissan_gtr_2017_"), l.gain))
                .collect();
            let idle: Vec<String> = e.idle.iter().map(|i| format!("{:.2}", i.gain)).collect();
            println!(
                "{rpm} rpm, throttle {throttle}: rms {:.3} | {} | idle {}",
                rms(&s),
                gains.join(" "),
                idle.join(" ")
            );
            rms(&s)
        };
        let sum = |e: &Engine, p: Pedal| -> f32 {
            (e.layers.iter().zip(&pedals))
                .filter(|(_, q)| **q == p)
                .map(|(l, _)| l.gain)
                .sum()
        };
        let idle = level(&mut e, 1100.0, 0.0);
        assert!(sum(&e, Pedal::Accel) + sum(&e, Pedal::Decel) < 1e-3);
        assert!(e.idle.iter().all(|i| i.gain > 0.1) && idle > 0.005);
        let mid = level(&mut e, 3750.0, 1.0);
        assert!(sum(&e, Pedal::Decel) < 1e-3 && sum(&e, Pedal::Accel) > 2.0);
        assert!(e.idle.iter().all(|i| i.gain < 1e-3));
        let _ = level(&mut e, 3750.0, 0.0);
        assert!(sum(&e, Pedal::Decel) > sum(&e, Pedal::Accel));
        let top = level(&mut e, 6400.0, 1.0);
        let _ = level(&mut e, 6400.0, 0.0);
        assert!(idle < mid && mid < top, "{idle} {mid} {top}");
        assert!(top < 0.5);
    }

    /// The GT-R's one-shots from the store `NFSH_STORE` points at, rendered headless:
    /// stock, the limiter clicks at each cut and never pops; customised, it pops with
    /// the cuts and a lift from high revs pops and backfires; the ignition plays at the
    /// start. Its levels are printed (`--nocapture`) for DECISIONS.
    #[test]
    fn the_gtrs_limiter_and_lift() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = frostbite::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let sound = EngineSound::read(&store, frostbite::vehicle::DEFAULT_CAR, 0.0).unwrap();
        let mut e = Engine::new(sound, 1100.0, 7350.0, 48_000);
        let rms = |s: &[f32]| (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt();
        let peak = |s: &[f32]| s.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        e.start();
        let mut start = vec![0.0; 48_000];
        e.render(1100.0, 0.0, &mut start);
        assert_eq!(e.shots.started[2], 1);
        // Stock, on the limiter: a click a cut, no pops.
        let mut s = vec![0.0; 48_000];
        e.render(7350.0, 1.0, &mut s);
        let [pops, clicks, _] = e.shots.started;
        assert!(pops == 0 && (11..=14).contains(&clicks), "{pops} {clicks}");
        println!(
            "limiter, stock: {clicks} clicks, rms {:.3}, peak {:.3}",
            rms(&s),
            peak(&s)
        );
        // Customised: a pop with nearly every cut.
        e.set_overrun(1.0);
        e.render(7350.0, 1.0, &mut s);
        let pops = e.shots.started[0];
        assert!(pops >= 10, "{pops}");
        println!(
            "limiter, customised: {pops} pops, rms {:.3}, peak {:.3}",
            rms(&s),
            peak(&s)
        );
        // Three seconds lifted at 6,000 rpm once the limiter has let go: pops and
        // backfires, a few a second.
        e.render(6000.0, 1.0, &mut s);
        let before = e.shots.started[0];
        let mut lifted = vec![0.0; 3 * 48_000];
        e.render(6000.0, 0.0, &mut lifted);
        let lift = e.shots.started[0] - before;
        assert!(lift >= 5, "{lift}");
        println!(
            "3 s lifted at 6000 rpm, customised: {lift} pops and backfires, rms {:.3}, peak {:.3}",
            rms(&lifted),
            peak(&lifted)
        );
        // Stock, the same lift: none.
        e.set_overrun(0.0);
        let before = e.shots.started[0];
        e.render(6000.0, 0.0, &mut s);
        assert_eq!(e.shots.started[0], before);
        assert!(s.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
    }
}
