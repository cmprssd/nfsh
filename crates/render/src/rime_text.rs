//! The text of Heat's screens (FORMATS "UI fonts"), without the GPU: a [`Text`]'s string set
//! in lines in its font style, and the pictures of its glyphs, each made when first drawn at
//! a size, through its effect, and kept in a buffer the shader reads.

use std::collections::HashMap;

use fontdue::{Font, FontSettings};
use frostbite::rime::{FontEffect, FontStyle, Kind, Text, TextFit, TextX, TextY, Widget};
use frostbite::text::Text as Strings;

use crate::frame::FRAMES_IN_FLIGHT;
use crate::text_effect::{Coverage, Effect, Picture};

/// The language of the strings and of the styles' fonts.
pub const LANGUAGE: &str = "English";
/// The most texels each half of the glyphs' buffer holds: 4 MiB. The largest style (396
/// points) at 4K takes about 200,000 a glyph.
pub const HALF: usize = 1 << 20;
/// The largest size, in pixels, a glyph is made at for an element scaled up.
const LARGEST: f32 = 1024.0;
/// The size, in pixels, the fonts' curves are smooth up to: Heat's largest style's.
const SMOOTH: f32 = 400.0;
/// Ends a text cut short.
const ELLIPSIS: &str = "...";

/// A glyph's texels in the buffer: where they start, its width and its height.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Glyph {
    pub first: u32,
    pub size: [u32; 2],
}

/// Texels to put in the buffer from `first` on: linear red, green and blue, and opacity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Texels {
    pub first: u32,
    pub texels: Vec<[u8; 4]>,
}

/// A glyph where its text puts it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    /// Left, top, width and height in the element, a texel wider all round than the glyph.
    pub rect: [f32; 4],
    /// The glyph's texels at the rectangle's left top and right bottom.
    pub uv: [f32; 4],
    pub glyph: Glyph,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    face: usize,
    effect: Option<usize>,
    /// The size's bits.
    size: u32,
    c: char,
}

/// A glyph's picture in the buffer, its left top from the pen in texels.
#[derive(Debug, Clone, Copy)]
struct Drawn {
    offset: [i32; 2],
    glyph: Glyph,
}

/// The fonts and effects the screens' texts name, and the glyphs made of them.
#[derive(Default)]
pub struct Fonts {
    strings: Option<Strings>,
    faces: Vec<(String, Font)>,
    effects: Vec<(String, Effect)>,
    /// Those in the half being filled; `None` for one that draws nothing.
    glyphs: HashMap<Key, Option<Drawn>>,
    room: Room,
}

/// A text's font and measures, in the screen's units.
struct Set<'a> {
    face: usize,
    font: &'a Font,
    effect: Option<usize>,
    size: f32,
    /// Added after every character.
    spacing: f32,
    /// Added before and after each one that draws something.
    around: [f32; 2],
    /// From a line's top to its baseline, and to the next line's top.
    ascent: f32,
    line: f32,
}

impl Set<'_> {
    /// `c`'s glyph, the font's `?` where it has none.
    fn of(&self, c: char) -> char {
        if self.font.lookup_glyph_index(c) == 0 {
            '?'
        } else {
            c
        }
    }

    /// How far the pen moves before and after `c` is drawn.
    fn advance(&self, c: char) -> [f32; 2] {
        let m = self.font.metrics(self.of(c), self.size);
        let [before, after] = match m.width {
            0 => [0.0; 2],
            _ => self.around,
        };
        [before, m.advance_width + after + self.spacing]
    }

    fn width(&self, text: &str) -> f32 {
        text.chars().flat_map(|c| self.advance(c)).sum()
    }

    /// `text`'s lines, broken at spaces to stay within `room` if there is one.
    fn lines(&self, text: &str, room: Option<f32>) -> Vec<String> {
        let mut lines = Vec::new();
        for line in text.lines() {
            let Some(room) = room else {
                lines.push(line.to_owned());
                continue;
            };
            let mut now = String::new();
            for word in line.split(' ') {
                if now.is_empty() {
                    now.push_str(word);
                    continue;
                }
                let longer = format!("{now} {word}");
                // A hair over is the room the text itself asked for, rounded.
                if self.width(&longer) > room + 0.01 {
                    lines.push(std::mem::replace(&mut now, word.to_owned()));
                } else {
                    now = longer;
                }
            }
            lines.push(now);
        }
        lines
    }

    /// `line` cut to end in dots within `room`.
    fn cut(&self, line: &mut String, room: f32) {
        if self.width(line) <= room + 0.01 {
            return;
        }
        while line.pop().is_some() {
            let cut = format!("{}{ELLIPSIS}", line.trim_end());
            if self.width(&cut) <= room || line.is_empty() {
                *line = cut;
                return;
            }
        }
    }
}

