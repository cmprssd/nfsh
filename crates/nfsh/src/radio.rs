//! The cops' radio heard: roadblocks and the pursuit's moments called in ([`Call`])
//! said as Heat's sentences ([`frostbite::cop_radio`]), one at a time. A thread of its own picks
//! and decodes each sentence, so neither the frame loop nor the sound thread waits on
//! it; the sound thread plays the sentences it is handed in turn ([`Voice`]). See
//! DECISIONS "The cops' radio on roadblocks" and "The cops' radio in the pursuit".

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use frostbite::audio::Wave;
use frostbite::cop_radio::{self, Place, Radio as Lines};

/// The patrol cars whose voices the radio has (`patrol_car_ID`'s values, 1 to 4).
pub const PATROL_CARS: u32 = 4;
/// The most calls kept untaken.
const MOST_CALLS: usize = 16;

/// Something called in on the cops' radio: the sentence event, the patrol car saying
/// it (the lead unit, for the helicopter's), whether by night, why the car is out of
/// the pursuit (`LOST_PC`'s [`cop_radio::LOST_REASON`]; 0 for the rest), and where the
/// player is (none for the roadblocks').
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Call {
    pub event: &'static str,
    pub patrol_car: u32,
    pub night: bool,
    pub lost_reason: u32,
    pub place: Place,
}

/// Adds `call` to `calls`; nobody taking them (a headless run), the oldest give way.
pub fn queue(calls: &mut Vec<Call>, call: Call) {
    if calls.len() >= MOST_CALLS {
        calls.remove(0);
    }
    calls.push(call);
}

/// The pursuit's moments on the radio (the sentence database's event names): it
/// starts, a cop finds the player again after searching, the cops start searching,
/// busted, escaped, a patrol car joins or is wrecked, and the helicopter is sent,
/// arrives over the player and leaves.
pub const PURSUIT_START: &str = "PURSUIT_START_GENERIC";
pub const FOUND: &str = "PURSUIT_START_AFTER_SEARCH";
pub const SEARCH: &str = "SEARCH_STARTED";
pub const BUSTED: &str = "BUSTED_GENERIC";
pub const ESCAPED: &str = "ESCAPED_GENERIC";
pub const ARRIVED: &str = "PATROL_CAR_ARRIVED";
pub const DISABLED: &str = "PATROL_CAR_DISABLED";
pub const HELI_SENT: &str = "HELICOPTER_DISPATCHED";
pub const HELI_ARRIVES: &str = "HELICOPTER_ARRIVES";
pub const HELI_LEAVES: &str = "HELICOPTER_DEPARTS";
/// Its later moments: the busting begun and run out, a heat level up, a patrol car
/// out of the pursuit, a cop hit head on or on its side, rammed by the player or
/// ramming the player, and a cop's health low.
pub const BUSTING: &str = "BUSTING";
pub const BUSTING_FAILED: &str = "BUSTING_FAILED";
pub const ESCALATION: &str = "ESCALATION";
pub const LOST: &str = "LOST_PC";
pub const HEAD_ON: &str = "COLLISION_COP_HEAD_ON";
pub const SIDE: &str = "COLLISION_COP_SIDE";
pub const RAMMED: &str = "COLLISION_PLAYER_TO_COP_AGGRESSION";
pub const RAMMING: &str = "COLLISION_COP_TO_PLAYER_AGGRESSION";
pub const HEALTH_LOW: &str = "COLLISION_HEALTH_LOW_COP";
/// The busting run out, told as the unit's line and then dispatch asking where the
/// player is and the unit's answer: said for [`BUSTING_FAILED`] when the player's
/// place has lines ([`said_as`]).
pub const BUSTING_FAILED_UNIT: &str = "BUSTING_FAILED_LOCATION_UPDATE_P1";
pub const LOCATION_UPDATE: &str = "BUSTING_FAILED_LOCATION_UPDATE_P2";
pub const PURSUIT_EVENTS: [&str; 21] = [
    PURSUIT_START,
    FOUND,
    SEARCH,
    BUSTED,
    ESCAPED,
    ARRIVED,
    DISABLED,
    HELI_SENT,
    HELI_ARRIVES,
    HELI_LEAVES,
    BUSTING,
    BUSTING_FAILED,
    ESCALATION,
    LOST,
    HEAD_ON,
    SIDE,
    RAMMED,
    RAMMING,
    HEALTH_LOW,
    BUSTING_FAILED_UNIT,
    LOCATION_UPDATE,
];

