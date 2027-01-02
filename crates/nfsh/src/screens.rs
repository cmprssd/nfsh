//! Heat's screens with all they draw with: the widgets, their textures and their fonts, read
//! once, posed at any time of their timelines and laid out together ([`Kit`]). Every timeline
//! of a screen itself is taken as started together, and its logic and that of the widgets in
//! it run on what it is given. [`Hud`] is those a drive shows. Their texts are in English.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use frostbite::powertrain::MPH;
use frostbite::rime::{FillKind, Kind, Library, Widget};
use frostbite::rime_logic::{Data, Given, Logic};
use frostbite::rime_state::Memory;
use frostbite::store::Store;
use frostbite::text::{ENGLISH, Text};
use frostbite::texture::Textures;
use frostbite::vehicle::Handling;
use frostbite::{Result, ebx::name_hash, font};
use nfsh_render::rime::is_white;
use nfsh_render::rime_layout::{Assets, Drawing, View, layout};
use nfsh_render::rime_text::{Fonts, LANGUAGE};
use nfsh_render::zone::{mips, sampled_format};
use nfsh_render::{Gpu, Image};

use crate::drive::Car;
use crate::race::Run;

/// A race's countdown: 3, 2 and 1 a second each, GO! on the third for one more.
pub const COUNTDOWN: &str = "ui/hud/hud_eventcountdown_screen";
/// A time GO! shows on it.
const GO: f32 = 3.5;
/// A km/h in m/s.
const KMH: f32 = 1.0 / 3.6;
/// A race's place, lap, time and progress, a circuit's too.
pub const RACE: &str = "ui/hud/hud_sprintrace";
/// The field of [`RACE`]'s interface that hides the place; its name isn't known.
const NO_PLACE: i32 = -324_586_114;
/// The speedometer and the nitrous under it.
const INSTRUMENTS: &str = "ui/hud/instruments/hud_instruments";
/// What tells them of the car.
const VEHICLE: &str = "vehiclequery";
/// Where they stand, and the view they lean back in (FORMATS "Rime widgets").
const INSTRUMENTS_VIEW: View = View {
    corner: [1408.0, 568.0],
    field_of_view: 45.0,
};

pub struct Screen {
    /// As last posed.
    pub widget: Widget,
    /// Where it stands if it is seen in depth; else it is in the frame's middle.
    pub view: Option<View>,
    /// As its file has it, which each pose starts from: a track says nothing of the time
    /// before its first key.
    file: Widget,
    /// What its interface's fields are given.
    inputs: BTreeMap<i32, Data>,
    /// What the game holds, by context key.
    keys: BTreeMap<String, Data>,
    /// What it holds in each channel and query, by field.
    channels: BTreeMap<String, BTreeMap<i32, Data>>,
    /// What its logic keeps from a step to the next.
    memory: Memory,
    /// How many take part in the event.
    pub participants: usize,
}

/// What screens draw with.
pub struct Kit {
    pub assets: Assets,
    fonts: Fonts,
}

/// Screens, and their textures for the pass that draws them.
pub struct Loaded<const N: usize> {
    pub kit: Kit,
    pub screens: [Screen; N],
    pub images: Vec<([u8; 16], Image)>,
    /// What of them can't be drawn, and why.
    pub failures: Vec<String>,
}

impl Kit {
    pub fn load<const N: usize>(
        gpu: &Arc<Gpu>,
        store: &Store,
        names: [&str; N],
    ) -> Result<Loaded<N>> {
        let mut library = Library::new(store)?;
        let mut fonts = Fonts::new(Some(Text::read(store, ENGLISH)?));
        let mut failures = Vec::new();
        let mut pictures = BTreeSet::new();
        let mut widgets = Vec::with_capacity(N);
        for name in names {
            let widget = library.tree(name)?;
            each(&widget, &mut |w| {
                named(w, &mut pictures);
                failures.extend(fonts.add(w, |name| font::ttf(store, name)));
            });
            widgets.push(widget);
        }
        let mut widgets = widgets.into_iter();
        let screens = names.map(|_| Screen::new(widgets.next().expect("one a name")));

        let mut assets = Assets::default();
        let mut textures = Textures::new(store)?;
        let mut images = Vec::new();
        for partition in pictures {
            let (name, texture) = textures.by_partition(&partition)?;
            let size = [f32::from(texture.width), f32::from(texture.height)];
            let (texture, data) = textures.pixels(&texture)?;
            let image = sampled_format(gpu, &texture).and_then(|format| {
                let mips = mips(&texture, data.len())?;
                let image = Image::sampled(gpu, format, &mips, &data).map_err(|e| e.0)?;
                Ok((image, is_white(format, &data)))
            });
            match image {
                Ok((image, white)) => {
                    if white {
                        assets.white.insert(partition);
                    }
                    assets.textures.insert(partition, size);
                    images.push((partition, image));
                }
                Err(why) => failures.push(format!("{name} not drawn: {why}")),
            }
        }
        Ok(Loaded {
            kit: Self { assets, fonts },
            screens,
            images,
            failures,
        })
    }