/// Whether a text's lines break at its field's width.
fn wraps(fit: TextFit) -> bool {
    use TextFit as F;
    matches!(
        fit,
        F::WordWrapOverflow | F::WordWrapGrowField | F::WordWrapClip
    )
}

/// Whether what is past a text's field doesn't show. One that scrolls is drawn unscrolled.
pub fn clips(fit: TextFit) -> bool {
    matches!(
        fit,
        TextFit::Clip | TextFit::WordWrapClip | TextFit::AutoScroll
    )
}

/// The font asset `style` uses.
fn face(style: &FontStyle) -> Option<&str> {
    let font = style.fonts.iter().find(|(l, _)| l == LANGUAGE);
    font.map(|(_, name)| name.as_str())
}

impl Fonts {
    /// No fonts yet; `strings` are what texts with an id show.
    pub fn new(strings: Option<Strings>) -> Self {
        Self {
            strings,
            ..Self::default()
        }
    }

    /// The strings texts with an id show.
    pub fn strings(&self) -> Option<&Strings> {
        self.strings.as_ref()
    }

    /// Takes in the fonts and effects `widget`'s texts name and aren't here yet, `ttf` giving
    /// a font asset's file. What failed is returned; texts in such a font aren't drawn, and
    /// such an effect is left out.
    pub fn add<E: std::fmt::Display>(
        &mut self,
        widget: &Widget,
        mut ttf: impl FnMut(&str) -> Result<Vec<u8>, E>,
    ) -> Vec<String> {
        let mut failed = Vec::new();
        for e in widget.elements.values() {
            let Kind::Text(text) = &e.kind else { continue };
            if let Some(name) = text.font.as_deref().and_then(face)
                && !self.faces.iter().any(|(n, _)| n == name)
            {
                let font = ttf(name).map_err(|e| e.to_string()).and_then(|file| {
                    let settings = FontSettings {
                        scale: SMOOTH,
                        ..FontSettings::default()
                    };
                    Font::from_bytes(file, settings).map_err(str::to_owned)
                });
                match font {
                    Ok(font) => self.faces.push((name.to_owned(), font)),
                    Err(why) => failed.push(format!("{name}: {why}")),
                }
            }
            if let Some(FontEffect { name, script }) = text.effect.as_deref()
                && !self.effects.iter().any(|(n, _)| n == name)
            {
                match Effect::parse(script) {
                    Ok(effect) => self.effects.push((name.clone(), effect)),
                    Err(why) => failed.push(format!("{name}: {why}")),
                }
            }
        }
        failed
    }

    /// What `text` shows: the string of its id, else its own.
    fn string(&self, text: &Text) -> Option<String> {
        let by_id = text.id.as_deref().zip(self.strings.as_ref());
        by_id
            .and_then(|(id, strings)| strings.get(id))
            .or_else(|| text.text.clone())
            .filter(|s| !s.is_empty())
    }

