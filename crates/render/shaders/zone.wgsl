// A zone's meshes: each placement's transform from the instance, the colour from the
// section's texture as its look says, the normal from the mesh's own bent by its
// normal map (or, where it has none, from the triangle itself, by its screen-space
// derivatives), lit by the time of day's sun and sky, exposed; then, once a pixel
// after the scene (fs_post), fogged, tonemapped and graded.
// Decals (and the helicopter's rotor blurs) are blended over what is drawn under them, then cars' windows over all of it. The ground is its tiles' colour
// with its layers' diffuse maps over it as detail, its normal (from its heights) bent
// by their normal maps. Asphalt blends two layers by its road's mask, lays detail
// colours over them and gives way to the ground at its edges.

struct Push {
    view_proj: mat4x4<f32>,
    // w: the two times whose grading LUTs are blended, first + 4 × second, plus half
    // the water on the world (water_cycle) as its fraction.
    eye: vec4<f32>,
    // Towards the sun; w: the second time's share of the grading.
    sun: vec4<f32>,
    // The sun's light on a white surface facing it, exposed; w: the ground's.
    sun_light: vec4<f32>,
    // The sky's light from straight above, exposed; w: what a lamp's lux is
    // multiplied by (0: the lamps are off).
    sky: vec4<f32>,
}

var<immediate> push: Push;

// The two times whose grading LUTs are blended, first + 4 × second.
fn times() -> f32 {
    return floor(push.eye.w);
}

// The water on the world, Heat's WaterCycle x (zone.rs, Light::wet): 0 dry, 1 in rain,
// 1.2 after it.
fn water_cycle() -> f32 {
    return fract(push.eye.w) * 2.0;
}

const PI: f32 = 3.14159265;

// How a draw's colour comes from its texture (zone.rs, Look).
struct Look {
    // Multiplies the colour; w = 1: the texture's red as grey; w = 2: this alone.
    tint: vec4<f32>,
    // A decal's opacity: the texture's blue and alpha weighted by select.xy,
    // times opacity.x.
    select: vec4<f32>,
    opacity: vec4<f32>,
    // What a decal's texture's red is multiplied by: this when w = 1, else the vertex
    // colour. Asphalt's dirt's tint (scene.rs, Dirt).
    colour: vec4<f32>,
    // The ground's: each detail layer's scale (0: none), then the inverse of its
    // average colour, with 1 in w where it has a normal map; its far detail's scale
    // (0: none), layer in far_maps, and how much of it the normal and the colour
    // take, then which of its channels the colour takes (1 in that one).
    scale: array<vec4<f32>, 2>,
    inverse_mean: array<vec4<f32>, 8>,
    far: array<vec4<f32>, 8>,
    far_channel: array<vec4<f32>, 8>,
    // Asphalt's (scene.rs, Asphalt): its clean layer's tint is `tint`, its damaged
    // one's this; both layers' tiling (clean in xy); the layers' blend (xy) and the
    // wheel paths' (zw), each an offset and a contrast; the wheel paths' tint, with
    // the bias both blends add in w; the detail colours.
    tint_bg: vec4<f32>,
    tiling: vec4<f32>,
    blend: vec4<f32>,
    tyre_tint: vec4<f32>,
    detail: array<vec4<f32>, 5>,
    // Asphalt's edge (scene.rs, Edge): the shoulder's tiling, with 1 in z where the
    // road gives way to the ground, or its dirt's (scene.rs, Dirt), with 2 in z; the
    // dirt's offset, contrast and paint boost; the ground map's corner (x, z) and one
    // over its size.
    edge: vec4<f32>,
    dirt: vec4<f32>,
    ground_map: vec4<f32>,
    // A cut-out draw's: the alpha under which a pixel is not drawn, and 1 in y for
    // far vegetation's normals (scene.rs, Shading::Vista) or a car paint's flakes.
    cut: vec4<f32>,
    // Parallax (scene.rs, Parallax): its height (0: none), steps face on and edge
    // on, and the blue that lies on the surface.
    parallax: vec4<f32>,
    // A police car's light bulbs' glow (scene.rs, Shading::CopLight): by vertex colour
    // channel, a colour with its luminance (cd/m²) in w; all 0 for none.
    glow: array<vec4<f32>, 4>,
}

@group(0) @binding(0) var colour: texture_2d<f32>;
@group(0) @binding(1) var filtered: sampler;
// Asphalt's other layers (scene.rs, ASPHALT_LAYERS); grey for every other draw but
// a car's paint, whose trim swatches are in the first (scene.rs, Shading::Livery),
// and a car's trim, whose metal map is (Shading::Swatch).
@group(0) @binding(2) var damaged_diffuse: texture_2d<f32>;
@group(0) @binding(3) var damaged_normal: texture_2d<f32>;
@group(0) @binding(4) var road_mask: texture_2d<f32>;
@group(0) @binding(5) var noise: texture_2d<f32>;
@group(0) @binding(6) var clean_normal: texture_2d<f32>;
// The shoulder, or the dirt's colour (scene.rs, Dirt), whose normal map is the section's.
@group(0) @binding(7) var shoulder: texture_2d<f32>;
// The ground's colour, its weights (four a layer), its normal, then its packed height,
// on a grid (zone.rs, upload_ground_map); and its detail layers' diffuse maps, one per layer.
@group(0) @binding(8) var ground_map: texture_2d_array<f32>;
@group(0) @binding(9) var layers: texture_2d_array<f32>;
// The section's normal map (red and green the normal); grey, a flat normal, for none.
@group(0) @binding(10) var normal_map: texture_2d<f32>;
// The ground's detail layers' normal maps, in the same slots as their diffuse maps.
@group(0) @binding(11) var layer_normals: texture_2d_array<f32>;
// The far detail maps the ground's layers overlay, each once.
@group(0) @binding(12) var far_maps: texture_2d_array<f32>;
@group(1) @binding(0) var<uniform> look: Look;

// The zone's lights (lamps.rs): where each is and its reach, where its beam points and
// its outer cone's half-angle cosine, its colour times its candela and its inner
// cone's, where its IES profile's horizontal angle 0 is and the grid word its profile
// starts at (-1: none); and the grid over x and z listing in each cell the lights that
// reach it, then the profiles (lamps.rs Profiles).
struct Lamp {
    position: vec4<f32>,
    direction: vec4<f32>,
    colour: vec4<f32>,
    axis: vec4<f32>,
}
@group(2) @binding(0) var<storage, read> lamps: array<Lamp>;
@group(2) @binding(1) var<storage, read> lamp_grid: array<u32>;
// The grading's LUTs (grade.rs): 33 layers a time of day, one per blue step.
@group(2) @binding(2) var grades: texture_2d_array<f32>;
// The puddles' noise (scene.rs, WATER_NOISE), its green the one read.
@group(2) @binding(9) var water_noise: texture_2d_array<f32>;
// Each time of day's fog (fog.rs): the depth fog's start and end and the height fog's,
// their cubics, the height fog's altitude, depth, extinction and how it follows the
// eye, and its sky gradient's scale to exposed light, bearing, 1 in z where the
// fog takes its colour, and in w what a luminance (cd/m²) is multiplied by to give
// exposed light at that time (fog.rs, Fog::with_exposure); and its baked sky light,
// what its constant, x, y and z terms add to a white surface's luminance (1 in the
// first's w, the share of the sun's light the ground sends back up in the second's;
// all 0 for none: fog.rs, Fog::with_probe); and where its local light grid lies, its
// least corner and points per metre, then its points along x, y, z and its first in
// `local_light` (-1: none; fog.rs, Fog::with_local).
struct Fog {
    ramp: vec4<f32>,
    curve: vec4<f32>,
    height_curve: vec4<f32>,
    height: vec4<f32>,
    sky: vec4<f32>,
    probe: array<vec4<f32>, 4>,
    grid: vec4<f32>,
    grid_size: vec4<f32>,
    // The time's cat's eyes' glint in x (fog.rs, Fog::with_retro_reflect).
    retro: vec4<f32>,
}
@group(2) @binding(3) var<storage, read> fogs: array<Fog>;
// The times' local light grids (Heat's GI grid cells' probes): each point's light by
// the normal, packed as frostbite's giprobes.rs `pack` has it, all 0 where no probe
// reached it (scene.rs, Scene::local_light).
@group(2) @binding(5) var<storage, read> local_light: array<vec4<u32>>;
// The fogs' sky gradients, a layer each (fog.rs, gradients), as sky.wgsl's.
@group(2) @binding(4) var fog_gradients: texture_2d_array<f32>;

// The sun's shadows (shadow.rs): each slice's matrix to its tile; the world's size
// of a texel in each, with 1 in w when the sun casts them; one over each depth's
// range in metres, with the distance they end at in w. The map holds the depth
// nearest the sun (1) in each tile, two tiles to a row.
struct Shadows {
    cascades: array<mat4x4<f32>, 3>,
    texel: vec4<f32>,
    depth: vec4<f32>,
    // Where each slice ends ahead of the eye (shadow.rs's ENDS), and the eye's forward.
    ends: vec4<f32>,
    forward: vec4<f32>,
}
@group(2) @binding(6) var<storage, read> shadows: Shadows;
@group(2) @binding(7) var shadow_map: texture_depth_2d;
@group(2) @binding(8) var shadow_test: sampler_comparison;
// shadow.rs's CASCADES and TILE.
const CASCADES: u32 = 3u;
const SHADOW_TILE: f32 = 2048.0;

struct Out {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) vertex_colour: vec4<f32>,
    @location(3) uv2: vec2<f32>,
    @location(4) vertex_colour2: vec4<f32>,
    @location(5) uv3: vec2<f32>,
    // The mesh's normal in world space; w 1 where it has one.
    @location(6) normal: vec4<f32>,
    // Its tangent (along u) in world space; w the bitangent's sign there, 0 for none.
    @location(7) tangent: vec4<f32>,
}

@vertex
fn vs_main(
    @location(0) p: vec3<f32>,
    @location(1) right: vec4<f32>,
    @location(2) up: vec4<f32>,
    @location(3) forward: vec4<f32>,
    @location(4) uv: vec2<f32>,
    @location(5) vertex_colour: vec4<f32>,
    @location(7) uv2: vec2<f32>,
    @location(8) vertex_colour2: vec4<f32>,
    @location(9) uv3: vec2<f32>,
    @location(10) normal: vec4<f32>,
    @location(11) tangent: vec4<f32>,
) -> Out {
    let world = p.x * right.xyz + p.y * up.xyz + p.z * forward.xyz
        + vec3(right.w, up.w, forward.w);
    var out: Out;
    out.clip = push.view_proj * vec4(world, 1.0);
    out.world = world;
    out.uv = uv;
    out.vertex_colour = vertex_colour;
    out.uv2 = uv2;
    out.vertex_colour2 = vertex_colour2;
    out.uv3 = uv3;
    // Normals go through the transform's cofactor, which keeps them across the
    // surface under any scale, its sign turned back where the transform mirrors.
    let mirror = sign(dot(right.xyz, cross(up.xyz, forward.xyz)));
    out.normal = vec4(
        mirror * (normal.x * cross(up.xyz, forward.xyz) + normal.y * cross(forward.xyz, right.xyz)
            + normal.z * cross(right.xyz, up.xyz)),
        normal.w,
    );
    // A tangent runs along the surface, as positions do; the bitangent, made again
    // from the normal and tangent, turns over where the transform mirrors.
    out.tangent = vec4(
        tangent.x * right.xyz + tangent.y * up.xyz + tangent.z * forward.xyz,
        tangent.w * mirror,
    );
    return out;
}

// The mesh's normal `mesh` bent by a normal map's red and green `rg` (x along the
// tangent, y along the bitangent, which runs along v decreasing; z made up to unit
// length), where the mesh has a frame; else `mesh` as it is.
fn bent(mesh: vec4<f32>, tangent: vec4<f32>, rg: vec2<f32>) -> vec4<f32> {
    if mesh.w < 0.5 || tangent.w == 0.0 {
        return mesh;
    }
    let n = normalize(mesh.xyz);
    let t = normalize(tangent.xyz - n * dot(n, tangent.xyz));
    let b = sign(tangent.w) * cross(n, t);
    let xy = rg * 2.0 - 1.0;
    let z = sqrt(saturate(1.0 - dot(xy, xy)));
    return vec4(xy.x * t + xy.y * b + z * n, 1.0);
}

