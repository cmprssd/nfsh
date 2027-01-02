//! One of Heat's screens with all it draws with: the widgets in it, their textures and their
//! fonts, read once, and laid out at any time of its timelines. Every
//! timeline of the screen itself is taken as started together, and its logic runs on the
//! values it is given; the widgets in it show as their files have them, their own looping
//! parts playing. Its texts are in English.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use frostbite::rime::{AssetRef, Element, FillKind, Kind, Library, Widget};
use frostbite::rime_logic::Data;
use frostbite::rime_timeline::AutoPlay;
use frostbite::store::Store;
use frostbite::text::{ENGLISH, Text};
use frostbite::texture::Textures;
use frostbite::{Error, Result, ebx::name_hash, font};
use nfsh_render::rime::is_white;
use nfsh_render::rime_layout::{Assets, Drawing, layout};
use nfsh_render::rime_text::{Fonts, LANGUAGE};
use nfsh_render::zone::{mips, sampled_format};
use nfsh_render::{Gpu, Image};

/// A race's countdown: 3, 2 and 1 a second each, GO! on the third for one more.
pub const COUNTDOWN: &str = "ui/hud/hud_eventcountdown_screen";
/// A time GO! shows on it.
const GO: f32 = 3.5;

pub struct Screen {
    /// As last posed.
    pub widget: Widget,
    /// The widgets in it, as last posed, and its textures' sizes.
    pub assets: Assets,
    /// What its interface's fields are given.
    inputs: BTreeMap<i32, Data>,
    fonts: Fonts,
    /// The screen's elements as its file has them, which each pose starts from: a track
    /// says nothing of the time before its first key.
    file: BTreeMap<usize, Element>,
    /// The same of the widgets in it, by partition.
    files: HashMap<[u8; 16], BTreeMap<usize, Element>>,
}

/// A [`Screen`] and its textures, for the pass that draws it.
pub struct Loaded {
    pub screen: Screen,
    pub images: Vec<([u8; 16], Image)>,
    /// What of it can't be drawn, and why.
    pub failures: Vec<String>,
}

impl Screen {
    pub fn load(gpu: &Arc<Gpu>, store: &Store, name: &str) -> Result<Loaded> {
        let mut library = Library::new(store)?;
        let widget = read(store, &mut library, name)?;
        let mut fonts = Fonts::new(Some(Text::read(store, ENGLISH)?));
        let mut failures = fonts.add(&widget, |name| font::ttf(store, name));
        let mut assets = Assets::default();
        let (mut wanted, mut pictures) = (Vec::new(), BTreeSet::new());
        named(&widget, &mut wanted, &mut pictures);
        while let Some(asset) = wanted.pop() {
            if assets.widgets.contains_key(&asset.partition) {
                continue;
            }
            let inner = read(store, &mut library, &asset.name)?;
            named(&inner, &mut wanted, &mut pictures);
            failures.extend(fonts.add(&inner, |name| font::ttf(store, name)));
            assets.widgets.insert(asset.partition, inner);
        }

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
        let inner = assets.widgets.iter();
        let screen = Self {
            file: widget.elements.clone(),
            files: inner.map(|(&p, w)| (p, w.elements.clone())).collect(),
            widget,
            assets,
            inputs: BTreeMap::new(),
            fonts,
        };
        Ok(Loaded {
            screen,
            images,
            failures,
        })
    }

    /// Gives its interface's field `name` a value, for the poses from now on.
    pub fn give(&mut self, name: &str, value: Data) {
        self.inputs.insert(name_hash(name) as i32, value);
    }

    /// Puts its elements where its timelines have them `seconds` after they started, and
    /// on them what its logic makes of what it is given.
    pub fn pose(&mut self, seconds: f32) {
        let times = pose(&mut self.widget, &self.file, seconds, |_| true);
        let language = format!("LanguageFormat_{LANGUAGE}");
        let strings = self.fonts.strings();
        (self.widget).run(&self.inputs, &times, &language, strings);
        for (partition, widget) in &mut self.assets.widgets {
            if let Some(file) = self.files.get(partition) {
                pose(widget, file, seconds, |auto| auto == AutoPlay::Play);
            }
        }
    }

