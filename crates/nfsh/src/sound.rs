//! The sound device, through cpal: plays the driven car's [`Engine`], and its skids,
//! blows, wind and scrape ([`Effects`]), what breaks ([`Crashes`]), the rain ([`Rain`]), the chasing cops' sirens ([`Sirens`]) and the
//! police helicopter ([`Rotor`]), the cops' radio ([`crate::radio`]) and Heat's songs
//! ([`crate::music`]) where they could be read, on the system's default output. The frame loop only sets atomics
//! (rpm, throttle, the skid, the speed, the rain, the strongest blow and scrape since the last
//! buffer) and the sirens' and helicopter's latest cues, which the sound thread takes without waiting;
//! the device's own thread renders, all but the songs in mono. With no device the car drives in silence.

use std::cell::Cell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::crash::{Crashes, Hit};
use crate::drive::Blows;
use crate::effects::{Effects, Skid};
use crate::engine::Engine;
use crate::music::{self, Cue};
use crate::radio::{Call, Radio, Voice};
use crate::rain::Rain;
use crate::rotor::{Rotor, RotorCue};
use crate::sirens::{SirenCue, Sirens};

/// What the frame loop tells the sound thread, as f32 bits: the rpm and throttle, the
/// skid (and the brakes on, 0 or 1), the car's speed, and the fastest blows and scrape
/// not yet heard (taken by the sound thread, so a blow between two buffers isn't lost).
#[derive(Default)]
struct Controls {
    rpm: AtomicU32,
    throttle: AtomicU32,
    lateral: AtomicU32,
    spin: AtomicU32,
    braking: AtomicU32,
    wall_blow: AtomicU32,
    car_blow: AtomicU32,
    speed: AtomicU32,
    scrape: AtomicU32,
    /// How hard it rains, the weather's eased amount, 0 to 1.
    rain: AtomicU32,
    /// Tyres burst and whole again, not yet heard (counts).
    bursts: AtomicU32,
    reinflated: AtomicU32,
    /// The sirens' cues, newest last set; none since the sound thread took them.
    cues: Mutex<Option<Vec<SirenCue>>>,
    /// The helicopter's cue, the same way.
    rotor: Mutex<Option<RotorCue>>,
    /// Another car's engine, to play from the next buffer on.
    engine: Mutex<Option<Engine>>,
    /// Crashes not yet started.
    crashes: Mutex<Vec<Hit>>,
}

/// The most crashes waiting for the sound thread: more are dropped.
const MOST_WAITING: usize = 8;

fn load(a: &AtomicU32) -> f32 {
    f32::from_bits(a.load(Ordering::Relaxed))
}

/// What the sound thread owns: the engine, rendered mono into a buffer kept between
/// callbacks, then the music over it in stereo, copied to the channels in the device's format.
struct Fill {
    engine: Engine,
    effects: Option<Effects>,
    rain: Option<Rain>,
    sirens: Option<Sirens>,
    rotor: Option<Rotor>,
    radio: Option<Voice>,
    music: Option<music::Voice>,
    crashes: Crashes,
    controls: Arc<Controls>,
    mono: Vec<f32>,
    stereo: Vec<[f32; 2]>,
}