    fn set(&self, text: &Text) -> Option<Set<'_>> {
        let style = text.font.as_deref()?;
        let name = face(style)?;
        let face = self.faces.iter().position(|(n, _)| n == name)?;
        let font = &self.faces[face].1;
        let own = style.overrides.iter().find(|o| o.language == LANGUAGE);
        let (size, line, spacing) = own
            .map_or((style.size, style.line_height, style.letter_spacing), |o| {
                (o.size, o.line_height, o.letter_spacing)
            });
        if !(size > 0.0 && size.is_finite()) {
            return None;
        }
        let name = text.effect.as_ref().map(|e| &e.name);
        let effect = name.and_then(|name| self.effects.iter().position(|(n, _)| n == name));
        // As EAText: each away from the baseline to a whole pixel.
        let own = font.horizontal_line_metrics(size)?;
        let ascent = own.ascent.floor();
        Some(Set {
            face,
            font,
            effect,
            size,
            spacing,
            around: effect.map_or([0.0; 2], |i| self.effects[i].1.space),
            ascent,
            line: match line {
                l if l > 0.0 => l,
                _ => own.ascent.ceil() - own.descent.floor(),
            },
        })
    }

    /// How wide and high `text` is, a line high at least, its lines broken at `room` where they wrap.
    pub fn size(&self, text: &Text, room: f32) -> Option<[f32; 2]> {
        let (string, set) = (self.string(text).unwrap_or_default(), self.set(text)?);
        let lines = set.lines(&string, wraps(text.fit).then_some(room));
        let widest = lines.iter().map(|l| set.width(l)).fold(0.0, f32::max);
        Some([widest, lines.len().max(1) as f32 * set.line])
    }

    /// The glyphs of `text` in a field of `size`, for an element whose units are `frame`
    /// pixels each, and `scale` times that by its own transforms.
    pub fn place(&mut self, text: &Text, size: [f32; 2], frame: f32, scale: f32) -> Vec<Placed> {
        let Some(string) = self.string(text) else {
            return Vec::new();
        };
        let Some(set) = self.set(text) else {
            return Vec::new();
        };
        let mut lines = set.lines(&string, wraps(text.fit).then_some(size[0]));
        if text.fit == TextFit::Truncate {
            lines.iter_mut().for_each(|l| set.cut(l, size[0]));
        }
        // An effect's shadow is as wide in pixels however large the element is drawn.
        let mut finer = 1.0;
        while set.effect.is_none()
            && finer < 4.0
            && finer < scale
            && set.size * frame * finer * 2.0 <= LARGEST
        {
            finer *= 2.0;
        }
        let texels = frame * finer;
        let widths: Vec<f32> = lines.iter().map(|l| set.width(l)).collect();
        let widest = widths.iter().copied().fold(0.0, f32::max);
        let squash = (size[0] / widest).clamp(0.0, 1.0);
        let [across, down] = match text.fit {
            TextFit::Squash => [squash, 1.0],
            TextFit::ProportionalSquash => [squash; 2],
            _ => [1.0; 2],
        };
        let height = lines.len() as f32 * set.line * down;
        let top = match text.align.1 {
            TextY::Top => 0.0,
            TextY::Center => (size[1] - height) / 2.0,
            TextY::Bottom => size[1] - height,
            // The last line stands on the field's bottom.
            TextY::Baseline => size[1] - height + (set.line - set.ascent) * down,
            // The first line's highest glyph touches the field's top.
            TextY::GlyphTop => {
                let tops = lines.first().into_iter().flat_map(|l| l.chars()).map(|c| {
                    let b = set.font.metrics(set.of(c), set.size).bounds;
                    b.ymin + b.height
                });
                (tops.fold(0.0, f32::max) - set.ascent) * down
            }
        };
        // Each glyph and its pen, in texels of the line.
        let mut glyphs = Vec::new();
        for (i, (line, width)) in lines.iter().zip(&widths).enumerate() {
            let left = match text.align.0 {
                TextX::Left | TextX::Justify => 0.0,
                TextX::Center => (size[0] - width * across) / 2.0,
                TextX::Right => size[0] - width * across,
            };
            let baseline = top + (i as f32 * set.line + set.ascent) * down;
            let start = [left, baseline].map(|v| (v * texels).round());
            let mut pen = 0.0;
            for c in line.chars() {
                let [before, after] = set.advance(c);
                pen += before;
                let key = Key {
                    face: set.face,
                    effect: set.effect,
                    size: (set.size * texels).to_bits(),
                    c: set.of(c),
                };
                glyphs.push((key, start, (pen * texels).round()));
                pen += after;
            }
        }
        let mut placed = Vec::new();
        for (key, start, pen) in glyphs {
            let Some(Drawn { offset, glyph }) = self.glyph(key) else {
                continue;
            };
            let [w, h] = glyph.size.map(|v| v as f32);
            let left = start[0] + (pen + offset[0] as f32 - 1.0) * across;
            let top = start[1] + (offset[1] as f32 - 1.0) * down;
            let rect = [left, top, (w + 2.0) * across, (h + 2.0) * down];
            placed.push(Placed {
                rect: rect.map(|v| v / texels),
                uv: [-1.0, -1.0, w + 1.0, h + 1.0],
                glyph,
            });
        }
        placed
    }

    fn glyph(&mut self, key: Key) -> Option<Drawn> {
        if let Some(&made) = self.glyphs.get(&key) {
            return made;
        }
        let Some(picture) = self.picture(key) else {
            self.glyphs.insert(key, None);
            return None;
        };
        let texels: Vec<[u8; 4]> = picture.texels.into_iter().map(linear).collect();
        let (first, emptied) = self.room.put(texels)?;
        if emptied {
            self.glyphs.clear();
        }
        let drawn = Drawn {
            offset: picture.offset,
            glyph: Glyph {
                first,
                size: picture.size.map(|v| v as u32),
            },
        };
        self.glyphs.insert(key, Some(drawn));
        Some(drawn)
    }

    /// `key`'s glyph through its effect, white without one; `None` if it draws nothing.
    fn picture(&self, key: Key) -> Option<Picture> {
        let font = &self.faces[key.face].1;
        let (m, coverage) = font.rasterize(key.c, f32::from_bits(key.size));
        if coverage.is_empty() {
            return None;
        }
        let glyph = Coverage {
            // fontdue's ymin is the bitmap's bottom above the baseline.
            offset: [m.xmin, -(m.ymin + m.height as i32)],
            size: [m.width, m.height],
            texels: &coverage,
        };
        match key.effect {
            Some(i) => self.effects[i].1.draw(glyph),
            None => Some(Picture {
                offset: glyph.offset,
                size: glyph.size,
                texels: coverage.iter().map(|&c| [255, 255, 255, c]).collect(),
            }),
        }
    }

    /// The texels of the glyphs made since the last frame, which ends it.
    pub fn end_frame(&mut self) -> Vec<Texels> {
        self.room.frame += 1;
        std::mem::take(&mut self.room.new)
    }
}

