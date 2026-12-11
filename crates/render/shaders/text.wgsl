// Text over the frame: one glyph per draw, a quad from push constants (in pixels)
// sampling the glyph atlas's coverage, tinted. Shapes the same way: a solid line, its
// ends `rect`, `screen.z` half its width, or a solid box.

struct Push {
    // The quad's corners, left top and right bottom, in pixels.
    rect: vec4<f32>,
    // Its corners in the atlas.
    uv: vec4<f32>,
    // Linear colour and opacity.
    colour: vec4<f32>,
    // The frame's width and height in pixels; a line's half width (0: a box or a
    // glyph); 1 where it is solid, not the atlas's coverage.
    screen: vec4<f32>,
}

var<immediate> p: Push;

@group(0) @binding(0) var atlas: texture_2d<f32>;
@group(0) @binding(1) var smp: sampler;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_text(@builtin(vertex_index) i: u32) -> Out {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    let c = corners[i];
    var px = mix(p.rect.xy, p.rect.zw, c);
    let half = p.screen.z;
    if half > 0.0 {
        // From one end to the other and half the width past each, as wide across.
        let span = p.rect.zw - p.rect.xy;
        let long = length(span);
        var along = vec2<f32>(1.0, 0.0);
        if long > 0.0 {
            along = span / long;
        }
        let across = vec2<f32>(-along.y, along.x);
        px = p.rect.xy + along * (c.x * (long + 2.0 * half) - half) + across * (c.y * 2.0 - 1.0) * half;
    }
    var out: Out;
    out.pos = vec4<f32>(px / p.screen.xy * 2.0 - 1.0, 0.0, 1.0);
    out.uv = mix(p.uv.xy, p.uv.zw, c);
    return out;
}

@fragment
fn fs_text(in: Out) -> @location(0) vec4<f32> {
    var coverage = textureSample(atlas, smp, in.uv).r;
    if p.screen.w > 0.5 {
        coverage = 1.0;
    }
    return vec4<f32>(p.colour.rgb, p.colour.a * coverage);
}
