//! Heat's screens laid out (FORMATS "Rime widgets"): a [`Widget`]'s elements placed by
//! their anchors, offsets, stacks and transforms, as the list of [`Quad`]s that draws them,
//! back to front, and of the [`Mask`]s they show through.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use frostbite::ebx::name_hash;
use frostbite::level::Transform;
use frostbite::rime::{
    Address, Axis, BlendMode, ContentX, ContentY, Element, FillKind, FillLayer, Flow, Kind,
    LetterboxArea, MaskingMode, MeterType, Orientation, OutlineAlignment, Overflow, ResizeMode,
    SizeDistribution, SpaceDistribution, Text, TextFit, Widget,
};

use crate::rime_text::{Fonts, Glyph, Texels, clips};

/// The size every screen is laid out at.
pub const SCREEN: [f32; 2] = [1920.0, 1080.0];
/// How deep widgets hold widgets at most.
const MAX_WIDGETS: usize = 16;
/// The element a map's marks are on.
const POIS: &str = "MapPoiDrawerElementData";
/// How wide a map's route is, in its element's units.
const ROUTE_WIDTH: f32 = 8.0;
/// Degrees: a route's `CornerTooSharpAngle`.
const SHARP: f32 = 45.0;

/// What the elements name in other partitions, by partition.
#[derive(Debug, Default)]
pub struct Assets {
    /// Each texture's width and height.
    pub textures: HashMap<[u8; 16], [f32; 2]>,
    /// Those white and opaque all over, which draw as solids.
    pub white: HashSet<[u8; 16]>,
    /// What a minimap shows; without it, no map.
    pub minimap: Option<Minimap>,
}

/// What of the city a minimap shows, in the world's x and z, metres.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Minimap {
    /// What is in its middle.
    pub middle: [f32; 2],
    /// How far it is turned, in radians, counter-clockwise; 0 has north (-z) up.
    pub turn: f32,
    /// From its middle to its edge.
    pub radius: f32,
    /// The mip its tiles are of.
    pub mip: u8,
    /// The tiles there are textures of, by their [`Tile::key`].
    pub ready: HashSet<Tile>,
    pub route: Vec<[f32; 2]>,
    /// Over the map, back to front.
    pub marks: Vec<Mark>,
}

/// A solid shape on a minimap, upright whatever its turn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    pub at: [f32; 2],
    /// Its corners from there, clockwise, of a map 1 wide; they make a convex shape.
    pub corners: [[f32; 2]; 4],
    pub color: [f32; 4],
    /// It stays at the edge when it is farther.
    pub kept: bool,
}

/// A tile of the city's map, its mip 0 the finest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Tile {
    pub mip: u8,
    pub across: u8,
    pub down: u8,
}

impl Tile {
    /// The coarsest mip: 4 tiles a side, each next one twice as many.
    pub const LAST: u8 = 3;
    /// The side of the square the tiles cover, its middle the world's.
    const CITY: f32 = 16384.0;
    /// A tile's side, in texels.
    const TEXELS: f32 = 512.0;

    /// What its texture goes by: no partition's.
    pub fn key(self) -> [u8; 16] {
        let mut key = *b"minimap-tile\0\0\0\0";
        key[12..15].copy_from_slice(&[self.mip, self.across, self.down]);
        key
    }

    fn a_side(mip: u8) -> u8 {
        4 << (Self::LAST - mip)
    }

    /// Metres a side.
    fn side(mip: u8) -> f32 {
        Self::CITY / f32::from(Self::a_side(mip))
    }

    /// Its corner with the least x and z.
    fn corner(self) -> [f32; 2] {
        [self.across, self.down].map(|i| f32::from(i) * Self::side(self.mip) - Self::CITY / 2.0)
    }

    /// The coarsest mip with a texel a pixel or more, where a pixel is so many `metres`.
    pub fn mip(metres: f32) -> u8 {
        let texel = Self::side(0) / Self::TEXELS;
        // One under 0 goes to 0, as NaN does.
        ((metres / texel).log2().floor() as u8).min(Self::LAST)
    }

    /// Those of `mip` within `radius` of `middle`, nearest first.
    pub fn within(mip: u8, middle: [f32; 2], radius: f32) -> Vec<Self> {
        let side = Self::side(mip);
        let gap = |t: &Self| {
            let corner = t.corner();
            let [x, z] = [0, 1].map(|i| middle[i] - middle[i].clamp(corner[i], corner[i] + side));
            x.hypot(z)
        };
        let span = |i: usize| {
            let at = |v: f32| ((v + Self::CITY / 2.0) / side).floor();
            let last = f32::from(Self::a_side(mip) - 1);
            let [from, to] = [middle[i] - radius, middle[i] + radius].map(at);
            // Nothing where it is all past an edge.
            from.max(0.0) as u8..(to.min(last) + 1.0).max(0.0) as u8
        };
        let mut all: Vec<Self> = span(1)
            .flat_map(|down| span(0).map(move |across| Self { mip, across, down }))
            .filter(|t| gap(t) <= radius)
            .collect();
        all.sort_by(|a, b| gap(a).total_cmp(&gap(b)));
        all
    }

    /// The finest of `ready` that shows what this does, itself or a coarser one, and the
    /// part of it that is this.
    fn shown(self, ready: &HashSet<Self>) -> Option<(Self, [f32; 4])> {
        (self.mip..=Self::LAST).find_map(|mip| {
            let by = mip - self.mip;
            let (across, down) = (self.across >> by, self.down >> by);
            let share = 1.0 / f32::from(1u8 << by);
            let [x, y] = [(self.across, across), (self.down, down)]
                .map(|(own, of)| f32::from(own - (of << by)) * share);
            let tile = Self { mip, across, down };
            (ready.contains(&tile)).then_some((tile, [x, y, x + share, y + share]))
        })
    }
}

impl Minimap {
    /// What puts the world's x and z, as a point's first two, on a map `size` large.
    fn on(&self, size: [f32; 2]) -> Transform {
        let (s, c) = self.turn.sin_cos();
        let [kx, ky] = size.map(|v| v / 2.0 / self.radius);
        let (x, z) = ([c * kx, -s * ky], [s * kx, c * ky]);
        let middle = [0, 1].map(|i| size[i] / 2.0 - x[i] * self.middle[0] - z[i] * self.middle[1]);
        Transform {
            right: [x[0], x[1], 0.0],
            up: [z[0], z[1], 0.0],
            trans: [middle[0], middle[1], 0.0],
            ..Transform::IDENTITY
        }
    }

    /// How its border and what goes by the north turn with it.
    pub fn rotation(&self) -> Transform {
        let (s, c) = self.turn.sin_cos();
        Transform {
            right: [c, -s, 0.0],
            up: [s, c, 0.0],
            ..Transform::IDENTITY
        }
    }
}

/// Where a screen that is seen in depth stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// Its left top, on a [`SCREEN`].
    pub corner: [f32; 2],
    /// The angle its height is seen under, in degrees, from before its middle.
    pub field_of_view: f32,
}

/// A 3D transform and the view of it: a point `p` goes to `x * p.x + y * p.y + z * p.z +
/// origin`, whose first two over its third are the frame's pixels. +z is away.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub x: [f32; 3],
    pub y: [f32; 3],
    pub z: [f32; 3],
    pub origin: [f32; 3],
}

impl Place {
    /// Seen from straight ahead, whatever its depth.
    pub fn flat(scale: f32, [left, top]: [f32; 2]) -> Self {
        Self {
            x: [scale, 0.0, 0.0],
            y: [0.0, scale, 0.0],
            z: [0.0; 3],
            origin: [left, top, 1.0],
        }
    }

    /// Of something `size` large at depth 0, its middle at `middle` in pixels, seen from
    /// `distance` before it.
    fn seen(scale: f32, middle: [f32; 2], size: [f32; 2], distance: f32) -> Self {
        let [x, y] = middle;
        let corner = [0, 1].map(|i| middle[i] - size[i] / 2.0 * scale);
        Self {
            z: [x / distance, y / distance, 1.0 / distance],
            ..Self::flat(scale, corner)
        }
    }