/// `texel`'s sRGB colour made linear.
fn linear([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    let linear = |c: u8| {
        let c = f32::from(c) / 255.0;
        let l = match c {
            c if c <= 0.04045 => c / 12.92,
            c => ((c + 0.055) / 1.055).powf(2.4),
        };
        (l * 255.0).round() as u8
    };
    [linear(r), linear(g), linear(b), a]
}

/// Where the glyphs' texels go: one half of the buffer is filled, then the other from its
/// start, so none is written over while a frame that reads it is drawn.
#[derive(Default)]
struct Room {
    second: bool,
    used: usize,
    frame: u64,
    /// The frame the half not being filled was last drawn from in.
    left: Option<u64>,
    new: Vec<Texels>,
}

impl Room {
    /// Where `texels` go, and whether the other half was begun for them, its glyphs lost.
    /// `None` when there is no room for them in this frame.
    fn put(&mut self, texels: Vec<[u8; 4]>) -> Option<(u32, bool)> {
        if texels.len() > HALF {
            return None;
        }
        let full = self.used + texels.len() > HALF;
        if full {
            if self
                .left
                .is_some_and(|f| self.frame - f < FRAMES_IN_FLIGHT as u64)
            {
                return None;
            }
            self.left = Some(self.frame);
            self.second = !self.second;
            self.used = 0;
        }
        let first = (usize::from(self.second) * HALF + self.used) as u32;
        self.used += texels.len();
        self.new.push(Texels { first, texels });
        Some((first, full))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frostbite::rime::{Capitalization, Decoration, Library};
    use frostbite::store::Store;
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::sync::Arc;

    #[test]
    fn a_half_is_begun_again_only_once_no_frame_draws_from_it() {
        let mut room = Room::default();
        let half = || vec![[0; 4]; HALF];
        assert_eq!(room.put(vec![[0; 4]; 10]), Some((0, false)));
        assert_eq!(room.put(vec![[0; 4]; 5]), Some((10, false)));
        assert_eq!(room.put(half()), Some((HALF as u32, true)));
        // The first is drawn from in this frame, and may be in the next.
        assert_eq!(room.put(half()), None);
        room.frame = 1;
        assert_eq!(room.put(half()), None);
        room.frame = 2;
        assert_eq!(room.put(half()), Some((0, true)));
        room.frame = 9;
        assert_eq!(room.put(vec![[0; 4]; HALF + 1]), None);
    }

    fn store() -> Option<Store> {
        let dir = std::env::var_os("NFSH_STORE");
        if dir.is_none() {
            eprintln!("NFSH_STORE not set; skipped");
        }
        Some(Store::open(Path::new(&dir?)).unwrap())
    }

    #[test]
    fn every_font_and_effect_of_heats_texts_reads() {
        let Some(store) = store() else { return };
        let mut library = Library::new(&store).unwrap();
        let bundles = store.superbundles.iter().flat_map(|s| &s.bundles);
        let ui = (bundles.flat_map(|b| &b.bundle.ebx))
            .filter(|e| e.name.to_lowercase().starts_with("ui/"))
            .map(|e| (&e.name, e.location));
        let ui: BTreeMap<_, _> = ui.collect();
        let mut fonts = Fonts::default();
        for &location in ui.values() {
            if let Some(w) = library.widget(location).unwrap() {
                let failed = fonts.add(&w, |name| frostbite::font::ttf(&store, name));
                assert_eq!(failed, [""; 0]);
            }
        }
        assert!(!fonts.faces.is_empty() && !fonts.effects.is_empty());
    }

    /// `string` in Heat's black face at 100 points, a line 120 high.
    fn text(string: &str, fit: TextFit, align: (TextX, TextY)) -> Text {
        let style = FontStyle {
            name: String::new(),
            size: 100.0,
            line_height: 120.0,
            letter_spacing: 0.0,
            capitalization: Capitalization::None,
            decoration: Decoration::None,
            fonts: vec![(LANGUAGE.into(), frostbite::font::HUD.into())],
            overrides: vec![],
        };
        Text {
            text: Some(string.into()),
            id: None,
            font: Some(Arc::new(style)),
            effect: None,
            fit,
            align,
            locale_direction: false,
            markup: false,
        }
    }

    fn fonts(store: &Store) -> Fonts {
        let file = frostbite::font::ttf(store, frostbite::font::HUD).unwrap();
        let font = Font::from_bytes(file, FontSettings::default()).unwrap();
        Fonts {
            faces: vec![(frostbite::font::HUD.into(), font)],
            ..Fonts::default()
        }
    }

    const CENTER: (TextX, TextY) = (TextX::Center, TextY::Center);

    /// The left, top, right and bottom of what `placed` covers, without the empty edges.
    fn covered(placed: &[Placed]) -> [f32; 4] {
        placed.iter().fold([f32::MAX, f32::MAX, 0.0, 0.0], |b, p| {
            let [x, y, w, h] = p.rect;
            let edge = [0, 1].map(|i| p.rect[i + 2] / (p.uv[i + 2] - p.uv[i]));
            [
                b[0].min(x + edge[0]),
                b[1].min(y + edge[1]),
                b[2].max(x + w - edge[0]),
                b[3].max(y + h - edge[1]),
            ]
        })
    }

    #[test]
    fn a_text_is_set_where_its_alignment_and_fit_say() {
        let Some(store) = store() else { return };
        let mut fonts = fonts(&store);
        let t = |s: &str, fit| text(s, fit, CENTER);
        let [wide, high] = fonts.size(&t("000", TextFit::Overflow), 0.0).unwrap();
        assert_eq!(high, 120.0);
        // Centred, past its field on both sides alike.
        let placed = fonts.place(&t("000", TextFit::Overflow), [10.0, 120.0], 1.0, 1.0);
        assert_eq!(placed.len(), 3);
        let [l, _, r, _] = covered(&placed);
        assert!((l + r - 10.0).abs() <= 2.0, "{l} {r}");
        assert!(l < -0.4 * wide && r > 0.4 * wide, "{l} {r} of {wide}");
        // Squashed to its field, as high as it was or not.
        let field = [wide / 2.0, 120.0];
        let height = |fonts: &mut Fonts, fit| {
            let [l, t, r, b] = covered(&fonts.place(&text("000", fit, CENTER), field, 1.0, 1.0));
            assert!(l >= -1.0 && r <= field[0] + 1.0 || fit == TextFit::Overflow);
            b - t
        };
        let full = height(&mut fonts, TextFit::Overflow);
        assert_eq!(height(&mut fonts, TextFit::Squash), full);
        assert_eq!(height(&mut fonts, TextFit::ProportionalSquash), full / 2.0);
        // Its first glyph's top and its last line's foot on the field's edges.
        let at = |fonts: &mut Fonts, y| {
            let t = text("H", TextFit::Overflow, (TextX::Left, y));
            covered(&fonts.place(&t, [100.0, 300.0], 1.0, 1.0))
        };
        assert!(at(&mut fonts, TextY::GlyphTop)[1].abs() <= 1.0);
        assert!((at(&mut fonts, TextY::Baseline)[3] - 300.0).abs() <= 1.0);
    }

    #[test]
    fn lines_break_at_spaces_and_a_cut_one_ends_in_dots() {
        let Some(store) = store() else { return };
        let fonts = fonts(&store);
        let t = text("00 00 00", TextFit::WordWrapOverflow, CENTER);
        let set = fonts.set(&t).unwrap();
        let two = set.width("00 00");
        assert_eq!(set.lines("00 00 00", Some(two)), ["00 00", "00"]);
        assert_eq!(set.lines("00 00\n00", None), ["00 00", "00"]);
        // A word with no room is still set.
        assert_eq!(set.lines("00 00", Some(1.0)), ["00", "00"]);
        assert_eq!(fonts.size(&t, two), Some([two, 240.0]));
        let mut line = "00000".to_owned();
        set.cut(&mut line, set.width("000..."));
        assert_eq!(line, "000...");
        // One with nothing to show still has a line's height.
        let empty = text("", TextFit::Overflow, CENTER);
        assert_eq!(fonts.size(&empty, 0.0), Some([0.0, 120.0]));
    }

    #[test]
    fn a_larger_element_gets_larger_glyphs_and_each_is_made_once() {
        let Some(store) = store() else { return };
        let mut fonts = fonts(&store);
        let t = text("GO", TextFit::Overflow, CENTER);
        let small = fonts.place(&t, [256.0; 2], 1.0, 1.0);
        let sizes: Vec<u32> = fonts.end_frame().iter().map(|t| t.first).collect();
        assert_eq!(sizes, [0, small[0].glyph.size.iter().product()]);
        assert_eq!(fonts.place(&t, [256.0; 2], 1.0, 1.0), small);
        assert_eq!(fonts.end_frame(), []);
        // The GO of Heat's countdown is 1.88 times its style's size.
        let large = fonts.place(&t, [256.0; 2], 1.0, 1.88);
        let ratio = large[0].glyph.size[1] as f32 / small[0].glyph.size[1] as f32;
        assert!((ratio - 2.0).abs() < 0.05, "{ratio}");
        let (a, b) = (covered(&small), covered(&large));
        assert!(
            a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 1.0),
            "{a:?} {b:?}"
        );
    }
}