// The section's normal map at the colour's coordinates.
fn mapped(in: Out) -> vec4<f32> {
    return bent(in.normal, in.tangent, textureSample(normal_map, filtered, in.uv).rg);
}

// A filmic curve (Narkowicz's fit of ACES), for the tonemap's FilmicNeutral.
fn filmic(x: vec3<f32>) -> vec3<f32> {
    return clamp(x * (2.51 * x + 0.03) / (x * (2.43 * x + 0.59) + 0.14), vec3(0.0), vec3(1.0));
}

// The sRGB encoding of a linear colour, and back: the grading's LUTs take and give
// encoded colours.
fn encoded(c: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3(0.0031308));
}
fn decoded(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3(2.4)), c / 12.92, c <= vec3(0.04045));
}

// The encoded colour `c` through the time `time`'s LUT, between its texels.
fn lut(c: vec3<f32>, time: f32) -> vec3<f32> {
    let x = saturate(c) * 32.0;
    let blue = min(floor(x.b), 31.0);
    let uv = (x.rg + 0.5) / 33.0;
    let layer = i32(time * 33.0 + blue);
    let lo = textureSampleLevel(grades, filtered, uv, layer, 0.0).rgb;
    let hi = textureSampleLevel(grades, filtered, uv, layer + 1, 0.0).rgb;
    return mix(lo, hi, x.b - blue);
}

// A tonemapped colour graded as the clock's times of day grade it (Heat's colour
// correction, read in lighting.rs, Grading), blended between the two.
fn graded(c: vec3<f32>) -> vec3<f32> {
    let e = encoded(saturate(c));
    let first = times() % 4.0;
    var g = lut(e, first);
    if push.sun.w > 0.0 {
        g = mix(g, lut(e, floor(times() / 4.0)), push.sun.w);
    }
    return decoded(g);
}

// Lit by the mesh's normal `mesh` where its w is 1, else by the triangle's.
fn shade(world: vec3<f32>, mesh: vec4<f32>, albedo: vec3<f32>, alpha: f32) -> vec4<f32> {
    return lit(world, seen_normal(world, mesh), albedo, alpha);
}

// Lit as `shade` lights it, wet as Heat's ordinary surfaces are (generic's program,
// FORMATS "Water on the roads"): their colour as it stands, smoother by up to 0.3 the
// more they face up, all of it at WaterCycle 1.
fn wet_shade(world: vec3<f32>, mesh: vec4<f32>, albedo: vec3<f32>) -> vec4<f32> {
    let n = seen_normal(world, mesh);
    let w = max(1.0 - abs(water_cycle() - 1.0), 0.0) * saturate(n.y + 0.25);
    let reach = reach_of(world, n);
    if w > 0.0 {
        emission += w * reflected(world, n, 0.3 * w, 0.04, reach);
    }
    return lit_by(world, n, albedo, 1.0, reach);
}

// Lit under Heat's water (FORMATS "Water on the roads"), as its road, pavement and
// ground programs lay it: a film as the rain comes and dries, and puddles standing
// where the surface's height is under the water's level, at most `top`. `height` is the
// surface's own, `base` its mesh's normal, whose slope and the world's noise are added
// to it; `mesh` is its normal bent by its normal maps, flattened under a puddle;
// `smoothness` its own. The colour is darkened as the program darkens it. What it
// reflects is only drawn as much as it is wet, since dry roads reflect nothing in nfsh.
fn water_shade(world: vec3<f32>, mesh: vec4<f32>, base: vec3<f32>, albedo: vec3<f32>, smoothness: f32, height: f32, top: f32) -> vec4<f32> {
    return pooled_shade(world, mesh, base, albedo, smoothness, height, top, vec4(0.0));
}

// As `water_shade`, its colour under a puddle mixed toward `pool` as much as its w,
// as the road decals' programs do (their WaterColor): all of it 0.1 deep.
fn pooled_shade(world: vec3<f32>, mesh: vec4<f32>, base: vec3<f32>, albedo: vec3<f32>, smoothness: f32, height: f32, top: f32, pool: vec4<f32>) -> vec4<f32> {
    let p = water_cycle();
    if p <= 0.0 {
        return shade(world, mesh, albedo, 1.0);
    }
    let film = saturate(min(2.3752968 * p, 3.4 - 2.4 * p));
    let level = clamp(min(2.2 - 1.2 * p, 1.0 + (p - 1.0) * 1.6949152), 0.0, top);
    // The noise only raises what stands: not read where that is over the water already.
    let own = height + 5.0 * (1.0 - base.y);
    var depth = 0.0;
    if saturate(own) * 0.98 + 0.01 < level {
        let patches = smoothstep(0.0, 0.6, textureSampleLevel(water_noise, filtered, world.xz * 0.03, 0, 0.0).g);
        depth = max(level - (saturate(own + 0.4 * patches) * 0.98 + 0.01), 0.0);
    }
    let shallow = smoothstep(0.0, 0.5, depth);
    let deep = smoothstep(0.0, 0.1, depth);
    let wet = min(shallow + 0.8 * film, 1.0);
    let darkened = mix(albedo, pow(max(albedo, vec3(0.0)), vec3(0.5 * (shallow + 2.4))), wet);
    let colour = mix(darkened, pool.rgb, deep * pool.w);
    let bumpy = select(base, mesh.xyz, mesh.w > 0.5);
    let n = seen_normal(world, vec4(mix(bumpy, base, deep), 1.0));
    let smoothed = clamp(smoothness + 0.37 * film + shallow, 0.1, 0.9);
    let reflectance = mix(0.5, 0.3, shallow);
    let reach = reach_of(world, n);
    emission += wet * reflected(world, n, smoothed, 0.16 * reflectance * reflectance, reach);
    return lit_by(world, n, colour, 1.0, reach);
}

// The sky and the sun reflected at `world` off the unit normal `n` by a surface of
// Frostbite's `smoothness` that gives back `f0` face on: the sky's light from the
// mirrored direction by Karis's fit of the split sum, the sun by GGX, its lobe no
// tighter than 0.03 so its glint isn't a lone pixel. Our choice, not read from Heat.
fn reflected(world: vec3<f32>, n: vec3<f32>, smoothness: f32, f0: f32, reach: Reach) -> vec3<f32> {
    let v = normalize(push.eye.xyz - world);
    let nv = saturate(dot(n, v));
    let rough = 1.0 - smoothness;
    let r = rough * vec4(-1.0, -0.0275, -0.572, 0.022) + vec4(1.0, 0.0425, 1.04, -0.04);
    let a004 = min(r.x * r.x, exp2(-9.28 * nv)) * r.x + r.y;
    let ab = vec2(-1.04, 1.04) * a004 + r.zw;
    let sky = max(f0 * ab.x + ab.y, 0.0) * ambient_by(reach, reflect(-v, n));
    let nl = saturate(dot(n, push.sun.xyz));
    if nl <= 0.0 {
        return sky;
    }
    let h = normalize(v + push.sun.xyz);
    let a = max(rough * rough, 0.03);
    let a2 = a * a;
    let nh = saturate(dot(n, h));
    let d = nh * nh * (a2 - 1.0) + 1.0;
    let k = 0.5 * a;
    let shadowing = 4.0 * (nl * (1.0 - k) + k) * (nv * (1.0 - k) + k);
    let f = f0 + (1.0 - f0) * pow(1.0 - saturate(dot(v, h)), 5.0);
    // The sun's light is a white surface's, pi already divided out.
    return sky + push.sun_light.rgb * nl * f * a2 / (d * d * shadowing) * reach.sun;
}

// The unit normal at `world` on the side seen: the mesh's `mesh` where its w is 1,
// else the triangle's.
fn seen_normal(world: vec3<f32>, mesh: vec4<f32>) -> vec3<f32> {
    var face = normalize(cross(dpdx(world), dpdy(world)));
    // Triangles are drawn from both sides: the side seen faces the eye, and the
    // mesh's normal is turned to that side with it.
    let to_eye = push.eye.xyz - world;
    if dot(face, to_eye) < 0.0 {
        face = -face;
    }
    var n = face;
    if mesh.w > 0.5 {
        n = normalize(mesh.xyz);
        if dot(n, face) < 0.0 {
            n = -n;
        }
    }
    return n;
}

// Lit by the unit normal `n` as it stands.
fn lit(world: vec3<f32>, n: vec3<f32>, albedo: vec3<f32>, alpha: f32) -> vec4<f32> {
    return lit_by(world, n, albedo, alpha, reach_of(world, n));
}

// What of the sun's and the sky's light reaches a point, found once for what it
// scatters and what it reflects.
struct Reach {
    // The sun's share, `sun_shadow`; 0 facing away from it.
    sun: f32,
    // All other light but the lamps', exposed: what its constant, x, y and z terms (of
    // the normal) add to a white surface's luminance.
    light: array<vec3<f32>, 4>,
}

fn reach_of(world: vec3<f32>, n: vec3<f32>) -> Reach {
    var reach = local_reach(world);
    if dot(n, push.sun.xyz) > 0.0 {
        reach.sun = sun_shadow(world, n);
    }
    return reach;
}

// `lit`, by the light found to reach `world`.
fn lit_by(world: vec3<f32>, n: vec3<f32>, albedo: vec3<f32>, alpha: f32, reach: Reach) -> vec4<f32> {
    let sun = max(dot(n, push.sun.xyz), 0.0) * reach.sun;
    let ambient = ambient_by(reach, n);
    let light = albedo * (ambient + push.sun_light.rgb * sun + lamplight(world, n)) + emission;
    return vec4(light, alpha);
}

// How much of the sun reaches `world`, whose unit normal is `n`: 1 where nothing
// casts a shadow on it, or the sun casts none, 0 in shadow. Tested in the nearest
// slice whose tile holds it, a little off the surface along its normal (a texel and
// a half) and 5 cm towards the sun, so a surface doesn't shadow itself; four tests
// between texels soften the edge. Past the last slice none, fading in over its last
// tenth.
fn sun_shadow(world: vec3<f32>, n: vec3<f32>) -> f32 {
    if shadows.texel.w < 0.5 {
        return 1.0;
    }
    let end = shadows.depth.w;
    let d = distance(world, push.eye.xyz);
    if d >= end {
        return 1.0;
    }
    // Three texels in from the tile's edge, in clip units (2 across the tile).
    let inside = 1.0 - 6.0 / SHADOW_TILE;
    // The slice the point's depth ahead of the eye falls in: only that slice's casters
    // are sure to be drawn for it (shadow.rs, `Cascade::reaches`).
    let ahead = dot(world - push.eye.xyz, shadows.forward.xyz);
    var first = 0u;
    while first + 1u < CASCADES && ahead >= shadows.ends[first] {
        first++;
    }
    for (var i = first; i < CASCADES; i++) {
        let p = shadows.cascades[i] * vec4(world + n * (1.5 * shadows.texel[i]), 1.0);
        if any(abs(p.xy) > vec2(inside)) || p.z > 1.0 {
            continue;
        }
        let corner = vec2(f32(i % 2u), f32(i / 2u));
        let at = (corner + p.xy * 0.5 + 0.5) * 0.5;
        let depth = p.z + 0.05 * shadows.depth[i];
        let t = 0.75 / (2.0 * SHADOW_TILE);
        var lit = textureSampleCompareLevel(shadow_map, shadow_test, at + vec2(-t, -t), depth);
        lit += textureSampleCompareLevel(shadow_map, shadow_test, at + vec2(t, -t), depth);
        lit += textureSampleCompareLevel(shadow_map, shadow_test, at + vec2(-t, t), depth);
        lit += textureSampleCompareLevel(shadow_map, shadow_test, at + vec2(t, t), depth);
        return mix(lit * 0.25, 1.0, smoothstep(0.9 * end, end, d));
    }
    return 1.0;
}