/// The events `event` is said as: the busting run out as its location update when
/// `placed` (the player's place has lines for it), else itself.
pub fn said_as(event: &'static str, placed: bool) -> Vec<&'static str> {
    if event == BUSTING_FAILED && placed {
        vec![BUSTING_FAILED_UNIT, LOCATION_UPDATE]
    } else {
        vec![event]
    }
}

/// Every event the radio may be asked to say: the pursuit's, and the roadblocks' when
/// there are any.
pub fn events(roadblocks: bool) -> Vec<&'static str> {
    let mut out = PURSUIT_EVENTS.to_vec();
    if roadblocks {
        out.extend(crate::roadblock::events());
    }
    out
}

/// The voice of the cop numbered `id` (its own number, kept through reordering):
/// 1 to [`PATROL_CARS`] in turn.
pub fn voice(id: usize) -> u32 {
    (id % PATROL_CARS as usize) as u32 + 1
}

/// How loud the radio plays, of full scale (decided by Claude, pending review: under
/// the blows' 0.8, over the engine at cruise).
pub const LEVEL: f32 = 0.6;
/// A sentence not begun this long after it was called in is dropped: it would be
/// about something long past (decided by Claude, pending review).
pub const STALE: Duration = Duration::from_secs(4);
/// The most sentences waiting their turn; the oldest give way.
pub const WAITING: usize = 2;

/// A sentence ready to play: its samples at the output rate, and when it was called in.
pub struct Said {
    pub samples: Vec<f32>,
    pub called: Instant,
}

/// The sentences waiting, shared by the radio's thread and the sound thread.
pub type Waiting = Arc<Mutex<VecDeque<Said>>>;

/// The sentence playing, on the sound thread.
pub struct Voice {
    waiting: Waiting,
    playing: Vec<f32>,
    at: usize,
}

impl Voice {
    pub fn new(waiting: Waiting) -> Self {
        Self {
            waiting,
            playing: Vec::new(),
            at: 0,
        }
    }

    /// Adds the radio into `out`: the sentence playing, then the next one waiting
    /// that isn't stale at `now`. Never waits: a locked queue is looked at next buffer.
    pub fn render(&mut self, out: &mut [f32], now: Instant) {
        let mut k = 0;
        while k < out.len() {
            if self.at >= self.playing.len() {
                let Ok(mut waiting) = self.waiting.try_lock() else {
                    return;
                };
                let next = std::iter::from_fn(|| waiting.pop_front())
                    .find(|s| now.saturating_duration_since(s.called) <= STALE);
                drop(waiting);
                match next {
                    Some(s) => (self.playing, self.at) = (s.samples, 0),
                    None => return,
                }
            }
            let n = (out.len() - k).min(self.playing.len() - self.at);
            let from = &self.playing[self.at..self.at + n];
            for (o, s) in out[k..k + n].iter_mut().zip(from) {
                *o += s;
            }
            (k, self.at) = (k + n, self.at + n);
        }
    }
}

/// `waves` one after another at `rate`, at [`LEVEL`] (linear interpolation).
pub fn join(waves: &[Wave], rate: u32) -> Vec<f32> {
    let mut out = Vec::new();
    for w in waves.iter().filter(|w| w.rate > 0 && !w.samples.is_empty()) {
        let step = f64::from(w.rate) / f64::from(rate.max(1));
        let n = (w.samples.len() as f64 / step).round() as usize;
        out.extend((0..n).map(|i| {
            let x = i as f64 * step;
            let (j, f) = ((x as usize).min(w.samples.len() - 1), (x.fract()) as f32);
            let a = f32::from(w.samples[j]);
            let b = f32::from(*w.samples.get(j + 1).unwrap_or(&w.samples[j]));
            (a + (b - a) * f) / 32_768.0 * LEVEL
        }));
    }
    out
}

