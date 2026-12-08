//! The police helicopter heard, from its patch (frostbite::heli_sound): while it flies,
//! its eight loops play, each as loud as its distance and the way it faces the player
//! say, the chops pulsing; it fades in over the patch's attack when it comes and out
//! over its release when it is parked, settles a few decibels quieter after flying a
//! while, falls off by the output's attenuation curve behind a low-pass that closes
//! with distance, and is Doppler-shifted. Rendered into a buffer, as the sirens are.

use frostbite::engine_patch::db_to_gain;
use frostbite::heli_sound::{HeliSound, Pitch};

use crate::sirens::{ENGINE_LEVEL, ENGINE_LOUDNESS, SMOOTHING, doppler, looped_at};

/// What the frame loop says of the helicopter, for its sound.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RotorCue {
    /// Whether it is flying (joined the pursuit, or leaving it).
    pub flying: bool,
    /// Metres from the player.
    pub distance: f32,
    /// How fast it closes on the player (away is negative), and its own speed, m/s.
    pub closing: f32,
    pub speed: f32,
    /// The way it faces: 0 towards the player, 1 away (the angle over 180 degrees).
    pub away: f32,
}

/// One loop: where it is in its recording, and its gain and pitch as smoothed.
#[derive(Debug, Clone, Copy, Default)]
struct Loop {
    pos: f64,
    gain: f32,
    pitch: f32,
}

/// The helicopter's sound, rendered at a rate.
pub struct Rotor {
    sound: HeliSound,
    loops: Vec<Loop>,
    cue: RotorCue,
    /// The fade, 0 to 1; seconds since it started flying; whether it is sounding.
    fade: f32,
    time: f32,
    sounding: bool,
    /// The level at 0 dB, the low-pass's state, the output rate.
    level: f32,
    lp: f32,
    out_rate: f32,
    /// The layers mixed, before the low-pass (kept between buffers).
    mix: Vec<f32>,
}

fn finite(x: f32) -> f32 {
    if x.is_finite() { x } else { 0.0 }
}

impl Rotor {
    pub fn new(sound: HeliSound, out_rate: u32) -> Self {
        let level = ENGINE_LEVEL * db_to_gain(sound.patch.loudness - ENGINE_LOUDNESS);
        let loops = vec![Loop::default(); sound.patch.layers.len()];
        Self {
            sound,
            loops,
            cue: RotorCue::default(),
            fade: 0.0,
            time: 0.0,
            sounding: false,
            level: finite(level),
            lp: 0.0,
            out_rate: out_rate.max(1) as f32,
            mix: Vec::new(),
        }
    }

    /// Takes the frame loop's latest cue.
    pub fn cue(&mut self, c: RotorCue) {
        self.cue = RotorCue {
            flying: c.flying,
            distance: finite(c.distance).max(0.0),
            closing: finite(c.closing),
            speed: finite(c.speed).abs(),
            away: finite(c.away).clamp(0.0, 1.0),
        };
    }

    /// Whether it is heard.
    #[cfg(test)]
    fn sounding(&self) -> bool {
        self.sounding
    }