    fn turn(&self, v: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|i| self.x[i] * v[0] + self.y[i] * v[1] + self.z[i] * v[2])
    }

    fn point(&self, p: [f32; 3]) -> [f32; 3] {
        let v = self.turn(p);
        std::array::from_fn(|i| v[i] + self.origin[i])
    }

    /// The pixel a point at depth 0 is on.
    pub fn pixel(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        let [x, y, w] = self.point([x, y, 0.0]);
        [x / w, y / w]
    }

    /// `inner`, then this.
    fn then(&self, inner: &Transform) -> Self {
        Self {
            x: self.turn(inner.right),
            y: self.turn(inner.up),
            z: self.turn(inner.forward),
            origin: self.point(inner.trans),
        }
    }

    /// The rows that take a pixel (and 1) back to its point at depth 0, as `[x, y, 1]` times
    /// the last; none where this flattens everything.
    pub fn inverse(&self) -> Option<[[f32; 3]; 3]> {
        let cross = |a: [f32; 3], b: [f32; 3]| {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        let rows = [
            cross(self.y, self.origin),
            cross(self.origin, self.x),
            cross(self.x, self.y),
        ];
        let size: f32 = (0..3).map(|i| rows[2][i] * self.origin[i]).sum();
        (size != 0.0 && size.is_finite()).then(|| rows.map(|row| row.map(|v| v / size)))
    }

    /// The unit square's corners put on `corners`, from its left top clockwise, which make a
    /// convex shape, then this.
    fn over(&self, [a, b, c, d]: [[f32; 2]; 4]) -> Option<Self> {
        let minus = |p: [f32; 2], q: [f32; 2]| [p[0] - q[0], p[1] - q[1]];
        let cross = |p: [f32; 2], q: [f32; 2]| p[0] * q[1] - p[1] * q[0];
        let (right, down) = (minus(b, c), minus(d, c));
        let past = [0, 1].map(|i| a[i] - b[i] + c[i] - d[i]);
        let size = cross(right, down);
        if size == 0.0 {
            return None;
        }
        // How much farther its right and its down edge are than the corner.
        let (g, h) = (cross(past, down) / size, cross(right, past) / size);
        let image = |[x, y]: [f32; 2], w: f32| {
            std::array::from_fn(|i| self.x[i] * x + self.y[i] * y + self.origin[i] * w)
        };
        Some(Self {
            x: image([0, 1].map(|i| b[i] - a[i] + g * b[i]), g),
            y: image([0, 1].map(|i| d[i] - a[i] + h * d[i]), h),
            z: self.z,
            origin: image(a, 1.0),
        })
    }

    /// The unit square put on `rect` (left, top, width, height), then this.
    fn on(&self, [left, top, width, height]: [f32; 4]) -> Self {
        Self {
            x: self.x.map(|v| v * width),
            y: self.y.map(|v| v * height),
            z: self.z,
            origin: self.point([left, top, 0.0]),
        }
    }
}

/// A textured or solid rectangle as it is seen, or a glyph's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quad {
    /// Where the unit square goes, in pixels from the frame's left top.
    pub place: Place,
    /// The texture at the square's left top and right bottom; for a glyph, in its texels.
    pub uv: [f32; 4],
    /// Linear, and opacity.
    pub color: [f32; 4],
    pub blend: BlendMode,
    /// `None` for a solid and a glyph.
    pub texture: Option<[u8; 16]>,
    pub glyph: Option<Glyph>,
    pub address: [Address; 2],
    /// The part shown of a circular meter's.
    pub sector: Option<Sector>,
    /// The innermost mask it shows through, in [`Drawing::masks`].
    pub mask: Option<usize>,
    /// In a mask, its opacity is its texture's red.
    pub red: bool,
}

/// A slice of a circle, clockwise from an angle, y down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sector {
    /// The circle's, as a share of the quad.
    pub center: [f32; 2],
    /// In radians.
    pub from: f32,
    pub sweep: f32,
    /// Its straight edges are softened.
    pub fuzzy: bool,
}

/// What a masking container's elements show through.
#[derive(Debug, Clone, PartialEq)]
pub struct Mask {
    /// Their opacities are the mask, 0 where there is none.
    pub quads: Vec<Quad>,
    /// The opacity that hides and the one that shows, going evenly between; where they are
    /// equal, that opacity and more shows.
    pub ramp: [f32; 2],
    pub invert: bool,
    /// The mask round this one, earlier in the list.
    pub within: Option<usize>,
}

/// What draws a screen.
#[derive(Debug, Default, PartialEq)]
pub struct Drawing {
    /// Back to front.
    pub quads: Vec<Quad>,
    pub masks: Vec<Mask>,
    /// What the glyphs' buffer lacks for them. Later drawings count on it too, so none may
    /// go unrecorded.
    pub texels: Vec<Texels>,
}

/// The quads of `widgets`, back to front, on a screen that is scaled up to the `frame`'s size
/// in pixels with its proportions kept, their texts in `fonts`. One without a view is
/// centred on it. Called once a frame.
pub fn layout(
    widgets: &[(&Widget, Option<View>)],
    assets: &Assets,
    fonts: &mut Fonts,
    frame: [f32; 2],
) -> Drawing {
    let scale = (frame[0] / SCREEN[0]).min(frame[1] / SCREEN[1]);
    let mut out = Layout {
        assets,
        fonts,
        frame,
        scale,
        middle: [0.0; 2],
        out: Drawing::default(),
        mask: None,
    };
    for (widget, view) in widgets {
        let size = [widget.width, widget.height];
        let corner = view.map_or([0, 1].map(|i| (SCREEN[i] - size[i]) / 2.0), |v| v.corner);
        let middle = [0, 1].map(|i| {
            let from_middle = corner[i] + (size[i] - SCREEN[i]) / 2.0;
            frame[i] / 2.0 + from_middle * scale
        });
        out.middle = middle;
        let place = match view {
            Some(view) => {
                let half = (view.field_of_view / 2.0).to_radians();
                Place::seen(scale, middle, size, size[1] / 2.0 / half.tan())
            }
            None => Place::flat(scale, [0, 1].map(|i| middle[i] - size[i] / 2.0 * scale)),
        };
        out.widget(widget, place, size, 1.0, 0);
    }
    let mut out = out.out;
    out.texels = fonts.end_frame();
    out.quads.retain(drawable);
    for mask in &mut out.masks {
        mask.quads.retain(drawable);
    }
    out
}

/// The corners, from the left top of one going right, of what shows each line of `points`
/// `width` wide. Two lines meet along the middle of the angle they make, and where it is
/// sharper than [`SHARP`] each ends square.
fn ribbon(points: &[[f32; 2]], width: f32) -> Vec<[[f32; 2]; 4]> {
    let mut points = points.to_vec();
    points.dedup();
    let ways: Vec<[f32; 2]> = (points.windows(2))
        .map(|p| {
            let [x, y] = [0, 1].map(|i| p[1][i] - p[0][i]);
            let length = x.hypot(y);
            [x / length, y / length]
        })
        .collect();
    // From the middle to the right-hand side of the line `i`, at its joint with `other`.
    let aside = |i: usize, other: Option<&[f32; 2]>| {
        let [x, y] = ways[i];
        let way = match other {
            Some([ox, oy]) if x * ox + y * oy >= SHARP.to_radians().cos() => [x + ox, y + oy],
            _ => [x, y],
        };
        // As long as leaves the line its width.
        let by = width / 2.0 / (way[0] * x + way[1] * y);
        [-way[1] * by, way[0] * by]
    };
    (0..ways.len())
        .map(|i| {
            let from = aside(i, i.checked_sub(1).and_then(|i| ways.get(i)));
            let to = aside(i, ways.get(i + 1));
            let (a, b) = (points[i], points[i + 1]);
            [
                [a[0] - from[0], a[1] - from[1]],
                [b[0] - to[0], b[1] - to[1]],
                [b[0] + to[0], b[1] + to[1]],
                [a[0] + from[0], a[1] + from[1]],
            ]
        })
        .collect()
}

/// Whether `q` shows, no corner of it behind the viewer.
fn drawable(q: &Quad) -> bool {
    let p = &q.place;
    let numbers = [p.x, p.y, p.origin].concat();
    let [across, down, near] = [p.x[2], p.y[2], p.origin[2]];
    numbers.iter().chain(&q.uv).all(|v| v.is_finite())
        && q.color[3] > 0.0
        && near + across.min(0.0) + down.min(0.0) > 0.0
}

struct Layout<'a> {
    assets: &'a Assets,
    fonts: &'a mut Fonts,
    frame: [f32; 2],
    /// The frame's pixels to one of the screen's.
    scale: f32,
    /// Where the screen being laid out is seen from straight ahead, in pixels.
    middle: [f32; 2],
    out: Drawing,
    /// The innermost mask round what is being laid out.
    mask: Option<usize>,
}