impl Fill {
    fn render(&mut self, frames: usize) -> &[[f32; 2]] {
        self.mono.resize(frames, 0.0);
        let c = &self.controls;
        if let Ok(mut next) = c.engine.try_lock()
            && let Some(engine) = next.take()
        {
            self.engine = engine;
        }
        self.engine.set_speed(load(&c.speed));
        self.engine
            .render(load(&c.rpm), load(&c.throttle), &mut self.mono);
        if let Some(e) = &mut self.effects {
            e.strike(Blows {
                wall: f32::from_bits(c.wall_blow.swap(0, Ordering::Relaxed)),
                car: f32::from_bits(c.car_blow.swap(0, Ordering::Relaxed)),
                scrape: f32::from_bits(c.scrape.swap(0, Ordering::Relaxed)),
                bursts: c.bursts.swap(0, Ordering::Relaxed),
                reinflated: c.reinflated.swap(0, Ordering::Relaxed),
                at: None,
            });
            let skid = Skid {
                lateral: load(&c.lateral),
                spin: load(&c.spin),
                braking: load(&c.braking) > 0.5,
            };
            e.render(skid, load(&c.speed), &mut self.mono);
        }
        if let Ok(mut hits) = c.crashes.try_lock() {
            for hit in hits.drain(..) {
                self.crashes.start(hit);
            }
        }
        self.crashes.render(&mut self.mono);
        if let Some(r) = &mut self.rain {
            r.render(load(&c.rain), load(&c.speed), &mut self.mono);
        }
        if let Some(s) = &mut self.sirens {
            // Never waits on the frame loop: a locked cue is taken next buffer.
            if let Ok(mut cues) = c.cues.try_lock()
                && let Some(cues) = cues.take()
            {
                s.cue(&cues);
            }
            s.render(&mut self.mono);
        }
        if let Some(r) = &mut self.rotor {
            if let Ok(mut cue) = c.rotor.try_lock()
                && let Some(cue) = cue.take()
            {
                r.cue(cue);
            }
            r.render(&mut self.mono);
        }
        if let Some(r) = &mut self.radio {
            r.render(&mut self.mono, Instant::now());
        }
        self.stereo.clear();
        self.stereo.extend(self.mono.iter().map(|&s| [s; 2]));
        if let Some(m) = &mut self.music {
            m.render(&mut self.stereo);
        }
        for s in &mut self.stereo {
            *s = s.map(|s| s.clamp(-1.0, 1.0));
        }
        &self.stereo
    }
}

/// What a device's channel `k` of `channels` plays of a stereo frame: the first two a side
/// each, a lone one and any more the average.
fn channel(k: usize, channels: usize, [l, r]: [f32; 2]) -> f32 {
    match k {
        0 if channels > 1 => l,
        1 => r,
        _ => (l + r) * 0.5,
    }
}

/// What a speaker plays: the engine, and the effects, rain, sirens, helicopter,
/// radio and music if read.
pub type Voices = (
    Engine,
    Option<Effects>,
    Option<Rain>,
    Option<Sirens>,
    Option<Rotor>,
    Option<Radio>,
    Option<(mpsc::Sender<Cue>, music::Voice)>,
);

/// The engine playing on the default output. Dropping it stops the sound.
pub struct Speaker {
    controls: Arc<Controls>,
    /// Where the radio's calls go, when it has lines.
    calls: Option<mpsc::Sender<(Call, Instant)>>,
    /// Where the music's cues go, and the last one sent.
    music: Option<mpsc::Sender<Cue>>,
    cue: Cell<Option<Cue>>,
    /// Samples a second.
    rate: u32,
    _stream: cpal::Stream,
}

