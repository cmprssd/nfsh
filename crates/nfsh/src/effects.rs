//! The driven car's sounds beside its engine, from Heat's shared recordings
//! (frostbite::audio::CarEffects): its tyres skidding, looped and raised by how far
//! they slip, and its blows, a metal impact over a low thump, as loud as the blow
//! was fast: a guardrail's (slow or fast) against a wall, a car's against a car; the
//! wind past it, risen with its speed as Heat's `AerodynamicsPatch` says; and its metal
//! scraping while it slides along a wall; a tyre bursting and, later, reinflating, as
//! Heat's `Wheel_BurstAndReinflate` patch plays them. Rendered into a buffer, like the engine, so a
//! test can listen without a sound device.

use frostbite::audio::{CarEffects, Wave};
use frostbite::burst_sound::Play;
use frostbite::vehicle::Handling;

use crate::drive::{Blows, Car};
use crate::engine::{CROSSFADE, Voice};

/// A tyre's skid starts at this share of its slip angle for peak grip, and is at
/// full voice at the second.
const SLIP_QUIET: f32 = 0.6;
const SLIP_LOUD: f32 = 1.3;
/// Below the first speed, m/s, a slipping tyre is quiet; it is at full voice from
/// the second.
const SKID_SPEED: [f32; 2] = [1.0, 6.0];
/// A spin ratio starts to squeal at the first and is at full voice at the second.
const SPIN: [f32; 2] = [0.1, 0.5];
/// A blow, closing at this many m/s, starts to be heard, and is at full voice at the
/// second.
const BLOW: [f32; 2] = [1.0, 12.0];
/// Seconds after a blow's sound starts before a softer blow starts another: a car
/// pressed along a wall is struck every tick.
const BLOW_GAP: f32 = 0.12;
/// At most this many one-shots play at once (a blow is two: its impact and its thump;
/// a burst one); a new one replaces the oldest.
const MOST_BLOWS: usize = 8;
/// From this closing speed, m/s, a blow against a wall plays the guardrail's fast
/// impacts, below it the slow ones (decided by Claude, pending review: Heat's own
/// switch is in its sound graph, not read).
const WALL_FAST_FROM: f32 = 6.0;
/// How loud a skid, a blow's impact and its thump are at full voice, a recording at
/// full scale being 1.
const SKID_LEVEL: f32 = 0.45;
const BLOW_LEVEL: f32 = 0.8;
const THUMP_LEVEL: f32 = 0.5;
/// A skid's pitch at full voice over its pitch at the start.
const SKID_RISE: f32 = 0.15;
/// Miles per hour in a metre per second: `AerodynamicsPatch` turns the car's speed into
/// mph before its curves.
const MPH: f32 = 2.23694;
/// The patch's wind loop: silent to the first mph, at full voice from the second, by
/// the square between; its pitch from the first factor at the first mph to the second
/// at the second. The patch also shakes both with an LFO that grows with speed, not
/// read (decided by Claude, pending review: its output range is unknown).
const WIND_MPH: [f32; 2] = [10.0, 150.0];
const WIND_PITCH: [f32; 2] = [0.9, 1.1];
const WIND_PITCH_MPH: [f32; 2] = [10.0, 200.0];
/// A scrape, sliding along a wall at this many m/s, starts to be heard, and is at
/// full voice at the second; it goes on this many seconds after the car last touched
/// the wall, so the frames between touches don't break it (decided by Claude, pending
/// review: Heat's scrape graph not read).
const SCRAPE: [f32; 2] = [0.5, 12.0];
const SCRAPE_HOLD: f32 = 0.1;
/// How loud the wind and a scrape are at full voice (decided by Claude, pending review).
const WIND_LEVEL: f32 = 0.4;
const SCRAPE_LEVEL: f32 = 0.5;
/// How loud a burst's deflate and a reinflate are at the patch's 0 dB: a blow's impact
/// at full voice (decided by Claude, pending review: the patch's loudness is relative).
const BURST_LEVEL: f32 = BLOW_LEVEL;
/// At most this many tyres' bursts or reinflates are started in one buffer.
const MOST_AT_ONCE: u32 = 4;
/// Seconds the skids' levels take to move two thirds of the way to a new value.
pub(crate) const SMOOTHING: f32 = 0.04;

