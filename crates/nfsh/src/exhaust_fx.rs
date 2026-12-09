//! The exhaust customisation's filters on the engine's exhaust (frostbite::engine_patch's
//! `ExhaustStages`): the tone's EQ on the exhaust's tone, the timbre's shelf and gain on
//! its noise, and the resonance's comb, a delay fed back through a low-pass and a low
//! shelf, on the whole exhaust. Standard biquads (the audio EQ cookbook's forms) where
//! the graph gives a frequency, Q and amplitude. At stock every stage passes the sound
//! through untouched.

use frostbite::engine_patch::{ExhaustStages, HARMONICS, PEAK_Q, db_to_gain};

/// The Q of the shelves the graph gives none, and of the comb's Butterworth low-pass.
const BUTTERWORTH_Q: f64 = std::f64::consts::FRAC_1_SQRT_2;
/// The timbre's noise shelf's corner, Hz.
const NOISE_SHELF_HZ: f64 = 1000.0;
/// The longest delay the comb holds, seconds (the graph's lowest comb is 100 Hz).
const MAX_DELAY: f32 = 0.02;

/// One second-order section, direct form I, in f64 so the low corners stay exact.
#[derive(Debug, Clone, Copy, Default)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    x: [f64; 2],
    y: [f64; 2],
}

/// The filter's shape, from the cookbook.
#[derive(Debug, Clone, Copy)]
enum Shape {
    Peak,
    LowShelf,
    HighShelf,
    LowPass,
}

impl Biquad {
    /// A `shape` at `hz` with `q` and a gain of `db`, at `rate` samples a second; the
    /// frequency is held below Nyquist.
    fn new(shape: Shape, hz: f32, q: f64, db: f32, rate: f32) -> Self {
        let rate = f64::from(rate.max(1.0));
        let hz = f64::from(hz).clamp(1.0, rate * 0.45);
        let w = std::f64::consts::TAU * hz / rate;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * q);
        let a = 10f64.powf(f64::from(db) / 40.0);
        let sq = 2.0 * a.sqrt() * alpha;
        let (b, den) = match shape {
            Shape::Peak => (
                [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a],
                [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a],
            ),
            Shape::LowShelf => (
                [
                    a * ((a + 1.0) - (a - 1.0) * cos + sq),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                    a * ((a + 1.0) - (a - 1.0) * cos - sq),
                ],
                [
                    (a + 1.0) + (a - 1.0) * cos + sq,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                    (a + 1.0) + (a - 1.0) * cos - sq,
                ],
            ),
            Shape::HighShelf => (
                [
                    a * ((a + 1.0) + (a - 1.0) * cos + sq),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                    a * ((a + 1.0) + (a - 1.0) * cos - sq),
                ],
                [
                    (a + 1.0) - (a - 1.0) * cos + sq,
                    2.0 * ((a - 1.0) - (a + 1.0) * cos),
                    (a + 1.0) - (a - 1.0) * cos - sq,
                ],
            ),
            Shape::LowPass => (
                [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0],
                [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
            ),
        };
        Self {
            b: b.map(|v| v / den[0]),
            a: [den[1] / den[0], den[2] / den[0]],
            ..Self::default()
        }
    }

    fn next(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[0] * self.y[0]
            - self.a[1] * self.y[1];
        self.x = [x, self.x[0]];
        // A sound gone silent decays to nothing rather than to denormals.
        self.y = [if y.abs() < 1e-30 { 0.0 } else { y }, self.y[0]];
        y
    }

    /// Takes `other`'s coefficients, keeping this one's state, so a change of setting
    /// doesn't click.
    fn retune(&mut self, other: Self) {
        self.b = other.b;
        self.a = other.a;
    }
}

/// The exhaust customisation's filters, at one setting, with their state.
pub(crate) struct ExhaustFx {
    /// The tone's peaks; empty at stock.
    tone: Vec<Biquad>,
    /// The timbre's shelf and gain on the noise; none at stock.
    noise_shelf: Option<Biquad>,
    noise_gain: f64,
    /// The exhaust's gain before the comb.
    bus_gain: f64,
    /// The comb: its line, where it writes, its delay in samples, the loop's low-pass
    /// and shelf, and its feedback (0 at stock: no comb).
    line: Vec<f64>,
    at: usize,
    delay: f64,
    cutoff: Biquad,
    loop_shelf: Biquad,
    feedback: f64,
    rate: f32,
}

