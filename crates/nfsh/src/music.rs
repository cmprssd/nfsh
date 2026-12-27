//! Heat's songs heard: the [`Director`] picks what plays from the lists
//! ([`frostbite::music`]) as the drive's [`State`] changes and as songs end; the
//! [`Player`], on a thread of its own, decodes it about a second ahead; the sound thread
//! plays the blocks it is handed ([`Voice`]). An install without the music tier has the
//! lists but no recordings: what can't be read is passed over, and the rest plays on.

use std::collections::VecDeque;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use frostbite::music::{Music, Segment};
use frostbite::store::Store;

use crate::drive::Driving;
use crate::pursuit::Phase;

/// How loud the songs play, of full scale (decided by Claude: under the radio's 0.6).
const LEVEL: f32 = 0.4;
/// Seconds a pursuit's music goes on after it, and that a free drive's songs wait
/// (FORMATS.md, "Music").
const AFTER_PURSUIT: f32 = 7.0;
const BEFORE_DRIVE: f32 = 15.0;
/// Seconds a song cut off fades over, under what comes next (decided by Claude).
const FADE: f32 = 0.25;
/// Frames in a block, and the seconds of them kept ready.
const BLOCK: usize = 1024;
const AHEAD: f32 = 1.0;
/// How often a full queue is looked at again.
const LOOK: Duration = Duration::from_millis(100);

/// What the music goes by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// The main menu.
    Menu,
    Garage,
    Drive,
    /// A race before GO.
    Countdown,
    Race,
    /// A pursuit, and the cops searching in one.
    Chased,
    Searched,
}

impl State {
    /// `d`'s. The pause menu and the map change nothing.
    pub fn of(d: &Driving) -> Self {
        if d.menu.as_ref().is_some_and(|m| m.back().is_none()) {
            return Self::Menu;
        }
        if let Some(c) = d.cops.as_ref().filter(|c| !c.pursuit.over()) {
            return match c.pursuit.phase {
                Phase::Search(_) => Self::Searched,
                _ => Self::Chased,
            };
        }
        match &d.race {
            Some(r) if r.finished.is_none() && r.started() => Self::Race,
            Some(r) if r.finished.is_none() => Self::Countdown,
            _ if d.garage.is_some() => Self::Garage,
            _ => Self::Drive,
        }
    }

    fn pursuit(self) -> bool {
        matches!(self, Self::Chased | Self::Searched)
    }
}

/// What the frame loop tells the music.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cue {
    pub state: State,
    pub night: bool,
}

/// What a cue does to what is playing.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Cut {
    Keep,
    Now,
    /// It plays on this many seconds.
    After(f32),
}

/// What plays next.
#[derive(Debug, Clone, PartialEq)]
enum Next {
    Play(Segment),
    /// Silence for this many seconds, then ask again.
    Rest(f32),
    /// Silence until the state changes.
    Nothing,
}

/// A list's shuffled order: nothing again until all have played, nor the last one first.
#[derive(Debug, Clone, Default)]
struct Bag {
    left: Vec<usize>,
    last: Option<usize>,
}

impl Bag {
    /// The next of `n`, none of an empty list.
    fn take(&mut self, n: usize, seed: &mut u64) -> Option<usize> {
        if self.left.is_empty() {
            self.left = (0..n).collect();
            for k in (1..n).rev() {
                self.left.swap(k, roll(seed, k + 1));
            }
            // Taken from the end.
            if n > 1 && self.left.last() == self.last.as_ref() {
                self.left.swap(0, n - 1);
            }
        }
        self.last = self.left.pop();
        self.last
    }

    /// Counts `i` of `n` as played just now.
    fn played(&mut self, i: usize, n: usize) {
        if self.left.is_empty() {
            self.left = (0..n).collect();
        }
        self.left.retain(|&k| k != i);
        self.last = Some(i);
    }
}

/// A number under `n` (xorshift; `seed` isn't 0).
fn roll(seed: &mut u64, n: usize) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    ((*seed >> 32) as usize) % n.max(1)
}

