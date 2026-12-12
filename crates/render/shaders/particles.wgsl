// Particles over the graded frame: one instanced draw of quads, each facing the camera
// (smoke, spray) or drawn along its `stretch` (a spark's path, a raindrop's fall),
// tested against the scene's depth, not writing it. Colours are premultiplied: an
// opacity of 0 adds the colour to what is behind (a spark's glow).

struct Push {
    view_proj: mat4x4<f32>,
    // The camera's place, its right and its up.
    eye: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
}

var<immediate> p: Push;

struct In {
    // Its centre (a streak's start) and half its size across, metres.
    @location(0) at: vec4<f32>,
    // A streak's way from its start; none, a quad facing the camera.
    @location(1) stretch: vec4<f32>,
    // Linear colour times opacity, and opacity.
    @location(2) colour: vec4<f32>,
}

struct Out {
    @builtin(position) pos: vec4<f32>,
    // Across the quad, -1 to 1; z 1 for a streak (soft across it alone).
    @location(0) uv: vec3<f32>,
    @location(1) colour: vec4<f32>,
}

@vertex
fn vs_particle(@builtin(vertex_index) i: u32, v: In) -> Out {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(-1.0, 1.0),
        vec2<f32>(-1.0, 1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
    );
    let c = corners[i];
    let size = v.at.w;
    var world: vec3<f32>;
    var streak = 0.0;
    let way = v.stretch.xyz;
    if dot(way, way) > 1e-8 {
        let to_eye = p.eye.xyz - v.at.xyz;
        var side = cross(way, to_eye);
        let l = length(side);
        if l > 1e-6 {
            side = side / l;
        } else {
            side = p.right.xyz;
        }
        world = v.at.xyz + way * (c.x * 0.5 + 0.5) + side * c.y * size;
        streak = 1.0;
    } else {
        // Brought a little towards the camera, so a large soft quad cuts into the
        // ground less.
        let to_eye = normalize(p.eye.xyz - v.at.xyz);
        world = v.at.xyz + (p.right.xyz * c.x + p.up.xyz * c.y) * size + to_eye * size * 0.5;
    }
    var out: Out;
    out.pos = p.view_proj * vec4<f32>(world, 1.0);
    out.uv = vec3<f32>(c, streak);
    out.colour = v.colour;
    return out;
}

@fragment
fn fs_particle(in: Out) -> @location(0) vec4<f32> {
    var r2 = dot(in.uv.xy, in.uv.xy);
    if in.uv.z > 0.5 {
        r2 = in.uv.y * in.uv.y;
    }
    let f = max(1.0 - r2, 0.0);
    return in.colour * (f * f);
}