    /// What draws `screens`, back to front, on a `frame` of this size, which must be
    /// recorded, and once a frame.
    pub fn layout(&mut self, screens: &[&Screen], frame: [f32; 2]) -> Drawing {
        let widgets: Vec<_> = screens.iter().map(|s| (&s.widget, s.view)).collect();
        layout(&widgets, &self.assets, &mut self.fonts, frame)
    }
}

impl Screen {
    fn new(widget: Widget) -> Self {
        let instruments = widget.name.eq_ignore_ascii_case(INSTRUMENTS);
        let view = instruments.then_some(INSTRUMENTS_VIEW);
        Self {
            file: widget.clone(),
            widget,
            view,
            inputs: BTreeMap::new(),
            keys: BTreeMap::new(),
            channels: BTreeMap::new(),
            memory: Memory::default(),
            participants: 0,
        }
    }

    /// Gives its interface's field `name` ([`field`]) a value, for the poses from now on.
    pub fn give(&mut self, name: &str, value: Data) {
        self.inputs.insert(field(name), value);
    }

    /// Has the game hold `value` for the context key `name`, for the poses from now on.
    pub fn hold(&mut self, name: &str, value: Data) {
        self.keys.insert(name.to_owned(), value);
    }

    /// Has the game hold `value` in the field `name` ([`field`]) of `channel` (an asset's
    /// name without its folder, in lowercase), for the poses from now on.
    pub fn send(&mut self, channel: &str, name: &str, value: Data) {
        let id = field(name);
        if let Some(fields) = self.channels.get_mut(channel) {
            fields.insert(id, value);
        } else {
            let fields = BTreeMap::from([(id, value)]);
            self.channels.insert(channel.to_owned(), fields);
        }
    }

    /// Puts its elements where its timelines have them `seconds` after they started, and
    /// on them what its logic makes of what it is given.
    pub fn pose(&mut self, seconds: f32, kit: &Kit) {
        self.shown(kit, |widget, file, given, _| {
            widget.run(file, given, seconds)
        });
    }

    /// Puts them as they are `seconds` after the last step: its logic's events sent, its
    /// tweens, delays and the timelines they start moved on.
    pub fn step(&mut self, seconds: f32, kit: &Kit) {
        self.shown(kit, |widget, file, given, memory| {
            widget.step(file, given, memory, seconds);
        });
    }

    /// Has the next step be a screen's first.
    pub fn restart(&mut self) {
        self.memory = Memory::default();
    }

    fn shown(&mut self, kit: &Kit, by: impl FnOnce(&mut Widget, &Widget, &Given, &mut Memory)) {
        let given = Given {
            inputs: &self.inputs,
            keys: &self.keys,
            channels: &self.channels,
            participants: self.participants,
            language: &format!("LanguageFormat_{LANGUAGE}"),
            strings: kit.fonts.strings(),
            size: &|text, room| kit.fonts.size(text, room),
        };
        by(&mut self.widget, &self.file, &given, &mut self.memory);
    }
}

/// A field's id: its name's hash, or the id itself for one whose name isn't known.
fn field(name: &str) -> i32 {
    name.parse().unwrap_or_else(|_| name_hash(name) as i32)
}

/// What a race's own screen shows of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Race {
    /// On its clock, in seconds.
    pub time: f32,
    /// The player's, from 1, of how many race; none for a race against nobody.
    pub place: Option<(usize, usize)>,
    /// The lap driven, from 1, of how many.
    pub lap: (u32, u32),
    /// How much of it is done, 0 to 1.
    pub progress: f32,
}