impl Layout<'_> {
    fn widget(&mut self, w: &Widget, place: Place, size: [f32; 2], alpha: f32, depth: usize) {
        if depth >= MAX_WIDGETS {
            return;
        }
        for (_, layer) in w.layers.iter().filter(|(_, l)| l.visible) {
            self.children(w, &layer.elements, place, size, alpha, depth);
        }
    }

    /// `list` in a parent of `size` that keeps each where its own layout says.
    fn children(
        &mut self,
        w: &Widget,
        list: &[usize],
        place: Place,
        size: [f32; 2],
        alpha: f32,
        depth: usize,
    ) {
        let mut list: Vec<&Element> = list.iter().filter_map(|c| w.elements.get(c)).collect();
        list.sort_by_key(|e| match e.kind {
            Kind::LayoutItem { z } => z,
            _ => 0,
        });
        for e in list {
            let own = [0, 1].map(|i| self.length(w, e, i));
            let [x, y] = [0, 1].map(|i| along(axis(e, i), own[i], size[i]));
            self.element(w, e, place, [x, y], alpha, depth);
        }
    }

    /// `e` at `spans`, its start and length across and down its parent, which `place`
    /// puts on the frame.
    fn element(
        &mut self,
        w: &Widget,
        e: &Element,
        place: Place,
        spans: [(f32, f32); 2],
        alpha: f32,
        depth: usize,
    ) {
        let alpha = alpha * e.alpha;
        if !e.visible || alpha <= 0.0 {
            return;
        }
        let size = spans.map(|s| s.1);
        let place = place.then(&turned(&e.transform, e.pivot, spans));
        let color = [0, 1, 2].map(|c| e.color.values.default[c] * e.tint[c]);
        let [r, g, b] = color;
        let quad = Quad {
            place,
            uv: [0.0, 0.0, 1.0, 1.0],
            color: [r, g, b, alpha],
            blend: e.blend,
            texture: None,
            glyph: None,
            address: [Address::Clamp; 2],
            sector: None,
            mask: self.mask,
            red: false,
        };
        match &e.kind {
            Kind::Stack { .. } => self.stack(w, e, place, size, alpha, depth),
            Kind::Widget { .. } => {
                if let Some(inner) = w.inner.get(&e.instance) {
                    self.widget(inner, place, size, alpha, depth + 1);
                }
            }
            Kind::Texture {
                texture: Some(texture),
                uv,
                resize,
                align,
                address,
                flip,
                clip,
            } => {
                let Some(&own) = self.assets.textures.get(&texture.partition) else {
                    return;
                };
                let across = match align.0 {
                    ContentX::Left => 0.0,
                    ContentX::Center => 0.5,
                    ContentX::Right => 1.0,
                };
                let down = match align.1 {
                    ContentY::Top => 0.0,
                    ContentY::Center => 0.5,
                    ContentY::Bottom => 1.0,
                };
                let Some((rect, mut uv)) = picture(size, own, *resize, [across, down], *clip, *uv)
                else {
                    return;
                };
                for (i, _) in flip.iter().enumerate().filter(|(_, f)| **f) {
                    uv.swap(i, i + 2);
                }
                self.out.quads.push(Quad {
                    place: place.on(rect),
                    uv,
                    texture: self.picture(texture.partition),
                    address: *address,
                    ..quad
                });
            }
            Kind::Text(text) => self.text(text, size, &quad),
            Kind::Fill(None) => self.out.quads.push(Quad {
                place: place.on([0.0, 0.0, size[0], size[1]]),
                ..quad
            }),
            Kind::Fill(Some(style)) => {
                for layer in &style.layers {
                    self.fill(layer, size, &quad);
                }
            }
            Kind::Mask {
                masks,
                mode,
                threshold,
                gradient,
                invert,
            } => {
                let around = self.mask.take();
                let drawn = std::mem::take(&mut self.out.quads);
                self.children(w, masks, place, size, 1.0, depth);
                let mask = Mask {
                    quads: std::mem::replace(&mut self.out.quads, drawn),
                    ramp: match mode {
                        MaskingMode::Stencil => [*threshold; 2],
                        MaskingMode::Gradient => *gradient,
                    },
                    invert: *invert,
                    within: around,
                };
                self.mask = Some(self.out.masks.len());
                self.out.masks.push(mask);
                self.children(w, &e.children, place, size, alpha, depth);
                self.mask = around;
            }
            Kind::Meter {
                texture: Some(texture),
                center,
                start,
                sweep,
                value,
                grows,
                fuzzy_edge,
                runtime,
            } if self.assets.textures.contains_key(&texture.partition) => {
                let [start, sweep] = runtime.map_or([*start, *sweep], |r| r.map(f32::to_radians));
                let Some((from, sweep)) = swept(start, sweep * value.clamp(0.0, 1.0), *grows)
                else {
                    return;
                };
                self.out.quads.push(Quad {
                    place: place.on([0.0, 0.0, size[0], size[1]]),
                    texture: self.picture(texture.partition),
                    sector: Some(Sector {
                        center: *center,
                        from,
                        sweep,
                        fuzzy: *fuzzy_edge,
                    }),
                    ..quad
                });
            }
            Kind::Letterbox { portion, area } => {
                let whole = Place::flat(1.0, [0.0; 2]);
                let bars = letterbox(self.frame, *portion, *area)
                    .into_iter()
                    .map(|r| Quad {
                        place: whole.on(r),
                        ..quad
                    });
                self.out.quads.extend(bars);
            }
            Kind::TiledTexture { parameter } => self.tiles(*parameter, size, &quad),
            Kind::ShaderTextures { mask } => {
                // The render target connected to it, drawn here as it is.
                let target = (w.properties.iter())
                    .find(|c| {
                        c.target == Some(e.instance) && c.target_id == name_hash("Texture1") as i32
                    })
                    .and_then(|c| w.inner.get(&c.source?));
                let Some(target) = target else {
                    return;
                };
                let around = self.mask;
                if let Some(mask) = mask
                    && self.assets.textures.contains_key(&mask.partition)
                {
                    self.mask = Some(self.out.masks.len());
                    self.out.masks.push(Mask {
                        quads: vec![Quad {
                            place: place.on([0.0, 0.0, size[0], size[1]]),
                            color: [1.0; 4],
                            texture: self.picture(mask.partition),
                            red: true,
                            ..quad
                        }],
                        ramp: [0.0, 1.0],
                        invert: false,
                        within: around,
                    });
                }
                let own = [target.width, target.height];
                let scaled = Transform {
                    right: [size[0] / own[0], 0.0, 0.0],
                    up: [0.0, size[1] / own[1], 0.0],
                    ..Transform::IDENTITY
                };
                self.widget(target, place.then(&scaled), own, alpha, depth + 1);
                self.mask = around;
            }
            Kind::MapRoute { texture } => {
                let texture = texture.as_ref().map(|t| t.partition);
                let texture = texture.filter(|t| self.assets.textures.contains_key(t));
                self.route(texture.and_then(|t| self.picture(t)), size, &quad);
            }
            Kind::Unknown if e.type_name == POIS => self.marks(size, &quad),
            _ => self.children(w, &e.children, place, size, alpha, depth),
        }
    }

    /// The map's tiles on an element of `size`, `element` its own quad, as `parameter` has
    /// them: times its x, and its y more.
    fn tiles(&mut self, [times, plus, ..]: [f32; 4], size: [f32; 2], element: &Quad) {
        let Some(map) = &self.assets.minimap else {
            return;
        };
        let [r, g, b, alpha] = element.color;
        let place = element.place.then(&map.on(size));
        for tile in Tile::within(map.mip, map.middle, map.radius) {
            let Some((shown, uv)) = tile.shown(&map.ready) else {
                continue;
            };
            let ([x, z], side) = (tile.corner(), Tile::side(tile.mip));
            self.out.quads.push(Quad {
                place: place.on([x, z, side, side]),
                uv,
                color: [r * times, g * times, b * times, alpha],
                texture: Some(shown.key()),
                ..*element
            });
        }
        if plus > 0.0 {
            self.out.quads.push(Quad {
                place: element.place.on([0.0, 0.0, size[0], size[1]]),
                color: [r, g, b, alpha * plus],
                blend: BlendMode::Add,
                ..*element
            });
        }
    }

    /// The way to go on a map's element of `size`, `element` its own quad, with `texture`
    /// across it.
    fn route(&mut self, texture: Option<[u8; 16]>, size: [f32; 2], element: &Quad) {
        let Some(map) = &self.assets.minimap else {
            return;
        };
        let on = map.on(size);
        let points: Vec<[f32; 2]> = (map.route.iter())
            .map(|&[x, z]| [0, 1].map(|i| on.right[i] * x + on.up[i] * z + on.trans[i]))
            .collect();
        let quads = ribbon(&points, ROUTE_WIDTH).into_iter().filter(|corners| {
            // Some of it may be on the element.
            (0..2).all(|i| {
                corners.iter().any(|c| c[i] > 0.0) && corners.iter().any(|c| c[i] < size[i])
            })
        });
        self.out.quads.extend(quads.filter_map(|corners| {
            Some(Quad {
                place: element.place.over(corners)?,
                // The texture is a dot, whose middle column is the way across it.
                uv: [0.5, 0.0, 0.5, 1.0],
                texture,
                ..*element
            })
        }));
    }

    /// The marks of a map's element of `size`, `element` its own quad.
    fn marks(&mut self, size: [f32; 2], element: &Quad) {
        let Some(map) = &self.assets.minimap else {
            return;
        };
        let (s, c) = map.turn.sin_cos();
        for mark in &map.marks {
            // From the middle, 1 at the edge.
            let [x, z] = [0, 1].map(|i| (mark.at[i] - map.middle[i]) / map.radius);
            let far = x.hypot(z);
            let by = match mark.kept {
                true => far.max(1.0),
                false if far > 1.0 => continue,
                false => 1.0,
            };
            let at = [c * x + s * z, c * z - s * x].map(|v| (v / by + 1.0) / 2.0);
            let corners = (mark.corners).map(|by| [0, 1].map(|i| (at[i] + by[i]) * size[i]));
            self.out
                .quads
                .extend(element.place.over(corners).map(|place| Quad {
                    place,
                    color: mark.color,
                    ..*element
                }));
        }
    }

    /// `text` in a field of `size`, `element` the field's own quad.
    fn text(&mut self, text: &Text, size: [f32; 2], element: &Quad) {
        let place = element.place;
        // Its size before the view, which a tilt leaves as it is: glyphs aren't made again for
        // each.
        let [x, y] = self.middle;
        let longest = [place.x, place.y].map(|[a, b, w]| (a - x * w).hypot(b - y * w));
        let scale = longest[0].max(longest[1]) / self.scale;
        let glyphs = self.fonts.place(text, size, self.scale, scale);
        let mut mask = element.mask;
        if clips(text.fit) && !glyphs.is_empty() {
            mask = Some(self.out.masks.len());
            self.out.masks.push(Mask {
                quads: vec![Quad {
                    place: place.on([0.0, 0.0, size[0], size[1]]),
                    color: [1.0; 4],
                    ..*element
                }],
                ramp: [0.0, 1.0],
                invert: false,
                within: element.mask,
            });
        }
        self.out.quads.extend(glyphs.iter().map(|g| Quad {
            place: place.on(g.rect),
            uv: g.uv,
            glyph: Some(g.glyph),
            mask,
            ..*element
        }));
    }

    /// What a quad showing the texture `partition` samples.
    fn picture(&self, partition: [u8; 16]) -> Option<[u8; 16]> {
        (!self.assets.white.contains(&partition)).then_some(partition)
    }

    /// One layer of a fill `size` large, `element` the fill's own quad.
    fn fill(&mut self, layer: &FillLayer, size: [f32; 2], element: &Quad) {
        let c = layer.color.values.default;
        let [r, g, b, a] = element.color;
        let texture = match &layer.kind {
            FillKind::Texture(None) => return,
            FillKind::Texture(Some(t)) if !self.assets.textures.contains_key(&t.partition) => {
                return;
            }
            FillKind::Texture(Some(t)) => self.picture(t.partition),
            _ => None,
        };
        let quad = Quad {
            color: [r * c[0], g * c[1], b * c[2], a * layer.alpha],
            blend: match layer.blend {
                BlendMode::Normal => element.blend,
                blend => blend,
            },
            texture,
            ..*element
        };
        let rect = grown(
            [layer.offset[0], layer.offset[1], size[0], size[1]],
            layer.expand,
        );
        let rects = match layer.kind {
            FillKind::Outline {
                thickness,
                alignment,
            } => outline(rect, thickness, alignment),
            _ => vec![rect],
        };
        let visible = rects.into_iter().filter(|r| r[2] > 0.0 && r[3] > 0.0);
        self.out.quads.extend(visible.map(|r| Quad {
            place: element.place.on(r),
            ..quad
        }));
    }

    /// The stack `e`'s children, one after another from the last listed, in lines where it
    /// wraps. They draw in the order listed all the same.
    fn stack(
        &mut self,
        w: &Widget,
        e: &Element,
        place: Place,
        size: [f32; 2],
        alpha: f32,
        depth: usize,
    ) {
        let Kind::Stack {
            flow,
            orientation,
            spacing,
            wrap_spacing,
            overflow,
            sizes,
            spaces,
        } = &e.kind
        else {
            return;
        };
        let main = main_axis(*orientation);
        let cross = 1 - main;
        let mut items: Vec<&Element> = shown(w, e).collect();
        items.reverse();
        let own: Vec<f32> = items.iter().map(|c| self.length(w, c, main)).collect();
        let room = match overflow {
            Overflow::Wrap => size[main],
            Overflow::Visible | Overflow::Compress => f32::INFINITY,
        };
        let lines = wrapped(&own, *spacing, room);
        let one = lines.len() == 1;
        let mut placed = Vec::with_capacity(items.len());
        let mut down = 0.0;
        for line in lines {
            let (items, own) = (&items[line.clone()], &own[line]);
            let across = match one {
                true => size[cross],
                false => self.content(w, items.iter().copied(), cross),
            };
            let along_main = spread(own, *spacing, size[main], *sizes, *spaces);
            for (c, (at, length)) in items.iter().zip(along_main) {
                let start = match flow {
                    Flow::Reverse => size[main] - at - length,
                    Flow::Default | Flow::TextDirection => at,
                };
                let mut spans = [(start, length); 2];
                spans[cross] = along(axis(c, cross), self.length(w, c, cross), across);
                spans[cross].0 += down;
                placed.push((*c, spans));
            }
            down += across + wrap_spacing;
        }
        for (c, spans) in placed.into_iter().rev() {
            self.element(w, c, place, spans, alpha, depth);
        }
    }

    /// How long `e` is across (`i` 0) or down (1) where its parent doesn't stretch it.
    fn length(&self, w: &Widget, e: &Element, i: usize) -> f32 {
        let stored = [e.width, e.height][i];
        let fit = [e.fit_width, e.fit_height][i];
        match &e.kind {
            Kind::Widget { own_size, .. } if own_size[i] || fit => {
                let inner = w.inner.get(&e.instance);
                inner.map_or(stored, |w| [w.width, w.height][i])
            }
            Kind::Text(text) => {
                let grows = match text.fit {
                    TextFit::GrowField => true,
                    TextFit::WordWrapGrowField => i == 1,
                    _ => false,
                };
                if !fit && !grows {
                    return stored;
                }
                let own = self.fonts.size(text, e.width);
                own.map_or(stored, |own| match fit {
                    true => own[i],
                    false => own[i].max(stored),
                })
            }
            _ if !fit => stored,
            Kind::Texture {
                texture: Some(t), ..
            } => {
                let own = self.assets.textures.get(&t.partition);
                own.map_or(stored, |size| size[i])
            }
            Kind::Stack {
                orientation,
                spacing,
                ..
            } if main_axis(*orientation) == i => {
                stacked(shown(w, e).map(|c| self.length(w, c, i)), *spacing)
            }
            Kind::Stack { .. } => self.content(w, shown(w, e), i),
            Kind::Container(_)
            | Kind::Mask { .. }
            | Kind::LayoutItem { .. }
            | Kind::StackPanel { .. }
            | Kind::GridPanel { .. } => {
                let children = e.children.iter().filter_map(|c| w.elements.get(c));
                self.content(w, children, i)
            }
            _ => stored,
        }
    }

    /// The least length that holds each of `children` where its anchor puts it. One
    /// stretched with its parent asks for none.
    fn content<'e>(
        &self,
        w: &Widget,
        children: impl Iterator<Item = &'e Element>,
        i: usize,
    ) -> f32 {
        let mut least = 0.0f32;
        for c in children {
            let a = axis(c, i);
            if a.anchor_start != a.anchor_end {
                continue;
            }
            let length = self.length(w, c, i);
            let before = a.sizing_pivot * length - a.offset_start;
            let after = a.offset_start + (1.0 - a.sizing_pivot) * length;
            if a.anchor_start > 0.0 {
                least = least.max(before / a.anchor_start);
            }
            if a.anchor_start < 1.0 {
                least = least.max(after / (1.0 - a.anchor_start));
            }
        }
        least
    }
}