// The shadow map's draws (zone.rs, `shadows`): a placement's positions through the
// slice's matrix (pushed as view_proj), with its colour's coordinates for cut-outs.
struct ShadowOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_shadow(
    @location(0) p: vec3<f32>,
    @location(1) right: vec4<f32>,
    @location(2) up: vec4<f32>,
    @location(3) forward: vec4<f32>,
    @location(4) uv: vec2<f32>,
) -> ShadowOut {
    let world = p.x * right.xyz + p.y * up.xyz + p.z * forward.xyz
        + vec3(right.w, up.w, forward.w);
    var out: ShadowOut;
    out.clip = push.view_proj * vec4(world, 1.0);
    out.uv = uv;
    return out;
}

// A cut-out's shadow: where fs_cutout draws.
@fragment
fn fs_shadow_cut(in: ShadowOut) {
    if textureSample(colour, filtered, in.uv).a < look.cut.x {
        discard;
    }
}

// Fog, the tonemap and the grading come after the scene, once a pixel (fs_post): the
// scene's draws give their exposed light alone.

// The scene's light, exposed, before fog, tonemap and grading, and its depth
// (frame.rs, Layers), read by the pass after it.
@group(3) @binding(0) var scene_light: texture_2d<f32>;
@group(3) @binding(1) var scene_depth: texture_depth_2d;
// The sea (sea.rs, words): its height, its square's least x and z, one over a cell's
// side and over the square's (f32 bits), its cells to a side (0: no sea), its words a
// row and which of its textures were made (1 the tint, 2 the ripples, 4 the shore's
// frames, 8 its foam, 16 the mask); then its map, a bit a cell, set where it is drawn.
// Its tint over the same square, and its ripples' normal map, tiling.
@group(3) @binding(2) var<storage, read> sea: array<u32>;
@group(3) @binding(3) var sea_tint: texture_2d<f32>;
@group(3) @binding(4) var sea_ripples: texture_2d<f32>;
// The shore's breaking waves (sea.rs, Shading::Shore): their 64 frames, each a normal
// in red and green, the water's cover in blue and the foam's reach in alpha, and the
// foam's pattern over a segment.
@group(3) @binding(5) var shore_frames: texture_2d_array<f32>;
@group(3) @binding(6) var shore_foam: texture_2d<f32>;
// The sea's masks over its square (FORMATS "The sea"): red where it is drawn, blue how
// strong its waves are.
@group(3) @binding(7) var sea_mask: texture_2d<f32>;