impl Race {
    /// `run`'s, with the player in `place` and their car at `at`.
    pub fn of(run: &Run, place: Option<(usize, usize)>, at: [f32; 3]) -> Self {
        Self {
            time: run.time() as f32,
            place: place.filter(|&(_, of)| of > 1),
            lap: (run.lap(), run.race.laps),
            progress: run.progress(at),
        }
    }
}

/// What the speedometer and the nitrous under it show of the car driven.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Instruments {
    /// However it goes, in m/s.
    pub speed: f32,
    pub rpm: f32,
    /// Where the rev limiter cuts.
    pub max_rpm: f32,
    /// -1 reverse, 0 neutral, 1 first.
    pub gear: i8,
    /// None for a car without.
    pub nitrous: Option<Nitrous>,
}

/// A car's nitrous, as its gauge has it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Nitrous {
    pub tanks: u32,
    /// How many of them what is left would fill.
    pub held: f32,
    pub burning: bool,
}

impl Instruments {
    pub fn of(car: &Car, handling: &Handling) -> Self {
        Self {
            speed: car.speed.hypot(car.slide),
            rpm: car.rpm,
            max_rpm: handling.powertrain.max_rpm,
            gear: car.gear,
            nitrous: handling.nitrous.as_ref().map(|n| Nitrous {
                tanks: n.tanks as u32,
                held: (n.tanks - car.tank.used / n.capacity).clamp(0.0, n.tanks),
                burning: car.tank.burning.is_some(),
            }),
        }
    }
}

impl Nitrous {
    /// Which tank is in use, from 0 (the last is emptied first), and how full it is.
    fn in_use(&self) -> (u32, f32) {
        let tank = (self.held.ceil() as u32).saturating_sub(1);
        (tank, (self.held - tank as f32).clamp(0.0, 1.0))
    }
}

/// The screens a drive shows, drawn together, their glyphs made before they are needed.
pub struct Hud {
    kit: Kit,
    instruments: Screen,
    race: Screen,
    countdown: Screen,
    /// The speed in mph, else in km/h.
    imperial: bool,
    /// The frame glyphs were made for, and how many steps of [`Hud::ahead`].
    ready: ([f32; 2], usize),
    /// The race's time as last drawn; none before its first.
    time: Option<f32>,
}

impl Hud {
    /// The screens [`Hud::new`] takes.
    pub const SCREENS: [&str; 3] = [INSTRUMENTS, RACE, COUNTDOWN];
    /// GO!, a figure each, in the race and on the instruments, the final lap's text.
    const STEPS: usize = 12;

    pub fn new(kit: Kit, [instruments, race, countdown]: [Screen; 3]) -> Self {
        let mut hud = Self {
            kit,
            instruments,
            race,
            countdown,
            imperial: true,
            ready: ([0.0; 2], 0),
            time: None,
        };
        hud.imperial(true);
        hud
    }

    /// Whether the speed is in mph, as at first, or in km/h.
    pub fn imperial(&mut self, yes: bool) {
        self.imperial = yes;
        self.instruments.hold("useimperialunits", Data::Bool(yes));
    }

    /// Has `seconds` pass for the instruments, showing `of` the car.
    pub fn drive(&mut self, of: &Instruments, seconds: f32) {
        self.show(of);
        self.instruments.step(seconds, &self.kit);
    }

