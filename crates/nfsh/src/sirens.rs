//! The chasing cops' sirens, from Heat's siren patch (frostbite::siren): each cop
//! joining the chase picks one of the patch's modes at random and loops its recording;
//! leaving the chase stops it, and a wrecked cop's siren winds down with the mode's
//! own recording. Each is heard as far away as it is, by the patch's attenuation curve,
//! a low-pass that closes with distance (the cops' `VehicleAudioDistancing`), a few
//! decibels more the faster it moves past, and Doppler-shifted. Rendered into a buffer,
//! like the engine, so a test can listen without a sound device.

use std::collections::HashMap;

use frostbite::engine_patch::db_to_gain;
use frostbite::siren::Siren;

use crate::engine::at;

/// What the frame loop says of one police car, for its siren.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SirenCue {
    /// The car's own number, the same from frame to frame.
    pub id: usize,
    /// Whether its siren is on: chasing, in a pursuit not yet over.
    pub on: bool,
    /// Whether it has been wrecked: its siren winds down.
    pub wrecked: bool,
    /// Metres from the player.
    pub distance: f32,
    /// The speed between it and the player, and how fast it closes on the player (away
    /// is negative), m/s.
    pub relative_speed: f32,
    pub closing: f32,
}

/// The engine's graph's loudness, which the engine's level is set at: a patch this
/// many decibels quieter plays that much under it (the siren's graph is 82, the
/// engine's `nfs20_engineexhaust` 88).
pub(crate) const ENGINE_LOUDNESS: f32 = 88.0;
/// The engine's level before its limiter (`engine::LEVEL`): a recording at full
/// scale and 0 dB.
pub(crate) const ENGINE_LEVEL: f32 = 0.5;
/// The low-pass by distance, from the cops' `VehicleAudioDistancing`: open (24 kHz)
/// up to the first distance, closed to the far cutoff (between its far minimum and
/// maximum, 800 and 1,200 Hz) at its `DspMaxDistance`, falling evenly in octaves
/// between (decided by Claude, pending review: the entity's own curve isn't read).
const OPEN: (f32, f32) = (7.0, 24_000.0);
const CLOSED: (f32, f32) = (180.0, 1_000.0);
/// The speed of sound, m/s, for the Doppler shift (the patch's `DopplerFactor` is 1);
/// the shift is kept within an octave either way.
const SOUND: f32 = 343.0;
/// The patch's low-pass on the relative speed before its decibels, Hz.
const SPEED_HZ: f32 = 1.0;
/// Seconds a siren's gain and pitch take to move two thirds of the way to a new value:
/// the frame loop's cues come a frame apart.
pub(crate) const SMOOTHING: f32 = 0.05;
/// A cue not heard of for this many seconds is forgotten.
const FORGET: f32 = 1.0;

/// The cutoff of the low-pass at `distance` metres.
pub fn cutoff(distance: f32) -> f32 {
    let t = ((distance - OPEN.0) / (CLOSED.0 - OPEN.0)).clamp(0.0, 1.0);
    let t = if t.is_nan() { 0.0 } else { t };
    OPEN.1 * (CLOSED.1 / OPEN.1).powf(t)
}

/// The Doppler pitch of a siren closing at `closing` m/s.
pub fn doppler(closing: f32) -> f32 {
    let p = SOUND / (SOUND - closing.clamp(-SOUND, SOUND * 0.5));
    if p.is_finite() {
        p.clamp(0.5, 2.0)
    } else {
        1.0
    }
}

/// Sample `pos` of the loop `w`, between two samples linearly, its last sample
/// running into its first.
pub(crate) fn looped_at(w: &[i16], pos: f64) -> f32 {
    let i = pos as usize;
    if pos.is_nan() || pos < 0.0 || i >= w.len() {
        return 0.0;
    }
    let frac = (pos - i as f64) as f32;
    let a = f32::from(w[i]);
    let b = f32::from(w[(i + 1) % w.len()]);
    (a + (b - a) * frac) / 32768.0
}

