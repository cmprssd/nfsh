//! `view --drive`: what breaks heard as it breaks (DECISIONS "The crash heard"). Each
//! breaking prop names the recording Heat plays for it ([`frostbite::level::Crash`]);
//! [`Recordings`] reads them on a thread of its own as the zones that place them come,
//! so a hit never waits on a read; the frame loop turns each hit ([`Struck`]) into a
//! [`Hit`] by how fast and how near it was, and the sound thread plays it ([`Crashes`]).

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};

use frostbite::audio::Wave;
use frostbite::store::Store;

use crate::effects::blow_gain;
use crate::props::Struck;

/// How loud a crash is at full speed and next to the player, as a blow is.
const LEVEL: f32 = 0.8;
/// How far off another car's crash is still heard, metres: it fades to nothing there,
/// as the square of the way.
const HEARD_WITHIN: f32 = 60.0;
/// The most crashes playing at once; a new one takes the oldest one's place.
const MOST_PLAYING: usize = 6;

/// The crash recordings read, by their wave asset's partition GUID: each a few
/// variations (none where it couldn't be read).
type Read = Arc<Mutex<HashMap<[u8; 16], Arc<Vec<Wave>>>>>;

/// The crash recordings, read on their own thread as they are asked for.
pub struct Recordings {
    read: Read,
    asked: Mutex<HashSet<[u8; 16]>>,
    ask: Mutex<Sender<Vec<[u8; 16]>>>,
}

impl Recordings {
    /// Starts the thread that reads them from `store`; it ends when this is dropped.
    pub fn open(store: Arc<Store>) -> Self {
        let read = Read::default();
        let (ask, asks) = mpsc::channel::<Vec<[u8; 16]>>();
        let into = Arc::clone(&read);
        std::thread::spawn(move || {
            let (Ok(mut entries), chunks) = (store.entries(), store.whole_chunks()) else {
                return;
            };
            for sounds in asks {
                for guid in sounds {
                    let waves = frostbite::audio::crash_waves(&store, &mut entries, &chunks, &guid)
                        .inspect_err(|e| eprintln!("  crash sound: {e}"))
                        .unwrap_or_default();
                    let waves = waves
                        .into_iter()
                        .filter(|w| w.rate > 0 && !w.samples.is_empty());
                    if let Ok(mut read) = into.lock() {
                        read.insert(guid, Arc::new(waves.collect()));
                    }
                }
            }
        });
        Self {
            read,
            asked: Mutex::default(),
            ask: Mutex::new(ask),
        }
    }

    /// Has those of `sounds` not asked for before read.
    pub fn want(&self, sounds: impl IntoIterator<Item = [u8; 16]>) {
        let Ok(mut asked) = self.asked.lock() else {
            return;
        };
        let new: Vec<[u8; 16]> = sounds.into_iter().filter(|s| asked.insert(*s)).collect();
        if !new.is_empty()
            && let Ok(ask) = self.ask.lock()
        {
            // The thread gone (it can't be), they are never heard.
            let _ = ask.send(new);
        }
    }

    /// The variations of `sound`, if read; never waits for the reading thread.
    pub fn get(&self, sound: &[u8; 16]) -> Option<Arc<Vec<Wave>>> {
        let read = self.read.try_lock().ok()?;
        read.get(sound).filter(|w| !w.is_empty()).cloned()
    }
}

/// A crash to play: its recording's variations, and how loud.
#[derive(Debug, Clone)]
pub struct Hit {
    pub waves: Arc<Vec<Wave>>,
    pub gain: f32,
}

/// How loud `struck` is heard from the player's car at `listener`: by how fast it was
/// hit, as a blow is, and, where another car hit it, by how far off it is.
pub fn gain(struck: &Struck, listener: [f32; 3]) -> f32 {
    let near = if struck.player {
        1.0
    } else {
        let d = (0..3)
            .map(|k| (struck.at[k] - listener[k]).powi(2))
            .sum::<f32>()
            .sqrt();
        (1.0 - d / HEARD_WITHIN).clamp(0.0, 1.0).powi(2)
    };
    let g = LEVEL * blow_gain(struck.speed) * near;
    if g.is_finite() { g } else { 0.0 }
}

/// One playing.
struct Playing {
    waves: Arc<Vec<Wave>>,
    wave: usize,
    pos: f64,
    gain: f32,
}

