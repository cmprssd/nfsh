//! Heat's screens laid out (FORMATS "Rime widgets"): a [`Widget`]'s elements placed by
//! their anchors, offsets, stacks and transforms, as the list of [`Quad`]s that draws them,
//! back to front, and of the [`Mask`]s they show through.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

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

/// What the elements name in other partitions, by partition.
#[derive(Debug, Default)]
pub struct Assets {
    pub widgets: HashMap<[u8; 16], Widget>,
    /// Each texture's width and height.
    pub textures: HashMap<[u8; 16], [f32; 2]>,
    /// Those white and opaque all over, which draw as solids.
    pub white: HashSet<[u8; 16]>,
}

/// A 2D transform: a point `p` goes to `x * p.x + y * p.y + origin`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Affine {
    pub x: [f32; 2],
    pub y: [f32; 2],
    pub origin: [f32; 2],
}

impl Affine {
    fn scale_and_move(scale: f32, origin: [f32; 2]) -> Self {
        Self {
            x: [scale, 0.0],
            y: [0.0, scale],
            origin,
        }
    }

    fn turn(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        [self.x[0] * x + self.y[0] * y, self.x[1] * x + self.y[1] * y]
    }

    fn point(&self, p: [f32; 2]) -> [f32; 2] {
        let [x, y] = self.turn(p);
        [x + self.origin[0], y + self.origin[1]]
    }

    /// `inner`, then this.
    fn then(&self, inner: &Self) -> Self {
        Self {
            x: self.turn(inner.x),
            y: self.turn(inner.y),
            origin: self.point(inner.origin),
        }
    }

    /// What undoes this, unless it flattens everything.
    pub fn inverse(&self) -> Option<Self> {
        let [[a, b], [c, d]] = [self.x, self.y];
        let area = a * d - b * c;
        if area == 0.0 || !area.is_finite() {
            return None;
        }
        let back = Self {
            x: [d / area, -b / area],
            y: [-c / area, a / area],
            origin: [0.0; 2],
        };
        let [x, y] = back.turn(self.origin);
        Some(Self {
            origin: [-x, -y],
            ..back
        })
    }

    /// The unit square put on `rect` (left, top, width, height), then this.
    fn on(&self, [left, top, width, height]: [f32; 4]) -> Self {
        self.then(&Self {
            x: [width, 0.0],
            y: [0.0, height],
            origin: [left, top],
        })
    }
}

/// A textured or solid parallelogram, or a glyph's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quad {
    /// Where the unit square goes, in pixels from the frame's left top.
    pub place: Affine,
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

/// The quads of `widget`, centred on a screen that is scaled up to the `frame`'s size in
/// pixels with its proportions kept, its texts in `fonts`. Called once a frame.
pub fn layout(widget: &Widget, assets: &Assets, fonts: &mut Fonts, frame: [f32; 2]) -> Drawing {
    let scale = (frame[0] / SCREEN[0]).min(frame[1] / SCREEN[1]);
    let size = [widget.width, widget.height];
    let origin = [0, 1].map(|i| (frame[i] - size[i] * scale) / 2.0);
    let mut out = Layout {
        assets,
        fonts,
        frame,
        scale,
        out: Drawing::default(),
        mask: None,
    };
    let place = Affine::scale_and_move(scale, origin);
    out.widget(widget, place, size, 1.0, 0);
    let mut out = out.out;
    out.texels = fonts.end_frame();
    out.quads.retain(drawable);
    for mask in &mut out.masks {
        mask.quads.retain(drawable);
    }
    out
}

fn drawable(q: &Quad) -> bool {
    let p = &q.place;
    let numbers = [p.x, p.y, p.origin].concat();
    numbers.iter().chain(&q.uv).all(|v| v.is_finite()) && q.color[3] > 0.0
}

struct Layout<'a> {
    assets: &'a Assets,
    fonts: &'a mut Fonts,
    frame: [f32; 2],
    /// The frame's pixels to one of the screen's.
    scale: f32,
    out: Drawing,
    /// The innermost mask round what is being laid out.
    mask: Option<usize>,
}