    /// What draws the instruments, showing these after as many seconds, the `race` and, over it, the countdown `count` seconds in, on a `frame`
    /// of this size, to be recorded. Each of the first at a size brings some glyphs to
    /// come: made as they show they'd cost up to 30 ms (GO!'s at 4K), a stutter as the car
    /// is let go. After many sizes the glyphs' buffer may start over, and a glyph is then
    /// made as it shows.
    pub fn draw(
        &mut self,
        instruments: Option<&(Instruments, f32)>,
        race: Option<&Race>,
        count: Option<f32>,
        frame: [f32; 2],
    ) -> Drawing {
        if self.ready.0 != frame {
            self.ready = (frame, 0);
        }
        let mut texels = Vec::new();
        if self.ready.1 < Self::STEPS {
            texels = self.ahead(self.ready.1, frame);
            self.ready.1 += 1;
        }
        if let Some((of, seconds)) = instruments {
            self.drive(of, *seconds);
        }
        if let Some(race) = race {
            self.give(race);
            // Another race, or the same again.
            let last = self.time.filter(|&t| t <= race.time).unwrap_or_else(|| {
                self.race.restart();
                race.time
            });
            self.race.step(race.time - last, &self.kit);
        }
        self.time = race.map(|r| r.time);
        if let Some(seconds) = count {
            self.countdown.pose(seconds, &self.kit);
        }
        let screens = [
            instruments.map(|_| &self.instruments),
            race.map(|_| &self.race),
            count.map(|_| &self.countdown),
        ];
        let shown: Vec<_> = screens.into_iter().flatten().collect();
        let mut drawing = self.kit.layout(&shown, frame);
        texels.append(&mut drawing.texels);
        drawing.texels = texels;
        drawing
    }

    /// The glyphs of one of the [`Hud::STEPS`].
    fn ahead(&mut self, step: usize, frame: [f32; 2]) -> Vec<nfsh_render::rime_text::Texels> {
        let shown = if step == 0 {
            self.countdown.pose(GO, &self.kit);
            &self.countdown
        } else {
            let figure = (step - 1) % 10;
            let lap = match step {
                11 => (2, 2),
                _ => (figure as u32, figure as u32 + 2),
            };
            let race = Race {
                // Past a minute, for the colon, and where the final lap's text, which
                // comes and goes in 3 s, shows.
                time: 61.5 + figure as f32 * 0.11,
                place: Some((figure, figure)),
                lap,
                progress: figure as f32 * 0.011,
            };
            self.give(&race);
            self.race.pose(race.time, &self.kit);
            &self.race
        };
        let mut texels = self.kit.layout(&[shown], frame).texels;
        // The figure three times as the speed, and each gear from reverse, a second after
        // the instruments came; what they stood at is kept.
        let figure = (step + 9) % 10;
        let unit = if self.imperial { MPH } else { KMH };
        self.show(&Instruments {
            speed: (figure as f32 * 111.0 + 0.5) * unit,
            rpm: 0.0,
            max_rpm: 8000.0,
            gear: (step as i8 - 1).min(9),
            nitrous: None,
        });
        let kept = std::mem::take(&mut self.instruments.memory);
        self.instruments.step(0.0, &self.kit);
        self.instruments.step(1.0, &self.kit);
        self.instruments.memory = kept;
        texels.extend(self.kit.layout(&[&self.instruments], frame).texels);
        texels
    }

    /// Gives the instruments what they show `of` the car.
    fn show(&mut self, of: &Instruments) {
        let mut send = |name, value| self.instruments.send(VEHICLE, name, value);
        send("IsEngineOn", Data::Bool(true));
        send("Health", Data::Float(1.0));
        send("Speed", Data::Float(of.speed));
        send("Rpm", Data::Float(of.rpm));
        send("-1460795241", Data::Float(of.max_rpm));
        // Reverse is 0, neutral 1.
        let gear = i32::from(of.gear) + 1;
        send("Gear", Data::Int(gear));
        let (in_use, left) = of.nitrous.map_or((0, 0.0), |n| n.in_use());
        let tanks = of.nitrous.map_or(0, |n| n.tanks);
        send("Nos", Data::Float(left));
        send("1085520235", Data::Float(left));
        send(
            "2082409702",
            Data::Bool(of.nitrous.is_some_and(|n| n.burning)),
        );
        send("1646670602", Data::Int(tanks as i32));
        send("1482975134", Data::Int(in_use as i32));
    }

    /// Gives the race's screen what it shows of `race`.
    fn give(&mut self, race: &Race) {
        let s = &mut self.race;
        let (place, of) = race.place.unwrap_or((1, 1));
        s.participants = of;
        s.inputs.insert(NO_PLACE, Data::Bool(race.place.is_none()));
        s.give("CircuitRaceActive", Data::Bool(race.lap.1 > 1));
        s.hold("position", Data::Int(place as i32));
        s.hold("elapsedtimefloat", Data::Float(race.time));
        s.hold("currentlap", Data::Int(race.lap.0 as i32));
        s.hold("totallaps", Data::Int(race.lap.1 as i32));
        let percent = Data::Float(race.progress * 100.0);
        s.hold("totalprogressionpercent", percent);
    }
}