impl Speaker {
    /// Opens the default output and plays the engine, and the effects, sirens and
    /// helicopter if any, that `make` builds for its rate.
    pub fn open(make: impl FnOnce(u32) -> Voices) -> Result<Self, String> {
        let device = (cpal::default_host().default_output_device()).ok_or("no sound output")?;
        let supported = device.default_output_config().map_err(|e| e.to_string())?;
        let config = supported.config();
        let channels = usize::from(config.channels.max(1));
        let rate = config.sample_rate;
        let (engine, effects, rain, sirens, rotor, radio, songs) = make(rate);
        let (calls, radio) = radio.map(Radio::split).unzip();
        let (cues, songs) = songs.unzip();
        let controls = Arc::new(Controls::default());
        let mut fill = Fill {
            engine,
            effects,
            rain,
            sirens,
            rotor,
            radio,
            music: songs,
            crashes: Crashes::new(rate),
            controls: Arc::clone(&controls),
            mono: Vec::new(),
            stereo: Vec::new(),
        };
        let error = |e: cpal::Error| eprintln!("  sound: {e}");
        let stream = match supported.sample_format() {
            cpal::SampleFormat::F32 => device.build_output_stream(
                config,
                move |out: &mut [f32], _: &_| {
                    let stereo = fill.render(out.len() / channels);
                    for (frame, &s) in out.chunks_mut(channels).zip(stereo) {
                        for (k, o) in frame.iter_mut().enumerate() {
                            *o = channel(k, channels, s);
                        }
                    }
                },
                error,
                None,
            ),
            cpal::SampleFormat::I16 => device.build_output_stream(
                config,
                move |out: &mut [i16], _: &_| {
                    let stereo = fill.render(out.len() / channels);
                    for (frame, &s) in out.chunks_mut(channels).zip(stereo) {
                        for (k, o) in frame.iter_mut().enumerate() {
                            *o = (channel(k, channels, s) * 32767.0) as i16;
                        }
                    }
                },
                error,
                None,
            ),
            other => return Err(format!("the output takes {other} samples")),
        }
        .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Self {
            controls,
            calls,
            music: cues,
            cue: Cell::new(None),
            rate,
            _stream: stream,
        })
    }

    /// The engine's rpm and the throttle held, for the sound thread's next buffer.
    pub fn set(&self, rpm: f32, throttle: f32) {
        self.controls.rpm.store(rpm.to_bits(), Ordering::Relaxed);
        (self.controls.throttle).store(throttle.to_bits(), Ordering::Relaxed);
    }

    /// Plays the engine `make` builds for the output's rate from the sound thread's next
    /// buffer on, in the last one's place: another car's.
    pub fn engine(&self, make: impl FnOnce(u32) -> Engine) {
        let engine = make(self.rate);
        if let Ok(mut at) = self.controls.engine.lock() {
            *at = Some(engine);
        }
    }

    /// The cops' sirens as the frame loop sees them now, for the sound thread's next
    /// buffer.
    pub fn sirens(&self, cues: Vec<SirenCue>) {
        if let Ok(mut at) = self.controls.cues.lock() {
            *at = Some(cues);
        }
    }

    /// A call on the cops' radio, for it to say when its turn comes.
    pub fn radio(&self, call: Call) {
        if let Some(c) = &self.calls {
            // The radio's thread gone (it can't be), the call is dropped.
            let _ = c.send((call, Instant::now()));
        }
    }

    /// What the music goes by now; only a change is sent on.
    pub fn music(&self, cue: Cue) {
        if let Some(m) = &self.music
            && self.cue.replace(Some(cue)) != Some(cue)
        {
            // The music's thread gone (nothing to play), the cue is dropped.
            let _ = m.send(cue);
        }
    }

    /// How hard it rains now (the weather's eased amount, 0 to 1), for the sound
    /// thread's next buffer.
    pub fn rain(&self, amount: f32) {
        (self.controls.rain).store(amount.to_bits(), Ordering::Relaxed);
    }

    /// Something broken by a car, to be heard from the sound thread's next buffer.
    pub fn crash(&self, hit: Hit) {
        if let Ok(mut hits) = self.controls.crashes.lock()
            && hits.len() < MOST_WAITING
        {
            hits.push(hit);
        }
    }

    /// The helicopter as the frame loop sees it now, for the sound thread's next buffer.
    pub fn rotor(&self, cue: RotorCue) {
        if let Ok(mut at) = self.controls.rotor.lock() {
            *at = Some(cue);
        }
    }

    /// The tyres' skid, the car's speed in m/s, and the blows against a wall and a car
    /// and the scrape along a wall, for the sound thread's next buffer: the fastest of
    /// each since it last took them is played; and every tyre burst or whole again.
    pub fn effects(&self, skid: Skid, speed: f32, blows: Blows) {
        let c = &self.controls;
        c.speed.store(speed.to_bits(), Ordering::Relaxed);
        c.lateral.store(skid.lateral.to_bits(), Ordering::Relaxed);
        c.spin.store(skid.spin.to_bits(), Ordering::Relaxed);
        c.braking.store(
            f32::from(u8::from(skid.braking)).to_bits(),
            Ordering::Relaxed,
        );
        // A non-negative f32's bits order as the number does.
        let taken = [
            (&c.wall_blow, blows.wall),
            (&c.car_blow, blows.car),
            (&c.scrape, blows.scrape),
        ];
        for (at, blow) in taken {
            if blow.is_finite() && blow > 0.0 {
                at.fetch_max(blow.to_bits(), Ordering::Relaxed);
            }
        }
        c.bursts.fetch_add(blows.bursts, Ordering::Relaxed);
        c.reinflated.fetch_add(blows.reinflated, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_goes_to_one_channel_two_or_six() {
        let of = |n: usize| -> Vec<f32> { (0..n).map(|k| channel(k, n, [1.0, 0.0])).collect() };
        assert_eq!(of(1), [0.5]);
        assert_eq!(of(2), [1.0, 0.0]);
        assert_eq!(of(6), [1.0, 0.0, 0.5, 0.5, 0.5, 0.5]);
    }
}