/// The radio: calls go to its thread, which says each and hands it to the [`Voice`].
pub struct Radio {
    calls: mpsc::Sender<(Call, Instant)>,
    pub voice: Voice,
}

impl Radio {
    /// Starts the radio's thread with `lines`, its sentences made at `rate`.
    pub fn new(lines: Lines, rate: u32) -> Self {
        let waiting: Waiting = Arc::default();
        let (calls, heard) = mpsc::channel::<(Call, Instant)>();
        let handed = Arc::clone(&waiting);
        // Ends when the sender goes, with the speaker.
        let spawned = std::thread::Builder::new()
            .name("radio".into())
            .spawn(move || {
                let mut seed = 0x2545_F491_4F6C_DD1Du64;
                let mut roll = move || {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    (seed >> 40) as f32 / (1u64 << 24) as f32
                };
                let mut last = HashMap::new();
                for (call, at) in heard {
                    let value = cop_radio::values_at(
                        call.patrol_car,
                        call.night,
                        call.lost_reason,
                        call.place,
                    );
                    let placed = call.event == BUSTING_FAILED
                        && !lines.sayable(LOCATION_UPDATE, &value).is_empty();
                    let events = said_as(call.event, placed);
                    let said: Result<Vec<Vec<Wave>>, _> = (events.iter())
                        .map(|e| lines.say(e, &value, &mut roll, &mut last))
                        .collect();
                    match said.map(|w| w.concat()) {
                        Ok(waves) => {
                            let said = Said {
                                samples: join(&waves, rate),
                                called: at,
                            };
                            if let Ok(mut w) = handed.lock() {
                                w.push_back(said);
                                while w.len() > WAITING {
                                    w.pop_front();
                                }
                            }
                        }
                        Err(e) => eprintln!("  radio: {e}"),
                    }
                }
            });
        if let Err(e) = spawned {
            eprintln!("  radio: {e}");
        }
        Self {
            calls,
            voice: Voice::new(waiting),
        }
    }

    /// The sender calls go to, kept by the speaker; the voice goes to the sound thread.
    pub fn split(self) -> (mpsc::Sender<(Call, Instant)>, Voice) {
        (self.calls, self.voice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(samples: Vec<f32>, called: Instant) -> Said {
        Said { samples, called }
    }

    #[test]
    fn sentences_play_whole_one_after_another_and_stale_ones_are_dropped() {
        let waiting: Waiting = Arc::default();
        let now = Instant::now();
        {
            let mut w = waiting.lock().unwrap();
            w.push_back(said(vec![0.1; 3], now));
            w.push_back(said(vec![0.5; 2], now - STALE - Duration::from_secs(1)));
            w.push_back(said(vec![0.2; 2], now));
        }
        let mut v = Voice::new(Arc::clone(&waiting));
        let mut out = vec![0.0; 4];
        v.render(&mut out, now);
        // The first whole, the stale one skipped, the third begun in the same buffer.
        assert_eq!(out, [0.1, 0.1, 0.1, 0.2]);
        let mut out = vec![1.0; 3];
        v.render(&mut out, now);
        assert_eq!(out, [1.2, 1.0, 1.0], "added to what is there, then silent");
        assert!(waiting.lock().unwrap().is_empty());
    }

    #[test]
    fn the_busting_run_out_is_told_as_the_location_update_when_the_place_has_lines() {
        assert_eq!(
            said_as(BUSTING_FAILED, true),
            [BUSTING_FAILED_UNIT, LOCATION_UPDATE]
        );
        assert_eq!(said_as(BUSTING_FAILED, false), [BUSTING_FAILED]);
        assert_eq!(said_as(PURSUIT_START, true), [PURSUIT_START]);
    }

    #[test]
    fn a_line_is_resampled_to_the_output_and_played_at_the_radio_level() {
        let w = Wave {
            rate: 48_000,
            samples: vec![16_384; 480],
        };
        let out = join(&[w.clone(), w], 44_100);
        assert_eq!(out.len(), 2 * 441);
        assert!(out.iter().all(|&s| (s - 0.5 * LEVEL).abs() < 1e-6));
    }
}