// One triangle over the screen at depth 0, infinitely far, over every pixel (zone.rs,
// the post pipeline): the sky (sky.wgsl) is drawn before it, and where the scene drew
// nothing it draws only the sea, seen past the last streamed zone.
@vertex
fn vs_post(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let xy = vec2(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    return vec4(xy, 0.0, 1.0);
}

// The pass after the scene: each pixel's light fogged, tonemapped and graded. Its
// point comes back from the depth: push.view_proj holds, for this pass, the camera's
// forward, right times the half-width tangent and up times the half-height one in
// its first three columns, and the near distance in the fourth's x (zone.rs,
// ZoneRenderer::post); depth is near over the distance along forward.
@fragment
fn fs_post(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(at.xy);
    let light = textureLoad(scene_light, p, 0).rgb;
    let depth = textureLoad(scene_depth, p, 0);
    let ndc = at.xy / vec2<f32>(textureDimensions(scene_light)) * 2.0 - 1.0;
    let m = push.view_proj;
    // Clip y points down the screen.
    let toward = m[0].xyz + ndc.x * m[1].xyz - ndc.y * m[2].xyz;
    // Where the scene drew nothing the ray goes on past the sea's far edge.
    let sky = depth <= 0.0;
    var to_point = normalize(toward) * SKY_FAR;
    if !sky {
        to_point = m[3].x / depth * toward;
    }
    // The sea, where its plane is nearer than what the scene drew: its light, and the
    // fog over the way to it instead.
    let pixel = 2.0 * length(m[2].xyz) / f32(textureDimensions(scene_light).y);
    let water = sea_at(to_point, select(light, vec3(0.0), sky), pixel);
    if water.w > 0.0 {
        return vec4(graded(filmic(fogged(water.rgb, normalize(to_point) * water.w))), 1.0);
    }
    // The sky, already drawn.
    if sky {
        discard;
    }
    return vec4(graded(filmic(fogged(light, to_point))), 1.0);
}

// Heat's sea (sea.rs; DECISIONS "The sea"): the view ray's crossing of the sea's
// plane, from above, where that is nearer than the scene's point `to_point` (from the
// eye; its light `under`) and the map says water. Its light in rgb and the distance to
// it in w; w 0 where there is none. `pixel` is a pixel's height over the distance, in
// radians, for the ripples' mip.
//
// The surface reflects the sky's colour along the reflected ray (each time's fog
// gradient, as the fog takes its colour) and the sun as a narrow highlight, by
// Schlick's Fresnel term from water's 2% face on; what it lets through is the sea
// floor's light, fading with the way it travels under the surface into the water's
// own colour (its tint, lit by the sky and the sun). The ripples are the normal map
// twice, at two scales, drifting with the ocean simulation's wind.
fn sea_at(to_point: vec3<f32>, under: vec3<f32>, pixel: f32) -> vec4<f32> {
    if arrayLength(&sea) < 8u || sea[5] == 0u {
        return vec4(0.0);
    }
    let height = bitcast<f32>(sea[0]);
    let eye = push.eye.xyz;
    let d = length(to_point);
    let ray = to_point / max(d, 1e-3);
    if eye.y <= height || ray.y >= -1e-4 {
        return vec4(0.0);
    }
    let t = (height - eye.y) / ray.y;
    if t >= d {
        return vec4(0.0);
    }
    let hit = eye + ray * t;
    let corner = vec2(bitcast<f32>(sea[1]), bitcast<f32>(sea[2]));
    let cells = (hit.xz - corner) * bitcast<f32>(sea[3]);
    let side = sea[5];
    if any(cells < vec2(0.0)) || any(cells >= vec2(f32(side))) {
        return vec4(0.0);
    }
    let cell = vec2<u32>(cells);
    let word = cell.y * sea[6] + cell.x / 32u;
    if 8u + word >= arrayLength(&sea) || ((sea[8u + word] >> (cell.x % 32u)) & 1u) == 0u {
        return vec4(0.0);
    }
    let flags = sea[7];
    let uv = (hit.xz - corner) * bitcast<f32>(sea[4]);
    // Its mask, as water_ocean's programs read it: no sea where red is under 0.4 (a
    // smooth edge inside the map's squares), the ripples as strong as blue says.
    var strength = 1.0;
    if (flags & 16u) != 0u {
        let mask = textureSampleLevel(sea_mask, filtered, uv, 0.0);
        if mask.r < SEA_SHOWN {
            return vec4(0.0);
        }
        strength = mask.b;
    }

    // The ripples: tangent along x, bitangent along -z (as the ground's maps).
    var n = vec3(0.0, 1.0, 0.0);
    if (flags & 2u) != 0u {
        let drift = SEA_DRIFT * push.view_proj[3].y;
        // The footprint of a pixel on the plane, stretched as the ray grazes it.
        let foot = t * pixel / sqrt(max(-ray.y, 0.02));
        let size = f32(textureDimensions(sea_ripples).x);
        // Two tiles drifting apart along the diagonal, the second mirrored, as
        // water_ocean's programs sample them.
        let a = ripple(hit.xz / SEA_TILES.x - drift, foot / SEA_TILES.x * size);
        let b = -ripple(hit.xz / SEA_TILES.y + drift, foot / SEA_TILES.y * size);
        let xy = (a + b) * 0.5;
        n = normalize(mix(n, normalize(vec3(xy.x, 1.0, -xy.y)), strength));
    }
    let view = -ray;
    let cos_v = saturate(dot(n, view));
    let fresnel = 0.02 + 0.98 * pow(1.0 - cos_v, 5.0);
    var r = reflect(ray, n);
    r.y = abs(r.y);

    // The sky along the reflected ray, the clock's two times blended.
    let air = (push.sky.rgb + push.sun_light.rgb * max(push.sun.y, 0.0)) * 0.5;
    var sky = fog_colour(u32(times() % 4.0), r, air);
    if push.sun.w > 0.0 {
        sky = mix(sky, fog_colour(u32(floor(times() / 4.0)), r, air), push.sun.w);
    }
    // The sun's highlight: normalised Blinn-Phong, as sharp as calm water's.
    let h = normalize(push.sun.xyz + view);
    let spec = (SEA_SHINE + 8.0) / (8.0 * PI) * pow(saturate(dot(n, h)), SEA_SHINE);
    let glint = push.sun_light.rgb * spec * fresnel * saturate(push.sun.y * 4.0);

    // The water's own colour, lit from above, and the floor seen through it.
    var tint = vec3(0.02, 0.06, 0.07);
    if (flags & 1u) != 0u {
        tint = textureSampleLevel(sea_tint, filtered, uv, 0.0).rgb;
    }
    let up = vec3(0.0, 1.0, 0.0);
    let body = tint * (ambient_of(hit, up) + push.sun_light.rgb * max(push.sun.y, 0.0));
    let through = d - t;
    let kept = exp(-SEA_ABSORB * through);
    let below = under * kept + body * (1.0 - exp(-SEA_SCATTER * through));
    return vec4(mix(below, sky, fresnel) + glint, t);
}

// The shore's strips (`slm_*`, scene.rs Shading::Shore), drawn after the pass after the
// scene, over the sea it drew, blended into the graded frame. Placed by the post
// pass's rays (ZoneRenderer::post): clip x and y are the point's offset from the eye
// along right and up over their tangents, its w the distance along forward and its
// depth the near distance over that, as Camera::view_proj has them.
@vertex
fn vs_shore(
    @location(0) p: vec3<f32>,
    @location(1) right: vec4<f32>,
    @location(2) up: vec4<f32>,
    @location(3) forward: vec4<f32>,
    @location(4) uv: vec2<f32>,
    @location(5) vertex_colour: vec4<f32>,
    @location(7) uv2: vec2<f32>,
    @location(8) vertex_colour2: vec4<f32>,
    @location(9) uv3: vec2<f32>,
    @location(10) normal: vec4<f32>,
    @location(11) tangent: vec4<f32>,
) -> Out {
    let world = p.x * right.xyz + p.y * up.xyz + p.z * forward.xyz
        + vec3(right.w, up.w, forward.w);
    let m = push.view_proj;
    let d = world - push.eye.xyz;
    var out: Out;
    out.clip = vec4(
        dot(d, m[1].xyz) / dot(m[1].xyz, m[1].xyz),
        -dot(d, m[2].xyz) / dot(m[2].xyz, m[2].xyz),
        m[3].x,
        dot(d, m[0].xyz),
    );
    out.world = world;
    out.uv = uv;
    out.vertex_colour = vertex_colour;
    out.uv2 = uv2;
    out.vertex_colour2 = vertex_colour2;
    out.uv3 = uv3;
    // The strips are placed level and unscaled: their frame turns as the placement does.
    out.normal = vec4(normal.x * right.xyz + normal.y * up.xyz + normal.z * forward.xyz, normal.w);
    out.tangent = vec4(
        tangent.x * right.xyz + tangent.y * up.xyz + tangent.z * forward.xyz,
        tangent.w,
    );
    return out;
}

// The shore's breaking waves as ws_crashingwaves's programs draw them (docs/FORMATS.md,
// "The shore's waves"): across a strip's segment, v runs from the beach (0) to the sea
// (1), u along the shore. The frame at the segment's phase gives the water's cover
// (blue × 6 - 3), the foam's reach (alpha) and a normal; the foam is where the foam's
// pattern rises above one less its reach; the colour runs from wet sand to the sea's
// tint × 1.2 across the strip, foam white; the strip fades out over its last tenth
// towards the sea, the foam less so where the scene lies a metre or more under it.
// What of it lies under the sea's plane is hidden by the sea, as if the sea were drawn
// first with its depth (decided by Claude: Heat's order isn't read).
// The frame and its phase are the vertex shader's in Heat, whose program isn't read:
// here the frames run at SHORE_FPS from the vertex colour's red as the phase, two
// frames blended (decided by Claude).
@fragment
fn fs_shore(in: Out) -> @location(0) vec4<f32> {
    let flags = select(0u, sea[7], arrayLength(&sea) >= 8u);
    let frames = f32(textureNumLayers(shore_frames));
    let at = (push.view_proj[3].y * SHORE_FPS + in.vertex_colour.r * frames) % frames;
    let first = u32(floor(at)) % u32(frames);
    let next = (first + 1u) % u32(frames);
    let uv = in.uv;
    let a = textureSample(shore_frames, filtered, uv, first);
    let b = textureSample(shore_frames, filtered, uv, next);
    let frame = mix(a, b, fract(at));
    let foam_at = textureSample(shore_foam, filtered, uv).g;
    var tint = vec3(0.02, 0.06, 0.07);
    if (flags & 1u) != 0u {
        let corner = vec2(bitcast<f32>(sea[1]), bitcast<f32>(sea[2]));
        let tint_at = (in.world.xz - corner) * bitcast<f32>(sea[4]);
        tint = textureSampleLevel(sea_tint, filtered, tint_at, 0.0).rgb;
    }
    if (flags & 4u) == 0u {
        discard;
    }

    // The foam: where the pattern rises over one less the frame's reach.
    let reach = max(frame.a, 1e-4);
    let foam = smoothstep(0.0, 1.0, saturate((foam_at - (1.0 - reach)) / reach));
    // The water's cover, the strip's sea edge, and the foam, the most of them.
    let edge_on = pow(saturate(uv.y + 0.05), 25.0);
    let cover = max(max(saturate(frame.b * 6.0 - 3.0), edge_on), foam);
    let fade = smoothstep(0.0, 1.0, saturate((0.95 - uv.y) * 20.0));
    // The scene behind, along the view: how far, up to a metre, and the sea's light
    // where the post pass drew the sea there.
    let p = vec2<i32>(in.clip.xy);
    let depth = textureLoad(scene_depth, p, 0);
    let to_point = in.world - push.eye.xyz;
    let mine = dot(to_point, push.view_proj[0].xyz);
    var gap = 1.0;
    var behind = normalize(to_point) * SKY_FAR;
    if depth > 0.0 {
        gap = saturate(push.view_proj[3].x / depth - mine);
        behind = to_point * (push.view_proj[3].x / depth / max(mine, 1e-3));
    }
    let alpha = saturate(fade * (cover - gap * foam) + gap * foam);
    let pixel = 2.0 * length(push.view_proj[2].xyz) / f32(textureDimensions(scene_light).y);
    let under = select(textureLoad(scene_light, p, 0).rgb, vec3(0.0), depth <= 0.0);
    let sea_behind = sea_at(behind, under, pixel);

    // Wet sand to the sea across the strip, white where it foams. The programs grade
    // to the sea's tint × 1.2, the colour of Heat's water there; here to the light of
    // what is drawn behind, the sea where there is one (its shallows show more of the
    // floor than Heat's tint), else the ground where the strip's sea edge lies on land
    // (decided by Claude).
    emission = vec3(0.0);
    let n = seen_normal(in.world, bent(in.normal, in.tangent, frame.rg));
    let sand = lit(in.world, n, SHORE_SAND, 1.0).rgb;
    var sea_light = lit(in.world, n, tint * 1.2, 1.0).rgb;
    if sea_behind.w > 0.0 {
        sea_light = sea_behind.rgb;
    } else if depth > 0.0 {
        sea_light = under;
    }
    let between = mix(sea_light, sand, 0.543);
    let across = saturate(uv.y) * 3.0;
    var light = sand;
    if across > 2.0 {
        light = mix(between, sea_light, across - 2.0);
    } else if across > 1.0 {
        light = mix(sand, between, across - 1.0);
    }
    light = mix(light, lit(in.world, n, vec3(1.0), 1.0).rgb, foam);

    // Its sea edge lies under the sea's plane, which hides it there.
    if sea_at(to_point, vec3(0.0), 1.0).w > 0.0 {
        return vec4(0.0);
    }
    return vec4(graded(filmic(fogged(light, to_point))), alpha);
}

// The wet sand the strips start from at the beach (the programs' constant, linear).
const SHORE_SAND: vec3<f32> = vec3(0.3969039, 0.3291471, 0.2565799);
// How many of the shore's frames go by a second (ours: the vertex shader that runs
// them isn't read; 64 frames in 8 s, a wave every 8 s).
const SHORE_FPS: f32 = 8.0;

// The ripples' two tiles' sides in metres and how many tiles a second they drift
// (water_ocean's programs: 0.1 and 0.07346 tiles a metre, 0.1 a second); the
// highlight's sharpness, and how much of the floor's light each metre of water takes
// (red most) and how fast the water's own colour comes in: our choices where Heat's
// program isn't read (DECISIONS "The sea").
// How far a ray where the scene drew nothing is taken, in metres: past the sea's
// far corner from anywhere over it (its square is 16,384 m a side).
const SKY_FAR: f32 = 100000.0;
const SEA_TILES: vec2<f32> = vec2(10.0, 13.613);
const SEA_DRIFT: f32 = 0.1;
const SEA_SHINE: f32 = 600.0;
const SEA_ABSORB: vec3<f32> = vec3(0.45, 0.12, 0.09);
const SEA_SCATTER: f32 = 0.15;
// The mask's red under which water_ocean's pixel programs draw no sea.
const SEA_SHOWN: f32 = 0.4;

// The ripples' normal map at `uv`, its red and green as a slope (-1 to 1), at the mip
// a footprint of `texels` takes.
fn ripple(uv: vec2<f32>, texels: f32) -> vec2<f32> {
    let level = log2(max(texels, 1.0));
    return textureSampleLevel(sea_ripples, filtered, uv, level).rg * 2.0 - 1.0;
}

// Heat's fog over the light `light` of the point `to_point` from the eye, the clock's
// two times blended, its colour each time's sky gradient along the view ray
// (FogGradientEnable; none sets its own colour, FogColorEnable is off), or where a
// time has none the light falling on the air.
fn fogged(light: vec3<f32>, to_point: vec3<f32>) -> vec3<f32> {
    let air = (push.sky.rgb + push.sun_light.rgb * max(push.sun.y, 0.0)) * 0.5;
    let d = length(to_point);
    let ray = to_point / max(d, 1e-3);
    let y = push.eye.y + to_point.y;
    let first = u32(times() % 4.0);
    var fog = fog_of(first, d, y);
    var tint = fog_colour(first, ray, air);
    if push.sun.w > 0.0 {
        let second = u32(floor(times() / 4.0));
        fog = mix(fog, fog_of(second, d, y), push.sun.w);
        tint = mix(tint, fog_colour(second, ray, air), push.sun.w);
    }
    return mix(light, tint, fog);
}

// x t³ + y t² + z t + w of `c`, kept in [0, 1].
fn cubic(c: vec4<f32>, t: f32) -> f32 {
    return saturate(((c.x * t + c.y) * t + c.z) * t + c.w);
}

// The sky's light on a white surface at `world` facing `n`, exposed (`Reach`'s light).
fn ambient_of(world: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    return ambient_by(local_reach(world), n);
}

// The light but the sun's at `world`, the sun's share left 0: each of the clock's two
// times' baked light there, exposed for its own time as its sky is, then blended: at the
// blended exposure, midday's would wash out the hours beside it.
fn local_reach(world: vec3<f32>) -> Reach {
    var light = light_at(u32(times() % 4.0), world);
    if push.sun.w > 0.0 {
        let second = light_at(u32(floor(times() / 4.0)), world);
        for (var i = 0; i < 4; i++) {
            light[i] = mix(light[i], second[i], push.sun.w);
        }
    }
    return Reach(0.0, light);
}

// `ambient_of`, by the light found there.
fn ambient_by(reach: Reach, n: vec3<f32>) -> vec3<f32> {
    let l = reach.light;
    return max(l[0] + l[1] * n.x + l[2] * n.y + l[3] * n.z, vec3(0.0));
}

// Time `time`'s baked light at `world`, at its exposure: its local probes', which hold
// the ground's bounce; where none reaches, its default probe's, the open sky alone, with
// the sun's light sent back up by the ground, half on a wall and none on a roof; for a
// time without one, the sky's colour from above and the ground's from below.
fn light_at(time: u32, world: vec3<f32>) -> array<vec3<f32>, 4> {
    let f = fogs[min(time, arrayLength(&fogs) - 1u)];
    let p = f.probe;
    let e = f.sky.w;
    if p[0].w <= 0.5 {
        let ground = vec3(push.sun_light.w);
        let half = 0.5 * (push.sky.rgb - ground);
        return array(ground + half, vec3(0.0), half, vec3(0.0));
    }
    let local = local_of(f, world);
    let open = 1.0 - local.cover;
    let bounce = push.sun_light.rgb * (max(push.sun.y, 0.0) * p[1].w * 0.5 * open);
    let l = local.light;
    return array(
        (p[0].rgb * open + l[0]) * e + bounce,
        (p[1].rgb * open + l[1]) * e,
        (p[2].rgb * open + l[2]) * e - bounce,
        (p[3].rgb * open + l[3]) * e,
    );
}

// The local probes' light at a point, by the normal as `Fog.probe`'s, times `cover`:
// the share of the point they reach.
struct Local {
    light: array<vec3<f32>, 4>,
    cover: f32,
}

// The time `f`'s local light at `world`, trilinear over its grid's points that a probe
// reached; none outside the grid, or where the time has none.
fn local_of(f: Fog, world: vec3<f32>) -> Local {
    var sum = Local(array(vec3(0.0), vec3(0.0), vec3(0.0), vec3(0.0)), 0.0);
    if f.grid_size.w < 0.0 {
        return sum;
    }
    let dims = vec3<i32>(f.grid_size.xyz);
    let g = (world - f.grid.xyz) * f.grid.w;
    if any(g < vec3(0.0)) || any(g > vec3<f32>(dims - 1)) {
        return sum;
    }
    let base = min(vec3<i32>(floor(g)), max(dims - 2, vec3(0)));
    let t = clamp(g - vec3<f32>(base), vec3(0.0), vec3(1.0));
    let first = i32(f.grid_size.w);
    let last = i32(arrayLength(&local_light)) - 1;
    for (var c = 0; c < 8; c++) {
        let d = vec3<i32>(c & 1, (c >> 1u) & 1, (c >> 2u) & 1);
        let at = min(base + d, dims - 1);
        let w = select(1.0 - t, t, d == vec3(1));
        let i = first + at.x + dims.x * (at.y + dims.y * at.z);
        let p = local_light[clamp(i, 0, last)];
        let x = unpack4x8unorm(p.y);
        // A point no probe reached is all 0: its weight is too.
        let weight = w.x * w.y * w.z * x.w;
        let light = colour_of(p.x) * weight;
        sum.light[0] += light;
        sum.light[1] += light * (x.rgb * 4.0 - 2.0);
        sum.light[2] += light * (unpack4x8unorm(p.z).rgb * 4.0 - 2.0);
        sum.light[3] += light * (unpack4x8unorm(p.w).rgb * 4.0 - 2.0);
        sum.cover += weight;
    }
    return sum;
}

// The R11G11B10 colour `v`: each channel's exponent rebased from 15 to 127, as f32s.
fn colour_of(v: u32) -> vec3<f32> {
    let bits = vec3((v & 0x7ffu) << 17u, ((v >> 11u) & 0x7ffu) << 17u, (v >> 22u) << 18u);
    return bitcast<vec3<f32>>(bits + vec3(112u << 23u));
}

// The colour of time `time`'s fog seen along the unit ray `ray` from the eye: its sky
// gradient there (u from the bearing less the sky's, v from the zenith down to the
// nadir, as sky.wgsl's fs_sky), exposed; `air` for a time without one.
fn fog_colour(time: u32, ray: vec3<f32>, air: vec3<f32>) -> vec3<f32> {
    let i = min(time, arrayLength(&fogs) - 1u);
    let f = fogs[i];
    if f.sky.z <= 0.0 {
        return air;
    }
    let bearing = atan2(ray.x, ray.z) / (2.0 * PI);
    let elevation = asin(clamp(ray.y, -1.0, 1.0));
    let uv = vec2(fract(bearing - f.sky.y), 0.5 - elevation / PI);
    return textureSampleLevel(fog_gradients, filtered, uv, i32(i), 0.0).rgb * f.sky.x;
}

// The height fog layer's density (1 below 0, thinning to 0 at 1) integrated up to u.
fn layer_integral(u: f32) -> f32 {
    return select(select(0.5, u - 0.5 * u * u, u < 1.0), u, u < 0.0);
}

// How much of a surface's light the fog of time `time` takes over the `d` m from the
// eye to a point at height `y` (lighting.rs, Fog::amount).
fn fog_of(time: u32, d: f32, y: f32) -> f32 {
    let f = fogs[min(time, arrayLength(&fogs) - 1u)];
    let depth = cubic(f.curve, saturate((d - f.ramp.x) / max(f.ramp.y - f.ramp.x, 1e-3)));
    var height = 0.0;
    if f.height.z > 0.0 {
        let base = f.height.x + f.height.w * push.eye.y;
        let thick = max(f.height.y, 1e-3);
        let u = (push.eye.y - base) / thick;
        let v = (y - base) / thick;
        var density = saturate(1.0 - u);
        if abs(v - u) >= 1e-4 {
            density = (layer_integral(v) - layer_integral(u)) / (v - u);
        }
        let ramp = saturate((d - f.ramp.z) / max(f.ramp.w - f.ramp.z, 1e-3));
        height = cubic(f.height_curve, ramp) * (1.0 - exp(-f.height.z * density * d));
    }
    return 1.0 - (1.0 - depth) * (1.0 - height);
}

// The light the lamps near `world` give a surface facing `n`, exposed: each as
// Frostbite's lights fall off, the inverse square of the distance windowed to nothing
// at its reach, (1 - (d/r)^4)^2, times its cone's smooth edge between its inner and
// outer angles, squared. The grid's cell lists the zone's lamps that reach it; the
// moving lights (lamps.rs with_moving: header words 5 and 6) are summed everywhere.
fn lamplight(world: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    if push.sky.w <= 0.0 {
        return vec3(0.0);
    }
    var sum = vec3(0.0);
    let corner = vec2(bitcast<f32>(lamp_grid[0]), bitcast<f32>(lamp_grid[1]));
    let cell = floor((world.xz - corner) * bitcast<f32>(lamp_grid[2]));
    let cols = lamp_grid[3];
    if cell.x >= 0.0 && cell.y >= 0.0 && cell.x < f32(cols) && cell.y < f32(lamp_grid[4]) {
        let at = 8u + 2u * (u32(cell.y) * cols + u32(cell.x));
        let start = lamp_grid[at];
        let count = lamp_grid[at + 1u];
        for (var i = 0u; i < count; i++) {
            sum += lamp_of(lamps[lamp_grid[start + i]], world, n);
        }
    }
    let first = lamp_grid[5];
    let moving = min(lamp_grid[6], 4u);
    for (var i = 0u; i < moving; i++) {
        sum += lamp_of(lamps[first + i], world, n);
    }
    return sum * push.sky.w;
}

// One lamp's light at `world` on a surface facing `n`, as lamplight sums it.
fn lamp_of(l: Lamp, world: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let to = l.position.xyz - world;
    let d2 = max(dot(to, to), 1e-4);
    let towards = to * inverseSqrt(d2);
    let facing = dot(n, towards);
    let r2 = l.position.w * l.position.w;
    if facing <= 0.0 || d2 >= r2 {
        return vec3(0.0);
    }
    let ratio = d2 / r2;
    let window = saturate(1.0 - ratio * ratio);
    let scale = 1.0 / max(l.colour.w - l.direction.w, 1e-3);
    let cone = saturate((dot(-towards, l.direction.xyz) - l.direction.w) * scale);
    var mask = 1.0;
    if l.axis.w >= 0.0 {
        mask = ies_mask(u32(l.axis.w), -towards, l.direction.xyz, l.axis.xyz);
    }
    return l.colour.rgb * (facing * window * window * cone * cone * mask / d2);
}

// The share of a lamp's peak its IES profile (at grid word `at`) gives along the unit
// `v` from it, its beam along `beam` and horizontal angle 0 facing away from `right`
// (Frostbite's light space: the angle is atan2 over up and right, plus π): bilinear
// over the profile's rows, 0 to 180° from the beam, and its columns round it, wrapping
// (frostbite lights.rs Ies::at).
fn ies_mask(at: u32, v: vec3<f32>, beam: vec3<f32>, right: vec3<f32>) -> f32 {
    let columns = lamp_grid[at];
    let rows = lamp_grid[at + 1u];
    if columns == 0u || rows < 2u {
        return 1.0;
    }
    let up = cross(right, beam);
    let vertical = acos(clamp(dot(v, beam), -1.0, 1.0)) / PI * f32(rows - 1u);
    let horizontal = (atan2(dot(v, up), dot(v, right)) / (2.0 * PI) + 0.5) * f32(columns);
    let r = min(u32(vertical), rows - 2u);
    let c = u32(horizontal) % columns;
    let fv = saturate(vertical - f32(r));
    let fh = fract(horizontal);
    let c1 = (c + 1u) % columns;
    let top = mix(ies_value(at, columns, r, c), ies_value(at, columns, r, c1), fh);
    let bottom = mix(ies_value(at, columns, r + 1u, c), ies_value(at, columns, r + 1u, c1), fh);
    return mix(top, bottom, fv);
}

// The profile at grid word `at`'s value at row `r`, column `c`: unorm16s two a word.
fn ies_value(at: u32, columns: u32, r: u32, c: u32) -> f32 {
    let i = r * columns + c;
    let pair = unpack2x16unorm(lamp_grid[at + 2u + i / 2u]);
    return select(pair.x, pair.y, (i & 1u) == 1u);
}

// An sRGB-encoded value, linear: the ground's tile colours (the road textures' greys
// are linear as they are, unorm, and go in as they stand).
fn linear(x: f32) -> f32 {
    return select(pow((x + 0.055) / 1.055, 2.4), x / 12.92, x <= 0.04045);
}

// The texture's colour, or its red as grey (tint.w 1), times the tint; the tint alone
// (tint.w 2: one colour, scene.rs Shading::Solid and Shading::Tint); the tint under
// the texture's colour as much as its alpha (tint.w 3: a car's paint under its livery,
// Shading::Livery), or a trim swatch where the vertex colour `v` says (paint).
fn albedo(c: vec4<f32>, v: vec4<f32>) -> vec3<f32> {
    if look.tint.w > 2.5 {
        return mix(paint(v.r), c.rgb, c.a);
    }
    if look.tint.w > 1.5 {
        return look.tint.rgb;
    }
    return select(c.rgb, vec3(c.r), look.tint.w > 0.5) * look.tint.rgb;
}

// A car's paint, or where the selector `s` (its vertex colour's red) is under 0.99
// one of its trim swatches (look.cut.z of them, 0: none): cell ⌊s × count⌋ of the
// atlas, its cells a square laid out row by row, read at the cell's centre, as
// cs_pbr_carpaint_max's program reads trimswatches_da (FORMATS "Car materials").
fn paint(s: f32) -> vec3<f32> {
    let count = look.cut.z;
    if s >= 0.99 || count < 1.0 {
        return look.tint.rgb;
    }
    let side = sqrt(count);
    let cell = floor(s * count);
    let at = vec2(fract(cell / side), floor(cell / side) / side) + 0.5 / side;
    return textureSampleLevel(damaged_diffuse, filtered, at, 0.0).rgb;
}

// What a surface gives off on its own, exposed, added to the light it gives back
// (lit); set by the fragment shader that draws a glow.
var<private> emission: vec3<f32>;

// What a luminance (cd/m²) is multiplied by to give exposed light, as the clock's two
// times expose it, blended between them.
fn exposure() -> f32 {
    let last = arrayLength(&fogs) - 1u;
    var e = fogs[min(u32(times() % 4.0), last)].sky.w;
    if push.sun.w > 0.0 {
        e = mix(e, fogs[min(u32(floor(times() / 4.0)), last)].sky.w, push.sun.w);
    }
    return e;
}

// The cat's eyes' glint, a share of their retroReflectiveSwitch, as the clock's two
// times set it (RetroRefIntensity_VE's w: 0 by day), blended between them.
fn retro_reflect() -> f32 {
    let last = arrayLength(&fogs) - 1u;
    var r = fogs[min(u32(times() % 4.0), last)].retro.x;
    if push.sun.w > 0.0 {
        r = mix(r, fogs[min(u32(floor(times() / 4.0)), last)].retro.x, push.sun.w);
    }
    return r;
}

// The most a glow's colour is multiplied by once exposed: a bulb at night is
// thousands of times white, which the tonemap, channel by channel, would turn white;
// at four times its colour a red stays red (decided by Claude: how
// Heat keeps the hue, its bloom and tonemap, isn't read).
const GLOW_MAX: f32 = 4.0;

// A police car's light bulbs' glow by its vertex colour `c` (scene.rs,
// Shading::CopLight), exposed: each channel's share of its colour at its luminance,
// at most GLOW_MAX times the colour.
fn glow(c: vec4<f32>) -> vec3<f32> {
    let g = look.glow;
    let e = exposure();
    let share = c * vec4(g[0].w, g[1].w, g[2].w, g[3].w) * e;
    let level = min(share, vec4(GLOW_MAX));
    return g[0].rgb * level.x + g[1].rgb * level.y + g[2].rgb * level.z + g[3].rgb * level.w;
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    emission = glow(in.vertex_colour);
    let uv = parallaxed(in, dpdx(in.uv), dpdy(in.uv));
    let nm = textureSample(normal_map, filtered, uv);
    let n = bent(in.normal, in.tangent, nm.rg);
    let c = textureSample(colour, filtered, uv);
    if look.tint.w > 7.5 {
        return lettered(in);
    }
    if look.tint.w > 6.5 {
        return two_layer(in, c);
    }
    if look.tint.w > 5.5 {
        return trunk(in, uv, c.rgb, nm.rg);
    }
    if look.tint.w > 4.5 {
        return tyre(in.world, seen_normal(in.world, n), c.rg);
    }
    if look.tint.w > 3.5 {
        return swatch(in.world, seen_normal(in.world, n), c.rgb, textureSample(damaged_diffuse, filtered, uv).rg);
    }
    if look.tint.w > 2.5 {
        let f = flakes(in.uv3, paint_row(in.vertex_colour.r));
        let flake = bent(in.normal, in.tangent, f.rg);
        return car_paint(
            in.world,
            seen_normal(in.world, in.normal),
            seen_normal(in.world, flake),
            c,
            in.vertex_colour,
            in.normal.y,
            f.b,
        );
    }
    if look.edge.w > 1.5 {
        // Paved (scene.rs, Shading::Paved): a pavement, or a road's far LOD.
        let height = select(nm.b, c.a * c.a, look.edge.w > 2.5);
        return water_shade(in.world, n, up_side(in), albedo(c, in.vertex_colour), 0.3, height, 0.62);
    }
    if look.edge.w > 0.5 {
        let shows = verge_shows(in.world, nm.b, in.vertex_colour.r);
        let under = ground_under(in.world.xz);
        let level = ground_normal_under(in.world.xz, n.xyz);
        let blended = mix(ground_bent(level, under.rg).xyz, n.xyz, shows);
        let colour = mix(under.colour, albedo(c, in.vertex_colour), shows);
        return water_shade(in.world, vec4(normalize(blended), 1.0), up_side(in), colour, 0.3, 0.5, 0.62);
    }
    if look.parallax.w > 0.0 {
        // An opaque parallax surface (scene.rs, Shading::Parallax), its SMD not read.
        return water_shade(in.world, n, up_side(in), albedo(c, in.vertex_colour), 0.3, nm.b, 0.62);
    }
    return wet_shade(in.world, n, albedo(c, in.vertex_colour));
}

// A tree's trunk (scene.rs, Shading::Trunk), its colour `c` and normal map's red and
// green `rg`, as veg_ss_trunk_ao_vertex's program draws it (FORMATS "Tree trunks"):
// with its tiling layer blended in (look.blend.z), each layer's relief is kept by
// look.blend.x and the tiling normal map's, read at look.tiling.zw, added by
// look.blend.y; the two layers' colours and normals are mixed by the vertex's blend.
// The colour is then overlaid by look.tint. With its break surface (look.detail[0].w),
// that surface, read at look.detail[1].xy and overlaid by look.detail[0].rgb, is mixed
// over both by ⌊u⌋ times the vertex's break weight (unclamped, as the program).
fn trunk(in: Out, uv: vec2<f32>, c: vec3<f32>, rg: vec2<f32>) -> vec4<f32> {
    // The break weight and the blend, unpacked per vertex (scene.rs, Trunk::weights).
    let weights = in.vertex_colour2.gb;
    var albedo = c;
    var n = framed(in.normal, in.tangent, rg * 2.0 - 1.0);
    if look.blend.z > 0.5 {
        let w = weights.y;
        let tiled_uv = uv * look.tiling.xy;
        let fine = (textureSample(damaged_normal, filtered, uv * look.tiling.zw).rg - 0.5) * look.blend.y;
        let tiled_rg = textureSample(damaged_normal, filtered, tiled_uv).rg;
        let own = framed(in.normal, in.tangent, 2.0 * ((rg - 0.5) * look.blend.x + fine));
        let tiled = framed(in.normal, in.tangent, 2.0 * ((tiled_rg - 0.5) * look.blend.x + fine));
        n = vec4(normalize(mix(own.xyz, tiled.xyz, w)), own.w);
        albedo = mix(c, textureSample(damaged_diffuse, filtered, tiled_uv).rgb, w);
    }
    albedo = overlay(albedo, look.tint.rgb, 1.0);
    if look.detail[0].w > 0.5 {
        let w = floor(in.uv.x) * weights.x;
        let break_uv = in.uv * look.detail[1].xy;
        let broken = overlay(textureSample(road_mask, filtered, break_uv).rgb, look.detail[0].rgb, 1.0);
        let face = framed(in.normal, in.tangent, textureSample(noise, filtered, break_uv).rg * 2.0 - 1.0);
        albedo = mix(albedo, broken, w);
        n = vec4(normalize(mix(n.xyz, face.xyz, w)), n.w);
    }
    return wet_shade(in.world, n, albedo);
}

// A surface of two colour layers (scene.rs, Shading::TwoLayer), as
// generic_2basecolor_2uv_tint's program draws it (FORMATS "Two-layer surfaces"): the
// background read at uv2 (the mesh's first coordinates) times look.tiling.x, tinted
// from look.detail[0] where its alpha is 0 to look.tint_bg where it is 1; the
// foreground `c`, at uv (the mesh's second), times look.tint, over it by its alpha times look.tint_bg.w; the
// normal the background's normal map's, z made up as 1 − xy.
fn two_layer(in: Out, c: vec4<f32>) -> vec4<f32> {
    let uv = in.uv2 * look.tiling.x;
    let b = textureSample(damaged_diffuse, filtered, uv);
    let back = b.rgb * mix(look.detail[0].rgb, look.tint_bg.rgb, b.a);
    let albedo = mix(back, c.rgb * look.tint.rgb, c.a * look.tint_bg.w);
    let rg = textureSample(normal_map, filtered, uv).rg;
    return wet_shade(in.world, framed(in.normal, in.tangent, rg * 2.0 - 1.0), albedo);
}

// A freeway sign's panel and its lettering (scene.rs, Shading::Lettered), as
// sgn_emissive_2uv_retroreflective's program draws them (FORMATS "Lettered signs"): the
// panel tinted by look.tint, by the SMD's blue where look.tint_bg.z; over it the atlas
// at the mesh's second coordinates, by three times its alpha, its studs where that is
// near 1. The colour so made glows, added to its light: the studs at look.tint_bg.x
// cd/m², all the letters at look.tint_bg.y from 10 to 600 m away, faded out between
// the distances look.tiling.zw, exposed and held to GLOW_MAX as a bulb's glow is.
fn lettered(in: Out) -> vec4<f32> {
    let uv = in.uv * look.tiling.xy;
    let panel = textureSample(colour, filtered, uv).rgb;
    let mask = select(1.0, textureSample(damaged_normal, filtered, uv).b, look.tint_bg.z > 0.5);
    let letters = textureSample(damaged_diffuse, filtered, in.uv2);
    let cover = saturate(3.0 * letters.a);
    let studs = saturate(3.0 * letters.a - 2.0);
    let albedo = mix(panel * mix(vec3(1.0), look.tint.rgb, mask), letters.rgb, cover);
    let d = distance(in.world, push.eye.xyz);
    let fade = look.tiling.zw * look.tiling.zw;
    let shown = smoothstep(10.0, 30.0, d) * (1.0 - smoothstep(30.0, 600.0, d))
        * saturate(1.0 - (d * d - fade.x) / max(fade.y - fade.x, 1.0));
    let glow = studs * look.tint_bg.x + cover * look.tint_bg.y * shown;
    emission = albedo * min(glow * exposure(), GLOW_MAX);
    let n = bent(in.normal, in.tangent, textureSample(normal_map, filtered, uv).rg);
    return wet_shade(in.world, n, albedo);
}

// The mesh's normal `mesh` bent by a normal `xy` along its tangent and bitangent, as
// the trunk's, the vista structures' and the two-layer surfaces' programs make it up: z 1 − xy, the three made unit length; `mesh` as
// it is where it has no frame.
fn framed(mesh: vec4<f32>, tangent: vec4<f32>, xy: vec2<f32>) -> vec4<f32> {
    if mesh.w < 0.5 || tangent.w == 0.0 {
        return mesh;
    }
    let n = normalize(mesh.xyz);
    let t = normalize(tangent.xyz - n * dot(n, tangent.xyz));
    let b = sign(tangent.w) * cross(n, t);
    let v = normalize(vec3(xy, 1.0 - xy.x * xy.y));
    return vec4(normalize(v.x * t + v.y * b + v.z * n), 1.0);
}

// How much of a verge's own colour shows over the ground's (scene.rs,
// Shading::TerrainBlend), as verge_basergb_n_smd_terrainblend_vertex's programs blend
// them (FORMATS "A verge's blend into the ground"): from 0.3 m under the ground's
// height there to `reach` metres over that (the normal map's blue), smoothly, where the
// vertex colour's red `red` is 1; all of it where red is 0, or where the map has no
// height. The programs raise the reach to a power the vertex shader passes, which
// isn't read: taken as 1 (decided by Claude).
fn verge_shows(world: vec3<f32>, reach: f32, red: f32) -> f32 {
    let under = ground_height_under(world.xz);
    if under.y < 0.5 {
        return 1.0;
    }
    let h = smoothstep(0.0, 1.0, (world.y - (under.x - 0.3)) / max(reach, 1e-3));
    return 1.0 - saturate(red) * (1.0 - h);
}

// The lowest height the ground map's packed heights hold (terrain.rs, HEIGHT_FLOOR).
const HEIGHT_FLOOR: f32 = -1000.0;

// The ground's height at `xz` from its map's fifth layer (terrain.rs, pack_height:
// millimetres over HEIGHT_FLOOR in red, green and blue), interpolated between the four
// nearest texels as they unpack; y 1 where all four have one, else 0.
fn ground_height_under(xz: vec2<f32>) -> vec2<f32> {
    let size = vec2<i32>(textureDimensions(ground_map));
    let p = ground_map_uv(xz) * vec2<f32>(size) - 0.5;
    let first = floor(p);
    let f = p - first;
    var h = vec4(0.0);
    var have = 1.0;
    for (var k = 0; k < 4; k++) {
        let at = clamp(vec2<i32>(first) + vec2(k % 2, k / 2), vec2(0), size - 1);
        let t = round(textureLoad(ground_map, at, 4, 0) * 255.0);
        h[k] = (t.r * 65536.0 + t.g * 256.0 + t.b) / 1000.0 + HEIGHT_FLOOR;
        have = min(have, t.a / 255.0);
    }
    return vec2(mix(mix(h.x, h.y, f.x), mix(h.z, h.w, f.x), f.y), have);
}

// A car's trim (scene.rs, Shading::Swatch), its swatch's colour `c` and its metal
// map's metalness and smoothness `m`, as cs_pbr_opaque_max's programs read them (FORMATS
// "Car materials"): the base colour is 0.6 c; a metal diffuses none of it and
// reflects it, the rest diffuses it and reflects 4%, rising to the smoothness edge on
// (Schlick's term). What it reflects is the sky's light from the mirrored direction;
// the sun's highlight is left out, as on the glass (decided by Claude).
fn swatch(world: vec3<f32>, n: vec3<f32>, c: vec3<f32>, m: vec2<f32>) -> vec4<f32> {
    return sheen(world, n, 0.6 * c, saturate(m.r), saturate(m.g), 0.04);
}

// A car's paint (scene.rs, Shading::Livery) under its livery `c`, its vertex colour `v`
// and its mesh normal's height `up`, as cs_pbr_carpaint_max's deferred program writes a
// clean, dry car (FORMATS "Car materials"), its flakes' normal `flake` and the coat's
// reflectance factor `reflectance` (flakes): three layers. Under them the colour, 0.98 ×
// as much as clamp(green² × clamp(up + 1, 0.01, 1), 0.2, 1), diffused (its fifth
// output); over it the flakes, a metal of base colour 0.6 × the colour, as much as the
// paint's row (paint_metal) says, the livery taking that towards none as much as it
// covers, turned by their own normal; on top the clear coat, a dielectric reflecting
// 4% × (green² × clamp(up + 1, 0.05, 1) × reflectance)² face on, all of it edge on
// (its smoothness 1), by the mesh's normal. What the
// flakes and the coat reflect is the sky's light from the mirrored direction; the
// sun's highlight is left out, as on the glass. How Heat's lighting pass lights the
// paint's layers isn't read (decided by Claude).
fn car_paint(world: vec3<f32>, n: vec3<f32>, flake: vec3<f32>, c: vec4<f32>, v: vec4<f32>, up: f32, reflectance: f32) -> vec4<f32> {
    let colour = albedo(c, v);
    let metal = mix(paint_metal(paint_row(v.r)), 0.0, c.a);
    let k = v.g * v.g * clamp(up + 1.0, 0.05, 1.0) * reflectance;
    let f0 = 0.04 * k * k;
    let e = normalize(push.eye.xyz - world);
    let coat = f0 + (1.0 - f0) * pow(1.0 - saturate(dot(n, e)), 5.0);
    emission += metal * 0.6 * colour * (1.0 - coat) * ambient_of(world, reflect(-e, flake));
    emission += coat * ambient_of(world, reflect(-e, n));
    let body = clamp(v.g * v.g * clamp(up + 1.0, 0.01, 1.0), 0.2, 1.0);
    return lit(world, n, 0.98 * body * colour, 1.0);
}

// The paint's flakes at the second coordinates `uv` for its type's `row`, as
// cs_pbr_carpaint_max's programs read paintnormalarray (FORMATS "Car materials"):
// from row 3 up, layer row - 3 at uv × TileMultiply (0.02) × the layer's own tiling
// (45 for layer 0); under row 3 flat. Red and green are the flakes' normal, blue
// the coat's reflectance factor. Only layer 0 is uploaded (scene.rs,
// CAR_PAINT_FLAKES), so the rows past 3, which no car item's type reaches, are drawn
// flat too, as is a paint without the flakes' map (look.cut.y).
fn flakes(uv: vec2<f32>, row: f32) -> vec3<f32> {
    // Sampled before the test: the row varies by pixel.
    let f = textureSample(normal_map, filtered, uv * (0.02 * 45.0)).rgb;
    return select(f, vec3(0.5, 0.5, 1.0), look.cut.y < 0.5 || row < 2.5 || row > 3.5);
}

// The row of the paint's type: the item's (look.cut.w) where the selector `s` is 0.99
// or more, else the trim cell's (paint), the cells 16 a row as the program counts them.
fn paint_row(s: f32) -> f32 {
    let count = look.cut.z;
    if s >= 0.99 || count < 1.0 {
        return look.cut.w;
    }
    return floor(floor(s * count) / 16.0);
}

// How metal cs_pbr_carpaint_max makes a row's flakes: not at all on rows 0 and 17, else
// fully (rows 4 and 15 take the paint normal array's alpha, 1 on the layers they read).
fn paint_metal(row: f32) -> f32 {
    let r = i32(row);
    return select(1.0, 0.0, r == 0 || r == 17);
}

// A car's tyre (scene.rs, Shading::Tyre), its metal map's reflectance and smoothness
// `m`, as cs_pbr_tire_max's deferred program writes a clean tyre (FORMATS "Car
// materials"): the base colour is the tint, no metal; the reflectance it writes is
// half the map's red, 0.5 being 4% (F0 = 0.16 × reflectance²).
fn tyre(world: vec3<f32>, n: vec3<f32>, m: vec2<f32>) -> vec4<f32> {
    let reflectance = 0.5 * saturate(m.r);
    return sheen(world, n, look.tint.rgb, 0.0, saturate(m.g), 0.16 * reflectance * reflectance);
}

// A car's surface of base colour `base`, `metal` and `smoothness`, a dielectric reflecting
// `f0` face on: a metal diffuses none of its base colour and reflects it, the rest
// diffuses it and reflects f0, rising to the smoothness edge on (Schlick's term). What
// it reflects is the sky's light from the mirrored direction; the sun's highlight is
// left out, as on the glass (decided by Claude).
fn sheen(world: vec3<f32>, n: vec3<f32>, base: vec3<f32>, metal: f32, smoothness: f32, f0: f32) -> vec4<f32> {
    let v = normalize(push.eye.xyz - world);
    let face = mix(vec3(f0), base, metal);
    let f = pow(1.0 - saturate(dot(n, v)), 5.0);
    let reflectance = face + (max(vec3(smoothness), face) - face) * f;
    emission += reflectance * ambient_of(world, reflect(-v, n));
    return lit(world, n, base * (1.0 - metal), 1.0);
}

// The colour's coordinates moved as rd_dcl_base_parallax's programs move them
// (scene.rs, Parallax; FORMATS "Parallax"): along the eye's direction in the frame,
// as far as a tenth of the height over the eye's slope, in steps from the top (fewer
// face on), until a step falls under the height there (one less the normal map's
// blue over its neutral), between that step and the last. `dx` and `dy` are the
// coordinates' derivatives, taken where every pixel takes them. The coordinates as
// they are without a height, a frame, or the eye in front.
fn parallaxed(in: Out, dx: vec2<f32>, dy: vec2<f32>) -> vec2<f32> {
    let p = look.parallax;
    if p.x == 0.0 || in.normal.w < 0.5 || in.tangent.w == 0.0 {
        return in.uv;
    }
    let n = normalize(in.normal.xyz);
    let t = normalize(in.tangent.xyz - n * dot(n, in.tangent.xyz));
    // The bitangent runs along v decreasing (see bent).
    let b = sign(in.tangent.w) * cross(n, t);
    let eye = normalize(push.eye.xyz - in.world);
    let facing = dot(eye, n);
    let along = vec2(dot(eye, t), -dot(eye, b));
    if facing <= 0.0 || dot(along, along) == 0.0 {
        return in.uv;
    }
    let reach = along * (p.x * 0.1 / facing);
    let count = clamp(trunc(mix(p.z, p.y, facing)), 1.0, 64.0);
    let step = 1.0 / count;
    var offset = vec2(0.0);
    var before = vec2(0.0);
    var level = 1.0;
    var last = 1.0;
    for (var i = 0; i < i32(count); i++) {
        let blue = textureSampleGrad(normal_map, filtered, in.uv + offset, dx, dy).b;
        let height = 1.0 - (blue - p.w);
        if level < height {
            let w = (height - level) / (step + height - last);
            offset = mix(offset, before, w);
            break;
        }
        level -= step;
        before = offset;
        last = height;
        offset += step * reach;
    }
    return in.uv + offset;
}

// Leaves and the like: what the texture's alpha leaves out is not drawn.
@fragment
fn fs_cutout(in: Out) -> @location(0) vec4<f32> {
    let c = textureSample(colour, filtered, in.uv);
    if c.a < look.cut.x {
        discard;
    }
    if look.cut.y > 1.5 {
        // A vista structure (scene.rs, Shading::Structure): its normal map's red and
        // green, z made up as its program does.
        let rg = textureSample(normal_map, filtered, in.uv).rg;
        return shade(in.world, framed(in.normal, in.tangent, rg * 2.0 - 1.0), albedo(c, in.vertex_colour), 1.0);
    }
    if look.cut.y > 0.5 {
        return vista(in, albedo(c, in.vertex_colour));
    }
    return shade(in.world, mapped(in), albedo(c, in.vertex_colour), 1.0);
}

// Far vegetation (scene.rs, Shading::Vista), as its program does: the normal map's
// red, green and blue, each unpacked, along the frame (x the tangent, y the
// bitangent, z the mesh's normal), made unit length; seen from behind, mirrored
// across the surface rather than turned around, so the tree's far side stays lit
// as its near side. Without a frame, lit as fs_cutout lights the rest.
fn vista(in: Out, albedo: vec3<f32>) -> vec4<f32> {
    if in.normal.w < 0.5 || in.tangent.w == 0.0 {
        return shade(in.world, in.normal, albedo, 1.0);
    }
    let m = normalize(in.normal.xyz);
    let t = normalize(in.tangent.xyz - m * dot(m, in.tangent.xyz));
    let b = sign(in.tangent.w) * cross(m, t);
    let xyz = textureSample(normal_map, filtered, in.uv).rgb * 2.0 - 1.0;
    var n = normalize(xyz.x * t + xyz.y * b + xyz.z * m);
    if dot(m, push.eye.xyz - in.world) < 0.0 {
        n -= 2.0 * dot(n, m) * m;
    }
    return lit(in.world, n, albedo, 1.0);
}

// Road lines, cracks and tyre marks over the asphalt; with look.colour.w = 2
// (scene.rs, Shading::Blend: the helicopter's rotor blurs), the texture's own colour
// by its alpha, the vertex colour unread.
@fragment
fn fs_decal(in: Out) -> @location(0) vec4<f32> {
    if look.select.z > 1.5 {
        return cat_eye(in);
    }
    if look.select.z > 0.5 {
        return parallax_decal(in);
    }
    let c = textureSample(colour, filtered, in.uv);
    let own = look.colour.w > 1.5;
    let weight = select(in.vertex_colour.r, 1.0, own);
    let alpha = saturate(dot(c.ba, look.select.xy)) * look.opacity.x * weight;
    let line = c.r * select(in.vertex_colour.rgb, look.colour.rgb, look.colour.w > 0.5);
    if own {
        return shade(in.world, mapped(in), c.rgb, alpha);
    }
    // Under the road's water, standing on its normal map's blue, its own smoothness
    // the texture's green where that blue is over the threshold.
    let nm = textureSample(normal_map, filtered, in.uv);
    let smoothness = select(0.0, c.g * look.opacity.y, nm.b > look.opacity.z);
    let n = bent(in.normal, in.tangent, nm.rg);
    let shaded = pooled_shade(in.world, n, up_side(in), line, smoothness, nm.b, 0.62, look.tint_bg);
    return vec4(shaded.rgb, alpha);
}

// A manhole blended over the road (scene.rs, Parallax's cover), as
// rd_dcl_base_parallax's programs blend it (FORMATS "Parallax"): at its moved
// coordinates, the colour times look.tint, lit under the road's water as fs_decal's
// paint is (its own smoothness, its SMD's red, not read), covering by
// the colour's alpha and its SMD's blue (the first layer, damaged_diffuse) weighed by
// look.select.xy, times look.opacity.x.
fn parallax_decal(in: Out) -> vec4<f32> {
    let uv = parallaxed(in, dpdx(in.uv), dpdy(in.uv));
    let c = textureSample(colour, filtered, uv);
    let smd = textureSample(damaged_diffuse, filtered, uv);
    let nm = textureSample(normal_map, filtered, uv);
    let n = bent(in.normal, in.tangent, nm.rg);
    let alpha = saturate(dot(vec2(c.a, smd.b), look.select.xy)) * look.opacity.x;
    let shaded = pooled_shade(in.world, n, up_side(in), c.rgb * look.tint.rgb, 0.3, nm.b, 0.62, look.tint_bg);
    return vec4(shaded.rgb, alpha);
}

// A road's cat's eyes (scene.rs, Shading::CatEye), as their programs draw them
// (FORMATS "Cat's eyes"): d the eye's distance, a the vertex alpha, k = 80 - 30a,
// s = smoothstep(0, k, d); covering by saturate(saturate(1.25s - 0.25) + a) times
// the Normal's alpha (the first layer, damaged_diffuse), the SMD's blue times the
// vertex colour lit; and glinting, added to that, at the Normal's alpha times s,
// fading out from k to 150 m, times the SMD's blue and the vertex colour, at
// look.opacity.x (retroReflectiveSwitch, cd/m²) times the time's share, exposed and
// held to GLOW_MAX times the vertex colour as a bulb's glow is.
fn cat_eye(in: Out) -> vec4<f32> {
    let smd = textureSample(colour, filtered, in.uv);
    let opacity = textureSample(damaged_diffuse, filtered, in.uv).a;
    let d = distance(in.world, push.eye.xyz);
    let a = saturate(in.vertex_colour.a);
    let k = 80.0 - 30.0 * a;
    let s = smoothstep(0.0, k, d);
    let far = 1.0 - smoothstep(k, 150.0, d);
    let cover = saturate(saturate(1.25 * s - 0.25) + a) * opacity;
    let albedo = smd.b * in.vertex_colour.rgb;
    let glint = opacity * s * far * look.opacity.x * retro_reflect() * exposure();
    emission = in.vertex_colour.rgb * min(smd.b * glint, GLOW_MAX);
    return shade(in.world, mapped(in), albedo, cover);
}

// A car's window (scene.rs, Shading::Glass), as cs_pbr_glass_max's program draws
// clean glass (no dust, dirt, rain or damage): it lets through what is behind it by
// (1 - F) times the vertex colour's green (0 on the dark band at its edge) times the
// car's tint (look.opacity.y), F = (1 - n·v)^5, as the alpha's complement; and
// gives back the sky it reflects (its light from the mirrored direction) at glass's
// reflectance, 0.04 face on rising as F. The sun's highlight is left out (decided
// by Claude: the program's lobe isn't read, and a sharp one over a
// flat window turns all of it white).
@fragment
fn fs_glass(in: Out) -> @location(0) vec4<f32> {
    let n = seen_normal(in.world, in.normal);
    let v = normalize(push.eye.xyz - in.world);
    let f = pow(1.0 - saturate(dot(n, v)), 5.0);
    let through = (1.0 - f) * saturate(in.vertex_colour.g) * look.opacity.y;
    let sky = ambient_of(in.world, reflect(-v, n));
    return vec4((0.04 + 0.96 * f) * sky, 1.0 - through);
}

// How much of a layer shows where its blend's input is `x`: none under the offset
// less the bias, all a little over it, sharper as the contrast rises.
fn blend(x: f32, offset: f32, contrast: f32) -> f32 {
    return smoothstep(0.0, 1.0, max(contrast * 10.0, 1.0) * (x - offset) + look.tyre_tint.w);
}

// `detail` laid over `c` as much as `amount`: under a half it darkens, over it
// lightens, a half leaves `c` as it is.
fn overlay(c: vec3<f32>, detail: vec3<f32>, amount: f32) -> vec3<f32> {
    let dark = 2.0 * c * detail;
    let light = 1.0 - 2.0 * (1.0 - c) * (1.0 - detail);
    return mix(c, select(light, dark, c < vec3(0.5)), amount);
}

// Asphalt: the damaged layer shows where its height (its normal map's blue) times
// the mask's red is low; the detail colours follow the layers' blue times the vertex
// colour's green and blue, and the noise times the second vertex colour; the wheel
// paths (the mask's blue, dark) take their tint. The layers' normal maps bend the
// normal as much as each layer shows, with the shoulder's added where the road gives
// way to the ground, and not where the ground shows through. Dirt, where a road has
// it, lies over the layers before the wheel paths, its normal map as much as it.
@fragment
fn fs_asphalt(in: Out) -> @location(0) vec4<f32> {
    let clean_uv = in.uv * look.tiling.xy;
    let damaged_uv = in.uv * look.tiling.zw;
    let clean = textureSample(colour, filtered, clean_uv);
    let damaged = textureSample(damaged_diffuse, filtered, damaged_uv);
    let damaged_n = textureSample(damaged_normal, filtered, damaged_uv);
    let clean_n = textureSample(clean_normal, filtered, clean_uv);
    let height = damaged_n.b;
    let mask = textureSample(road_mask, filtered, in.uv2);
    let s = blend(height * mask.r, look.blend.x, look.blend.y);
    var c = mix(damaged.r * look.tint_bg.rgb, clean.r * look.tint.rgb, s);
    c = overlay(c, look.detail[0].rgb, damaged.b * in.vertex_colour.g);
    c = overlay(c, look.detail[1].rgb, clean.b * in.vertex_colour.b);
    let n = textureSample(noise, filtered, in.uv).rgb * in.vertex_colour2.rgb;
    c = overlay(c, look.detail[2].rgb, n.r);
    c = overlay(c, look.detail[3].rgb, n.g);
    c = overlay(c, look.detail[4].rgb, n.b);
    let dirty = look.edge.z > 1.5;
    let edged = look.edge.z > 0.5 && !dirty;
    var layers = mix(damaged_n.rg, clean_n.rg, s);
    let dirt_uv = in.uv * look.edge.xy;
    let dirt_c = textureSample(shoulder, filtered, dirt_uv).rgb;
    let dirt_n = textureSample(normal_map, filtered, dirt_uv);
    // What its water stands on: the layers' height, the dirt's over it, less in the
    // wheel paths and where the mask's alpha is dark.
    var layers_height = mix(height, clean_n.b, s);
    var own = mix(damaged.g, clean.g, s) * mix(damaged_n.a, clean_n.a, s) * 2.0;
    if dirty {
        let d = dirt_shows(in, s, height, clean_n.b, mask.g, dirt_n.b);
        layers_height = mix(layers_height, dirt_n.b, d);
        c = mix(c, dirt_c * look.colour.rgb, d);
        layers = mix(layers, dirt_n.rg, d);
    }
    let alpha = twice(twice(mask.a));
    var water_height = select(
        0.8 * alpha * (layers_height - 0.57 * (1.0 - mask.b)),
        layers_height - 0.4919051 * (1.0 - mask.b),
        edged,
    );
    var top = 0.62;
    let tyre = 1.0 - blend(mask.b, look.blend.z, look.blend.w);
    c *= 1.0 + tyre * (2.0 * look.tyre_tint.rgb - 1.0);
    // The mesh's normal, or the triangle's where it has none, so the ground's can be
    // bent from it too.
    let base = vec4(select(upward(in.world), normalize(in.normal.xyz), in.normal.w > 0.5), 1.0);
    let shoulder_n = textureSample(shoulder, filtered, in.uv3 * look.edge.xy);
    var normal = bent(base, in.tangent, select(layers, shouldered(layers, shoulder_n.rg), edged));
    if edged {
        let road = road_shows(in, s, height, clean_n.b, mask.g, shoulder_n.b);
        let under = ground_under(in.world.xz);
        let level = ground_normal_under(in.world.xz, base.xyz);
        c = mix(under.colour, c, road);
        normal = vec4(mix(ground_bent(level, under.rg).xyz, normal.xyz, road), 1.0);
        // The ground's own height is 1 on the flat (GROUND_HEIGHT).
        water_height = mix(GROUND_HEIGHT, water_height * mix(1.0, mask.a, road), road);
        top = mix(0.4, 0.62, road);
        own = mix(GROUND_SMOOTHNESS, own, road);
    }
    // The wet road's program keeps its colour under 0.4, the blending one under 0.5.
    let most = select(0.4, 0.5, edged);
    return water_shade(in.world, normal, base.xyz, clamp(c, vec3(0.04), vec3(most)), own, water_height, top);
}

// The road mask's alpha sharpened round a half, as the wet road's program does twice.
fn twice(x: f32) -> f32 {
    return select(1.0 - 2.0 * (1.0 - x) * (1.0 - x), 2.0 * x * x, x < 0.5);
}

// The ground's height under its water: its programs store the square root of
// 1 - min(50 (1 - n.y), 1) times its layers', 1 wherever it is level, so it holds no
// puddles there, only the film. And its smoothness, its layers' SMD maps' red, not read.
const GROUND_HEIGHT: f32 = 1.0;
const GROUND_SMOOTHNESS: f32 = 0.2;

// The mesh's own normal at a pixel, turned up, or the triangle's where it has none.
fn up_side(in: Out) -> vec3<f32> {
    return select(upward(in.world), normalize(in.normal.xyz), in.normal.w > 0.5);
}

// The layers' normal-map red and green `layers` with the shoulder's `shoulder`, as
// Heat's road programs join them: added as stored (0 to 1, not yet unpacked), with
// 3 (1 - shoulder . layers) as the third component, made unit length, the red and
// green of that to be unpacked. Flat maps give a slight tilt (-0.03 on both once
// unpacked), as in the game; the sum's third component is at least 0, never all zero.
fn shouldered(layers: vec2<f32>, shoulder: vec2<f32>) -> vec2<f32> {
    return normalize(vec3(layers + shoulder, 3.0 * (1.0 - dot(shoulder, layers)))).xy;
}

// How much of the road shows over the ground: where the shoulder's blue says, in
// the third coordinates (none outside 0 to 1 across), and the vertex colour's red;
// taken away where the mask's green times the layers' height (as blended by `s`)
// falls under the dirt's offset, unless the red keeps it.
fn road_shows(in: Out, s: f32, damaged_height: f32, clean_height: f32, green: f32, blue: f32) -> f32 {
    let height = mix(damaged_height, clean_height, s);
    let dirt = 1.0 - blend(green * (1.0 - look.dirt.z) * height, look.dirt.x, look.dirt.y);
    let across = in.uv3.x >= 0.0 && in.uv3.x <= 1.0;
    let edge = select(0.0, saturate(blue), across);
    let red = in.vertex_colour.r;
    return max(edge, red) * (1.0 - dirt * (1.0 - red));
}

// How much dirt lies over the road (scene.rs, Dirt), as `rd_drv_basesurface_wetness`
// lays it: where the mask's green times the layers' height (as blended by `s`), less
// the dirt's own height `dirt_height` where the green is under 1, falls under the
// dirt's offset, unless the vertex colour's red keeps the road.
fn dirt_shows(in: Out, s: f32, damaged_height: f32, clean_height: f32, green: f32, dirt_height: f32) -> f32 {
    let height = mix(damaged_height, clean_height, s) - dirt_height * (1.0 - green);
    let dirt = 1.0 - blend(green * (1.0 - look.dirt.z) * height, look.dirt.x, look.dirt.y);
    return dirt * (1.0 - in.vertex_colour.r);
}

// Where `xz` falls on the ground's map.
fn ground_map_uv(xz: vec2<f32>) -> vec2<f32> {
    return clamp((xz - look.ground_map.xy) * look.ground_map.zw, vec2(0.0), vec2(1.0));
}

// The ground as it is drawn at `xz`, from its map.
fn ground_under(xz: vec2<f32>) -> Surface {
    let uv = ground_map_uv(xz);
    let c = textureSampleLevel(ground_map, filtered, uv, 0, 0.0);
    let low = textureSampleLevel(ground_map, filtered, uv, 1, 0.0);
    let high = textureSampleLevel(ground_map, filtered, uv, 2, 0.0);
    return ground(xz, c, low, high);
}

// The ground's smooth normal at `xz`, from its map; `fallback` where it has none.
fn ground_normal_under(xz: vec2<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let n = textureSampleLevel(ground_map, filtered, ground_map_uv(xz), 3, 0.0);
    return select(fallback, normalize(n.xyz * 2.0 - 1.0), n.w > 0.5);
}

struct GroundOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) colour: vec4<f32>,
    // Each detail layer's share of the ground's weight there.
    @location(2) weights_low: vec4<f32>,
    @location(3) weights_high: vec4<f32>,
    // Its normal from its heights; w 1 where it has one.
    @location(4) normal: vec4<f32>,
}