/// The children of a stack that take room in it.
fn shown<'w>(w: &'w Widget, stack: &'w Element) -> impl Iterator<Item = &'w Element> {
    let children = stack.children.iter().filter_map(|c| w.elements.get(c));
    children.filter(|c| c.visible)
}

fn axis(e: &Element, i: usize) -> &Axis {
    [&e.horizontal, &e.vertical][i]
}

fn main_axis(o: Orientation) -> usize {
    match o {
        Orientation::Horizontal => 0,
        Orientation::Vertical => 1,
    }
}

/// How long `lengths` are one after another, `spacing` between them.
fn stacked(lengths: impl Iterator<Item = f32>, spacing: f32) -> f32 {
    let (n, sum) = lengths.fold((0, 0.0), |(n, sum), l| (n + 1, sum + l));
    sum + spacing * (n as f32 - 1.0).max(0.0)
}

/// The items of each line where those `own` long wrap in a stack `room` long. One longer
/// than that has a line of its own.
fn wrapped(own: &[f32], spacing: f32, room: f32) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    let (mut first, mut used) = (0, 0.0);
    for (i, length) in own.iter().enumerate() {
        if i > first && used + spacing + length > room {
            lines.push(first..i);
            first = i;
        }
        used = if i == first {
            *length
        } else {
            used + spacing + length
        };
    }
    lines.push(first..own.len());
    lines
}