/// One cop's siren.
#[derive(Debug, Clone, Default)]
struct Voice {
    mode: usize,
    /// Where the loop is, and the wind-down, if playing, in their recordings' samples.
    looping: Option<f64>,
    death: Option<f64>,
    on: bool,
    wrecked: bool,
    /// The last cue's distance, relative speed and closing speed.
    distance: f32,
    raw_speed: f32,
    closing: f32,
    /// The relative speed after the patch's low-pass; the gain and pitch as smoothed.
    speed: f32,
    gain: f32,
    pitch: f32,
    /// Whether the gain and pitch have been set once (a siren starts where it is).
    settled: bool,
    /// The distance low-pass's state.
    lp: f32,
    /// Seconds since its last cue.
    since: f32,
}

/// The sirens, rendered at a rate.
pub struct Sirens {
    siren: Siren,
    voices: HashMap<usize, Voice>,
    /// The siren's level at 0 dB.
    level: f32,
    rng: u64,
    out_rate: f32,
}

/// `x`, or 0 for NaN or infinity.
fn finite(x: f32) -> f32 {
    if x.is_finite() { x } else { 0.0 }
}

impl Sirens {
    pub fn new(siren: Siren, out_rate: u32) -> Self {
        let level = ENGINE_LEVEL * db_to_gain(siren.patch.loudness - ENGINE_LOUDNESS);
        Self {
            siren,
            voices: HashMap::new(),
            level: finite(level),
            rng: 0x9E37_79B9_7F4A_7C15,
            out_rate: out_rate.max(1) as f32,
        }
    }