impl Layout<'_> {
    fn widget(&mut self, w: &Widget, place: Affine, size: [f32; 2], alpha: f32, depth: usize) {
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
        place: Affine,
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
        place: Affine,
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
        };
        match &e.kind {
            Kind::Stack { .. } => self.stack(w, e, place, size, alpha, depth),
            Kind::Widget {
                blueprint: Some(blueprint),
                on_event: false,
                ..
            } => {
                if let Some(inner) = self.assets.widgets.get(&blueprint.partition) {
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
                let whole = Affine::scale_and_move(1.0, [0.0; 2]);
                let bars = letterbox(self.frame, *portion, *area)
                    .into_iter()
                    .map(|r| Quad {
                        place: whole.on(r),
                        ..quad
                    });
                self.out.quads.extend(bars);
            }
            _ => self.children(w, &e.children, place, size, alpha, depth),
        }
    }

    /// `text` in a field of `size`, `element` the field's own quad.
    fn text(&mut self, text: &Text, size: [f32; 2], element: &Quad) {
        let place = element.place;
        let longest = [place.x, place.y].map(|[x, y]| x.hypot(y));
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
        place: Affine,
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
            Kind::Widget {
                blueprint: Some(blueprint),
                own_size,
                ..
            } if own_size[i] || fit => {
                let inner = self.assets.widgets.get(&blueprint.partition);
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
fn turned(t: &Transform, pivot: [f32; 3], spans: [(f32, f32); 2]) -> Affine {
    let pivot = [0, 1].map(|i| pivot[i] * spans[i].1);
    let turn = Affine {
        x: [t.right[0], t.right[1]],
        y: [t.up[0], t.up[1]],
        origin: [0.0; 2],
    };
    let back = turn.turn(pivot);
    let origin = [0, 1].map(|i| spans[i].0 + pivot[i] + t.trans[i] - back[i]);
    Affine { origin, ..turn }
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
    use frostbite::rime::{AssetRef, Color, Colors, FillStyle, Layer, Overflow, SizeDistribution};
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
        }
    }

    /// Each quad's left, top, right and bottom.
    fn rects(quads: &[Quad]) -> Vec<[f32; 4]> {
        let rect = |q: &Quad| {
            let ([l, t], [r, b]) = (q.place.point([0.0; 2]), q.place.point([1.0; 2]));
            [l, t, r, b]
        };
        quads.iter().map(rect).collect()
    }

    fn quads(w: &Widget, frame: [f32; 2]) -> Vec<Quad> {
        layout(w, &Assets::default(), &mut Fonts::default(), frame).quads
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
            &w,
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
        let id = [7; 16];
        let mut back = solid(256.0, 256.0);
        back.horizontal = stretched(0.0, 0.0);
        back.vertical = stretched(0.0, 0.0);
        let mut inner = widget(back, vec![]);
        (inner.width, inner.height) = (86.0, 60.0);
        let blueprint = Some(AssetRef {
            partition: id,
            name: String::new(),
        });
        let reference = |own_size| Kind::Widget {
            blueprint: blueprint.clone(),
            flow: Flow::Default,
            own_size,
            on_event: false,
        };
        let mut assets = Assets::default();
        // One that holds itself ends.
        let around = widget(element(10.0, 10.0, reference([false; 2])), vec![]);
        assets.widgets.insert(id, around.clone());
        assert_eq!(
            layout(&around, &assets, &mut Fonts::default(), SCREEN).quads,
            []
        );
        assets.widgets.insert(id, inner);
        let w = widget(element(256.0, 200.0, reference([true, false])), vec![]);
        let quads = layout(&w, &assets, &mut Fonts::default(), SCREEN).quads;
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
        let Drawing { quads, masks, .. } =
            layout(&w, &Assets::default(), &mut Fonts::default(), SCREEN);
        // What masks isn't drawn.
        let widths: Vec<_> = quads.iter().map(|q| (q.place.x[0], q.mask)).collect();
        assert_eq!(widths, [(20.0, Some(1)), (40.0, Some(0))]);
        let ramps: Vec<_> = masks.iter().map(|m| (m.ramp, m.within)).collect();
        assert_eq!(ramps, [([0.5, 0.5], None), ([0.2, 0.9], Some(0))]);
        // Its own opacity counts, its container's doesn't.
        assert_eq!(masks[1].quads.len(), 1);
        assert_eq!(masks[1].quads[0].color[3], 0.6);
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
            let quads = layout(&w, &assets, &mut Fonts::default(), SCREEN).quads;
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
            layout(&w, &assets, &mut Fonts::default(), SCREEN).quads[0].texture,
            Some(id)
        );
        assets.white.insert(id);
        assert_eq!(
            layout(&w, &assets, &mut Fonts::default(), SCREEN).quads[0].texture,
            None
        );
    }

    #[test]
    fn an_inverse_undoes_a_turn_and_a_flat_one_has_none() {
        let place = Affine {
            x: [0.0, 4.0],
            y: [-2.0, 1.0],
            origin: [5.0, 6.0],
        };
        let back = place.inverse().unwrap();
        assert_eq!(back.point(place.point([0.25, 0.75])), [0.25, 0.75]);
        assert_eq!(place.on([0.0, 0.0, 0.0, 3.0]).inverse(), None);
    }
}