/// `with` each of `widget` and those in it.
fn each(widget: &Widget, with: &mut impl FnMut(&Widget)) {
    with(widget);
    for inner in widget.inner.values() {
        each(inner, with);
    }
}

/// The textures `widget`'s own elements name, and those its logic puts on them.
fn named(widget: &Widget, textures: &mut BTreeSet<[u8; 16]>) {
    for entity in widget.entities.values() {
        if let Some(Logic::Textures(either)) = &entity.logic {
            textures.extend(either.iter().flatten().map(|t| t.partition));
        }
    }
    for e in widget.elements.values() {
        match &e.kind {
            Kind::Texture {
                texture: Some(t), ..
            }
            | Kind::Meter {
                texture: Some(t), ..
            } => {
                textures.insert(t.partition);
            }
            Kind::Fill(Some(style)) => {
                for layer in &style.layers {
                    if let FillKind::Texture(Some(t)) = &layer.kind {
                        textures.insert(t.partition);
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::race::{Standing, place};
    use frostbite::rime::Kind;

    /// Heat's own, from the store `NFSH_STORE` points at, given a race's clock, laps and
    /// place at two moments of it.
    #[test]
    fn the_position_and_time_are_the_races_own() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(dir.as_ref()).unwrap();
        let gpu = Gpu::new_headless().unwrap();
        let name = "ui/hud/hud_positiontimewidget";
        let loaded = Kit::load(&gpu, &store, [name]).unwrap();
        assert_eq!(loaded.failures, [""; 0]);
        let (mut kit, [mut screen]) = (loaded.kit, loaded.screens);
        let standing = |passed| Standing {
            finished: None,
            passed,
            to_next: 50.0,
        };
        let mut run = crate::race::Run::new(crate::race::tests::circuit(3));
        let mut at = |ticks: u64, lap: u32, passed: usize, others: &[usize]| {
            run.ticks = ticks;
            run.laps_done = lap - 1;
            let others: Vec<_> = others.iter().map(|&p| standing(p)).collect();
            let place = place(&standing(passed), &others);
            screen.give("TimePassed", Data::Float(run.time() as f32));
            screen.give("PlayerPosition", Data::Int(place as i32));
            screen.give("CurrentLap", Data::Int(run.lap() as i32));
            screen.give("TotalLaps", Data::Int(run.race.laps as i32));
            screen.give("CircuitRaceActive", Data::Bool(true));
            screen.pose(1.0, &kit);
            let quads = kit.layout(&[&screen], [1920.0, 1080.0]).quads.len();
            let texts = ["Time", "Position", "OrdinalText", "Lap Count"].map(|name| {
                let mut all = screen.widget.elements.values();
                let e = all.find(|e| e.name.as_deref() == Some(name)).unwrap();
                let Kind::Text(text) = &e.kind else { panic!() };
                (text.text.clone().unwrap(), e.transform.trans[0])
            });
            (texts, quads)
        };
        let tick = |seconds: f64| (seconds / f64::from(crate::drive::TICK)).round() as u64;
        let own = |t: &str, x: f32| (t.to_owned(), x);
        let (texts, quads) = at(tick(6.5), 1, 1, &[4, 3, 0]);
        assert_eq!(texts[0], own("00:06.50", 0.0));
        assert_eq!((&*texts[1].0, &*texts[2].0), ("3", "rd"));
        assert_eq!(texts[3].0, "LAP 1/3");
        assert!(quads > 15, "{quads}");
        let (later, _) = at(tick(83.25), 2, 9, &[4, 3, 0]);
        assert_eq!(later[0], own("01:23.25", 0.0));
        assert_eq!((&*later[1].0, &*later[2].0), ("1", "st"));
        assert_eq!(later[3].0, "LAP 2/3");
        // A place of two digits moves what follows it by 20.
        let (tenth, _) = at(tick(83.25), 2, 0, &[1; 9]);
        assert_eq!((&*tenth[1].0, &*tenth[2].0), ("10", "th"));
        for i in [2, 3] {
            assert_eq!(tenth[i].1, later[i].1 + 20.0);
        }
    }

    /// Heat's own countdown, from the store `NFSH_STORE` points at.
    #[test]
    fn the_countdown_shows_each_step_in_the_middle_of_any_frame() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(dir.as_ref()).unwrap();
        let gpu = Gpu::new_headless().unwrap();
        let loaded = Kit::load(&gpu, &store, [COUNTDOWN]).unwrap();
        assert_eq!(loaded.failures, [""; 0]);
        let (mut kit, [mut screen]) = (loaded.kit, loaded.screens);
        let mut at = |seconds: f32, frame: [f32; 2]| {
            screen.pose(seconds, &kit);
            let quads = kit.layout(&[&screen], frame).quads;
            // The middle of each, and how high the highest is.
            let middle = |p: &nfsh_render::rime_layout::Place| {
                [0, 1].map(|i| p.origin[i] + (p.x[i] + p.y[i]) / 2.0)
            };
            let middles: Vec<_> = quads.iter().map(|q| middle(&q.place)).collect();
            let high = quads.iter().map(|q| q.place.y[1]).fold(0.0, f32::max);
            let textures: Vec<_> = quads.iter().filter_map(|q| q.texture).collect();
            (middles, high, textures)
        };
        let frames = [[1280.0, 720.0], [1920.0, 1080.0], [3440.0, 1440.0]];
        for frame in frames {
            let mut seen = BTreeSet::new();
            for step in 0..3 {
                let (middles, high, textures) = at(step as f32 + 0.5, frame);
                // The number over its streak, as large on each frame as its height.
                assert_eq!((middles.len(), textures.len()), (2, 2), "{step}");
                assert!((high - 2048.0 * frame[1] / 1080.0).abs() < 1.0, "{high}");
                for [x, y] in middles {
                    assert!((x - frame[0] / 2.0).abs() < frame[1] * 0.05, "{x}");
                    assert!((y - frame[1] / 2.0).abs() < 1.0, "{y}");
                }
                seen.extend(textures);
            }
            assert_eq!(seen.len(), 6, "each step has its own");
            // GO! is text, its three glyphs across the middle.
            let (middles, _, textures) = at(3.5, frame);
            assert_eq!((middles.len(), textures.len()), (3, 0));
            assert!(middles[0][0] < frame[0] / 2.0 && middles[2][0] > frame[0] / 2.0);
            // Nothing at either end; and the next race's starts over from its first.
            assert!(at(4.0, frame).0.is_empty());
            assert!(at(0.0, frame).0.is_empty());
        }

        // GO!'s glyphs are made in the first frame at a size, none as it comes.
        for frame in [[1920.0, 1080.0], [3840.0, 2160.0]] {
            let loaded = Kit::load(&gpu, &store, Hud::SCREENS).unwrap();
            let mut hud = Hud::new(loaded.kit, loaded.screens);
            let first = hud.draw(None, None, Some(0.5), frame);
            assert_eq!((first.quads.len(), first.texels.is_empty()), (2, false));
            for _ in 1..Hud::STEPS {
                hud.draw(None, None, Some(0.5), frame);
            }
            let go = hud.draw(None, None, Some(GO), frame);
            assert_eq!((go.quads.len(), go.texels.is_empty()), (3, true));
        }
    }

    /// Heat's own, from the store `NFSH_STORE` points at, its texts in widgets of their own.
    #[test]
    fn a_races_screen_shows_its_place_lap_time_and_progress() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(dir.as_ref()).unwrap();
        let gpu = Gpu::new_headless().unwrap();
        let loaded = Kit::load(&gpu, &store, Hud::SCREENS).unwrap();
        assert_eq!(loaded.failures, [""; 0]);
        let mut hud = Hud::new(loaded.kit, loaded.screens);
        let frame = [1920.0, 1080.0];
        let mut race = Race {
            time: 0.0,
            place: Some((3, 8)),
            lap: (1, 3),
            progress: 0.0,
        };
        for _ in 0..Hud::STEPS {
            hud.draw(None, Some(&race), None, frame);
        }
        // The text of an element of a widget in it, as shown; none if that is hidden.
        let text = |hud: &Hud, within: usize, element: usize| {
            let w = &hud.race.widget;
            if !w.elements[&within].visible {
                return None;
            }
            let Kind::Text(text) = &w.inner[&within].elements[&element].kind else {
                panic!("{within} {element}");
            };
            text.text.clone()
        };
        // Place, participants, time, lap, percent.
        let pins = [(12, 4), (12, 3), (10, 2), (11, 2), (9, 3)];
        let mut at = |race: &Race| {
            let made = hud.draw(None, Some(race), None, frame).texels.len();
            assert_eq!(made, 0, "{race:?}: its glyphs are made before");
            let texts = pins.map(|(w, e)| text(&hud, w, e));
            let moved = hud.race.widget.inner[&12].elements[&1].transform.trans[0];
            (texts, moved)
        };
        let own = |t: [&str; 5]| t.map(|t| Some(t.to_owned()));
        (race.time, race.progress) = (6.5, 0.0421);
        let (texts, third) = at(&race);
        assert_eq!(texts, own(["3", "8", "06.50", "LAP 1/3", "4"]));
        (race.time, race.progress) = (83.25, 0.976);
        (race.place, race.lap) = (Some((10, 12)), (3, 3));
        let (texts, tenth) = at(&race);
        assert_eq!(texts, own(["10", "12", "01:23.25", "FINAL LAP ", "97"]));
        // The participants stand after the place, however wide it is.
        assert!(third > 30.0 && tenth > third + 20.0, "{third} {tenth}");
        // A sprint against nobody has neither laps nor a place.
        (race.place, race.lap) = (None, (1, 1));
        let (texts, _) = at(&race);
        assert_eq!([&texts[0], &texts[1], &texts[3]], [&None; 3]);
        assert_eq!(texts[2].as_deref(), Some("01:23.25"));
    }

    fn instruments(speed: f32, held: Option<(u32, f32, bool)>) -> Instruments {
        Instruments {
            speed,
            rpm: 4000.0,
            max_rpm: 8000.0,
            gear: 3,
            nitrous: held.map(|(tanks, held, burning)| Nitrous {
                tanks,
                held,
                burning,
            }),
        }
    }

    #[test]
    fn the_last_tank_with_anything_left_is_the_one_in_use() {
        let of = |held| {
            let of = instruments(0.0, Some((3, held, false)));
            of.nitrous.unwrap().in_use()
        };
        assert_eq!(of(3.0), (2, 1.0));
        assert_eq!(of(2.25), (2, 0.25));
        assert_eq!(of(2.0), (1, 1.0));
        assert_eq!(of(0.5), (0, 0.5));
        assert_eq!(of(0.0), (0, 0.0));
    }

    /// Heat's own, from the store `NFSH_STORE` points at: no glyph is made as they show,
    /// whatever the car does, in either unit.
    #[test]
    fn the_instruments_show_the_car_with_glyphs_made_before() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(dir.as_ref()).unwrap();
        let gpu = Gpu::new_headless().unwrap();
        let frame = [1920.0, 1080.0];
        for imperial in [true, false] {
            let loaded = Kit::load(&gpu, &store, Hud::SCREENS).unwrap();
            assert_eq!(loaded.failures, [""; 0]);
            let mut hud = Hud::new(loaded.kit, loaded.screens);
            hud.imperial(imperial);
            let standing = instruments(0.0, None);
            for _ in 0..Hud::STEPS {
                hud.draw(Some(&(standing, 1.0 / 60.0)), None, None, frame);
            }
            let mut most = 0;
            for i in 0..400 {
                let held = match i / 100 {
                    0 => None,
                    1 => Some((1, 1.0, false)),
                    2 => Some((1, 1.0 - (i % 100) as f32 / 100.0, true)),
                    _ => Some((3, 1.4, false)),
                };
                let of = Instruments {
                    gear: (i % 11) as i8 - 1,
                    rpm: 20.0 * i as f32,
                    ..instruments(i as f32 * 0.25, held)
                };
                let drawing = hud.draw(Some(&(of, 1.0 / 60.0)), None, None, frame);
                assert_eq!(drawing.texels.len(), 0, "{of:?}");
                most = most.max(drawing.quads.len());
            }
            assert!(most > 10, "{most}");
        }
    }
}