/// What the tyres are doing, for the sound: how loud the sideways skid and the
/// wheelspin (or lock) are, 0 to 1, and whether the brakes are on (a lock, not a
/// spin).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Skid {
    pub lateral: f32,
    pub spin: f32,
    pub braking: bool,
}

/// 0 at `edge[0]` or below, 1 at `edge[1]` or above, smooth between; 0 for NaN.
fn smoothstep(edge: [f32; 2], x: f32) -> f32 {
    let t = ((x - edge[0]) / (edge[1] - edge[0])).clamp(0.0, 1.0);
    if t.is_nan() {
        0.0
    } else {
        t * t * (3.0 - 2.0 * t)
    }
}

impl Skid {
    /// The skid of `car` on its tyres `h`, with the brakes on or not: sideways by
    /// its tyres' slip angles against each one's angle for peak grip, while moving;
    /// spinning or locked by its tyres' spin ratios.
    pub fn of(car: &Car, h: &Handling, braking: bool) -> Self {
        let moving = smoothstep(SKID_SPEED, car.speed.hypot(car.slide));
        let lateral = (0..4)
            .map(|k| {
                let peak = h.powertrain.tyres[k / 2].lateral.peak_at.max(0.1);
                smoothstep([SLIP_QUIET, SLIP_LOUD], car.slip[k].abs() / peak)
            })
            .fold(0.0f32, f32::max);
        let spin = (car.spin.iter()).fold(0.0f32, |m, s| m.max(smoothstep(SPIN, s.abs())));
        Self {
            lateral: lateral * moving,
            spin,
            braking,
        }
    }

    /// Each tyre's skid, front left, front right, rear left, rear right, 0 to 1: its
    /// slide by its slip angle as [`Skid::of`] hears it, while moving, or its spin or
    /// lock, the louder. What its smoke follows ([`crate::particles`]).
    pub fn by_tyre(car: &Car, h: &Handling) -> [f32; 4] {
        let moving = smoothstep(SKID_SPEED, car.speed.hypot(car.slide));
        std::array::from_fn(|k| {
            let peak = h.powertrain.tyres[k / 2].lateral.peak_at.max(0.1);
            let slide = smoothstep([SLIP_QUIET, SLIP_LOUD], car.slip[k].abs() / peak) * moving;
            slide.max(smoothstep(SPIN, car.spin[k].abs()))
        })
    }

    /// The same, each level a number from 0 to 1 (NaN taken as 0).
    fn clamped(self) -> Self {
        let c = |x: f32| if x.is_nan() { 0.0 } else { x.clamp(0.0, 1.0) };
        Self {
            lateral: c(self.lateral),
            spin: c(self.spin),
            braking: self.braking,
        }
    }
}

/// How loud a blow closing at `speed` m/s sounds, 0 to 1.
pub fn blow_gain(speed: f32) -> f32 {
    smoothstep(BLOW, speed)
}

/// `x`'s place from `edge[0]` to `edge[1]`, 0 to 1; 0 for NaN.
fn ramp(edge: [f32; 2], x: f32) -> f32 {
    let t = ((x - edge[0]) / (edge[1] - edge[0])).clamp(0.0, 1.0);
    if t.is_nan() { 0.0 } else { t }
}

/// How loud the wind is at `speed` m/s, 0 to 1, and its pitch.
pub fn wind(speed: f32) -> (f32, f32) {
    let mph = speed.abs() * MPH;
    let gain = ramp(WIND_MPH, mph).powi(2);
    let pitch = WIND_PITCH[0] + (WIND_PITCH[1] - WIND_PITCH[0]) * ramp(WIND_PITCH_MPH, mph);
    (gain, pitch)
}

/// A recording looped, with a crossfade where it starts over.
pub(crate) struct Loop {
    wave: Wave,
    voice: Voice,
    /// Its level as smoothed.
    level: f32,
}

impl Loop {
    pub(crate) fn new(wave: Wave) -> Self {
        Self {
            wave,
            voice: Voice {
                fade: 1.0,
                ..Voice::default()
            },
            level: 0.0,
        }
    }

