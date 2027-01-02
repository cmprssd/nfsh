// Heat's screens: one quad per draw, from push constants, its texture or glyph tinted, cut to a
// circular meter's sector and shown through its masks. The colour goes out multiplied by
// its opacity, or as `FADE_…` says.

struct Push {
    // Where the quad's right and down edges go, in pixels times how far (`far`).
    edges: vec4<f32>,
    // Its left top corner, as `edges`, then the frame's width and height.
    corner: vec4<f32>,
    // The texture at its left top and right bottom; for a glyph, in its texels.
    uv: vec4<f32>,
    // Linear colour and opacity.
    colour: vec4<f32>,
    // A meter's centre as a share of the quad, where it starts and how far it goes
    // clockwise, in radians.
    sector: vec4<f32>,
    // `FADE_…`, `METER_…`, then the innermost mask or `NONE`.
    how: vec4<u32>,
    // A glyph's first texel in `glyphs`, its width, 0 for none, and its height.
    glyph: vec4<u32>,
    // How much farther its right and down edges go, and how far its corner is: 1 is a pixel a pixel.
    far: vec4<f32>,
}

// To white, which changes nothing where the blend multiplies or takes the darker.
const FADE_WHITE: u32 = 1u;
// Hard light in two draws: what is under it multiplied, then this added.
const FADE_HARD_MULTIPLY: u32 = 2u;
const FADE_HARD_ADD: u32 = 3u;

const METER_NONE: u32 = 0u;
const METER_FUZZY: u32 = 2u;

const NONE: u32 = 0xffffffffu;
const TURN: f32 = 6.283185307179586;

// A mask's own quads are `shapes[first]` on.
struct Mask {
    // The opacity that hides and the one that shows.
    ramp: vec2<f32>,
    first: u32,
    count: u32,
    // The mask round it, an earlier one, or `NONE`.
    within: u32,
    invert: u32,
    pad: vec2<u32>,
}

struct Shape {
    // A pixel's place across the quad is `across.xy` · it + `across.z`, 0 to 1 on it, over
    // `opacity.yz` · it + `opacity.w`.
    across: vec4<f32>,
    // Down it, as `across`; w is 1 where its opacity is the mask texture's, 2 where
    // it is that one's red.
    down: vec4<f32>,
    uv: vec4<f32>,
    // x is its opacity.
    opacity: vec4<f32>,
}

var<immediate> p: Push;

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(1) @binding(0) var smp: sampler;
@group(2) @binding(0) var mask_picture: texture_2d<f32>;
@group(3) @binding(0) var<storage, read> masks: array<Mask>;
@group(3) @binding(1) var<storage, read> shapes: array<Shape>;
@group(3) @binding(2) var mask_smp: sampler;
// Red, green, blue and opacity, 8 bits each, linear.
@group(3) @binding(3) var<storage, read> glyphs: array<u32>;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    // 0 to 1 across and down the quad.
    @location(1) at: vec2<f32>,
}

@vertex
fn vs_rime(@builtin(vertex_index) i: u32) -> Out {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    let c = corners[i];
    let px = p.corner.xy + p.edges.xy * c.x + p.edges.zw * c.y;
    let w = p.far.z + dot(p.far.xy, c);
    var out: Out;
    out.pos = vec4<f32>(px / p.corner.zw * 2.0 - w, 0.0, w);
    out.uv = mix(p.uv.xy, p.uv.zw, c);
    out.at = c;
    return out;
}

// How much of a meter shows at `at`. Its angles are the quad's own, whatever its shape.
fn meter(at: vec2<f32>) -> f32 {
    if p.how.y == METER_NONE || p.sector.w >= TURN {
        return 1.0;
    }
    let d = at - p.sector.xy;
    let turned = atan2(d.y, d.x) - p.sector.z;
    let angle = turned - TURN * floor(turned / TURN);
    let sweep = p.sector.w;
    if p.how.y != METER_FUZZY {
        return select(0.0, 1.0, angle < sweep);
    }
    let inside = select(-min(angle - sweep, TURN - angle), min(angle, sweep - angle), angle < sweep);
    let size = vec2<f32>(length(p.edges.xy), length(p.edges.zw));
    let pixel = length(vec2<f32>(d.y, d.x) / size) / max(dot(d, d), 1e-6);
    return clamp(inside / max(pixel, 1e-6) + 0.5, 0.0, 1.0);
}

