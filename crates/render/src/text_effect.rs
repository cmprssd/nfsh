//! Heat's glyph effects (FORMATS "UI fonts"): a `RimeFontEffect`'s script run on one
//! glyph's coverage, giving the coloured picture drawn for it. Bytes are rounded as
//! EAText rounds them, so a shadow or a glow is as strong as Heat's.

/// Empty texels round a glyph for its effects to spread into, and the most they widen it.
const GUTTER: i32 = 12;
/// A brush texel fainter than this isn't drawn with.
const LEAST: u8 = 2;
/// What a curve makes of each 16th coverage. Heat's scripts name their curves `j`, `0` and
/// `3`, all of which read as this one.
const CURVE: [u8; 17] = [
    0, 3, 6, 12, 24, 38, 56, 76, 94, 112, 136, 154, 176, 194, 216, 235, 255,
];

/// A glyph's coverage, a byte a texel.
#[derive(Debug, Clone, Copy)]
pub struct Coverage<'a> {
    /// Its left top from the pen on the baseline, y down.
    pub offset: [i32; 2],
    pub size: [usize; 2],
    pub texels: &'a [u8],
}

/// A glyph as its effect draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    /// As [`Coverage`]'s.
    pub offset: [i32; 2],
    pub size: [usize; 2],
    /// Red, green, blue in sRGB, and opacity, which they aren't multiplied by.
    pub texels: Vec<[u8; 4]>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    /// Opacity, red, green, blue.
    Color([u8; 4]),
    Offset([i32; 2]),
    /// The brush's width, and its corners' and its other texels' opacity.
    Brush {
        size: i32,
        corner: u8,
        rest: u8,
    },
    Draw,
    Smear,
    Curve,
    Blur {
        radius: i32,
        gain: f32,
        passes: u32,
    },
    Merge,
    Clear,
}

/// A script read.
#[derive(Debug, Clone, PartialEq)]
pub struct Effect {
    steps: Vec<Step>,
    /// Pixels added before and after each glyph that draws something.
    pub space: [f32; 2],
}

impl Effect {
    /// Reads `script`, a command a line. A command not known is an error.
    pub fn parse(script: &str) -> Result<Self, String> {
        let mut effect = Self {
            steps: Vec::new(),
            space: [0.0; 2],
        };
        for line in script.lines() {
            let mut words = line.split_whitespace();
            let Some(command) = words.next().filter(|c| !c.starts_with("//")) else {
                continue;
            };
            let words: Vec<&str> = words.collect();
            let number = |i: usize| -> Result<f32, String> {
                let value = words.get(i).and_then(|w| w.parse::<f32>().ok());
                (value.filter(|v| v.is_finite())).ok_or_else(|| format!("effect: {line:?}"))
            };
            // Heat reads these as integers, their fraction dropped.
            let whole = |i: usize| number(i).map(|v| v.trunc() as i32);
            let step = match command {
                "SetGlyphColor" => {
                    let hex = words.first().map(|w| w.trim_start_matches("0x"));
                    let color = hex.and_then(|h| u32::from_str_radix(h, 16).ok());
                    let color = color.ok_or_else(|| format!("effect: {line:?}"))?;
                    // One with no opacity given is opaque.
                    let opaque = if color >> 24 == 0 { 0xff00_0000 } else { 0 };
                    Step::Color((color | opaque).to_be_bytes())
                }
                "SetGlyphOffset" => Step::Offset([whole(0)?, whole(1)?]),
                "SetGlyphBrush" => {
                    let (square, hardness, opacity) = (whole(0)? == 1, number(2)?, number(3)?);
                    // Heat's are all 3 wide. A round one's corners are as faint as it is
                    // soft; a square one is all so.
                    let size = whole(1)?;
                    if size != 3 {
                        return Err(format!("effect: a brush {size} wide"));
                    }
                    let (corner, rest) = match square {
                        true => (hardness * opacity, hardness * opacity),
                        false => (hardness * opacity, opacity),
                    };
                    Step::Brush {
                        size,
                        corner: (255.0 * corner) as u8,
                        rest: (255.0 * rest) as u8,
                    }
                }
                "DrawGlyph" => Step::Draw,
                "DrawGlyphSmearOutline" => Step::Smear,
                "ApplyCurve" => Step::Curve,
                "ApplyBoxBlur" => Step::Blur {
                    radius: whole(0)?.clamp(0, 64),
                    gain: number(1)?,
                    passes: whole(2)?.clamp(0, 16) as u32,
                },
                "Merge" => Step::Merge,
                "Clear" => Step::Clear,
                "SetGlyphHSpace" => {
                    effect.space = [whole(0)? as f32, whole(1)? as f32];
                    continue;
                }
                // Heat's all ask for smooth glyphs, or leave them so.
                "SetGlyphSmooth" => continue,
                _ => return Err(format!("effect: unknown {line:?}")),
            };
            effect.steps.push(step);
        }
        Ok(effect)
    }