/// Picks what plays. The pairs are by day, then by night: a change of it is only seen in
/// the next pick.
struct Director {
    music: Music,
    seed: u64,
    cue: Option<Cue>,
    /// The rest of the song playing.
    queue: VecDeque<Segment>,
    /// The race's part of the intro whose countdown plays, and its whole song in the
    /// race's list: night or day, and which.
    intro: Option<(Segment, Option<(usize, usize)>)>,
    /// The pursuit's night or day, and its variant.
    pursuit: (usize, usize),
    /// Seconds of silence due first.
    rest: Option<f32>,
    /// Songs picked since one was last heard.
    tried: usize,
    menu: Bag,
    drive: [Bag; 2],
    race: [Bag; 2],
    intros: [Bag; 2],
}

impl Director {
    fn new(music: Music, seed: u64) -> Self {
        Self {
            music,
            seed: seed.max(1),
            cue: None,
            queue: VecDeque::new(),
            intro: None,
            pursuit: (0, 0),
            rest: None,
            tried: 0,
            menu: Bag::default(),
            drive: Default::default(),
            race: Default::default(),
            intros: Default::default(),
        }
    }

    fn cue(&mut self, cue: Cue) -> Cut {
        use State::*;
        let from = self.cue.replace(cue).map(|c| c.state);
        let night = usize::from(cue.night);
        if from == Some(cue.state)
            || matches!(
                (from, cue.state),
                (Some(Menu), Garage) | (Some(Garage), Menu)
            )
        {
            return Cut::Keep;
        }
        self.queue.clear();
        (self.rest, self.tried) = (None, 0);
        let intro = self.intro.take();
        let chased = from.is_some_and(State::pursuit);
        match cue.state {
            Countdown => {
                let intros = &self.music.race[night].intros;
                let i = self.intros[night].take(intros.len(), &mut self.seed);
                // The panes before the countdown aren't shown here.
                if let Some(i) = i
                    && let [.., count, race] = &intros[i].song[..]
                {
                    self.queue.push_back(count.clone());
                    self.intro = Some((race.clone(), intros[i].same_as.map(|s| (night, s))));
                }
            }
            Race => {
                if let Some((race, same)) = intro {
                    self.queue.push_back(race);
                    if let Some((night, i)) = same {
                        self.race[night].played(i, self.music.race[night].songs.len());
                    }
                }
            }
            Chased | Searched if !chased => {
                let n = self.music.pursuit[night].len();
                self.pursuit = (night, roll(&mut self.seed, n));
            }
            // The first drive's songs start at once.
            Drive if !matches!(from, None | Some(Menu)) => self.rest = Some(BEFORE_DRIVE),
            _ => {}
        }
        if chased && matches!(cue.state, Drive | Race) {
            Cut::After(AFTER_PURSUIT)
        } else {
            Cut::Now
        }
    }

    /// What follows, what was playing having ended.
    fn next(&mut self) -> Next {
        if let Some(s) = self.rest.take() {
            return Next::Rest(s);
        }
        if let Some(s) = self.queue.pop_front() {
            return Next::Play(s);
        }
        let Some(cue) = self.cue else {
            return Next::Nothing;
        };
        let night = usize::from(cue.night);
        let (m, seed) = (&self.music, &mut self.seed);
        let (songs, bag) = match cue.state {
            State::Menu | State::Garage => (&m.menu, &mut self.menu),
            State::Drive => (&m.drive[night], &mut self.drive[night]),
            State::Race => (&m.race[night].songs, &mut self.race[night]),
            State::Countdown => return Next::Nothing,
            State::Chased | State::Searched => {
                let of = m.pursuit[self.pursuit.0].get(self.pursuit.1);
                let song = of.map(|p| match cue.state {
                    State::Chased => &p.chased,
                    _ => &p.searched,
                });
                if self.tried == 0 {
                    self.queue.extend(song.into_iter().flatten().cloned());
                }
                self.tried += 1;
                return self.queue.pop_front().map_or(Next::Nothing, Next::Play);
            }
        };
        // The whole list tried and none of it read: silence.
        if self.tried >= songs.len() {
            return Next::Nothing;
        }
        self.tried += 1;
        if let Some(i) = bag.take(songs.len(), seed) {
            self.queue.extend(songs[i].iter().cloned());
        }
        self.queue.pop_front().map_or(Next::Nothing, Next::Play)
    }