impl ExhaustFx {
    /// The filters at `s`, rendered `rate` samples a second.
    pub(crate) fn new(s: &ExhaustStages, rate: f32) -> Self {
        let rate = rate.max(1.0);
        let mut fx = Self {
            tone: Vec::new(),
            noise_shelf: None,
            noise_gain: 1.0,
            bus_gain: 1.0,
            line: vec![0.0; (MAX_DELAY * rate).ceil() as usize + 2],
            at: 0,
            delay: 1.0,
            cutoff: Biquad::default(),
            loop_shelf: Biquad::default(),
            feedback: 0.0,
            rate,
        };
        fx.set(s);
        fx
    }

    /// Changes the setting to `s`, keeping the filters' state where their shape holds.
    pub(crate) fn set(&mut self, s: &ExhaustStages) {
        let rate = self.rate;
        let finite = |v: f32, or: f32| if v.is_finite() { v } else { or };
        let f0 = finite(s.tone_hz, 0.0).max(0.0);
        let mut tone = Vec::new();
        if f0 > 0.0 && s.peaks_db.iter().any(|&d| d != 0.0) {
            for (h, &db) in HARMONICS.iter().zip(&s.peaks_db) {
                let q = f64::from(PEAK_Q);
                tone.push(Biquad::new(Shape::Peak, f0 * h, q, finite(db, 0.0), rate));
            }
        }
        if tone.len() == self.tone.len() {
            for (old, new) in self.tone.iter_mut().zip(tone) {
                old.retune(new);
            }
        } else {
            self.tone = tone;
        }
        let amp = finite(s.noise_shelf, 1.0).max(1e-6);
        self.noise_shelf = (amp != 1.0).then(|| {
            let db = 20.0 * amp.log10();
            let new = Biquad::new(
                Shape::HighShelf,
                NOISE_SHELF_HZ as f32,
                BUTTERWORTH_Q,
                db,
                rate,
            );
            match self.noise_shelf {
                Some(mut old) => {
                    old.retune(new);
                    old
                }
                None => new,
            }
        });
        self.noise_gain = f64::from(db_to_gain(finite(s.noise_db, 0.0)));
        self.bus_gain = f64::from(db_to_gain(finite(s.bus_db, 0.0)));
        // The comb's delay is the inverse of its frequency, held within the line.
        let hz = finite(s.comb_hz, 100.0).max(1.0 / MAX_DELAY);
        self.delay = (f64::from(rate) / f64::from(hz)).clamp(1.0, (self.line.len() - 2) as f64);
        let cutoff = Biquad::new(
            Shape::LowPass,
            finite(s.cutoff_hz, 500.0),
            BUTTERWORTH_Q,
            0.0,
            rate,
        );
        let shelf_amp = finite(s.loop_shelf, 1.0).max(1e-6);
        let shelf = Biquad::new(
            Shape::LowShelf,
            f0.max(1.0) * 2.0,
            BUTTERWORTH_Q,
            20.0 * shelf_amp.log10(),
            rate,
        );
        self.cutoff.retune(cutoff);
        self.loop_shelf.retune(shelf);
        // Below 1, so the loop (a low-pass and a shelf no louder than 1) stays stable.
        self.feedback = f64::from(finite(s.feedback, 0.0)).clamp(0.0, 0.95);
    }

    /// The exhaust's tone, one sample, through the tone's EQ.
    pub(crate) fn tone(&mut self, x: f32) -> f32 {
        let mut v = f64::from(x);
        for b in &mut self.tone {
            v = b.next(v);
        }
        v as f32
    }

    /// The exhaust's noise, one sample, through the timbre's shelf and gain.
    pub(crate) fn noise(&mut self, x: f32) -> f32 {
        let mut v = f64::from(x);
        if let Some(b) = &mut self.noise_shelf {
            v = b.next(v);
        }
        (v * self.noise_gain) as f32
    }

    /// The whole exhaust, one sample, through the bus's gain and the comb: what comes
    /// out is fed back, delayed, low-passed and shelved, at the feedback.
    pub(crate) fn bus(&mut self, x: f32) -> f32 {
        let x = f64::from(x) * self.bus_gain;
        if self.feedback == 0.0 {
            return x as f32;
        }
        let n = self.line.len();
        let back = self.delay;
        let i = back.floor();
        let frac = back - i;
        let i = i as usize;
        let tap = |k: usize| self.line[(self.at + n - k) % n];
        let delayed = tap(i) + (tap(i + 1) - tap(i)) * frac;
        let fed = self.loop_shelf.next(self.cutoff.next(delayed));
        let y = x + self.feedback * fed;
        self.at = (self.at + 1) % n;
        self.line[self.at] = y;
        y as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn sine(hz: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (std::f32::consts::TAU * hz * i as f32 / RATE).sin() * 0.25)
            .collect()
    }

