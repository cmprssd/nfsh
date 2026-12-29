// Heat's screens: one quad per draw, from push constants, its texture tinted. The colour
// goes out multiplied by its opacity, or, where the blend multiplies by it or takes the
// darker, faded to white: what changes nothing under it.

struct Push {
    // Where the quad's right and down edges go, in pixels.
    edges: vec4<f32>,
    // Its left top corner in pixels, then the frame's width and height.
    corner: vec4<f32>,
    // The texture at its left top and right bottom.
    uv: vec4<f32>,
    // Linear colour and opacity.
    colour: vec4<f32>,
    // 1 where it fades to white.
    white: vec4<f32>,
}

var<immediate> p: Push;

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(1) @binding(0) var smp: sampler;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_rime(@builtin(vertex_index) i: u32) -> Out {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    let c = corners[i];
    let px = p.corner.xy + p.edges.xy * c.x + p.edges.zw * c.y;
    var out: Out;
    out.pos = vec4<f32>(px / p.corner.zw * 2.0 - 1.0, 0.0, 1.0);
    out.uv = mix(p.uv.xy, p.uv.zw, c);
    return out;
}

@fragment
fn fs_rime(in: Out) -> @location(0) vec4<f32> {
    let c = textureSample(picture, smp, in.uv) * p.colour;
    return vec4<f32>(c.rgb * c.a + p.white.x * (1.0 - c.a), c.a);
}