// The ground, already in world space; its texture coordinates' bytes are its weights.
@vertex
fn vs_ground(
    @location(0) p: vec3<f32>,
    @location(4) weights_low: vec4<f32>,
    @location(5) vertex_colour: vec4<f32>,
    @location(6) weights_high: vec4<f32>,
    @location(10) normal: vec4<f32>,
) -> GroundOut {
    var out: GroundOut;
    var at = p;
    var n = normal;
    // The far ground (its normals' w -1, scene.rs's FAR_MARK) is sunk out of sight
    // near the eye, where the streamed ground is: past a tunnel's mouth, its coarser
    // heights would close it.
    if normal.w < -0.5 {
        n.w = 1.0;
        if distance(p.xz, push.eye.xz) < FAR_NEAR {
            at.y -= FAR_SINK;
        }
    }
    out.clip = push.view_proj * vec4(at, 1.0);
    out.world = at;
    out.colour = vertex_colour;
    out.weights_low = weights_low;
    out.weights_high = weights_high;
    out.normal = n;
    return out;
}

// How near the eye, in metres across, the far ground is sunk, and by how much: the
// ground streams in 500 m round the car (streaming.rs's AHEAD).
const FAR_NEAR: f32 = 400.0;
const FAR_SINK: f32 = 1000.0;