    /// The level of `s` past its first tenth of a second (the filters settled).
    fn rms(s: &[f32]) -> f32 {
        let s = &s[4800..];
        (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt()
    }

    fn stock() -> ExhaustStages {
        ExhaustStages {
            tone_hz: 115.0,
            noise_shelf: 1.0,
            comb_hz: 100.0,
            cutoff_hz: 500.0,
            loop_shelf: 1.0,
            ..ExhaustStages::default()
        }
    }

    /// The GT-R's numbers (frostbite's store test) at a setting of 1.
    fn top() -> ExhaustStages {
        ExhaustStages {
            tone_hz: 500.0,
            peaks_db: [9.0, 16.0, 15.0, 18.0, 15.0, 15.0],
            noise_shelf: 1.5,
            noise_db: 8.0,
            bus_db: -3.0,
            comb_hz: 400.0,
            cutoff_hz: 2000.0,
            loop_shelf: 0.5,
            feedback: 0.707,
        }
    }

    #[test]
    fn at_stock_every_stage_passes_the_sound_untouched() {
        let mut fx = ExhaustFx::new(&stock(), RATE);
        for (i, x) in sine(220.0, 4800).into_iter().enumerate() {
            let x = x + (i % 7) as f32 * 0.01;
            assert_eq!(fx.tone(x), x);
            assert_eq!(fx.noise(x), x);
            assert_eq!(fx.bus(x), x);
        }
    }

    #[test]
    fn the_tone_lifts_its_harmonics_and_leaves_between_them() {
        let mut fx = ExhaustFx::new(&top(), RATE);
        let mut through = |hz: f32| {
            let s = sine(hz, 24_000);
            let out: Vec<f32> = s.iter().map(|&x| fx.tone(x)).collect();
            20.0 * (rms(&out) / rms(&s)).log10()
        };
        // On the third harmonic's peak: up by its 16 dB; well below the fundamental,
        // about as it was.
        let (on, below) = (through(1500.0), through(200.0));
        assert!((on - 16.0).abs() < 1.0, "{on}");
        assert!(below.abs() < 1.0, "{below}");
    }

    #[test]
    fn the_timbre_brightens_and_lifts_the_noise() {
        let mut fx = ExhaustFx::new(&top(), RATE);
        let s = sine(5000.0, 24_000);
        let out: Vec<f32> = s.iter().map(|&x| fx.noise(x)).collect();
        // 8 dB of gain and the shelf's 1.5 (3.5 dB) well above its corner.
        let db = 20.0 * (rms(&out) / rms(&s)).log10();
        assert!((db - 11.5).abs() < 0.7, "{db}");
    }

    #[test]
    fn the_resonance_rings_at_the_combs_frequency() {
        let mut fx = ExhaustFx::new(&top(), RATE);
        let mut through = |hz: f32| {
            let s = sine(hz, 24_000);
            let out: Vec<f32> = s.iter().map(|&x| fx.bus(x)).collect();
            rms(&out) / rms(&s)
        };
        // On the comb's 400 Hz the feedback adds up; between its teeth it cancels.
        let (on, off) = (through(400.0), through(600.0));
        assert!(on > off * 2.0, "{on} {off}");
        assert!(on.is_finite() && on < 10.0, "{on}");
    }

    #[test]
    fn a_change_of_setting_keeps_the_sound_bounded() {
        let mut fx = ExhaustFx::new(&stock(), RATE);
        let s = sine(300.0, 48_000);
        for (i, &x) in s.iter().enumerate() {
            if i % 4800 == 0 {
                fx.set(&if (i / 4800) % 2 == 0 { top() } else { stock() });
            }
            let e = fx.tone(x) + fx.noise(x);
            let y = fx.bus(e);
            assert!(y.is_finite() && y.abs() < 50.0, "{i} {y}");
        }
        let mut bad = top();
        bad.tone_hz = f32::NAN;
        bad.feedback = f32::INFINITY;
        fx.set(&bad);
        let e = fx.tone(0.5);
        assert!(fx.bus(e).is_finite());
    }
}