    /// What draws it on a `frame` of this size, which must be recorded, and once a frame.
    pub fn layout(&mut self, frame: [f32; 2]) -> Drawing {
        layout(&self.widget, &self.assets, &mut self.fonts, frame)
    }
}

/// The [`COUNTDOWN`], its glyphs made before they show.
pub struct Countdown {
    screen: Screen,
    /// The frame its glyphs were made for.
    ready: Option<[f32; 2]>,
}

impl Countdown {
    pub fn new(screen: Screen) -> Self {
        Self {
            screen,
            ready: None,
        }
    }

    /// What draws it `seconds` in on a `frame` of this size, to be recorded. The first at a
    /// size brings GO!'s glyphs too: making them takes up to 30 ms (at 4K), a stutter if it
    /// came as the car is let go. After many sizes the glyphs' buffer may start over in the
    /// middle of it, and a glyph is then made as it shows.
    pub fn draw(&mut self, seconds: f32, frame: [f32; 2]) -> Drawing {
        let mut texels = Vec::new();
        if self.ready.replace(frame) != Some(frame) {
            self.screen.pose(GO);
            texels = self.screen.layout(frame).texels;
        }
        self.screen.pose(seconds);
        let mut drawing = self.screen.layout(frame);
        texels.append(&mut drawing.texels);
        drawing.texels = texels;
        drawing
    }
}

fn read(store: &Store, library: &mut Library, name: &str) -> Result<Widget> {
    let Some(asset) = store.ebx(name) else {
        return Err(Error(format!("no ebx named {name} in the store")));
    };
    let widget = library.widget(asset.location)?;
    widget.ok_or_else(|| Error(format!("{name} is not a widget")))
}

/// `widget` as its `file` has it, then the timelines `plays` picks, `seconds` after they
/// started. Returns where on each of those play is.
fn pose(
    widget: &mut Widget,
    file: &BTreeMap<usize, Element>,
    seconds: f32,
    plays: impl Fn(AutoPlay) -> bool,
) -> Vec<(usize, f32)> {
    widget.elements.clone_from(file);
    let picked = widget.timelines.iter().filter(|(_, t)| plays(t.auto_play));
    let times: Vec<(usize, f32)> = picked.map(|(&i, t)| (i, t.time(seconds))).collect();
    for &(timeline, time) in &times {
        widget.pose(timeline, time);
    }
    times
}

/// The widgets and textures `widget`'s elements name.
fn named(widget: &Widget, widgets: &mut Vec<AssetRef>, textures: &mut BTreeSet<[u8; 16]>) {
    for e in widget.elements.values() {
        match &e.kind {
            Kind::Widget {
                blueprint: Some(b), ..
            } => widgets.push(b.clone()),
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
        let loaded = Screen::load(&gpu, &store, "ui/hud/hud_positiontimewidget").unwrap();
        assert_eq!(loaded.failures, [""; 0]);
        let mut screen = loaded.screen;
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
            screen.pose(1.0);
            let quads = screen.layout([1920.0, 1080.0]).quads.len();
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
        let loaded = Screen::load(&gpu, &store, COUNTDOWN).unwrap();
        assert_eq!(loaded.failures, [""; 0]);
        let mut screen = loaded.screen;
        let mut at = |seconds: f32, frame: [f32; 2]| {
            screen.pose(seconds);
            let quads = screen.layout(frame).quads;
            // The middle of each, and how high the highest is.
            let middle = |p: &nfsh_render::rime_layout::Affine| {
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
            let loaded = Screen::load(&gpu, &store, COUNTDOWN).unwrap();
            let mut countdown = Countdown::new(loaded.screen);
            let first = countdown.draw(0.5, frame);
            assert_eq!((first.quads.len(), first.texels.is_empty()), (2, false));
            let go = countdown.draw(GO, frame);
            assert_eq!((go.quads.len(), go.texels.is_empty()), (3, true));
        }
    }
}