    /// What [`Director::next`] gave is playing.
    fn heard(&mut self) {
        self.tried = 0;
    }

    /// What it gave can't be read: the rest of that song is passed over too.
    fn failed(&mut self) {
        self.queue.clear();
    }

    /// The recording a cue to come will ask for, where it is known.
    fn coming(&self) -> Option<&Segment> {
        self.intro.as_ref().map(|(race, _)| race)
    }
}

/// A recording, decoded a piece at a time.
trait Recording {
    fn rate(&self) -> u32;
    /// Samples a channel, at least 1.
    fn total(&self) -> usize;
    /// As [`frostbite::audio::Song::piece`].
    fn piece(&self, at: usize) -> frostbite::Result<(usize, Vec<[f32; 2]>)>;
}

impl Recording for frostbite::audio::Song {
    fn rate(&self) -> u32 {
        self.rate
    }
    fn total(&self) -> usize {
        self.total
    }
    fn piece(&self, at: usize) -> frostbite::Result<(usize, Vec<[f32; 2]>)> {
        self.piece(at)
    }
}

type Loaded = frostbite::Result<Box<dyn Recording>>;

/// `segment`'s recording from `store`. What finds it is dropped again: a song is
/// minutes long, and the store's chunks many.
fn load(store: &Store, segment: &Segment) -> Loaded {
    let data = {
        let (mut entries, chunks) = (store.entries()?, store.whole_chunks());
        frostbite::music::recording(store, &mut entries, &chunks, segment)?
    };
    Ok(Box::new(frostbite::audio::Song::open(&data)?))
}

/// A recording playing.
struct Track {
    recording: Box<dyn Recording>,
    gain: f32,
    loops: bool,
    /// Where it is, in the recording's samples, and how many each output frame is.
    at: f64,
    step: f64,
    /// The two pieces last read, with their first samples: a frame may lie between two.
    pieces: [(usize, Vec<[f32; 2]>); 2],
    /// Output frames it has left, if it is to end early.
    left: Option<usize>,
}

impl Track {
    /// An error where its beginning can't be decoded, so that one opened is heard.
    fn new(recording: Box<dyn Recording>, segment: &Segment, rate: u32) -> frostbite::Result<Self> {
        let step = f64::from(recording.rate().max(1)) / f64::from(rate.max(1));
        let mut t = Self {
            recording,
            gain: LEVEL * 10f32.powf(segment.gain_db / 20.0),
            loops: segment.loops,
            at: 0.0,
            step,
            pieces: Default::default(),
            left: None,
        };
        t.sample(0)?;
        Ok(t)
    }

    fn sample(&mut self, i: usize) -> frostbite::Result<[f32; 2]> {
        let held = |(from, p): &(usize, Vec<[f32; 2]>)| p.get(i.checked_sub(*from)?).copied();
        if let Some(s) = self.pieces.iter().find_map(held) {
            return Ok(s);
        }
        let piece = self.recording.piece(i)?;
        let s = held(&piece);
        self.pieces.swap(0, 1);
        self.pieces[1] = piece;
        s.ok_or_else(|| frostbite::Error(format!("a song's piece hasn't its sample {i}")))
    }

    /// The next output frame, none at its end.
    fn frame(&mut self, fade: usize) -> frostbite::Result<Option<[f32; 2]>> {
        let total = self.recording.total();
        if self.loops {
            self.at %= total as f64;
        }
        let (i, f) = (self.at as usize, self.at.fract() as f32);
        if i >= total || self.left == Some(0) {
            return Ok(None);
        }
        let a = self.sample(i)?;
        let b = match i + 1 {
            _ if f == 0.0 => a,
            j if j < total => self.sample(j)?,
            _ if self.loops => self.sample(0)?,
            _ => a,
        };
        let mut gain = self.gain;
        if let Some(left) = &mut self.left {
            gain *= (*left as f32 / fade.max(1) as f32).min(1.0);
            *left -= 1;
        }
        self.at += self.step;
        Ok(Some([0, 1].map(|k| (a[k] + (b[k] - a[k]) * f) * gain)))
    }
}

