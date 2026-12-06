//! The engine's one-shots (frostbite::engine_shots), played beside its layers: pops
//! and backfires on a lift, pops and a click at each of the rev limiter's cuts, the
//! ignition when the engine starts. Heat's graph runs them on events; nfsh makes the
//! events from the rpm, load and throttle it renders, at the graph's update rate.

use std::collections::HashMap;

use frostbite::audio::Wave;
use frostbite::engine_patch::db_to_gain;
use frostbite::engine_shots::{Kind, Shots};

use crate::engine::at;

/// Seconds between two updates of the graph: one event of each kind can pass each
/// (decided by Claude, pending review: 1,024 samples at 48 kHz, an audio frame).
pub(crate) const UPDATE: f32 = 1024.0 / 48_000.0;
/// Seconds between two of the limiter's cuts while it holds (decided by Claude,
/// pending review: Heat's game code sends them).
pub(crate) const CUT: f32 = 0.08;
/// How fast the limiter's flag rises and falls through the graph's filter, a second:
/// overrun stays off for about half a second after the limiter lets go.
const LIMITER_UP: f32 = 10.0;
const LIMITER_DOWN: f32 = 1.0;
/// The load under which the engine is overrunning (the graph's -0.1).
const OVERRUN_LOAD: f32 = -0.1;
/// The low-pass on the rpm's change that says it is falling (Hz), and how much it must
/// fall an update.
const FALLING_HZ: f32 = 2.0;
const FALLING: f32 = -0.001;

/// One one-shot playing: its recording (a bank and a variation), where and how loud.
#[derive(Debug, Clone, Copy, Default)]
struct Voice {
    bank: usize,
    var: usize,
    pos: f64,
    gain: f32,
    on: bool,
}

/// The one-shots of an engine, rendered at a rate.
pub(crate) struct Player {
    patch: Shots,
    /// Each recording's variations, and the bank of each name.
    banks: Vec<Vec<Wave>>,
    bank_of: HashMap<String, usize>,
    /// The last variation each bank played: the next is another.
    last: Vec<usize>,
    /// The exhaust customisation (`IN_ExhaustCustomOverrun`, 0 stock to 1).
    pub(crate) custom: f32,
    /// The pops' two voices, taken in turn; the click's and the ignition's.
    pops: [Voice; 2],
    turn: usize,
    click: Voice,
    ignition: Voice,
    out_rate: f32,
    /// Seconds to the next update and to the next cut, the limiter's flag as filtered,
    /// the rpm at the last update and its change low-passed.
    update: f32,
    cut: f32,
    limiter: f32,
    last_rpm: f32,
    falling: f32,
    rng: u64,
    /// Voices started: pops and backfires, clicks, ignitions.
    pub(crate) started: [usize; 3],
}

impl Player {
    pub(crate) fn new(patch: Shots, recordings: HashMap<String, Vec<Wave>>, out_rate: f32) -> Self {
        let mut banks = Vec::new();
        let mut bank_of = HashMap::new();
        for (name, waves) in recordings {
            let waves: Vec<Wave> = (waves.into_iter())
                .filter(|w| !w.samples.is_empty() && w.rate > 0)
                .collect();
            if !waves.is_empty() {
                bank_of.insert(name, banks.len());
                banks.push(waves);
            }
        }
        let last = vec![usize::MAX; banks.len()];
        Self {
            patch,
            banks,
            bank_of,
            last,
            custom: 0.0,
            pops: [Voice::default(); 2],
            turn: 0,
            click: Voice::default(),
            ignition: Voice::default(),
            out_rate: out_rate.max(1.0),
            update: 0.0,
            cut: 0.0,
            limiter: 0.0,
            last_rpm: 0.0,
            falling: 0.0,
            rng: 0x9e37_79b9_7f4a_7c15,
            started: [0; 3],
        }
    }