/// Each start and length of a line's items, `own` long, in `room`.
fn spread(
    own: &[f32],
    spacing: f32,
    room: f32,
    sizes: SizeDistribution,
    spaces: SpaceDistribution,
) -> Vec<(f32, f32)> {
    let n = own.len() as f32;
    let sum: f32 = own.iter().sum();
    let shared = (room - spacing * (n - 1.0)).max(0.0);
    let lengths = own.iter().map(|length| match sizes {
        SizeDistribution::Equally => shared / n,
        SizeDistribution::Proportionally if sum > 0.0 => length / sum * shared,
        SizeDistribution::Proportionally | SizeDistribution::None => *length,
    });
    let lengths: Vec<f32> = lengths.collect();
    let free = (room - stacked(lengths.iter().copied(), spacing)).max(0.0);
    let (lead, gap) = match spaces {
        SpaceDistribution::Between if n > 1.0 => (0.0, free / (n - 1.0)),
        SpaceDistribution::Around => (free / n / 2.0, free / n),
        SpaceDistribution::Evenly => (free / (n + 1.0), free / (n + 1.0)),
        SpaceDistribution::Between | SpaceDistribution::None => (0.0, 0.0),
    };
    let mut at = lead;
    let place = |length| {
        let start = at;
        at += length + spacing + gap;
        (start, length)
    };
    lengths.into_iter().map(place).collect()
}

/// A meter's clockwise sweep: where it starts and how far it goes, if anywhere.
fn swept(start: f32, sweep: f32, grows: MeterType) -> Option<(f32, f32)> {
    let (from, sweep) = match grows {
        MeterType::GrowClockwise => (start, sweep),
        MeterType::GrowCounterClockwise => (start - sweep, sweep),
        MeterType::GrowBothDirections => (start - sweep, 2.0 * sweep),
    };
    // One that turns the other way ends where it would have started.
    let (from, sweep) = (from + sweep.min(0.0), sweep.abs());
    (sweep > 0.0).then_some((from, sweep))
}

/// The bars that leave all but `portion` of a `frame` clear, in its middle.
fn letterbox(frame: [f32; 2], portion: f32, area: LetterboxArea) -> Vec<[f32; 4]> {
    let portion = portion.clamp(0.0, 1.0);
    let [w, h] = frame;
    let across = match area {
        LetterboxArea::TopAndBottom => 0.0,
        LetterboxArea::LeftAndRight | LetterboxArea::AllSides => portion * w / 2.0,
    };
    let down = match area {
        LetterboxArea::LeftAndRight => 0.0,
        LetterboxArea::TopAndBottom | LetterboxArea::AllSides => portion * h / 2.0,
    };
    let inner = h - 2.0 * down;
    let bars = [
        [0.0, 0.0, w, down],
        [0.0, h - down, w, down],
        [0.0, down, across, inner],
        [w - across, down, across, inner],
    ];
    (bars.into_iter())
        .filter(|b| b[2] > 0.0 && b[3] > 0.0)
        .collect()
}

/// Where an element `own` long starts in a parent `parent` long, and how long it is.
fn along(a: &Axis, own: f32, parent: f32) -> (f32, f32) {
    let start = a.anchor_start * parent + a.offset_start;
    let span = a.anchor_end * parent - a.offset_end - start;
    let length = span + (own - span) * a.sizing_weight;
    (start + (span - length) * a.sizing_pivot, length)
}

/// An element's own transform, about its pivot, at its place in its parent.
fn turned(t: &Transform, pivot: [f32; 3], spans: [(f32, f32); 2]) -> Transform {
    let pivot = [pivot[0] * spans[0].1, pivot[1] * spans[1].1, 0.0];
    let start = [spans[0].0, spans[1].0, 0.0];
    let back = t.rotate(pivot);
    Transform {
        trans: std::array::from_fn(|i| start[i] + pivot[i] + t.trans[i] - back[i]),
        ..*t
    }
}

/// Where a texture `own` large goes in an element of `size` (left, top, width, height), and
/// its part shown; `None` when nothing is.
fn picture(
    size: [f32; 2],
    own: [f32; 2],
    resize: ResizeMode,
    align: [f32; 2],
    clip: bool,
    custom: [f32; 4],
) -> Option<([f32; 4], [f32; 4])> {
    let whole = [0.0, 0.0, 1.0, 1.0];
    let ratio = [size[0] / own[0], size[1] / own[1]];
    let scale = match resize {
        ResizeMode::Stretch => return Some(([0.0, 0.0, size[0], size[1]], whole)),
        ResizeMode::Custom => return Some(([0.0, 0.0, size[0], size[1]], custom)),
        ResizeMode::Fit => ratio[0].min(ratio[1]),
        ResizeMode::Fill => ratio[0].max(ratio[1]),
        ResizeMode::None => 1.0,
    };
    let (mut rect, mut uv) = ([0.0; 4], whole);
    for i in 0..2 {
        let length = own[i] * scale;
        let start = (size[i] - length) * align[i];
        let (from, to) = match clip {
            true => (start.max(0.0), (start + length).min(size[i])),
            false => (start, start + length),
        };
        if to <= from {
            return None;
        }
        (rect[i], rect[i + 2]) = (from, to - from);
        (uv[i], uv[i + 2]) = ((from - start) / length, (to - start) / length);
    }
    Some((rect, uv))
}

fn grown([x, y, w, h]: [f32; 4], by: f32) -> [f32; 4] {
    [x - by, y - by, w + 2.0 * by, h + 2.0 * by]
}