fn opacity(s: Shape, px: vec2<f32>) -> f32 {
    let near = dot(s.opacity.yz, px) + s.opacity.w;
    let at = vec2<f32>(dot(s.across.xy, px) + s.across.z, dot(s.down.xy, px) + s.down.z) / near;
    if near <= 0.0 || any(at < vec2<f32>(0.0)) || any(at >= vec2<f32>(1.0)) {
        return 0.0;
    }
    if s.down.w == 0.0 {
        return s.opacity.x;
    }
    let scale = s.uv.zw - s.uv.xy;
    let dx = (vec2<f32>(s.across.x, s.down.x) - at * s.opacity.y) / near * scale;
    let dy = (vec2<f32>(s.across.y, s.down.y) - at * s.opacity.z) / near * scale;
    let c = textureSampleGrad(mask_picture, mask_smp, s.uv.xy + at * scale, dx, dy);
    return select(c.a, c.r, s.down.w == 2.0) * s.opacity.x;
}

// How much shows at `px` through every mask round the quad.
fn masked(px: vec2<f32>) -> f32 {
    var shown = 1.0;
    var index = p.how.z;
    while index != NONE && shown > 0.0 {
        let m = masks[index];
        var covered = 0.0;
        for (var i = m.first; i < m.first + m.count; i++) {
            let a = opacity(shapes[i], px);
            covered = covered + a - covered * a;
        }
        let range = m.ramp.y - m.ramp.x;
        var shows = select(0.0, 1.0, covered >= m.ramp.x);
        if range != 0.0 {
            shows = clamp((covered - m.ramp.x) / range, 0.0, 1.0);
        }
        shown *= select(shows, 1.0 - shows, m.invert != 0u);
        // A mask's own is always an earlier one, so this ends.
        index = select(NONE, m.within, m.within < index);
    }
    return shown;
}

// A glyph's texel, its colour multiplied by its opacity; clear past its edges.
fn texel(at: vec2<i32>) -> vec4<f32> {
    let size = vec2<i32>(p.glyph.yz);
    if any(at < vec2<i32>(0)) || any(at >= size) {
        return vec4<f32>(0.0);
    }
    let c = unpack4x8unorm(glyphs[p.glyph.x + u32(at.y * size.x + at.x)]);
    return vec4<f32>(c.rgb * c.a, c.a);
}

// The glyph at `at` in its texels, evenly between the four round it.
fn glyph(at: vec2<f32>) -> vec4<f32> {
    let corner = floor(at - 0.5);
    let f = at - 0.5 - corner;
    let i = vec2<i32>(corner);
    let top = mix(texel(i), texel(i + vec2<i32>(1, 0)), f.x);
    let bottom = mix(texel(i + vec2<i32>(0, 1)), texel(i + vec2<i32>(1, 1)), f.x);
    let c = mix(top, bottom, f.y);
    return vec4<f32>(c.rgb / max(c.a, 1e-6), c.a);
}

@fragment
fn fs_rime(in: Out) -> @location(0) vec4<f32> {
    var c = textureSample(picture, smp, in.uv);
    if p.glyph.y != 0u {
        c = glyph(in.uv);
    }
    c *= p.colour;
    let shown = meter(in.at) * masked(in.pos.xy);
    if shown <= 0.0 {
        discard;
    }
    let a = c.a * shown;
    switch p.how.x {
        case FADE_WHITE: {
            return vec4<f32>(c.rgb * a + 1.0 - a, a);
        }
        case FADE_HARD_MULTIPLY: {
            return vec4<f32>(min(2.0 * c.rgb, max(2.0 - 2.0 * c.rgb, vec3<f32>(0.0))) * a + 1.0 - a, a);
        }
        case FADE_HARD_ADD: {
            return vec4<f32>(max(2.0 * c.rgb - 1.0, vec3<f32>(0.0)) * a, a);
        }
        default: {
            return vec4<f32>(c.rgb * a, a);
        }
    }
}