    /// A number from 0 to 1 (xorshift).
    fn random(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 40) as f32 / (1u64 << 24) as f32
    }

    /// A voice playing the recording `name` at `db`, a variation other than the last
    /// one; none if it wasn't read.
    fn voice(&mut self, name: Option<&str>, db: f32) -> Option<Voice> {
        let bank = *self.bank_of.get(name?)?;
        let n = self.banks[bank].len();
        let mut var = (self.random() * n as f32) as usize % n;
        if n > 1 && var == self.last[bank] {
            var = (var + 1) % n;
        }
        self.last[bank] = var;
        Some(Voice {
            bank,
            var,
            pos: 0.0,
            gain: db_to_gain(db),
            on: true,
        })
    }

    /// Plays the ignition.
    pub(crate) fn ignite(&mut self) {
        let name = self.patch.ignition.clone();
        if let Some(v) = self.voice(name.as_deref(), self.patch.ignition_db) {
            self.ignition = v;
            self.started[2] += 1;
        }
    }

    /// Plays `kind` on the next pop voice, if its event passes its chance.
    fn chance(&mut self, kind: Kind, rpm: f32, gate: f32) {
        let p = self.patch.chance(kind, rpm, self.custom) * gate;
        if p <= 0.0 || self.random() >= p {
            return;
        }
        let name = self.patch.recording(kind, self.custom).map(str::to_owned);
        let db = self.patch.db(kind, rpm, self.custom);
        if let Some(v) = self.voice(name.as_deref(), db) {
            self.pops[self.turn] = v;
            self.started[0] += 1;
            self.turn = (self.turn + 1) % self.pops.len();
        }
    }

    /// One update of the graph at the normalised rpm `rpm` and engine load `load`,
    /// `limiter` when the rev limiter holds: a cut is due every `CUT` seconds of it
    /// (the click, and maybe pops); overrunning, each kind's event may pass.
    fn tick(&mut self, rpm: f32, load: f32, limiter: bool) {
        let target = if limiter { 1.0 } else { 0.0 };
        self.limiter += (target - self.limiter).clamp(-LIMITER_DOWN * UPDATE, LIMITER_UP * UPDATE);
        if limiter {
            self.cut -= UPDATE;
            if self.cut <= 0.0 {
                self.cut += CUT;
                let name = self.patch.click.clone();
                if let Some(v) = self.voice(name.as_deref(), self.patch.click_db) {
                    self.click = v;
                    self.started[1] += 1;
                }
                self.chance(Kind::LimiterPop, rpm, 1.0);
            }
        } else {
            self.cut = 0.0;
        }
        let k = 1.0 - (-UPDATE * std::f32::consts::TAU * FALLING_HZ).exp();
        self.falling += ((rpm - self.last_rpm) - self.falling) * k;
        self.last_rpm = rpm;
        // The graph's selector reads the filtered flag rounded: overrun waits for it
        // to fall back under a half.
        if load < OVERRUN_LOAD && self.limiter < 0.5 {
            let falling = if (-1.0..=FALLING).contains(&self.falling) {
                1.0
            } else {
                0.0
            };
            self.chance(Kind::Backfire, rpm, 1.0);
            self.chance(Kind::FallingPop, rpm, falling);
            self.chance(Kind::Burble, rpm, 1.0);
        }
    }

    /// The next sample: every voice playing, at the normalised rpm `rpm`, engine load
    /// `load` and the limiter's state, the graph updated when due.
    pub(crate) fn next(&mut self, rpm: f32, load: f32, limiter: bool) -> f32 {
        self.update -= 1.0 / self.out_rate;
        if self.update <= 0.0 {
            self.update += UPDATE;
            self.tick(rpm, load, limiter);
        }
        let mut sum = 0.0;
        let rate = self.out_rate;
        let banks = &self.banks;
        for v in self
            .pops
            .iter_mut()
            .chain([&mut self.click, &mut self.ignition])
        {
            if !v.on {
                continue;
            }
            let w = &banks[v.bank][v.var];
            sum += at(&w.samples, v.pos) * v.gain;
            v.pos += f64::from(w.rate as f32 / rate);
            v.on = v.pos < w.samples.len() as f64;
        }
        sum
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frostbite::engine_patch::RaceCurve;

    /// A one-shot of 100 ms of a full-scale square wave.
    fn bang() -> Vec<Wave> {
        vec![Wave {
            rate: 48_000,
            samples: (0..4800)
                .map(|k| if k % 96 < 48 { 20_000 } else { -20_000 })
                .collect(),
        }]
    }

    /// A patch whose pops and backfires always pass when customised, none stock; the
    /// backfires only above half the rpm range.
    fn player() -> Player {
        let one = RaceCurve::constant(1.0);
        let patch = Shots {
            custom_chance: RaceCurve::line([0.0, 1.0], 0.0, 1.0),
            limiter_level: one.clone(),
            backfire_level: one.clone(),
            backfire_rpm: RaceCurve::line([0.49, 0.5], 0.0, 1.0),
            click_db: -20.0,
            limiter_pops: vec!["pop".into()],
            backfires: vec!["backfire".into()],
            click: Some("click".into()),
            ignition: Some("ignition".into()),
            ..Shots::default()
        };
        let recordings = ["pop", "backfire", "click", "ignition"]
            .into_iter()
            .map(|n| (n.to_owned(), bang()))
            .collect();
        Player::new(patch, recordings, 48_000.0)
    }

    /// How many voices start over `seconds` of `p` at the normalised rpm, load and
    /// limiter, by kind: pops and backfires (the pop voices), clicks.
    fn starts(p: &mut Player, seconds: f32, rpm: f32, load: f32, limiter: bool) -> (usize, usize) {
        let (mut pops, mut clicks) = (0, 0);
        let mut was = (p.pops.map(|v| (v.on, v.pos)), p.click.pos);
        for _ in 0..(seconds * 48_000.0) as usize {
            p.next(rpm, load, limiter);
            for (v, w) in p.pops.iter().zip(was.0) {
                pops += usize::from(v.on && (v.pos < w.1 || !w.0));
            }
            clicks += usize::from(p.click.on && p.click.pos < was.1);
            was = (p.pops.map(|v| (v.on, v.pos)), p.click.pos);
        }
        (pops, clicks)
    }

    #[test]
    fn the_limiter_clicks_and_pops_at_each_cut() {
        let mut p = player();
        // Stock: a click a cut, no pops.
        let (pops, clicks) = starts(&mut p, 1.0, 1.0, 1.0, true);
        assert_eq!(pops, 0);
        assert!((12..=14).contains(&clicks), "{clicks}");
        // Customised: a pop with each.
        p.custom = 1.0;
        let (pops, clicks) = starts(&mut p, 1.0, 1.0, 1.0, true);
        assert!(
            (12..=14).contains(&pops) && pops == clicks,
            "{pops} {clicks}"
        );
        // Off the limiter, on the throttle: nothing.
        assert_eq!(starts(&mut p, 1.0, 1.0, 1.0, false), (0, 0));
    }

    #[test]
    fn a_lift_backfires_above_the_patchs_rpm_once_the_limiter_lets_go() {
        let mut p = player();
        p.custom = 1.0;
        // Lifting high in the range: a backfire each update.
        let (pops, _) = starts(&mut p, 1.0, 0.8, -1.0, false);
        assert!(pops > 40, "{pops}");
        // Low in the range, or under load: none.
        assert_eq!(starts(&mut p, 1.0, 0.3, -1.0, false).0, 0);
        assert_eq!(starts(&mut p, 1.0, 0.8, 0.5, false).0, 0);
        // Right after the limiter, none until its flag falls (about half a second).
        starts(&mut p, 0.5, 1.0, 1.0, true);
        assert_eq!(starts(&mut p, 0.4, 0.8, -1.0, false).0, 0);
        assert!(starts(&mut p, 0.3, 0.8, -1.0, false).0 > 0);
        // Stock: none.
        p.custom = 0.0;
        assert_eq!(starts(&mut p, 1.0, 0.8, -1.0, false).0, 0);
    }

    #[test]
    fn the_ignition_plays_once_and_ends() {
        let mut p = player();
        p.ignite();
        let s: Vec<f32> = (0..9600).map(|_| p.next(0.0, -1.0, false)).collect();
        assert!(s[..4800].iter().any(|x| x.abs() > 0.5));
        assert!(s[4800..].iter().all(|x| *x == 0.0));
        // A patch with no recordings is silent, whatever happens.
        let mut q = Player::new(Shots::default(), HashMap::new(), 48_000.0);
        q.ignite();
        q.custom = 1.0;
        assert!((0..48_000).all(|_| q.next(1.0, -1.0, true) == 0.0));
    }
}