/// The crashes playing, rendered at a rate on the sound thread.
pub struct Crashes {
    playing: Vec<Playing>,
    /// Which variation the next one of a recording plays: they take turns.
    turn: usize,
    out_rate: f32,
}

impl Crashes {
    pub fn new(out_rate: u32) -> Self {
        Self {
            playing: Vec::new(),
            turn: 0,
            out_rate: out_rate.max(1) as f32,
        }
    }

    /// Starts `hit`, unless it is silent or has nothing to play.
    pub fn start(&mut self, hit: Hit) {
        let n = hit.waves.len();
        if n == 0 || hit.gain.is_nan() || hit.gain <= 0.0 {
            return;
        }
        if self.playing.len() >= MOST_PLAYING {
            self.playing.remove(0);
        }
        self.turn = self.turn.wrapping_add(1);
        self.playing.push(Playing {
            wave: self.turn % n,
            waves: hit.waves,
            pos: 0.0,
            gain: hit.gain.min(1.0),
        });
    }

    /// Adds into `out` (mono) the crashes playing; those that end are let go.
    pub fn render(&mut self, out: &mut [f32]) {
        for p in &mut self.playing {
            let w = &p.waves[p.wave];
            let step = f64::from(w.rate as f32 / self.out_rate);
            for o in out.iter_mut() {
                *o += crate::engine::at(&w.samples, p.pos) * p.gain;
                p.pos += step;
            }
        }
        self.playing
            .retain(|p| p.pos < p.waves[p.wave].samples.len() as f64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frostbite::level::Crash;

    fn struck(speed: f32, player: bool, at: [f32; 3]) -> Struck {
        Struck {
            crash: Crash::default(),
            at,
            speed,
            player,
            effect: None,
            v: [0.0; 2],
        }
    }

    #[test]
    fn a_crash_is_as_loud_as_the_hit_was_hard_and_near() {
        let me = [0.0; 3];
        let hard = gain(&struck(20.0, true, [100.0, 0.0, 0.0]), me);
        assert!((hard - LEVEL).abs() < 1e-6, "{hard}");
        assert!(gain(&struck(3.0, true, me), me) < hard);
        assert_eq!(gain(&struck(0.5, true, me), me), 0.0);
        // Another car's: fainter further off, gone past the reach.
        let near = gain(&struck(20.0, false, [10.0, 0.0, 0.0]), me);
        let far = gain(&struck(20.0, false, [40.0, 0.0, 0.0]), me);
        assert!(hard > near && near > far && far > 0.0, "{near} {far}");
        assert_eq!(gain(&struck(20.0, false, [70.0, 0.0, 0.0]), me), 0.0);
        assert_eq!(gain(&struck(f32::NAN, true, me), me), 0.0);
    }

    fn waves() -> Arc<Vec<Wave>> {
        let wave = |v: i16| Wave {
            rate: 24_000,
            samples: vec![v; 2_400],
        };
        Arc::new(vec![wave(16_384), wave(-16_384)])
    }

    #[test]
    fn a_crash_plays_once_at_its_gain_taking_turns_and_ends() {
        let mut c = Crashes::new(48_000);
        c.start(Hit {
            waves: waves(),
            gain: 0.5,
        });
        let mut out = vec![0.0; 1000];
        c.render(&mut out);
        // The second variation (the turn moved on), at half of half scale.
        assert!(out.iter().all(|&s| (s + 0.25).abs() < 1e-3), "{}", out[0]);
        // 2,400 samples at 24 kHz is 0.1 s: 4,800 at 48 kHz, then silence.
        let mut rest = vec![0.0; 6000];
        c.render(&mut rest);
        assert!(c.playing.is_empty());
        let mut after = vec![0.0; 100];
        c.render(&mut after);
        assert!(after.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn silent_or_empty_crashes_never_play_and_at_most_a_few_at_once() {
        let mut c = Crashes::new(48_000);
        c.start(Hit {
            waves: Arc::new(Vec::new()),
            gain: 1.0,
        });
        for gain in [0.0, f32::NAN] {
            c.start(Hit {
                waves: waves(),
                gain,
            });
        }
        assert!(c.playing.is_empty());
        for _ in 0..20 {
            c.start(Hit {
                waves: waves(),
                gain: 1.0,
            });
        }
        assert_eq!(c.playing.len(), MOST_PLAYING);
    }
}