    /// Its next sample at `pitch`, the level moved toward `level` by `follow`.
    pub(crate) fn next(
        &mut self,
        level: f32,
        pitch: f32,
        out_rate: f32,
        follow: f32,
        fade: f32,
    ) -> f32 {
        self.level += (level - self.level) * follow;
        if self.level < 1e-4 {
            return 0.0;
        }
        let s = self.voice.sample(&self.wave.samples);
        let rate = self.wave.rate as f32;
        self.voice.advance(f64::from(pitch * rate / out_rate), fade);
        // Starts over before the end, so the fade reads only the recording.
        let fade_len = f64::from(CROSSFADE * rate * (1.0 + SKID_RISE));
        let len = self.wave.samples.len() as f64;
        if self.voice.pos >= len - fade_len && len > 2.0 * fade_len {
            self.voice.jump(self.voice.pos - (len - fade_len));
        }
        s * self.level
    }
}

/// The sets of a blow's recordings, indices into `Effects::sets`.
const THUMPS: usize = 0;
const CAR: usize = 1;
const WALL_SLOW: usize = 2;
const WALL_FAST: usize = 3;
const DEFLATES: usize = 4;
const REINFLATES: usize = 5;

/// A one-shot playing (a blow's, a burst's): which set and variation, how far in, how
/// loud, at what playback rate.
#[derive(Debug, Clone, Copy)]
struct Struck {
    set: usize,
    wave: usize,
    pos: f64,
    gain: f32,
    pitch: f32,
}

/// The skids, blows, wind and scrape, rendered at a rate.
pub struct Effects {
    lateral: Loop,
    peel: Loop,
    lock: Loop,
    wind: Loop,
    scrape: Loop,
    /// The scrape's level by the last slide along a wall, and seconds since it.
    scrape_gain: f32,
    since_scrape: f32,
    /// The thumps, car impacts and guardrail impacts, slow and fast; the deflates and
    /// reinflates.
    sets: [Vec<Wave>; 6],
    playing: Vec<Struck>,
    /// How the deflate and the reinflate play, and the state of the draws of their
    /// variation and pitch.
    deflate: Play,
    reinflate: Play,
    seed: u64,
    /// Each set's next variation to play (a deflate's last); per blow against a wall
    /// and a car, seconds since the last started, with its gain.
    next: [usize; 6],
    since: [f32; 2],
    last_gain: [f32; 2],
    out_rate: f32,
}

impl Effects {
    pub fn new(sounds: CarEffects, out_rate: u32) -> Self {
        Self {
            lateral: Loop::new(sounds.lateral),
            peel: Loop::new(sounds.peel),
            lock: Loop::new(sounds.lock),
            wind: Loop::new(sounds.wind),
            scrape: Loop::new(sounds.wall_scrape),
            scrape_gain: 0.0,
            since_scrape: f32::INFINITY,
            sets: [
                sounds.thumps,
                sounds.car_impacts,
                sounds.wall_slow,
                sounds.wall_fast,
                sounds.burst.deflates,
                sounds.burst.reinflates,
            ]
            .map(|set| {
                (set.into_iter())
                    .filter(|w| !w.samples.is_empty() && w.rate > 0)
                    .collect()
            }),
            playing: Vec::new(),
            deflate: sounds.burst.deflate,
            reinflate: sounds.burst.reinflate,
            seed: 0x9E37_79B9_7F4A_7C15,
            // None drawn yet.
            next: [0, 0, 0, 0, usize::MAX, usize::MAX],
            since: [f32::INFINITY; 2],
            last_gain: [0.0; 2],
            out_rate: out_rate.max(1) as f32,
        }
    }