    /// `glyph` drawn; nothing for one without coverage, as a space.
    pub fn draw(&self, glyph: Coverage) -> Option<Picture> {
        let [w, h] = glyph.size;
        if w == 0 || h == 0 || glyph.texels.len() < w * h {
            return None;
        }
        let gutter = GUTTER as usize;
        let mut layer = Layer {
            width: w + 2 * gutter,
            height: h + 2 * gutter,
            texels: vec![0; (w + 2 * gutter) * (h + 2 * gutter)],
        };
        let mut out = vec![[0u8; 4]; layer.texels.len()];
        let (mut color, mut offset) = ([255, 0, 0, 0], [0; 2]);
        let (mut brush, mut spread) = ((3, 127, 255), 0);
        // What was drawn on: left, top, right, bottom.
        let mut bounds: Option<[i32; 4]> = None;
        let mut empty = true;
        for step in &self.steps {
            match *step {
                Step::Color(c) => color = c,
                Step::Offset(o) => offset = o,
                Step::Brush { size, corner, rest } => brush = (size, corner, rest),
                Step::Draw | Step::Smear => {
                    let at = offset.map(|o| o + GUTTER);
                    let (size, corner, rest) = match step {
                        Step::Smear => brush,
                        _ => (0, 255, 255),
                    };
                    let first = -size / 2;
                    let last = first + (size - 1).max(0);
                    for y in first..=last {
                        for x in first..=last {
                            let is_corner = [x, y].iter().all(|&v| v == first || v == last);
                            let alpha = if is_corner { corner } else { rest };
                            if alpha >= LEAST {
                                layer.add(&glyph, [at[0] + x, at[1] + y], alpha);
                            }
                        }
                    }
                    let (l, t) = (at[0] + first, at[1] + first);
                    let drawn = [l, t, l + w as i32 + size, t + h as i32 + size];
                    let b = bounds.get_or_insert(drawn);
                    for i in 0..2 {
                        b[i] = b[i].min(drawn[i]);
                        b[i + 2] = b[i + 2].max(drawn[i + 2]);
                    }
                    empty = false;
                }
                Step::Curve => layer.texels.iter_mut().for_each(|c| *c = curved(*c)),
                Step::Blur {
                    radius,
                    gain,
                    passes,
                } if !empty => {
                    for _ in 0..passes {
                        layer.blur(radius, gain);
                    }
                    spread += (radius as f32 * gain / 2.0 * passes as f32) as i32;
                }
                Step::Blur { .. } => {}
                Step::Merge => {
                    for (under, &c) in out.iter_mut().zip(&layer.texels) {
                        merge(under, color, c);
                    }
                }
                Step::Clear => {
                    layer.texels.fill(0);
                    empty = true;
                }
            }
        }
        let spread = spread.clamp(0, GUTTER);
        let [l, t, r, b] = bounds?;
        let clip = |v: i32, most: usize| v.clamp(0, most as i32) as usize;
        let (l, r) = (clip(l - spread, layer.width), clip(r + spread, layer.width));
        let (t, b) = (
            clip(t - spread, layer.height),
            clip(b + spread, layer.height),
        );
        if l >= r || t >= b {
            return None;
        }
        let rows = out.chunks_exact(layer.width).take(b).skip(t);
        Some(Picture {
            offset: [
                glyph.offset[0] + l as i32 - GUTTER,
                glyph.offset[1] + t as i32 - GUTTER,
            ],
            size: [r - l, b - t],
            texels: rows.flat_map(|row| &row[l..r]).copied().collect(),
        })
    }
}

/// `a * b` where 255 is 1.
fn times(a: u8, b: u8) -> u8 {
    let c = u32::from(a) * u32::from(b) + 1;
    ((c + (c >> 8)) >> 8) as u8
}

fn curved(c: u8) -> u8 {
    let (i, rest) = (usize::from(c / 16), f32::from(c % 16) / 16.0);
    let (from, to) = (f32::from(CURVE[i]), f32::from(CURVE[i + 1]));
    (from + rest * (to - from)) as u8
}

/// `coverage` of `color` (opacity first) over `under` (opacity last).
fn merge(under: &mut [u8; 4], [opacity, r, g, b]: [u8; 4], coverage: u8) {
    let a = times(coverage, opacity);
    if a == 0 {
        return;
    }
    if under[3] == 0 {
        *under = [r, g, b, a];
        return;
    }
    let mix = |d: u8, s: u8| times(d, 255 - a).saturating_add(times(s, a));
    let [ur, ug, ub, ua] = *under;
    let over = times(ua, 255 - a).saturating_add(a);
    *under = [mix(ur, r), mix(ug, g), mix(ub, b), over];
}

/// The coverage being worked on.
struct Layer {
    width: usize,
    height: usize,
    texels: Vec<u8>,
}