/// The four sides of a line `thickness` wide along `rect`'s edge, no two overlapping.
fn outline(rect: [f32; 4], thickness: f32, alignment: OutlineAlignment) -> Vec<[f32; 4]> {
    let [x, y, w, h] = grown(
        rect,
        match alignment {
            OutlineAlignment::Inside => 0.0,
            OutlineAlignment::Center => thickness / 2.0,
            OutlineAlignment::Outside => thickness,
        },
    );
    let t = thickness;
    if w <= 2.0 * t || h <= 2.0 * t {
        return vec![[x, y, w, h]];
    }
    let inner = h - 2.0 * t;
    vec![
        [x, y, w, t],
        [x, y + h - t, w, t],
        [x, y + t, t, inner],
        [x + w - t, y + t, t, inner],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use frostbite::rime::{
        AssetRef, Color, Colors, Connection, FillStyle, Layer, Overflow, SizeDistribution,
    };
    use std::collections::BTreeMap;
    use std::sync::Arc;

    /// Its anchor, its offset from it, and its pivot.
    fn fixed(anchor: f32, offset: f32, pivot: f32) -> Axis {
        Axis {
            anchor_start: anchor,
            anchor_end: anchor,
            offset_start: offset,
            offset_end: -offset,
            sizing_pivot: pivot,
            sizing_weight: 1.0,
        }
    }

    fn stretched(start: f32, end: f32) -> Axis {
        Axis {
            anchor_start: 0.0,
            anchor_end: 1.0,
            offset_start: start,
            offset_end: end,
            sizing_pivot: 0.5,
            sizing_weight: 0.0,
        }
    }

    fn color(rgb: [f32; 3]) -> Color {
        Color {
            name: None,
            values: Colors {
                default: rgb,
                deuteranopia: rgb,
                protanopia: rgb,
                tritanopia: rgb,
            },
        }
    }

    /// An element in its parent's left top corner.
    fn element(width: f32, height: f32, kind: Kind) -> Element {
        Element {
            instance: 0,
            type_name: String::new(),
            name: None,
            horizontal: fixed(0.0, 0.0, 0.0),
            vertical: fixed(0.0, 0.0, 0.0),
            rtl: None,
            width,
            height,
            fit_width: false,
            fit_height: false,
            transform: Transform::IDENTITY,
            pivot: [0.5; 3],
            blend: BlendMode::Normal,
            color: color([1.0; 3]),
            tint: [1.0; 3],
            alpha: 1.0,
            visible: true,
            children: vec![],
            kind,
        }
    }

    fn solid(width: f32, height: f32) -> Element {
        element(width, height, Kind::Fill(None))
    }

    fn stack(spacing: f32, flow: Flow, spaces: SpaceDistribution) -> Kind {
        Kind::Stack {
            flow,
            orientation: Orientation::Horizontal,
            spacing,
            wrap_spacing: 0.0,
            overflow: Overflow::Visible,
            sizes: SizeDistribution::None,
            spaces,
        }
    }

    /// A screen-sized widget whose first element is the root of the rest.
    fn widget(mut root: Element, children: Vec<Element>) -> Widget {
        root.children = (1..=children.len()).collect();
        let elements = std::iter::once(root).chain(children).enumerate();
        let elements = elements.map(|(i, e)| (i, Element { instance: i, ..e }));
        Widget {
            name: String::new(),
            type_name: String::new(),
            instance: 0,
            width: SCREEN[0],
            height: SCREEN[1],
            layers: vec![(
                0,
                Layer {
                    visible: true,
                    elements: vec![0],
                },
            )],
            elements: elements.collect(),
            timelines: BTreeMap::new(),
            sequences: BTreeMap::new(),
            values: BTreeMap::new(),
            entities: BTreeMap::new(),
            properties: vec![],
            links: vec![],
            events: vec![],
            interface: None,
            inner: BTreeMap::new(),
        }
    }

    /// Each quad's left, top, right and bottom.
    fn rects(quads: &[Quad]) -> Vec<[f32; 4]> {
        let rect = |q: &Quad| {
            let ([l, t], [r, b]) = (q.place.pixel([0.0; 2]), q.place.pixel([1.0; 2]));
            [l, t, r, b]
        };
        quads.iter().map(rect).collect()
    }

    fn quads(w: &Widget, frame: [f32; 2]) -> Vec<Quad> {
        layout(
            &[(w, None)],
            &Assets::default(),
            &mut Fonts::default(),
            frame,
        )
        .quads
    }

    fn drawn(w: &Widget) -> Vec<[f32; 4]> {
        rects(&quads(w, SCREEN))
    }

    #[test]
    fn offsets_are_margins_and_a_stored_size_is_kept_only_at_one_anchor() {
        // Sizes Heat stores, up to date, for elements stretched in their parents.
        assert_eq!(along(&stretched(48.0, 0.0), 256.0, 334.0), (48.0, 286.0));
        assert_eq!(along(&stretched(2.0, 75.0), 256.0, 139.0), (2.0, 62.0));
        assert_eq!(
            along(&stretched(-50.0, -50.0), 256.0, 300.0),
            (-50.0, 400.0)
        );
        // The speedometer's glow, 512 long round the middle of 28, moved by 40.
        assert_eq!(along(&fixed(0.5, 40.0, 0.5), 512.0, 28.0), (-202.0, 512.0));
        assert_eq!(
            along(&fixed(1.0, -37.0, 1.0), 256.0, 1080.0),
            (787.0, 256.0)
        );
    }

    #[test]
    fn a_container_fits_what_its_children_reach_from_their_anchors() {
        let at = |length: f32, anchor: f32, offset: f32, pivot: f32| Element {
            horizontal: fixed(anchor, offset, pivot),
            ..solid(length, 10.0)
        };
        let fitted = |children: Vec<Element>| {
            let mut root = element(1.0, 10.0, Kind::Container(Flow::Default));
            root.fit_width = true;
            let w = widget(root, children);
            let assets = Assets::default();
            let l = Layout {
                assets: &assets,
                fonts: &mut Fonts::default(),
                frame: SCREEN,
                scale: 1.0,
                middle: [0.0; 2],
                out: Drawing::default(),
                mask: None,
            };
            l.length(&w, &w.elements[&0], 0)
        };
        let three = [-296.0, 0.0, 296.0].map(|o| at(292.0, 0.5, o, 0.5));
        assert_eq!(fitted(three.to_vec()), 884.0);
        assert_eq!(fitted(vec![at(32.0, 0.0, 16.0, 0.0)]), 48.0);
        let icon = at(24.0, 0.0, 25.0, 0.0);
        assert_eq!(fitted(vec![icon, at(50.0, 0.5, 0.0, 0.5)]), 50.0);
        // One past the end asks for nothing, nor does one stretched.
        let past = at(36.0, 1.0, 36.0, 1.0);
        let mut back = solid(256.0, 10.0);
        back.horizontal = stretched(0.0, 0.0);
        assert_eq!(fitted(vec![at(100.0, 0.0, 0.0, 0.0), past, back]), 100.0);
    }

    #[test]
    fn a_stack_goes_from_its_last_item_with_no_room_for_hidden_ones() {
        let mut hidden = solid(50.0, 10.0);
        hidden.visible = false;
        // Heat's items keep offsets along the stack from before it was one.
        let mut stale = solid(20.0, 10.0);
        stale.horizontal = fixed(0.0, 70.0, 0.0);
        let items = vec![solid(30.0, 10.0), hidden, stale];
        let root = |flow, spaces| element(100.0, 10.0, stack(4.0, flow, spaces));
        let w = widget(root(Flow::Default, SpaceDistribution::None), items.clone());
        let expected = [[24.0, 0.0, 54.0, 10.0], [0.0, 0.0, 20.0, 10.0]];
        assert_eq!(drawn(&w), expected);
        let w = widget(root(Flow::Reverse, SpaceDistribution::None), items.clone());
        let expected = [[46.0, 0.0, 76.0, 10.0], [80.0, 0.0, 100.0, 10.0]];
        assert_eq!(drawn(&w), expected);
        let w = widget(root(Flow::Default, SpaceDistribution::Between), items);
        assert_eq!(drawn(&w)[0], [70.0, 0.0, 100.0, 10.0]);
        // With nothing in it, it draws nothing.
        let w = widget(root(Flow::Default, SpaceDistribution::Evenly), vec![]);
        assert_eq!(drawn(&w), [[0.0; 4]; 0]);
    }

    #[test]
    fn a_parents_opacity_scale_and_place_carry_to_its_children() {
        let mut root = element(100.0, 100.0, Kind::Container(Flow::Default));
        root.horizontal = fixed(0.5, 0.0, 0.5);
        root.vertical = fixed(0.5, 0.0, 0.5);
        root.alpha = 0.5;
        root.transform.right = [2.0, 0.0, 0.0];
        root.transform.up = [0.0, 2.0, 0.0];
        root.transform.trans = [10.0, 0.0, 5.0];
        let mut child = solid(50.0, 100.0);
        child.alpha = 0.5;
        let w = widget(root, vec![child]);
        // Twice as large about its middle, (960, 540), and 10 to the right.
        assert_eq!(drawn(&w), [[870.0, 440.0, 970.0, 640.0]]);
        let quads = quads(&w, SCREEN);
        assert_eq!(quads[0].color, [1.0, 1.0, 1.0, 0.25]);
        // At twice the resolution but wider, the screen stays in the middle.
        let quads = layout(
            &[(&w, None)],
            &Assets::default(),
            &mut Fonts::default(),
            [4040.0, 2160.0],
        )
        .quads;
        assert_eq!(rects(&quads), [[1840.0, 880.0, 2040.0, 1280.0]]);
    }

    #[test]
    fn a_quarter_turn_is_about_the_pivot() {
        let mut e = solid(100.0, 20.0);
        e.transform.right = [0.0, 1.0, 0.0];
        e.transform.up = [-1.0, 0.0, 0.0];
        let quads = quads(&widget(e, vec![]), SCREEN);
        assert_eq!(rects(&quads), [[60.0, -40.0, 40.0, 60.0]]);
    }

    #[test]
    fn items_draw_by_their_z_index() {
        let item = |z, width| element(width, 10.0, Kind::LayoutItem { z });
        let mut w = widget(
            element(100.0, 10.0, Kind::Container(Flow::Default)),
            vec![item(2, 1.0), item(0, 2.0)],
        );
        for (i, width) in [(1, 11.0), (2, 22.0)] {
            w.elements.insert(i + 10, solid(width, 10.0));
            w.elements.get_mut(&i).unwrap().children = vec![i + 10];
        }
        let widths: Vec<f32> = drawn(&w).iter().map(|r| r[2]).collect();
        assert_eq!(widths, [22.0, 11.0]);
    }

    #[test]
    fn textures_keep_their_proportions_as_their_mode_says() {
        let put = |mode, clip| {
            picture(
                [100.0, 50.0],
                [200.0, 200.0],
                mode,
                [0.5; 2],
                clip,
                [2.0; 4],
            )
        };
        let whole = [0.0, 0.0, 1.0, 1.0];
        let all = [0.0, 0.0, 100.0, 50.0];
        assert_eq!(put(ResizeMode::Stretch, true), Some((all, whole)));
        assert_eq!(put(ResizeMode::Custom, true), Some((all, [2.0; 4])));
        assert_eq!(
            put(ResizeMode::Fit, true),
            Some(([25.0, 0.0, 50.0, 50.0], whole))
        );
        assert_eq!(
            put(ResizeMode::Fill, true),
            Some((all, [0.0, 0.25, 1.0, 0.75]))
        );
        assert_eq!(
            put(ResizeMode::Fill, false),
            Some(([0.0, -25.0, 100.0, 100.0], whole))
        );
        assert_eq!(
            put(ResizeMode::None, true),
            Some((all, [0.25, 0.375, 0.75, 0.625]))
        );
    }

    #[test]
    fn a_widget_in_a_widget_takes_its_own_size_when_asked() {
        let mut back = solid(256.0, 256.0);
        back.horizontal = stretched(0.0, 0.0);
        back.vertical = stretched(0.0, 0.0);
        let mut inner = widget(back, vec![]);
        (inner.width, inner.height) = (86.0, 60.0);
        let reference = Kind::Widget {
            blueprint: None,
            flow: Flow::Default,
            own_size: [true, false],
            on_event: false,
        };
        let mut w = widget(element(256.0, 200.0, reference), vec![]);
        assert_eq!(quads(&w, SCREEN), []);
        w.inner.insert(0, inner);
        let quads = quads(&w, SCREEN);
        assert_eq!(rects(&quads), [[0.0, 0.0, 86.0, 200.0]]);
    }

    #[test]
    fn a_fills_layers_each_draw_and_an_outline_is_its_four_sides() {
        let layer = |kind, expand, alpha| FillLayer {
            offset: [0.0; 2],
            expand,
            blend: BlendMode::Normal,
            alpha,
            color: color([0.5, 1.0, 1.0]),
            smooth_edges: false,
            kind,
        };
        let line = FillKind::Outline {
            thickness: 2.0,
            alignment: OutlineAlignment::Inside,
        };
        let style = FillStyle {
            name: String::new(),
            layers: vec![layer(FillKind::Solid, 1.0, 0.5), layer(line, 0.0, 1.0)],
        };
        let mut e = element(20.0, 10.0, Kind::Fill(Some(Arc::new(style))));
        e.blend = BlendMode::Add;
        let quads = quads(&widget(e, vec![]), SCREEN);
        assert_eq!(
            rects(&quads),
            [
                [-1.0, -1.0, 21.0, 11.0],
                [0.0, 0.0, 20.0, 2.0],
                [0.0, 8.0, 20.0, 10.0],
                [0.0, 2.0, 2.0, 8.0],
                [18.0, 2.0, 20.0, 8.0],
            ]
        );
        assert_eq!(quads[0].color, [0.5, 1.0, 1.0, 0.5]);
        assert!(quads.iter().all(|q| q.blend == BlendMode::Add));
    }

    #[test]
    fn a_stack_wraps_and_shares_its_room_out() {
        let items = |lengths: &[f32]| lengths.iter().map(|&l| solid(l, 10.0)).collect();
        let kind = |overflow, sizes| Kind::Stack {
            flow: Flow::Default,
            orientation: Orientation::Horizontal,
            spacing: 5.0,
            wrap_spacing: 3.0,
            overflow,
            sizes,
            spaces: SpaceDistribution::None,
        };
        let put = |overflow, sizes, lengths: &[f32]| {
            let root = element(100.0, 40.0, kind(overflow, sizes));
            drawn(&widget(root, items(lengths)))
        };
        // From the last: 40 and 55 fill a line, 30 begins the next.
        assert_eq!(
            put(Overflow::Wrap, SizeDistribution::None, &[30.0, 55.0, 40.0]),
            [
                [0.0, 13.0, 30.0, 23.0],
                [45.0, 0.0, 100.0, 10.0],
                [0.0, 0.0, 40.0, 10.0],
            ]
        );
        assert_eq!(
            put(Overflow::Visible, SizeDistribution::Equally, &[1.0, 80.0]),
            [[52.5, 0.0, 100.0, 10.0], [0.0, 0.0, 47.5, 10.0]]
        );
        assert_eq!(
            put(
                Overflow::Visible,
                SizeDistribution::Proportionally,
                &[10.0, 40.0]
            ),
            [[81.0, 0.0, 100.0, 10.0], [0.0, 0.0, 76.0, 10.0]]
        );
    }

    #[test]
    fn a_masks_elements_show_through_it_and_those_round_it() {
        let kind = |masks, mode| Kind::Mask {
            masks,
            mode,
            threshold: 0.5,
            gradient: [0.2, 0.9],
            invert: false,
        };
        // 0 holds 1 and 4 and is masked by 5; 1 holds 2, masked by 3.
        let mut root = element(100.0, 100.0, kind(vec![5], MaskingMode::Stencil));
        root.alpha = 0.5;
        let mut half = solid(30.0, 10.0);
        half.alpha = 0.6;
        let inner = element(50.0, 50.0, kind(vec![3], MaskingMode::Gradient));
        let rest = [
            inner,
            solid(20.0, 10.0),
            half,
            solid(40.0, 10.0),
            solid(50.0, 10.0),
        ];
        let mut w = widget(root, rest.to_vec());
        w.elements.get_mut(&0).unwrap().children = vec![1, 4];
        w.elements.get_mut(&1).unwrap().children = vec![2];
        let Drawing { quads, masks, .. } = layout(
            &[(&w, None)],
            &Assets::default(),
            &mut Fonts::default(),
            SCREEN,
        );
        // What masks isn't drawn.
        let widths: Vec<_> = quads.iter().map(|q| (q.place.x[0], q.mask)).collect();
        assert_eq!(widths, [(20.0, Some(1)), (40.0, Some(0))]);
        let ramps: Vec<_> = masks.iter().map(|m| (m.ramp, m.within)).collect();
        assert_eq!(ramps, [([0.5, 0.5], None), ([0.2, 0.9], Some(0))]);
        // Its own opacity counts, its container's doesn't.
        assert_eq!(masks[1].quads.len(), 1);
        assert_eq!(masks[1].quads[0].color[3], 0.6);
    }

    fn tile(mip: u8, across: u8, down: u8) -> Tile {
        Tile { mip, across, down }
    }

    #[test]
    fn the_tiles_near_a_place_are_found_and_a_coarser_one_stands_in() {
        // The four about the world's middle.
        let found = Tile::within(1, [10.0, -5.0], 100.0);
        assert_eq!(found[0], tile(1, 8, 7), "the one it is in comes first");
        assert_eq!(found.len(), 4);
        assert_eq!(Tile::within(1, [500.0, -500.0], 100.0), [tile(1, 8, 7)]);
        // Nothing past the city's edge, and all of the coarsest for a wide enough view.
        assert_eq!(Tile::within(0, [20_000.0, 0.0], 100.0), []);
        assert_eq!(Tile::within(0, [f32::NAN, 0.0], 100.0), []);
        assert_eq!(Tile::within(3, [0.0; 2], 20_000.0).len(), 16);
        // 1, 2, 4 and 8 metres a texel.
        assert_eq!(
            [0.5, 1.9, 2.0, 7.9, 100.0].map(Tile::mip),
            [0, 0, 1, 2, Tile::LAST]
        );

        let ready = HashSet::from([tile(3, 2, 1), tile(1, 8, 7)]);
        let own = tile(1, 8, 7).shown(&ready);
        assert_eq!(own, Some((tile(1, 8, 7), [0.0, 0.0, 1.0, 1.0])));
        let coarser = tile(1, 9, 7).shown(&ready);
        assert_eq!(coarser, Some((tile(3, 2, 1), [0.25, 0.75, 0.5, 1.0])));
        assert_eq!(tile(1, 0, 0).shown(&ready), None);
    }

    #[test]
    fn a_lines_segments_meet_along_the_middle_of_a_bend() {
        let close = |a: [f32; 2], b: [f32; 2]| {
            assert!((a[0] - b[0]).hypot(a[1] - b[1]) < 1e-4, "{a:?} {b:?}");
        };
        // Right, then 36.9 degrees down; a point said twice is one.
        let gentle = ribbon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 0.0], [18.0, 6.0]], 2.0);
        assert_eq!(gentle.len(), 2);
        close(gentle[0][0], [0.0, -1.0]);
        close(gentle[0][3], [0.0, 1.0]);
        close(gentle[0][1], gentle[1][0]);
        close(gentle[0][2], gentle[1][3]);
        close(gentle[0][1], [10.0 + 1.0 / 3.0, -1.0]);
        // A right angle is too sharp.
        let sharp = ribbon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]], 2.0);
        close(sharp[0][1], [10.0, -1.0]);
        close(sharp[1][0], [11.0, 0.0]);

        // Each corner of the square goes where it is asked, in a place seen in depth too.
        let place = Place {
            z: [0.0; 3],
            ..Place::seen(2.0, [50.0, 40.0], [20.0, 20.0], 30.0)
        };
        let over = place.over(gentle[0]).unwrap();
        let square = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        for (corner, of) in gentle[0].into_iter().zip(square) {
            close(over.pixel(of), place.pixel(corner));
        }
        assert_eq!(place.over([[0.0; 2]; 4]), None);
    }

    /// A map 100 wide showing 200 m round (1000, 2000), driven east.
    fn minimap() -> Assets {
        let mark = Mark {
            at: [1050.0, 2000.0],
            corners: [[-0.05, -0.05], [0.05, -0.05], [0.05, 0.05], [-0.05, 0.05]],
            color: [1.0; 4],
            kept: false,
        };
        Assets {
            textures: HashMap::from([([7; 16], [256.0; 2])]),
            minimap: Some(Minimap {
                middle: [1000.0, 2000.0],
                turn: std::f32::consts::FRAC_PI_2,
                radius: 100.0,
                mip: 3,
                ready: HashSet::from([tile(3, 2, 2)]),
                route: vec![[1000.0, 2000.0], [1100.0, 2000.0]],
                marks: vec![
                    mark,
                    Mark {
                        at: [1000.0, 2500.0],
                        ..mark
                    },
                    Mark {
                        at: [1000.0, 2500.0],
                        kept: true,
                        ..mark
                    },
                ],
            }),
            ..Assets::default()
        }
    }

    #[test]
    fn a_map_shows_through_its_masks_red_with_the_way_ahead_up() {
        let map = Kind::TiledTexture {
            parameter: [2.0, 0.1, 0.0, 0.0],
        };
        let route = element(50.0, 50.0, Kind::MapRoute { texture: None });
        let mut target = widget(element(50.0, 50.0, map), vec![]);
        target.elements.insert(
            1,
            Element {
                instance: 1,
                ..route
            },
        );
        target.layers[0].1.elements = vec![0, 1];
        (target.width, target.height) = (50.0, 50.0);
        let mask = AssetRef {
            partition: [7; 16],
            name: String::new(),
        };
        let mut shown = element(100.0, 100.0, Kind::ShaderTextures { mask: Some(mask) });
        shown.alpha = 0.8;
        let mut w = widget(shown, vec![]);
        w.inner.insert(14, target);
        w.properties.push(Connection {
            source: Some(14),
            source_id: 0,
            target: Some(0),
            target_id: name_hash("Texture1") as i32,
        });
        let assets = minimap();
        let drawn = layout(&[(&w, None)], &assets, &mut Fonts::default(), SCREEN);
        assert_eq!(drawn.masks.len(), 1);
        assert!(drawn.masks[0].quads[0].red);
        let [map, white, route] = &drawn.quads[..] else {
            panic!("{:?}", drawn.quads);
        };
        assert!(drawn.quads.iter().all(|q| q.mask == Some(0)));
        assert_eq!(map.texture, Some(tile(3, 2, 2).key()));
        assert_eq!(map.color, [2.0, 2.0, 2.0, 0.8]);
        assert_eq!((white.blend, white.texture), (BlendMode::Add, None));
        assert!((white.color[3] - 0.08).abs() < 1e-6);
        // From the middle to the top, 8 of the target's units wide.
        let close = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-2;
        assert!(close(route.place.pixel([0.0, 0.5]), [50.0, 50.0]));
        assert!(close(route.place.pixel([1.0, 0.5]), [50.0, 0.0]));
        assert!(close(route.place.pixel([0.0, 0.0]), [42.0, 50.0]));

        // Without a map there is nothing to show.
        let none = layout(
            &[(&w, None)],
            &Assets::default(),
            &mut Fonts::default(),
            SCREEN,
        );
        assert_eq!(none.quads, []);
    }

    #[test]
    fn a_maps_marks_are_where_they_are_or_at_its_edge() {
        let mut pois = element(100.0, 100.0, Kind::Unknown);
        pois.type_name = POIS.into();
        let w = widget(pois, vec![]);
        let drawn = layout(&[(&w, None)], &minimap(), &mut Fonts::default(), SCREEN);
        let found = rects(&drawn.quads);
        // 50 m ahead, then 500 m to the right (south) but kept.
        let wanted = [[45.0, 20.0, 55.0, 30.0], [95.0, 45.0, 105.0, 55.0]];
        assert_eq!(found.len(), wanted.len());
        for (found, wanted) in found.iter().flatten().zip(wanted.iter().flatten()) {
            assert!((found - wanted).abs() < 1e-3, "{found} {wanted}");
        }
    }

    #[test]
    fn a_meter_shows_as_much_of_its_circle_as_its_value() {
        let id = [7; 16];
        let mut assets = Assets::default();
        assets.textures.insert(id, [64.0, 64.0]);
        let sector = |value, grows| {
            let kind = Kind::Meter {
                texture: Some(AssetRef {
                    partition: id,
                    name: String::new(),
                }),
                center: [0.5; 2],
                start: 1.0,
                sweep: 4.0,
                value,
                grows,
                fuzzy_edge: false,
                runtime: None,
            };
            let w = widget(element(64.0, 64.0, kind), vec![]);
            let quads = layout(&[(&w, None)], &assets, &mut Fonts::default(), SCREEN).quads;
            quads.first().map(|q| q.sector.map(|s| (s.from, s.sweep)))
        };
        assert_eq!(sector(0.0, MeterType::GrowClockwise), None);
        assert_eq!(
            sector(0.5, MeterType::GrowClockwise),
            Some(Some((1.0, 2.0)))
        );
        assert_eq!(
            sector(9.0, MeterType::GrowClockwise),
            Some(Some((1.0, 4.0)))
        );
        let other_way = sector(0.5, MeterType::GrowCounterClockwise);
        assert_eq!(other_way, Some(Some((-1.0, 2.0))));
        let both = sector(0.5, MeterType::GrowBothDirections);
        assert_eq!(both, Some(Some((-1.0, 4.0))));
    }

    #[test]
    fn a_letterbox_covers_the_frame_from_its_edges() {
        let kind = |portion, area| Kind::Letterbox { portion, area };
        let mut e = element(0.0, 0.0, kind(1.0, LetterboxArea::AllSides));
        e.horizontal = fixed(0.5, 0.0, 0.5);
        let drawn = quads(&widget(e, vec![]), [2560.0, 1080.0]);
        let covers = [[0.0, 0.0, 2560.0, 540.0], [0.0, 540.0, 2560.0, 1080.0]];
        assert_eq!(rects(&drawn), covers);
        let half = letterbox([100.0, 100.0], 0.5, LetterboxArea::LeftAndRight);
        assert_eq!(half, [[0.0, 0.0, 25.0, 100.0], [75.0, 0.0, 25.0, 100.0]]);
    }

    #[test]
    fn a_white_texture_draws_as_a_solid() {
        let id = [7; 16];
        let mut assets = Assets::default();
        assets.textures.insert(id, [4.0, 4.0]);
        let kind = Kind::Texture {
            texture: Some(AssetRef {
                partition: id,
                name: String::new(),
            }),
            uv: [0.0, 0.0, 1.0, 1.0],
            resize: ResizeMode::Stretch,
            align: (ContentX::Left, ContentY::Top),
            address: [Address::Clamp; 2],
            flip: [false; 2],
            clip: false,
        };
        let w = widget(element(8.0, 8.0, kind), vec![]);
        assert_eq!(
            layout(&[(&w, None)], &assets, &mut Fonts::default(), SCREEN).quads[0].texture,
            Some(id)
        );
        assets.white.insert(id);
        assert_eq!(
            layout(&[(&w, None)], &assets, &mut Fonts::default(), SCREEN).quads[0].texture,
            None
        );
    }

    #[test]
    fn an_inverse_undoes_a_turn_and_a_flat_one_has_none() {
        let place = Place {
            x: [0.0, 4.0, 0.0],
            y: [-2.0, 1.0, 0.25],
            z: [0.0; 3],
            origin: [5.0, 6.0, 1.0],
        };
        let [x, y] = place.pixel([0.25, 0.75]);
        let [a, b, c] = (place.inverse().unwrap()).map(|r| r[0] * x + r[1] * y + r[2]);
        assert!((a / c - 0.25).abs() < 1e-6 && (b / c - 0.75).abs() < 1e-6);
        assert_eq!(place.on([0.0, 0.0, 0.0, 3.0]).inverse(), None);
    }

    #[test]
    fn a_view_shows_what_leans_back_smaller_at_its_top() {
        // 200 by 200 in the middle of a 512 screen, leant back by a turn of 0.5 about x.
        let mut e = solid(200.0, 200.0);
        (e.horizontal, e.vertical) = (fixed(0.5, 0.0, 0.5), fixed(0.5, 0.0, 0.5));
        let (sin, cos) = (-0.5f32).sin_cos();
        e.transform.up = [0.0, cos, sin];
        e.transform.forward = [0.0, -sin, cos];
        let mut w = widget(e, vec![]);
        (w.width, w.height) = (512.0, 512.0);
        let view = View {
            corner: [1408.0, 568.0],
            field_of_view: 45.0,
        };
        let see = |w: &Widget, frame| {
            let assets = Assets::default();
            layout(&[(w, Some(view))], &assets, &mut Fonts::default(), frame).quads
        };
        let quads = see(&w, [3840.0, 2160.0]);
        let corners = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]];
        let seen = corners.map(|c| quads[0].place.pixel(c).map(|v| v / 2.0));
        let distance = 256.0 / 22.5f32.to_radians().tan();
        let at = |x: f32, y: f32| {
            let near = distance / (distance + y * sin);
            [1664.0 + x * near, 824.0 + y * cos * near]
        };
        let wanted = [[-1.0, -1.0], [1.0, -1.0], [-1.0, 1.0], [1.0, 1.0]];
        for (seen, [x, y]) in seen.into_iter().zip(wanted) {
            let wanted = at(x * 100.0, y * 100.0);
            let off = (seen[0] - wanted[0]).hypot(seen[1] - wanted[1]);
            assert!(off < 0.01, "{seen:?} {wanted:?}");
        }
        assert!(seen[1][0] - seen[0][0] < 190.0 && seen[3][0] - seen[2][0] > 210.0);
        // One that reaches behind the viewer doesn't draw.
        w.elements.get_mut(&0).unwrap().transform.trans = [0.0, 0.0, -600.0];
        assert_eq!(see(&w, SCREEN), []);
    }
}