    /// Starts the sounds of the blows against a wall and a car, each heard by its
    /// closing speed: unless it comes within [`BLOW_GAP`] of the last of its kind and
    /// is no louder. A slide along a wall keeps the scrape going, by its speed.
    pub fn strike(&mut self, blows: Blows) {
        if blows.scrape > 0.0 {
            (self.scrape_gain, self.since_scrape) = (smoothstep(SCRAPE, blows.scrape), 0.0);
        }
        let wall = if blows.wall >= WALL_FAST_FROM {
            WALL_FAST
        } else {
            WALL_SLOW
        };
        for (kind, speed, impact) in [(0, blows.wall, wall), (1, blows.car, CAR)] {
            let gain = blow_gain(speed);
            if gain <= 0.0 || (self.since[kind] < BLOW_GAP && gain <= self.last_gain[kind]) {
                continue;
            }
            self.play(impact, gain * BLOW_LEVEL);
            self.play(THUMPS, gain * THUMP_LEVEL);
            (self.since[kind], self.last_gain[kind]) = (0.0, gain);
        }
        // Each tyre burst plays a deflate, each whole again a reinflate.
        for _ in 0..blows.bursts.min(MOST_AT_ONCE) {
            self.play_drawn(DEFLATES, self.deflate);
        }
        for _ in 0..blows.reinflated.min(MOST_AT_ONCE) {
            self.play_drawn(REINFLATES, self.reinflate);
        }
    }