    /// A number from 0 to `n - 1` (`n` at least 1), from a xorshift.
    fn pick(&mut self, n: usize) -> usize {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng % n.max(1) as u64) as usize
    }

    /// How many sirens are sounding.
    #[cfg(test)]
    fn sounding(&self) -> usize {
        (self.voices.values())
            .filter(|v| v.looping.is_some() || v.death.is_some())
            .count()
    }

    /// Takes the frame loop's latest cues: a cop coming on picks one of the patch's
    /// modes and starts its loop, one going off stops it, and one wrecked while on plays
    /// its mode's wind-down.
    pub fn cue(&mut self, cues: &[SirenCue]) {
        for c in cues {
            let mode = self.pick(self.siren.patch.modes);
            let v = self.voices.entry(c.id).or_default();
            v.since = 0.0;
            if c.on && !v.on {
                (v.mode, v.looping, v.death) = (mode, Some(0.0), None);
            }
            if !c.on {
                v.looping = None;
                if c.wrecked && !v.wrecked && v.on {
                    v.death = Some(0.0);
                }
            }
            (v.on, v.wrecked) = (c.on, c.wrecked);
            v.distance = finite(c.distance).max(0.0);
            v.raw_speed = finite(c.relative_speed).abs();
            v.closing = finite(c.closing);
            if !v.settled {
                v.speed = v.raw_speed;
            }
        }
    }

    /// Adds into `out` (mono) every siren sounding.
    pub fn render(&mut self, out: &mut [f32]) {
        let r = self.out_rate;
        let dt = out.len() as f32 / r;
        let follow = 1.0 - (-1.0 / (SMOOTHING * r)).exp();
        let speed_follow = 1.0 - (-std::f32::consts::TAU * SPEED_HZ * dt).exp();
        let (siren, level) = (&self.siren, self.level);
        for v in self.voices.values_mut() {
            v.since += dt;
            v.speed += (v.raw_speed - v.speed) * speed_follow;
            let (looped, death) = siren.mode(v.mode);
            // A loop or wind-down whose recording didn't decode is silent.
            if looped.is_none_or(|w| w.samples.is_empty() || w.rate == 0) {
                v.looping = None;
            }
            if death.is_none_or(|w| w.samples.is_empty() || w.rate == 0) {
                v.death = None;
            }
            if v.looping.is_none() && v.death.is_none() {
                v.settled = false;
                continue;
            }
            let p = &siren.patch;
            let db = p.speed_db(v.speed) + p.attenuation.at(v.distance);
            let (gain, pitch) = (finite(level * db_to_gain(db)), doppler(v.closing));
            if !v.settled {
                (v.gain, v.pitch, v.settled) = (gain, pitch, true);
            }
            let alpha = 1.0 - (-std::f32::consts::TAU * cutoff(v.distance) / r).exp();
            for o in out.iter_mut() {
                v.gain += (gain - v.gain) * follow;
                v.pitch += (pitch - v.pitch) * follow;
                let mut s = 0.0;
                if let (Some(pos), Some(w)) = (&mut v.looping, looped) {
                    s += looped_at(&w.samples, *pos);
                    *pos += f64::from(v.pitch * w.rate as f32 / r);
                    *pos %= w.samples.len() as f64;
                }
                if let (Some(pos), Some(w)) = (&mut v.death, death) {
                    s += at(&w.samples, *pos);
                    *pos += f64::from(v.pitch * w.rate as f32 / r);
                    if *pos >= w.samples.len() as f64 {
                        v.death = None;
                    }
                }
                v.lp += (s - v.lp) * alpha;
                *o += v.lp * v.gain;
            }
        }
        self.voices
            .retain(|_, v| v.since < FORGET || v.looping.is_some() || v.death.is_some());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frostbite::audio::Wave;
    use frostbite::siren::{FloatCurve, SirenPatch};

    /// A second of a 600 Hz sine at 48 kHz, full scale, and a quarter second of one.
    fn tone(len: usize) -> Wave {
        let samples = (0..len)
            .map(|i| {
                ((i as f32 * 600.0 / 48_000.0 * std::f32::consts::TAU).sin() * 32_000.0) as i16
            })
            .collect();
        Wave {
            rate: 48_000,
            samples,
        }
    }

    /// A siren of two modes over Heat's numbers: its attenuation, speed decibels and
    /// loudness.
    fn sirens() -> Sirens {
        let names = |s: &str| vec![format!("{s}0"), format!("{s}1")];
        let patch = SirenPatch {
            loops: names("loop"),
            deaths: names("death"),
            modes: 2,
            speed_db: [3.0, 20.0, -3.0, 0.0],
            attenuation: FloatCurve {
                points: vec![
                    [0.0, 0.0, -1.0, 0.0, 19.72, -10.07],
                    [95.29, -9.78, -12.91, 0.30, 0.0, -4.44],
                ],
            },
            loudness: 82.0,
        };
        let mut waves = HashMap::new();
        for n in &patch.loops {
            waves.insert(n.clone(), tone(48_000));
        }
        for n in &patch.deaths {
            waves.insert(n.clone(), tone(12_000));
        }
        Sirens::new(Siren { patch, waves }, 48_000)
    }

    fn cue(id: usize, on: bool, wrecked: bool, distance: f32) -> SirenCue {
        SirenCue {
            id,
            on,
            wrecked,
            distance,
            relative_speed: 0.0,
            closing: 0.0,
        }
    }

    fn peak(out: &[f32]) -> f32 {
        out.iter().fold(0.0f32, |m, s| m.max(s.abs()))
    }

    /// `seconds` of the sirens after `cues`.
    fn listen(s: &mut Sirens, cues: &[SirenCue], seconds: f32) -> Vec<f32> {
        s.cue(cues);
        let mut out = vec![0.0; (48_000.0 * seconds) as usize];
        for chunk in out.chunks_mut(480) {
            s.render(chunk);
        }
        out
    }

    #[test]
    fn a_chasing_cops_siren_loops_louder_nearer() {
        let (mut near, mut far) = (sirens(), sirens());
        let a = listen(&mut near, &[cue(0, true, false, 5.0)], 3.0);
        let b = listen(&mut far, &[cue(0, true, false, 150.0)], 3.0);
        assert!(a.iter().chain(&b).all(|s| s.is_finite()));
        // Looped past its one second, near: the level 6 dB under the engine's, the
        // patch's -3 dB standing still, the curve's at 5 m (its steep start: -2 dB),
        // the tone's peak 32,000.
        let curve = near.siren.patch.attenuation.at(5.0);
        assert!(-3.0 < curve && curve < -1.0, "{curve}");
        let level = ENGINE_LEVEL * db_to_gain(-6.0 - 3.0 + curve) * 32_000.0 / 32_768.0;
        let late = peak(&a[48_000 * 2..]);
        assert!((late - level).abs() < 0.1 * level, "{late} against {level}");
        // Far: the curve's -9.8 dB against its -2 dB near, and the low-pass (1.7 kHz
        // at 150 m) takes a little more of the 600 Hz tone.
        let ratio = peak(&b[48_000 * 2..]) / late;
        let by_curve = db_to_gain(far.siren.patch.attenuation.at(150.0) - curve);
        assert!(
            0.9 * by_curve < ratio && ratio < by_curve,
            "{ratio} against {by_curve}"
        );
        assert_eq!(near.sounding(), 1);
    }

    #[test]
    fn faster_past_is_louder_and_closing_is_higher() {
        assert_eq!(doppler(0.0), 1.0);
        assert!(doppler(20.0) > 1.0 && doppler(-20.0) < 1.0);
        assert_eq!(doppler(f32::NAN), 1.0);
        assert!(doppler(1e9) <= 2.0);
        assert_eq!(cutoff(0.0), 24_000.0);
        assert!((cutoff(500.0) - 1_000.0).abs() < 1.0);
        let (mut slow, mut fast) = (sirens(), sirens());
        let mut c = cue(0, true, false, 5.0);
        let a = listen(&mut slow, &[c], 3.0);
        c.relative_speed = 30.0;
        let b = listen(&mut fast, &[c], 3.0);
        let ratio = peak(&b[48_000 * 2..]) / peak(&a[48_000 * 2..]);
        assert!((ratio - db_to_gain(3.0)).abs() < 0.05, "{ratio}");
    }

    #[test]
    fn off_is_silent_and_a_wreck_winds_down_once() {
        let mut s = sirens();
        // Parked cops make no sound.
        let quiet = listen(
            &mut s,
            &[cue(0, false, false, 5.0), cue(1, false, false, 5.0)],
            0.5,
        );
        assert_eq!(peak(&quiet), 0.0);
        listen(
            &mut s,
            &[cue(0, true, false, 5.0), cue(1, true, false, 5.0)],
            0.5,
        );
        assert_eq!(s.sounding(), 2);
        // One wrecked: its loop stops and its quarter-second wind-down plays, then ends.
        let wreck = listen(
            &mut s,
            &[cue(0, false, true, 5.0), cue(1, true, false, 5.0)],
            0.1,
        );
        assert!(peak(&wreck) > 0.0);
        assert_eq!(s.sounding(), 2);
        listen(
            &mut s,
            &[cue(0, false, true, 5.0), cue(1, true, false, 5.0)],
            0.5,
        );
        assert_eq!(s.sounding(), 1);
        // The pursuit over: all off, silent at once; no wind-down without a wreck.
        let over = listen(
            &mut s,
            &[cue(0, false, true, 5.0), cue(1, false, false, 5.0)],
            0.2,
        );
        assert_eq!((s.sounding(), peak(&over[480..])), (0, 0.0));
        // Forgotten once no longer cued.
        listen(&mut s, &[], 1.5);
        assert!(s.voices.is_empty());
    }

    #[test]
    fn nonsense_cues_stay_finite() {
        let mut s = sirens();
        let wild = SirenCue {
            id: 7,
            on: true,
            wrecked: false,
            distance: f32::NAN,
            relative_speed: f32::INFINITY,
            closing: -1e30,
        };
        let out = listen(&mut s, &[wild], 0.5);
        assert!(out.iter().all(|x| x.is_finite()) && peak(&out) <= 1.0);
    }

    /// Heat's own siren, from the store `NFSH_STORE` points at, from a cop chasing 10 m
    /// and 100 m off: heard, finite, quieter far, and every mode's loop sounding.
    #[test]
    fn heats_siren_plays_from_a_chasing_cop() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = frostbite::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let siren = Siren::read(&store).unwrap();
        let rms = |out: &[f32]| (out.iter().map(|s| s * s).sum::<f32>() / out.len() as f32).sqrt();
        let mut levels = Vec::new();
        for distance in [10.0, 100.0] {
            let mut s = Sirens::new(siren.clone(), 48_000);
            let out = listen(&mut s, &[cue(0, true, false, distance)], 5.0);
            assert!(out.iter().all(|x| x.is_finite()));
            levels.push(rms(&out[48_000..]));
        }
        eprintln!(
            "siren rms at 10 m {:.4}, at 100 m {:.4}",
            levels[0], levels[1]
        );
        assert!(levels[0] > 0.005, "{levels:?}");
        assert!(levels[1] < levels[0] * 0.6, "{levels:?}");
        for mode in 0..siren.patch.modes {
            let (looped, _) = siren.mode(mode);
            let w = looped.unwrap();
            let full: Vec<f32> = w.samples.iter().map(|&v| f32::from(v) / 32_768.0).collect();
            eprintln!(
                "mode {mode}: {} s, rms {:.3}",
                w.samples.len() as f32 / w.rate as f32,
                rms(&full)
            );
            assert!(rms(&full) > 0.02, "mode {mode}");
        }
    }
}