enum Playing {
    Track(Box<Track>),
    /// Silence, for this many frames.
    Rest(usize),
    /// Silence until a cue.
    Nothing,
}

type Block = Vec<[f32; 2]>;
/// The blocks ready, shared by the music's thread and the sound thread.
type Ready = Arc<Mutex<VecDeque<Block>>>;

/// Plays what the director picks into the blocks ready.
struct Player<L> {
    director: Director,
    load: L,
    rate: u32,
    ready: Ready,
    playing: Playing,
    /// The end of what was cut, fading, to be added to what comes.
    tail: VecDeque<[f32; 2]>,
    /// The recording to come, read already (or not to be read), by its wave.
    coming: Option<(String, Loaded)>,
    /// Whether a recording that can't be read was said.
    said: bool,
}

impl<L: FnMut(&Segment) -> Loaded> Player<L> {
    fn new(director: Director, load: L, rate: u32, ready: Ready) -> Self {
        Self {
            director,
            load,
            rate,
            ready,
            playing: Playing::Nothing,
            tail: VecDeque::new(),
            coming: None,
            said: false,
        }
    }

    fn frames(&self, seconds: f32) -> usize {
        (seconds * self.rate as f32) as usize
    }

    fn queued(&self) -> usize {
        self.ready.lock().map_or(0, |r| r.len())
    }

    fn cue(&mut self, cue: Cue) {
        match self.director.cue(cue) {
            Cut::Keep => {}
            Cut::After(s) if matches!(self.playing, Playing::Track(_)) => {
                // What is queued plays first.
                let left = self.frames(s).saturating_sub(self.queued() * BLOCK);
                if let Playing::Track(t) = &mut self.playing {
                    t.left = Some(left);
                }
            }
            Cut::Now | Cut::After(_) => {
                // The next is read while the last still plays.
                self.advance();
                self.cut();
            }
        }
    }

    /// Goes on to what the director picks next that can be read.
    fn advance(&mut self) {
        self.playing = loop {
            let segment = match self.director.next() {
                Next::Play(s) => s,
                Next::Rest(s) => break Playing::Rest(self.frames(s)),
                Next::Nothing => break Playing::Nothing,
            };
            let read = match self.coming.take() {
                Some((wave, read)) if wave == segment.wave => read,
                _ => (self.load)(&segment),
            };
            match read.and_then(|r| Track::new(r, &segment, self.rate)) {
                Ok(t) => {
                    self.director.heard();
                    break Playing::Track(Box::new(t));
                }
                Err(e) => {
                    self.say(&e);
                    self.director.failed();
                }
            }
        };
    }

    fn say(&mut self, e: &frostbite::Error) {
        if !std::mem::replace(&mut self.said, true) {
            eprintln!("  music: {e}; songs that can't be read are passed over");
        }
    }

    /// Takes back the blocks ready; their first [`FADE`] seconds fade under what comes.
    fn cut(&mut self) {
        let fade = self.frames(FADE).max(1);
        let queued =
            (self.ready.lock()).map_or_else(|_| VecDeque::new(), |mut r| std::mem::take(&mut *r));
        let last = queued.into_iter().flatten().chain(self.tail.drain(..));
        self.tail = (last.take(fade).enumerate())
            .map(|(k, s)| s.map(|v| v * (1.0 - k as f32 / fade as f32)))
            .collect();
    }

    /// Fills the blocks ready; false when there is nothing to play until a cue.
    fn fill(&mut self) -> bool {
        let most = (self.frames(AHEAD) / BLOCK).max(2);
        while self.queued() < most {
            if matches!(self.playing, Playing::Nothing) && self.tail.is_empty() {
                break;
            }
            let block = self.block();
            if let Ok(mut r) = self.ready.lock() {
                r.push_back(block);
            }
        }
        if let Some(s) = self.director.coming()
            && self.coming.as_ref().is_none_or(|(wave, _)| *wave != s.wave)
        {
            self.coming = Some((s.wave.clone(), (self.load)(s)));
        }
        !matches!(self.playing, Playing::Nothing)
    }