    /// The next draw, 0 to 1 (a xorshift).
    fn draw(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Starts set `set`'s next variation at `gain`, if it has any.
    fn play(&mut self, set: usize, gain: f32) {
        let n = self.sets[set].len();
        if n == 0 {
            return;
        }
        let wave = self.next[set] % n;
        self.next[set] = (wave + 1) % n;
        self.start(set, wave, gain, 1.0);
    }

    /// Starts one of set `set`'s variations drawn at random, never the last one again
    /// (the deflate's random selection keeps one in its history), at `how`'s gain and
    /// a pitch drawn from its range.
    fn play_drawn(&mut self, set: usize, how: Play) {
        let n = self.sets[set].len();
        if n == 0 {
            return;
        }
        let last = self.next[set];
        let mut wave = ((self.draw() * n as f32) as usize).min(n - 1);
        if n > 1 && wave == last {
            wave = (wave + 1 + ((self.draw() * (n - 1) as f32) as usize).min(n - 2)) % n;
        }
        self.next[set] = wave;
        let [lo, hi] = how.pitch;
        let pitch = lo + (hi - lo) * self.draw();
        self.start(set, wave, how.gain * BURST_LEVEL, pitch);
    }

    fn start(&mut self, set: usize, wave: usize, gain: f32, pitch: f32) {
        if self.playing.len() >= MOST_BLOWS {
            self.playing.remove(0);
        }
        let pitch = if pitch.is_finite() {
            pitch.clamp(0.25, 4.0)
        } else {
            1.0
        };
        self.playing.push(Struck {
            set,
            wave,
            pos: 0.0,
            gain,
            pitch,
        });
    }

    /// Adds into `out` (mono) the tyres skidding as `skid` says, the blows playing,
    /// the wind at `speed` m/s and the scrape while it lasts.
    pub fn render(&mut self, skid: Skid, speed: f32, out: &mut [f32]) {
        let skid = skid.clamped();
        let follow = 1.0 - (-1.0 / (SMOOTHING * self.out_rate)).exp();
        let fade = 1.0 / (CROSSFADE * self.out_rate);
        let (peel, lock) = if skid.braking {
            (0.0, skid.spin)
        } else {
            (skid.spin, 0.0)
        };
        let r = self.out_rate;
        let pitch = |level: f32| 1.0 + SKID_RISE * level;
        let (wind, wind_pitch) = wind(speed);
        let scrape = if self.since_scrape < SCRAPE_HOLD {
            self.scrape_gain
        } else {
            0.0
        };
        for o in out.iter_mut() {
            let mut mix = self
                .lateral
                .next(skid.lateral, pitch(skid.lateral), r, follow, fade);
            mix += self.peel.next(peel, pitch(peel), r, follow, fade);
            mix += self.lock.next(lock, pitch(lock), r, follow, fade);
            mix *= SKID_LEVEL;
            mix += WIND_LEVEL * self.wind.next(wind, wind_pitch, r, follow, fade);
            mix += SCRAPE_LEVEL * self.scrape.next(scrape, 1.0, r, follow, fade);
            for s in &mut self.playing {
                let w = &self.sets[s.set][s.wave];
                mix += crate::engine::at(&w.samples, s.pos) * s.gain;
                s.pos += f64::from(w.rate as f32 / r * s.pitch);
            }
            *o += mix;
        }
        let sets = &self.sets;
        (self.playing).retain(|s| s.pos < sets[s.set][s.wave].samples.len() as f64);
        for since in self.since.iter_mut().chain([&mut self.since_scrape]) {
            *since += out.len() as f32 / r;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frostbite::burst_sound::BurstSound;

    /// A second of a 300 Hz sine at 24 kHz, full scale.
    fn tone() -> Wave {
        let rate = 24_000;
        let samples = (0..rate)
            .map(|i| {
                ((i as f32 * 300.0 / rate as f32 * std::f32::consts::TAU).sin() * 32_000.0) as i16
            })
            .collect();
        Wave { rate, samples }
    }

    fn effects() -> Effects {
        let sounds = CarEffects {
            lateral: tone(),
            peel: tone(),
            lock: tone(),
            thumps: vec![tone(); 3],
            car_impacts: vec![tone(); 2],
            wall_slow: vec![tone()],
            wall_fast: vec![tone(); 2],
            wind: tone(),
            wall_scrape: tone(),
            burst: BurstSound {
                deflates: vec![tone(); 5],
                deflate: Play {
                    gain: 1.0,
                    pitch: [1.0, 1.2],
                },
                reinflates: vec![tone()],
                reinflate: Play {
                    gain: 0.7,
                    pitch: [1.0, 1.2],
                },
            },
        };
        Effects::new(sounds, 48_000)
    }

    fn peak(out: &[f32]) -> f32 {
        out.iter().fold(0.0f32, |m, s| m.max(s.abs()))
    }

    /// A tyre burst plays one deflate, never the same variation twice running, at a
    /// pitch in the patch's range; a tyre whole again plays the reinflate; nothing
    /// else does.
    #[test]
    fn a_burst_plays_one_deflate_per_tyre_and_a_reinflate_when_whole() {
        let mut e = effects();
        e.strike(Blows::default());
        assert!(e.playing.is_empty());
        e.strike(Blows {
            bursts: 1,
            ..Blows::default()
        });
        assert_eq!(e.playing.len(), 1);
        assert_eq!(e.playing[0].set, DEFLATES);
        e.strike(Blows {
            bursts: 2,
            ..Blows::default()
        });
        let deflates: Vec<_> = (e.playing.iter()).filter(|s| s.set == DEFLATES).collect();
        assert_eq!(deflates.len(), 3);
        for w in deflates.windows(2) {
            assert_ne!(w[0].wave, w[1].wave);
        }
        for s in &deflates {
            assert!((1.0..=1.2).contains(&s.pitch), "{}", s.pitch);
            assert!((s.gain - BURST_LEVEL).abs() < 1e-6);
        }
        e.strike(Blows {
            reinflated: 1,
            ..Blows::default()
        });
        let reinflate = e.playing.last().unwrap();
        assert_eq!(reinflate.set, REINFLATES);
        assert!((reinflate.gain - 0.7 * BURST_LEVEL).abs() < 1e-6);
        // Heard, then over: a second of tone, at most 1.2 times as fast.
        let mut out = vec![0.0; 4_800];
        e.render(Skid::default(), 0.0, &mut out);
        assert!(peak(&out) > 0.5, "{}", peak(&out));
        let mut rest = vec![0.0; 48_000];
        e.render(Skid::default(), 0.0, &mut rest);
        assert!(e.playing.is_empty());
        // Many deflates in a row never repeat one straight after itself.
        let mut last = usize::MAX;
        for _ in 0..200 {
            e.strike(Blows {
                bursts: 1,
                ..Blows::default()
            });
            let wave = e.playing.last().unwrap().wave;
            assert_ne!(wave, last);
            last = wave;
        }
    }

    #[test]
    fn no_slip_and_no_blow_is_silent() {
        let mut e = effects();
        let mut out = vec![0.0; 4800];
        e.render(Skid::default(), 0.0, &mut out);
        e.strike(Blows {
            wall: 0.5,
            car: 0.5,
            ..Blows::default()
        });
        e.render(Skid::default(), 0.0, &mut out);
        assert_eq!(peak(&out), 0.0);
    }

    #[test]
    fn a_skid_is_heard_finite_and_bounded() {
        let mut e = effects();
        let mut out = vec![0.0; 48_000 * 3];
        let skid = Skid {
            lateral: 1.0,
            spin: 1.0,
            braking: false,
        };
        e.render(skid, 0.0, &mut out);
        assert!(out.iter().all(|s| s.is_finite()));
        // Two loops at full voice, each at most the level; heard once smoothed in,
        // through the loops' restarts.
        assert!(peak(&out) <= 2.0 * SKID_LEVEL + 1e-3);
        assert!(peak(&out[48_000 * 2..]) > SKID_LEVEL);
        // Nonsense in is taken as nothing, or full voice.
        let mut out = vec![0.0; 4800];
        let wild = Skid {
            lateral: f32::NAN,
            spin: 1e9,
            braking: true,
        };
        e.render(wild, 0.0, &mut out);
        assert!(out.iter().all(|s| s.is_finite()) && peak(&out) <= 3.0 * SKID_LEVEL);
    }

    #[test]
    fn a_blow_sounds_by_its_speed_once_and_ends() {
        assert_eq!(blow_gain(0.0), 0.0);
        assert_eq!(blow_gain(f32::NAN), 0.0);
        assert_eq!(blow_gain(100.0), 1.0);
        assert!(blow_gain(4.0) < blow_gain(8.0));
        let (mut soft, mut hard) = (effects(), effects());
        let (mut a, mut b) = (vec![0.0; 4800], vec![0.0; 4800]);
        let wall = |speed| Blows {
            wall: speed,
            car: 0.0,
            ..Blows::default()
        };
        soft.strike(wall(3.0));
        hard.strike(wall(30.0));
        soft.render(Skid::default(), 0.0, &mut a);
        hard.render(Skid::default(), 0.0, &mut b);
        assert!(0.0 < peak(&a) && peak(&a) < peak(&b));
        assert!(peak(&b) <= BLOW_LEVEL + THUMP_LEVEL + 1e-3);
        // A blow every tick along a wall, softer than the first, starts no more.
        for _ in 0..10 {
            hard.strike(wall(3.0));
        }
        assert_eq!(hard.playing.len(), 2);
        // The one-second recording ends, and the voice with it.
        let mut rest = vec![0.0; 48_000];
        hard.render(Skid::default(), 0.0, &mut rest);
        assert!(hard.playing.is_empty());
        let mut after = vec![0.0; 4800];
        hard.render(Skid::default(), 0.0, &mut after);
        assert_eq!(peak(&after), 0.0);
    }

    #[test]
    fn a_blow_plays_its_kinds_impact_over_a_thump() {
        let sets = |e: &Effects| e.playing.iter().map(|s| s.set).collect::<Vec<_>>();
        let mut e = effects();
        e.strike(Blows {
            wall: 3.0,
            car: 0.0,
            ..Blows::default()
        });
        assert_eq!(sets(&e), [WALL_SLOW, THUMPS]);
        let mut e = effects();
        e.strike(Blows {
            wall: 9.0,
            car: 4.0,
            ..Blows::default()
        });
        assert_eq!(sets(&e), [WALL_FAST, THUMPS, CAR, THUMPS]);
        // The thumps take turns.
        let waves: Vec<_> = e.playing.iter().map(|s| (s.set, s.wave)).collect();
        assert_eq!(waves[1], (THUMPS, 0));
        assert_eq!(waves[3], (THUMPS, 1));
        // A kind with no recordings still plays its thump.
        let mut bare = effects();
        bare.sets[CAR].clear();
        bare.strike(Blows {
            wall: 0.0,
            car: 30.0,
            ..Blows::default()
        });
        assert_eq!(sets(&bare), [THUMPS]);
    }

    #[test]
    fn the_wind_rises_with_speed_as_the_patch_says() {
        assert_eq!(wind(0.0), (0.0, WIND_PITCH[0]));
        assert_eq!(wind(f32::NAN).0, 0.0);
        // 10 mph is where it starts, 150 where it is at full voice; by the square.
        assert_eq!(wind(10.0 / MPH).0, 0.0);
        assert!((wind(80.0 / MPH).0 - 0.25).abs() < 1e-3);
        assert_eq!(wind(150.0 / MPH).0, 1.0);
        assert_eq!(wind(-150.0 / MPH).0, 1.0);
        assert!((wind(200.0 / MPH).1 - WIND_PITCH[1]).abs() < 1e-6);
        // Heard louder at speed, bounded by its level.
        let loudness = |speed: f32| {
            let mut e = effects();
            let mut out = vec![0.0; 48_000];
            e.render(Skid::default(), speed, &mut out);
            assert!(out.iter().all(|s| s.is_finite()));
            peak(&out[24_000..])
        };
        let (still, slow, fast) = (loudness(0.0), loudness(20.0), loudness(60.0));
        assert_eq!(still, 0.0);
        assert!(0.0 < slow && slow < fast, "{slow} {fast}");
        assert!(fast <= WIND_LEVEL + 1e-3);
    }

    #[test]
    fn a_scrape_plays_only_while_sliding_along_a_wall() {
        let mut e = effects();
        let along = |scrape| Blows {
            scrape,
            ..Blows::default()
        };
        // Pressed along a wall, a touch every 10 ms buffer: heard, bounded.
        let mut out = vec![0.0; 480];
        let mut heard = 0.0f32;
        for _ in 0..50 {
            e.strike(along(15.0));
            out.fill(0.0);
            e.render(Skid::default(), 0.0, &mut out);
            heard = heard.max(peak(&out));
        }
        assert!(heard > 0.5 * SCRAPE_LEVEL && heard <= SCRAPE_LEVEL + 1e-3);
        // A frame between touches doesn't break it.
        out.fill(0.0);
        e.render(Skid::default(), 0.0, &mut out);
        assert!(peak(&out) > 0.5 * SCRAPE_LEVEL);
        // Off the wall it fades out and stays silent.
        let mut after = vec![0.0; 48_000];
        for chunk in after.chunks_mut(480) {
            e.render(Skid::default(), 0.0, chunk);
        }
        assert_eq!(peak(&after[24_000..]), 0.0);
        // A square blow with no slide doesn't scrape.
        let mut e = effects();
        e.strike(along(0.0));
        let mut out = vec![0.0; 4800];
        e.render(Skid::default(), 0.0, &mut out);
        assert_eq!(peak(&out), 0.0);
    }

    #[test]
    fn everything_at_once_stays_bounded() {
        let mut e = effects();
        let mut out = vec![0.0; 48_000];
        let skid = Skid {
            lateral: 1.0,
            spin: 1.0,
            braking: false,
        };
        for chunk in out.chunks_mut(480) {
            e.strike(Blows {
                wall: 30.0,
                car: 30.0,
                scrape: 30.0,
                bursts: 4,
                reinflated: 4,
                at: None,
            });
            e.render(skid, 1e9, chunk);
        }
        assert!(out.iter().all(|s| s.is_finite()));
        let most = 2.0 * SKID_LEVEL
            + WIND_LEVEL
            + SCRAPE_LEVEL
            + MOST_BLOWS as f32 * BLOW_LEVEL.max(THUMP_LEVEL);
        assert!(peak(&out) <= most + 1e-3);
    }

    #[test]
    fn a_still_car_does_not_skid() {
        let h = crate::drive::tests::gtr();
        let car = Car::new([0.0; 3], 0.0);
        assert_eq!(Skid::of(&car, &h, false), Skid::default());
        let mut sliding = car;
        sliding.speed = 20.0;
        sliding.slip = [0.0, 0.0, 15.0, 15.0];
        assert!(Skid::of(&sliding, &h, false).lateral > 0.9);
        sliding.slip = [2.0; 4];
        assert_eq!(Skid::of(&sliding, &h, false).lateral, 0.0);
    }

    #[test]
    fn a_hard_turn_at_speed_skids_and_a_straight_run_does_not() {
        let h = crate::drive::tests::gtr();
        let run = |steer: f32| {
            let mut car = Car::new([0.0; 3], 0.0);
            car.speed = 30.0;
            let input = crate::drive::Input {
                throttle: 1.0,
                brake: 0.0,
                steer,
            };
            for _ in 0..120 {
                car.step(&h, input, crate::drive::TICK);
            }
            Skid::of(&car, &h, false)
        };
        assert_eq!(run(0.0).lateral, 0.0);
        assert!(run(1.0).lateral > 0.0, "{:?}", run(1.0));
    }
}
