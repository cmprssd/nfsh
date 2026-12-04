//! The sound device, through cpal: plays the driven car's [`Engine`] on the system's
//! default output. The frame loop only sets the rpm and throttle (two atomics); the
//! device's own thread renders. With no device the car drives in silence.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::engine::Engine;

/// What the frame loop tells the sound thread: the rpm and throttle, as f32 bits.
#[derive(Default)]
struct Controls {
    rpm: AtomicU32,
    throttle: AtomicU32,
}

/// What the sound thread owns: the engine, rendered mono into a buffer kept between
/// callbacks, then copied to each channel in the device's format.
struct Fill {
    engine: Engine,
    controls: Arc<Controls>,
    mono: Vec<f32>,
}

impl Fill {
    fn render(&mut self, frames: usize) -> &[f32] {
        self.mono.resize(frames, 0.0);
        let rpm = f32::from_bits(self.controls.rpm.load(Ordering::Relaxed));
        let throttle = f32::from_bits(self.controls.throttle.load(Ordering::Relaxed));
        self.engine.render(rpm, throttle, &mut self.mono);
        &self.mono
    }
}

/// The engine playing on the default output. Dropping it stops the sound.
pub struct Speaker {
    controls: Arc<Controls>,
    _stream: cpal::Stream,
}

impl Speaker {
    /// Opens the default output and plays the engine `make` builds for its rate.
    pub fn open(make: impl FnOnce(u32) -> Engine) -> Result<Self, String> {
        let device = (cpal::default_host().default_output_device()).ok_or("no sound output")?;
        let supported = device.default_output_config().map_err(|e| e.to_string())?;
        let config = supported.config();
        let channels = usize::from(config.channels.max(1));
        let engine = make(config.sample_rate);
        let controls = Arc::new(Controls::default());
        let mut fill = Fill {
            engine,
            controls: Arc::clone(&controls),
            mono: Vec::new(),
        };
        let error = |e: cpal::Error| eprintln!("  sound: {e}");
        let stream = match supported.sample_format() {
            cpal::SampleFormat::F32 => device.build_output_stream(
                config,
                move |out: &mut [f32], _: &_| {
                    let mono = fill.render(out.len() / channels);
                    for (frame, &s) in out.chunks_mut(channels).zip(mono) {
                        frame.fill(s);
                    }
                },
                error,
                None,
            ),
            cpal::SampleFormat::I16 => device.build_output_stream(
                config,
                move |out: &mut [i16], _: &_| {
                    let mono = fill.render(out.len() / channels);
                    for (frame, &s) in out.chunks_mut(channels).zip(mono) {
                        frame.fill((s * 32767.0) as i16);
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
            _stream: stream,
        })
    }

    /// The engine's rpm and the throttle held, for the sound thread's next buffer.
    pub fn set(&self, rpm: f32, throttle: f32) {
        self.controls.rpm.store(rpm.to_bits(), Ordering::Relaxed);
        (self.controls.throttle).store(throttle.to_bits(), Ordering::Relaxed);
    }
}