impl Layer {
    /// Draws `glyph` at `x`, `y`, `alpha` strong, over what is there.
    fn add(&mut self, glyph: &Coverage, [x, y]: [i32; 2], alpha: u8) {
        let [w, _] = glyph.size;
        for (row, line) in glyph.texels.chunks_exact(w).take(glyph.size[1]).enumerate() {
            let to_y = y + row as i32;
            if to_y < 0 || to_y >= self.height as i32 {
                continue;
            }
            for (column, &c) in line.iter().enumerate() {
                let to_x = x + column as i32;
                if c == 0 || to_x < 0 || to_x >= self.width as i32 {
                    continue;
                }
                let to = &mut self.texels[to_y as usize * self.width + to_x as usize];
                *to = 255 - times(255 - times(c, alpha), 255 - *to);
            }
        }
    }

    /// Each texel the mean of those within `radius` across and down, times `gain`.
    fn blur(&mut self, radius: i32, gain: f32) {
        let (w, h) = (self.width, self.height);
        // Each the sum of all up and left of it, a row and a column of zeros first.
        let mut sums = vec![0u32; (w + 1) * (h + 1)];
        for y in 0..h {
            let mut row = 0;
            for x in 0..w {
                row += u32::from(self.texels[y * w + x]);
                sums[(y + 1) * (w + 1) + x + 1] = sums[y * (w + 1) + x + 1] + row;
            }
        }
        let side = (2 * radius + 1) as f32;
        let scale = gain / (side * side);
        let r = radius as usize;
        for y in 0..h {
            let (top, bottom) = (y.saturating_sub(r), (y + r + 1).min(h));
            for x in 0..w {
                let (left, right) = (x.saturating_sub(r), (x + r + 1).min(w));
                let at = |x: usize, y: usize| sums[y * (w + 1) + x];
                let sum = at(right, bottom) + at(left, top) - at(left, bottom) - at(right, top);
                self.texels[y * w + x] = (sum as f32 * scale) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One solid texel, 5 right of the pen and 7 above it.
    const DOT: Coverage = Coverage {
        offset: [5, -7],
        size: [1, 1],
        texels: &[255],
    };

    fn drawn(script: &str) -> Picture {
        Effect::parse(script).unwrap().draw(DOT).unwrap()
    }

    #[test]
    fn a_shadow_shows_beside_the_glyph() {
        // Heat's `dropshadow_3`; its second colour, given no opacity, is opaque.
        let p = drawn(
            "SetGlyphColor 0x82000000\nSetGlyphSmooth 1\nSetGlyphOffset 1 1\nDrawGlyph\nMerge\n\
             Clear\nSetGlyphColor 0xffffff\nSetGlyphOffset 0 0\nDrawGlyph\nMerge",
        );
        assert_eq!((p.offset, p.size), ([5, -7], [2, 2]));
        let (white, clear, black) = ([255; 4], [0; 4], [0, 0, 0, 0x82]);
        assert_eq!(p.texels, [white, clear, clear, black]);
    }

    #[test]
    fn a_smear_is_the_brush_and_a_curve_darkens_it() {
        let outline = "SetGlyphColor 0xffffffff\nSetGlyphBrush 0 3 .5 1\nDrawGlyphSmearOutline\n";
        let opacity = |script: &str| -> Vec<u8> {
            let p = drawn(script);
            assert_eq!((p.offset, p.size), ([4, -8], [4, 4]));
            p.texels.iter().map(|t| t[3]).collect()
        };
        // The brush's square, and the texel past it EAText's bounds take in.
        let plain = opacity(&format!("{outline}Merge"));
        assert_eq!(plain[..8], [127, 255, 127, 0, 255, 255, 255, 0]);
        let curved = opacity(&format!("{outline}ApplyCurve 3 1\nMerge"));
        // 127 is 15 sixteenths of the way from 76 to 94.
        assert_eq!(curved[..4], [92, 253, 92, 0]);
    }

    #[test]
    fn a_blur_spreads_and_widens_the_picture() {
        let p = drawn("SetGlyphColor 0xff00ffff\nDrawGlyph\nApplyBoxBlur 2 1 1\nMerge");
        assert_eq!((p.offset, p.size), ([4, -8], [3, 3]));
        assert_eq!(p.texels, [[0, 255, 255, 10]; 9]);
    }

    #[test]
    fn space_is_kept_and_what_isnt_known_refused() {
        let e = Effect::parse("DrawGlyph\nMerge\nSetGlyphHSpace 1 2").unwrap();
        assert_eq!(e.space, [1.0, 2.0]);
        let space = Coverage {
            size: [0, 0],
            texels: &[],
            ..DOT
        };
        assert_eq!(e.draw(space), None);
        assert!(Effect::parse("DrawTwice").is_err());
        assert!(Effect::parse("SetGlyphOffset 1").is_err());
        assert!(Effect::parse("SetGlyphBrush 0 9 1 1").is_err());
    }
}