    fn block(&mut self) -> Block {
        let fade = self.frames(FADE);
        let mut out = Vec::with_capacity(BLOCK);
        while out.len() < BLOCK {
            let frame = match &mut self.playing {
                Playing::Track(t) => t.frame(fade),
                Playing::Rest(0) => Ok(None),
                Playing::Rest(left) => {
                    *left -= 1;
                    Ok(Some([0.0; 2]))
                }
                Playing::Nothing => Ok(Some([0.0; 2])),
            };
            let frame = frame.unwrap_or_else(|e| {
                self.say(&e);
                None
            });
            let Some([l, r]) = frame else {
                self.advance();
                continue;
            };
            let [tl, tr] = self.tail.pop_front().unwrap_or_default();
            out.push([l + tl, r + tr]);
        }
        out
    }

    /// Plays by `cues` until their sender goes.
    fn run(&mut self, cues: &mpsc::Receiver<Cue>) {
        loop {
            let cue = if self.fill() {
                cues.recv_timeout(LOOK)
            } else {
                cues.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            match cue {
                Ok(cue) => self.cue(cue),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

/// The music on the sound thread.
pub struct Voice {
    ready: Ready,
    /// Taken off the blocks ready, so that a moment they are locked isn't heard.
    own: VecDeque<Block>,
    at: usize,
}

impl Voice {
    fn new(ready: Ready) -> Self {
        Self {
            ready,
            own: VecDeque::new(),
            at: 0,
        }
    }

    /// Adds the music into `out`. Never waits: with none ready, silence.
    pub fn render(&mut self, out: &mut [[f32; 2]]) {
        let mut k = 0;
        loop {
            if self.own.len() < 2
                && let Ok(mut ready) = self.ready.try_lock()
            {
                while self.own.len() < 2
                    && let Some(b) = ready.pop_front()
                {
                    self.own.push_back(b);
                }
            }
            let Some(block) = self.own.front().filter(|_| k < out.len()) else {
                return;
            };
            let n = (out.len() - k).min(block.len() - self.at);
            for (o, s) in out[k..k + n].iter_mut().zip(&block[self.at..]) {
                *o = [o[0] + s[0], o[1] + s[1]];
            }
            (k, self.at) = (k + n, self.at + n);
            if self.at == block.len() {
                self.own.pop_front();
                self.at = 0;
            }
        }
    }
}

/// Starts the music's thread, playing `store`'s songs at `rate` by the cues sent to it,
/// for the sound thread's voice. It ends when the sender goes, with the speaker.
pub fn start(store: Arc<Store>, rate: u32) -> (mpsc::Sender<Cue>, Voice) {
    let ready = Ready::default();
    let (send, cues) = mpsc::channel();
    let voice = Voice::new(Arc::clone(&ready));
    let run = move || {
        let music = match Music::read(&store) {
            Ok(m) => m,
            Err(e) => return eprintln!("  music: {e}"),
        };
        let seed = SystemTime::UNIX_EPOCH
            .elapsed()
            .map_or(1, |t| t.as_nanos() as u64);
        let load = |s: &Segment| load(&store, s);
        Player::new(Director::new(music, seed), load, rate, ready).run(&cues);
    };
    let spawned = std::thread::Builder::new().name("music".into()).spawn(run);
    if let Err(e) = spawned {
        eprintln!("  music: {e}");
    }
    (send, voice)
}

#[cfg(test)]
mod tests {
    use super::*;
    use frostbite::music::{Intro, PursuitMusic, RaceMusic, Song};
    use std::collections::HashSet;

    fn segment(wave: &str, loops: bool) -> Segment {
        Segment {
            wave: wave.into(),
            artist: None,
            title: None,
            gain_db: 0.0,
            loops,
        }
    }

    fn songs(name: &str, n: usize) -> Vec<Song> {
        (0..n)
            .map(|k| vec![segment(&format!("{name}{k}"), false)])
            .collect()
    }

    /// Three songs a list; the intro of a race's song `k` is `day_count<k>`, `day_go<k>`.
    fn music() -> Music {
        let race = |t: &str| RaceMusic {
            intros: (0..3)
                .map(|k| Intro {
                    song: ["pane", "count", "go"]
                        .map(|p| segment(&format!("{t}_{p}{k}"), false))
                        .to_vec(),
                    same_as: Some(k),
                })
                .collect(),
            songs: songs(&format!("{t}_race"), 3),
        };
        let pursuit = |t: &str| {
            (0..3)
                .map(|k| PursuitMusic {
                    chased: vec![segment(&format!("{t}_chased{k}"), true)],
                    searched: vec![segment(&format!("{t}_searched{k}"), false)],
                })
                .collect()
        };
        Music {
            menu: songs("menu", 3),
            drive: [songs("day_drive", 3), songs("night_drive", 3)],
            race: [race("day"), race("night")],
            pursuit: [pursuit("day"), pursuit("night")],
        }
    }

    fn director() -> Director {
        Director::new(music(), 7)
    }

    fn day(state: State) -> Cue {
        Cue {
            state,
            night: false,
        }
    }

    /// The wave played next, as if heard.
    fn play(d: &mut Director) -> String {
        match d.next() {
            Next::Play(s) => {
                d.heard();
                s.wave
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_list_plays_shuffled_with_no_song_again_too_soon() {
        for (state, name) in [
            (State::Menu, "menu"),
            (State::Garage, "menu"),
            (State::Drive, "day_drive"),
            (State::Race, "day_race"),
        ] {
            let mut d = director();
            assert_eq!(d.cue(day(state)), Cut::Now);
            let heard: Vec<String> = (0..30).map(|_| play(&mut d)).collect();
            assert!(heard.iter().all(|w| w.starts_with(name)), "{heard:?}");
            for round in heard.chunks(3) {
                assert_eq!(round.iter().collect::<HashSet<_>>().len(), 3, "{heard:?}");
            }
            assert!(heard.windows(2).all(|w| w[0] != w[1]), "{heard:?}");
        }
    }

    #[test]
    fn night_changes_the_next_pick_and_the_garage_keeps_the_menus_song() {
        let mut d = director();
        d.cue(day(State::Drive));
        assert!(play(&mut d).starts_with("day_drive"));
        let night = Cue {
            state: State::Drive,
            night: true,
        };
        assert_eq!(d.cue(night), Cut::Keep);
        assert!(play(&mut d).starts_with("night_drive"));
        let mut d = director();
        d.cue(day(State::Menu));
        assert_eq!(d.cue(day(State::Garage)), Cut::Keep);
    }

    #[test]
    fn a_race_plays_its_countdown_then_the_same_song_from_go_then_the_others() {
        let mut d = director();
        d.cue(day(State::Drive));
        assert_eq!(d.cue(day(State::Countdown)), Cut::Now);
        let count = play(&mut d);
        let k = count.strip_prefix("day_count").unwrap().to_string();
        assert_eq!(d.next(), Next::Nothing, "held till GO");
        assert_eq!(d.coming().unwrap().wave, format!("day_go{k}"));
        assert_eq!(d.cue(day(State::Race)), Cut::Now);
        assert_eq!(play(&mut d), format!("day_go{k}"));
        let next = [play(&mut d), play(&mut d)];
        assert!(!next.contains(&format!("day_race{k}")), "{next:?}");
        assert_ne!(next[0], next[1]);
        // Over: the drive's songs, after their wait.
        assert_eq!(d.cue(day(State::Drive)), Cut::Now);
        assert_eq!(d.next(), Next::Rest(15.0));
        assert!(play(&mut d).starts_with("day_drive"));
    }

    #[test]
    fn a_pursuit_keeps_its_variant_and_plays_on_a_while_after() {
        let mut d = director();
        d.cue(day(State::Drive));
        assert_eq!(d.cue(day(State::Chased)), Cut::Now);
        let k = play(&mut d).strip_prefix("day_chased").unwrap().to_string();
        // Night falling in it changes nothing.
        let searched = Cue {
            state: State::Searched,
            night: true,
        };
        assert_eq!(d.cue(searched), Cut::Now);
        assert_eq!(play(&mut d), format!("day_searched{k}"));
        assert_eq!(play(&mut d), format!("day_searched{k}"), "again at its end");
        assert_eq!(d.cue(day(State::Chased)), Cut::Now);
        assert_eq!(play(&mut d), format!("day_chased{k}"));
        assert_eq!(d.cue(day(State::Drive)), Cut::After(7.0));
        assert_eq!(d.next(), Next::Rest(15.0));
        // Back to a race: its list, not an intro.
        d.cue(day(State::Chased));
        assert_eq!(d.cue(day(State::Race)), Cut::After(7.0));
        assert!(play(&mut d).starts_with("day_race"));
    }

    #[test]
    fn the_state_is_the_drives_under_a_pause_and_a_pursuit_outranks_its_race() {
        use crate::drive::tests::{chased_by, still};
        use crate::menu::Menu;
        let mut d = still();
        assert_eq!(State::of(&d), State::Drive);
        d.menu = Some(Menu::main(true));
        assert_eq!(State::of(&d), State::Menu);
        d.menu = Some(Menu::pause());
        assert_eq!(State::of(&d), State::Drive);
        d.race = Some(crate::race::Run::new(crate::race::tests::sprint()).with_countdown(3.0));
        assert_eq!(State::of(&d), State::Countdown);
        d.race.as_mut().unwrap().ticks = 100_000;
        assert_eq!(State::of(&d), State::Race);
        d.cops = Some(Box::new(chased_by(still())));
        assert_eq!(State::of(&d), State::Chased);
        d.cops.as_mut().unwrap().pursuit.phase = Phase::Search(1.0);
        assert_eq!(State::of(&d), State::Searched);
        d.cops.as_mut().unwrap().pursuit.phase = Phase::Escaped;
        assert_eq!(State::of(&d), State::Race);
        d.race.as_mut().unwrap().finished = Some(60.0);
        assert_eq!(State::of(&d), State::Drive);
    }

    /// `total` samples of 1, at `rate`.
    struct Ones {
        rate: u32,
        total: usize,
    }

    impl Recording for Ones {
        fn rate(&self) -> u32 {
            self.rate
        }
        fn total(&self) -> usize {
            self.total
        }
        fn piece(&self, at: usize) -> frostbite::Result<(usize, Vec<[f32; 2]>)> {
            let from = at / 100 * 100;
            Ok((from, vec![[1.0, 0.5]; 100.min(self.total - from)]))
        }
    }

    const RATE: u32 = 48_000;

    /// `n` frames as the sound thread hears them, the player filling between buffers.
    fn hear<L: FnMut(&Segment) -> Loaded>(
        p: &mut Player<L>,
        v: &mut Voice,
        n: usize,
    ) -> Vec<[f32; 2]> {
        let mut out = vec![[0.0; 2]; n];
        for buffer in out.chunks_mut(500) {
            p.fill();
            v.render(buffer);
        }
        out
    }

    #[test]
    fn songs_follow_one_another_and_a_cut_one_fades_under_the_next() {
        let loaded = std::cell::RefCell::new(Vec::new());
        let load = |s: &Segment| -> Loaded {
            loaded.borrow_mut().push(s.wave.clone());
            // At half the output's rate: 1 s each.
            Ok(Box::new(Ones {
                rate: RATE / 2,
                total: RATE as usize / 2,
            }))
        };
        let ready = Ready::default();
        let mut v = Voice::new(Arc::clone(&ready));
        let mut p = Player::new(director(), load, RATE, ready);
        p.cue(day(State::Drive));
        let out = hear(&mut p, &mut v, 3 * RATE as usize);
        assert!(out.iter().all(|s| (s[0] - 0.4).abs() < 1e-5), "no gap");
        assert!(out.iter().all(|s| (s[1] - 0.2).abs() < 1e-5));
        assert!(loaded.borrow().len() >= 3, "{:?}", loaded.borrow());
        p.cue(day(State::Chased));
        assert!(loaded.borrow().last().unwrap().starts_with("day_chased"));
        let out = hear(&mut p, &mut v, 5 * RATE as usize);
        // Heard within the voice's own two blocks, over the last one's quarter of a second.
        assert!(out[2 * BLOCK + 10][0] > 0.7);
        assert!((out[RATE as usize / 2][0] - 0.4).abs() < 1e-5);
        // Looped for as long as it lasts, on one read of it.
        assert!((out[5 * RATE as usize - 1][0] - 0.4).abs() < 1e-5);
        assert!(loaded.borrow().last().unwrap().starts_with("day_chased"));

        // Over: 7 s more, then 15 s of silence, then the drive's.
        p.cue(day(State::Drive));
        let out = hear(&mut p, &mut v, 25 * RATE as usize);
        let at = |s: f32| out[(s * RATE as f32) as usize][0];
        assert!((at(6.5) - 0.4).abs() < 1e-5);
        assert_eq!((at(7.2), at(21.5)), (0.0, 0.0));
        assert!((at(22.5) - 0.4).abs() < 1e-5);
    }

    #[test]
    fn go_plays_the_part_read_during_the_countdown() {
        let loaded = std::cell::RefCell::new(Vec::new());
        let load = |s: &Segment| -> Loaded {
            loaded.borrow_mut().push(s.wave.clone());
            Ok(Box::new(Ones {
                rate: RATE,
                total: RATE as usize * 9,
            }))
        };
        let mut p = Player::new(director(), load, RATE, Ready::default());
        p.cue(day(State::Countdown));
        p.fill();
        p.fill();
        assert_eq!(loaded.borrow().len(), 2, "{:?}", loaded.borrow());
        p.cue(day(State::Race));
        assert_eq!(loaded.borrow().len(), 2, "not read again");
        assert!(matches!(p.playing, Playing::Track(_)));
    }

    #[test]
    fn without_recordings_every_state_is_silent_and_goes_on() {
        let tries = std::cell::Cell::new(0);
        let load = |_: &Segment| -> Loaded {
            tries.set(tries.get() + 1);
            Err(frostbite::Error("cut".into()))
        };
        let ready = Ready::default();
        let mut v = Voice::new(Arc::clone(&ready));
        let mut p = Player::new(director(), load, RATE, ready);
        use State::*;
        // Each list tried whole, once; the race's after its intro.
        for (state, most) in [
            (Menu, 3),
            (Drive, 3),
            (Countdown, 2),
            (Race, 3),
            (Chased, 1),
            (Searched, 1),
            (Garage, 3),
        ] {
            tries.set(0);
            p.cue(day(state));
            let out = hear(&mut p, &mut v, RATE as usize);
            assert!(out.iter().all(|s| *s == [0.0; 2]), "{state:?}");
            assert_eq!(tries.get(), most, "{state:?}");
            assert!(!p.fill(), "{state:?}: asleep until a cue");
        }
        // The wait before a drive's songs first, as with them.
        tries.set(0);
        p.cue(day(Drive));
        hear(&mut p, &mut v, 17 * RATE as usize);
        assert_eq!(tries.get(), 3);
        assert!(!p.fill());
    }

    /// Each state's songs from the store `NFSH_STORE` points at, heard, and the next.
    #[test]
    fn heats_songs_play_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let ready = Ready::default();
        let mut v = Voice::new(Arc::clone(&ready));
        let director = Director::new(Music::read(&store).unwrap(), 7);
        let load = |s: &Segment| {
            let began = std::time::Instant::now();
            let r = load(&store, s);
            eprintln!("{}: read in {:?}", s.wave, began.elapsed());
            r
        };
        let mut p = Player::new(director, load, 44_100, ready);
        use State::*;
        for state in [Menu, Drive, Countdown, Race, Chased, Searched] {
            p.cue(day(state));
            let out = hear(&mut p, &mut v, 3 * 44_100);
            assert!(!p.said, "{state:?}");
            let loud = |k: usize| out[44_100..].iter().any(|s| s[k].abs() > 0.01);
            assert!(loud(0) && loud(1), "{state:?}");
        }
        // Put near its end, a song gives way to the next.
        p.cue(day(Garage));
        let Playing::Track(t) = &mut p.playing else {
            panic!("no song in the garage");
        };
        t.at = t.recording.total() as f64 - 48_000.0;
        let last = p.director.menu.last;
        let out = hear(&mut p, &mut v, 5 * 44_100);
        assert_ne!(p.director.menu.last, last);
        assert!(matches!(p.playing, Playing::Track(_)));
        assert!(out[4 * 44_100..].iter().any(|s| s[0].abs() > 0.01));
    }
}