    /// Adds into `out` (mono) the helicopter, while it flies and while it fades out.
    pub fn render(&mut self, out: &mut [f32]) {
        let r = self.out_rate;
        let dt = out.len() as f32 / r;
        let p = &self.sound.patch;
        let c = self.cue;
        if c.flying && !self.sounding {
            // Comes in: every loop from its start, gain and pitch where they'll be.
            (self.sounding, self.time, self.fade, self.lp) = (true, 0.0, 0.0, 0.0);
            self.loops.fill(Loop {
                pos: 0.0,
                gain: 0.0,
                pitch: f32::NAN,
            });
        }
        if !self.sounding {
            return;
        }
        let fade_to = if c.flying {
            (self.fade + dt / p.attack.max(1e-3)).min(1.0)
        } else {
            (self.fade - dt / p.release.max(1e-3)).max(0.0)
        };
        let settle = ((self.time - p.hold) / p.settle.max(1e-3)).clamp(0.0, 1.0);
        let shared = self.level * db_to_gain(p.settle_db * settle + p.attenuation.at(c.distance));
        let cutoff = p
            .cutoff
            .at(p.reach(c.distance).sqrt())
            .clamp(20.0, 0.45 * r);
        let alpha = 1.0 - (-std::f32::consts::TAU * cutoff / r).exp();
        let follow = 1.0 - (-1.0 / (SMOOTHING * r)).exp();
        let shift = doppler(c.closing);
        let t0 = self.time;
        let n = out.len().max(1) as f32;
        let (fade0, sound) = (self.fade, &self.sound);
        let mixed = &mut self.mix;
        mixed.clear();
        mixed.resize(out.len(), 0.0);
        for (layer, l) in p.layers.iter().zip(&mut self.loops) {
            let Some(w) = sound.waves.get(&layer.wave) else {
                continue;
            };
            if w.samples.is_empty() || w.rate == 0 {
                continue;
            }
            let gain = finite(shared * p.gain(layer, c.distance, c.away));
            let base = match &layer.pitch {
                Pitch::Fixed(v) => *v,
                Pitch::BySpeed(curve) => curve.at(c.speed),
                Pitch::Lfo(_) => 1.0,
            };
            if l.pitch.is_nan() {
                l.pitch = finite(base * shift).clamp(0.25, 4.0);
            }
            let step = f64::from(w.rate as f32 / r);
            for (i, m) in mixed.iter_mut().enumerate() {
                let t = t0 + i as f32 / r;
                let fade = fade0 + (fade_to - fade0) * (i as f32 + 1.0) / n;
                let pulse = layer.lfo.map_or(1.0, |o| o.at(t));
                let pitch = match &layer.pitch {
                    Pitch::Lfo(o) => o.at(t),
                    _ => base,
                };
                l.gain += (gain - l.gain) * follow;
                l.pitch += (finite(pitch * shift).clamp(0.25, 4.0) - l.pitch) * follow;
                *m += looped_at(&w.samples, l.pos) * l.gain * pulse * fade;
                l.pos = (l.pos + step * f64::from(l.pitch)) % w.samples.len() as f64;
            }
        }
        for (o, m) in out.iter_mut().zip(mixed.iter()) {
            self.lp += (m - self.lp) * alpha;
            *o += finite(self.lp);
        }
        self.fade = fade_to;
        self.time += dt;
        if !c.flying && self.fade <= 0.0 {
            self.sounding = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frostbite::audio::Wave;
    use frostbite::engine_patch::RaceCurve;
    use frostbite::heli_sound::{ByDistance, Facing, HeliPatch, Layer, Lfo};
    use frostbite::siren::FloatCurve;
    use std::collections::HashMap;

    /// A second of a 300 Hz sine at 48 kHz, full scale.
    fn tone() -> Wave {
        let samples = (0..48_000)
            .map(|i| {
                ((i as f32 * 300.0 / 48_000.0 * std::f32::consts::TAU).sin() * 32_000.0) as i16
            })
            .collect();
        Wave {
            rate: 48_000,
            samples,
        }
    }

    /// Two layers over Heat's numbers: a chop falling off as `(1 - d)^0.3` and facing
    /// the front, pulsing at 3.5 Hz, and a wash by a rising curve, its pitch by speed;
    /// the fade, settle, cutoff and attenuation as the patch has them.
    fn rotor() -> Rotor {
        let layers = vec![
            Layer {
                wave: "chop".into(),
                db: 0.0,
                distance: ByDistance::Power(0.3),
                facing: Facing::Front,
                lfo: Some(Lfo {
                    hz: 3.5,
                    min: 0.0,
                    max: 1.0,
                }),
                pitch: Pitch::Fixed(1.0),
            },
            Layer {
                wave: "wash".into(),
                db: -6.0,
                distance: ByDistance::Curve(RaceCurve::line([0.0, 0.3], 0.19, 1.0)),
                facing: Facing::Flat,
                lfo: None,
                pitch: Pitch::BySpeed(RaceCurve::line([0.0, 50.0], 0.8, 1.0)),
            },
        ];
        let patch = HeliPatch {
            layers,
            near: 30.0,
            far: 1_000.0,
            away: RaceCurve::line([10.0, 80.0], 0.0, 0.3),
            attack: 1.5,
            release: 1.5,
            hold: 10.0,
            settle: 30.0,
            settle_db: -8.0,
            cutoff: RaceCurve::line([0.0, 1.0], 24_000.0, 100.0),
            attenuation: FloatCurve {
                points: vec![
                    [0.0, 0.0, -40.0, 0.0, 113.09, -3.85],
                    [590.58, -14.81, -54.1, 2.66, 45.72, 3.85],
                ],
            },
            loudness: 82.0,
        };
        let waves = HashMap::from([("chop".to_string(), tone()), ("wash".to_string(), tone())]);
        Rotor::new(HeliSound { patch, waves }, 48_000)
    }

    fn cue(flying: bool, distance: f32) -> RotorCue {
        RotorCue {
            flying,
            distance,
            closing: 0.0,
            speed: 30.0,
            away: 0.0,
        }
    }

    fn rms(out: &[f32]) -> f32 {
        (out.iter().map(|s| s * s).sum::<f32>() / out.len().max(1) as f32).sqrt()
    }

    /// `seconds` of the helicopter after `c`.
    fn listen(r: &mut Rotor, c: RotorCue, seconds: f32) -> Vec<f32> {
        r.cue(c);
        let mut out = vec![0.0; (48_000.0 * seconds) as usize];
        for chunk in out.chunks_mut(480) {
            r.render(chunk);
        }
        out
    }

    #[test]
    fn heard_only_while_flying_and_louder_nearer() {
        let mut r = rotor();
        // Parked: silent.
        assert_eq!(rms(&listen(&mut r, cue(false, 40.0), 1.0)), 0.0);
        assert!(!r.sounding());
        // Flying in: it fades in over the attack, then holds.
        let a = listen(&mut r, cue(true, 40.0), 3.0);
        assert!(a.iter().all(|s| s.is_finite()));
        let (first, held) = (rms(&a[..12_000]), rms(&a[96_000..]));
        assert!(first < 0.5 * held, "{first} against {held}");
        // Far: quieter by the curves and the attenuation.
        let mut far = rotor();
        let b = listen(&mut far, cue(true, 400.0), 3.0);
        let far_level = rms(&b[96_000..]);
        assert!(far_level < 0.5 * held, "{far_level} against {held}");
        // Parked again: it fades out over the release and stops.
        let c = listen(&mut r, cue(false, 40.0), 2.0);
        assert!(rms(&c[..4_800]) > 0.0);
        assert_eq!(rms(&c[80_000..]), 0.0);
        assert!(!r.sounding());
    }

    #[test]
    fn it_settles_quieter_after_flying_a_while() {
        let mut r = rotor();
        let early = rms(&listen(&mut r, cue(true, 40.0), 5.0)[96_000..]);
        listen(&mut r, cue(true, 40.0), 40.0);
        let late = rms(&listen(&mut r, cue(true, 40.0), 3.0));
        let ratio = late / early;
        assert!((ratio - db_to_gain(-8.0)).abs() < 0.05, "{ratio}");
    }

    #[test]
    fn nonsense_cues_stay_finite() {
        let mut r = rotor();
        let wild = RotorCue {
            flying: true,
            distance: f32::NAN,
            closing: f32::INFINITY,
            speed: -1e30,
            away: f32::NAN,
        };
        let out = listen(&mut r, wild, 1.0);
        assert!(out.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
    }

    /// Heat's own helicopter, from the store `NFSH_STORE` points at, flying 40 m and
    /// 400 m off: heard, finite, quieter far.
    #[test]
    fn heats_helicopter_is_heard_flying() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = frostbite::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let sound = HeliSound::read(&store).unwrap();
        let mut levels = Vec::new();
        for distance in [40.0, 400.0] {
            let mut r = Rotor::new(sound.clone(), 48_000);
            let mut c = cue(true, distance);
            c.away = 0.2;
            let out = listen(&mut r, c, 4.0);
            assert!(out.iter().all(|x| x.is_finite()));
            levels.push(rms(&out[96_000..]));
        }
        eprintln!(
            "helicopter rms at 40 m {:.4}, at 400 m {:.4}",
            levels[0], levels[1]
        );
        assert!(levels[0] > 0.02 && levels[0] < 0.7, "{levels:?}");
        assert!(levels[1] < levels[0] * 0.5, "{levels:?}");
    }
}