@fragment
fn fs_ground(in: GroundOut) -> @location(0) vec4<f32> {
    let g = ground(in.world.xz, in.colour, in.weights_low, in.weights_high);
    let n = select(upward(in.world), normalize(in.normal.xyz), in.normal.w > 0.5);
    return water_shade(in.world, ground_bent(n, g.rg), n, g.colour, GROUND_SMOOTHNESS, GROUND_HEIGHT, 0.67);
}

// The triangle's normal at `world`, turned to face up.
fn upward(world: vec3<f32>) -> vec3<f32> {
    let face = normalize(cross(dpdx(world), dpdy(world)));
    return select(face, -face, face.y < 0.0);
}

// The normal `n` bent by the ground's layers' red and green `rg`: their coordinates
// are world x and z, so the tangent runs along x and the bitangent (v decreasing)
// along -z, which is n × x where n is up.
fn ground_bent(n: vec3<f32>, rg: vec2<f32>) -> vec4<f32> {
    return bent(vec4(n, 1.0), vec4(1.0, 0.0, 0.0, 1.0), rg);
}

// The ground's colour, and its layers' normal maps' red and green blended.
struct Surface {
    colour: vec3<f32>,
    rg: vec2<f32>,
}

// The tile's colour `v` (sRGB-encoded), times its layers' diffuse maps each divided
// by its own average, weighted: from afar the colour stays the tile's. Their normal
// maps are weighted alike, a layer without one counting as flat. Each layer's far
// detail is overlaid on both, as Heat's shaders do, and mixed in by its strengths.
fn ground(xz: vec2<f32>, v: vec4<f32>, weights_low: vec4<f32>, weights_high: vec4<f32>) -> Surface {
    let base = vec3(linear(v.r), linear(v.g), linear(v.b));
    // Derivatives taken here, where every pixel runs, for the samples in the branch.
    let dx = dpdx(xz);
    let dy = dpdy(xz);
    var weights = array<vec4<f32>, 2>(weights_low, weights_high);
    var detail = vec3(1.0);
    var rg = vec2(0.5);
    for (var i = 0u; i < 8u; i++) {
        let w = weights[i / 4u][i % 4u];
        let s = look.scale[i / 4u][i % 4u];
        if w > 0.002 && s > 0.0 {
            let far = look.far[i];
            var d = vec3(0.5);
            if far.x > 0.0 {
                let f = xz * far.x;
                d = textureSampleGrad(far_maps, filtered, f, u32(far.y), dx * far.x, dy * far.x).rgb;
            }
            var c = textureSampleGrad(layers, filtered, xz * s, i, dx * s, dy * s).rgb;
            c = overlay(c, vec3(dot(d, look.far_channel[i].rgb)), far.w);
            detail += w * (c * look.inverse_mean[i].rgb - 1.0);
            var n = vec2(0.5);
            if look.inverse_mean[i].w > 0.5 {
                n = textureSampleGrad(layer_normals, filtered, xz * s, i, dx * s, dy * s).rg;
            }
            n = overlay(vec3(n, 0.5), vec3(d.rg, 0.5), far.z).xy;
            rg += w * (n - 0.5);
        }
    }
    return Surface(base * max(detail, vec3(0.0)), rg);
}
