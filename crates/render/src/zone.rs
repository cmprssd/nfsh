//! Draws a [`Scene`] on the GPU: its buffers and textures uploaded once, one instanced
//! draw per mesh section, lit by a time of day's [`Light`]; opaque draws first, then
//! the ground, cut out, then decals blended over them, then cars' windows. Each frame draws only the
//! placements whose box is in view ([`crate::cull`]). A scene split by zone
//! ([`Scene::zones`]) is drawn as a [`Part`] for each, with what they share once.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::ffi::CStr;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use ash::vk;
use frostbite::level::{Meets, Transform};
use frostbite::lighting::Lighting;
use frostbite::staging::Bytes;
use frostbite::terrain::GroundMap;
use frostbite::texture::{Kind, Texture, bc1_mean};

use crate::cull::{self, Bounds, Frustum};

use crate::Camera;
use crate::frame::{FRAMES_IN_FLIGHT, Inputs};
use crate::gpu::{Error, Gpu, Result, lock};
use crate::lamps::Lamp;
use crate::pieces::{Fill, Piece, Pieces};
use crate::resource::{Buffer, DEPTH_FORMAT, Image, LIGHT_FORMAT, Mip, Uploader};

/// The sun's shadow map's depth: 16 bits over a slice's few hundred metres is about a
/// centimetre, half the memory of the scene's.
const SHADOW_FORMAT: vk::Format = vk::Format::D16_UNORM;
use crate::scene::{self, Instance, Lods, Parallax, Scene, Shading};

const VERT: (&[u8], &CStr) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/zone.vs_main.spv")),
    c"vs_main",
);
/// The ground's shaders: its vertices carry weights where others have texture
/// coordinates.
const GROUND_VERT: (&[u8], &CStr) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/zone.vs_ground.spv")),
    c"vs_ground",
);
const GROUND: (&[u8], &CStr) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/zone.fs_ground.spv")),
    c"fs_ground",
);
/// The fragment shaders, opaque, cut out and decal, with their entry points.
const FRAG: (&[u8], &CStr) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/zone.fs_main.spv")),
    c"fs_main",
);
const CUTOUT: (&[u8], &CStr) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/zone.fs_cutout.spv")),
    c"fs_cutout",
);
const DECAL: (&[u8], &CStr) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/zone.fs_decal.spv")),
    c"fs_decal",
);
const GLASS: (&[u8], &CStr) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/zone.fs_glass.spv")),
    c"fs_glass",
);
/// The shore's breaking waves, drawn over the sea after the pass after the scene.
const SHORE_VERT: (&[u8], &CStr) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/zone.vs_shore.spv")),
    c"vs_shore",
);
const SHORE: (&[u8], &CStr) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/zone.fs_shore.spv")),
    c"fs_shore",
);
const ASPHALT: (&[u8], &CStr) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/zone.fs_asphalt.spv")),
    c"fs_asphalt",
);
/// The sun's shadow map's draws ([`ZoneRenderer::shadows`]): positions alone, and cut-outs'
/// alpha.
const SHADOW_VERT: (&[u8], &CStr) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/zone.vs_shadow.spv")),
    c"vs_shadow",
);
const SHADOW_CUT: (&[u8], &CStr) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/zone.fs_shadow_cut.spv")),
    c"fs_shadow_cut",
);
/// The pass after the scene: fog, tonemap and grading, once a pixel.
const POST_VERT: (&[u8], &CStr) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/zone.vs_post.spv")),
    c"vs_post",
);
const POST: (&[u8], &CStr) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/zone.fs_post.spv")),
    c"fs_post",
);

/// The pipelines, in the order they draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Pass {
    Opaque,
    Asphalt,
    Ground,
    Cutout,
    Decal,
    Glass,
    /// Drawn by [`ZoneRenderer::post`], over the sea it draws, not with the rest.
    Shore,
}

/// How many [`Pass`]es there are.
const PASSES: usize = Pass::Shore as usize + 1;

impl Pass {
    fn of(shading: &Shading) -> Self {
        match shading {
            Shading::Colour
            | Shading::Grey { .. }
            | Shading::Solid { .. }
            | Shading::Tint { .. }
            | Shading::Livery { .. }
            | Shading::Swatch
            | Shading::Tyre { .. }
            | Shading::Parallax(Parallax { cover: None, .. })
            | Shading::TerrainBlend
            | Shading::Paved { .. }
            | Shading::Trunk(_)
            | Shading::TwoLayer(_)
            | Shading::Lettered(_)
            | Shading::CopLight(_) => Self::Opaque,
            Shading::Asphalt(_) => Self::Asphalt,
            Shading::Ground | Shading::FarGround => Self::Ground,
            Shading::Cutout | Shading::Vista | Shading::Structure => Self::Cutout,
            Shading::Decal { .. }
            | Shading::Blend
            | Shading::Parallax(_)
            | Shading::CatEye { .. } => Self::Decal,
            Shading::Glass { .. } => Self::Glass,
            Shading::Shore => Self::Shore,
        }
    }
}

/// A draw's [`Shading`] as the fragment shader reads it (std140).
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct Look {
    /// Multiplies the colour; `w` is 1 when the colour is the texture's red as grey,
    /// 2 when it is this alone, 3 when it is under the texture by its alpha, 4 when
    /// the texture is a car's trim swatches ([`Shading::Swatch`]), 5 when it is a
    /// tyre's metal map and this its base colour ([`Shading::Tyre`]), 6 when it is a
    /// trunk's overlay ([`Shading::Trunk`]), 7 when it is a two-layer surface's
    /// foreground tint ([`Shading::TwoLayer`]), 8 when it is a lettered sign's panel's
    /// tint ([`Shading::Lettered`]).
    tint: [f32; 4],
    /// A decal's opacity: the texture's blue and alpha weighted by this's `x` and `y`
    /// (a [`Shading::Parallax`] blended, 1 in `z`: its alpha and its SMD's blue; 2 in
    /// `z` for [`Shading::CatEye`], whose `switch` is `opacity[0]`)…
    select: [f32; 4],
    /// …times `opacity[0]`. A window's tint ([`Shading::Glass`]) in `opacity[1]`; a
    /// decal's smoothness and its threshold ([`crate::scene::DecalWet`]) in `[1]` and `[2]`.
    opacity: [f32; 4],
    /// What a decal's texture's red is multiplied by: this when `w` is 1, else the
    /// vertex colour; `w` 2 for [`Shading::Blend`]: the texture's own colour, its
    /// opacity not weighed by the vertex colour. Asphalt's dirt's tint
    /// ([`crate::scene::Dirt`]).
    colour: [f32; 4],
    /// The ground's: each detail layer's scale (0 for none)…
    scale: [[f32; 4]; 2],
    /// …the inverse of its average colour, with 1 in `w` when it has a normal map…
    inverse_mean: [[f32; 4]; 8],
    /// …its far detail's scale (0 for none), layer in the far maps, and how much of
    /// it the normal and the colour take…
    far: [[f32; 4]; 8],
    /// …and which of its channels the colour takes (1 in that one).
    far_channel: [[f32; 4]; 8],
    /// Asphalt's ([`crate::scene::Asphalt`]; its clean layer's tint is `tint`): the damaged
    /// layer's tint (a decal's or manhole's standing water's colour, with 1 in `w`)…
    tint_bg: [f32; 4],
    /// …both layers' tiling (clean, damaged)…
    tiling: [f32; 4],
    /// …the layers' blend and the wheel paths' (offset, contrast each)…
    blend: [f32; 4],
    // A trunk's ([`Shading::Trunk`]) are in `tiling` (its tiling layer's, then its
    // fine relief's), `blend` (its relief kept and added, and 1 in `z` when its
    // tiling layer is blended in), `detail[0]` (its
    // break surface's tint, with 1 in `w` when that is mixed in) and `detail[1]` (the
    // break surface's tiling). A two-layer surface's ([`Shading::TwoLayer`]) are
    // in `tint_bg` (its background's tint where its alpha is 1, and in `w` the
    // foreground's opacity), `detail[0]` (that tint where its alpha is 0) and
    // `tiling.x` (the background's tiling). A lettered sign's ([`Shading::Lettered`])
    // are in `tint_bg` (its studs' and its letters' luminances, and 1 in `z` where its
    // mask weighs the tint) and `tiling` (the panel's tiling, then the fades).
    /// …the wheel paths' tint, with the bias both blends add in `w`…
    tyre_tint: [f32; 4],
    /// …the detail colours…
    detail: [[f32; 4]; 5],
    /// …and its edge ([`crate::scene::Edge`]): the shoulder's tiling, with 1 in `z`
    /// where the road gives way to the ground (1 in `w`: a verge giving way to it,
    /// [`Shading::TerrainBlend`]; 2 and 3: a [`Shading::Paved`], 3 `far`), or its dirt's ([`crate::scene::Dirt`]), with 2 in `z`…
    edge: [f32; 4],
    /// …the dirt's offset, contrast and paint boost (the edge's or the dirt's)…
    dirt: [f32; 4],
    /// …and where the ground map lies: its corner (x, z) and one over its size.
    ground_map: [f32; 4],
    /// A cut-out draw's: the alpha under which a pixel is not drawn, and 1 in `y`
    /// for [`Shading::Vista`]'s normals (blue stored, mirrored behind), 2 for
    /// [`Shading::Structure`]'s (z made up as 1 − xy), or
    /// [`Shading::Livery`]'s flakes; in `z` the livery's trim swatches (0 for none),
    /// and in `w` its paint's row.
    cut: [f32; 4],
    /// [`Shading::Parallax`]'s height (0 for none), steps face on and edge on, and
    /// neutral blue.
    parallax: [f32; 4],
    /// [`Shading::CopLight`]'s glow: by vertex colour channel, a colour with its
    /// luminance (cd/m²) in `w`; all 0 for none.
    glow: [[f32; 4]; 4],
}

/// Where each look starts in the looks buffer: a multiple of 256 bytes, the most any
/// device may need a dynamic uniform offset aligned to.
const LOOK_STRIDE: usize = size_of::<Look>().next_multiple_of(256);

impl Look {
    fn new(shading: &Shading) -> Self {
        let mut look = Self {
            tint: [1.0, 1.0, 1.0, 0.0],
            select: [0.0; 4],
            opacity: [1.0, 0.0, 0.0, 0.0],
            colour: [0.0; 4],
            scale: [[0.0; 4]; 2],
            inverse_mean: [[0.0; 4]; 8],
            far: [[0.0; 4]; 8],
            far_channel: [[0.0; 4]; 8],
            tint_bg: [0.0; 4],
            tiling: [0.0; 4],
            blend: [0.0; 4],
            tyre_tint: [0.0; 4],
            detail: [[0.0; 4]; 5],
            edge: [0.0; 4],
            dirt: [0.0; 4],
            ground_map: [0.0; 4],
            cut: [0.5, 0.0, 0.0, 0.0],
            parallax: [0.0; 4],
            glow: [[0.0; 4]; 4],
        };
        let rgb = |c: [f32; 3], w| [c[0], c[1], c[2], w];
        match *shading {
            Shading::Colour
            | Shading::Cutout
            | Shading::Ground
            | Shading::FarGround
            | Shading::Shore => {}
            Shading::TerrainBlend => look.edge[3] = 1.0,
            Shading::Paved { far } => look.edge[3] = if far { 3.0 } else { 2.0 },
            Shading::Grey { tint } => look.tint = rgb(tint, 1.0),
            Shading::Solid { colour } | Shading::Tint { colour } => look.tint = rgb(colour, 2.0),
            Shading::Swatch => look.tint = [1.0, 1.0, 1.0, 4.0],
            Shading::Tyre { colour } => look.tint = rgb(colour, 5.0),
            Shading::Livery {
                paint,
                swatches,
                row,
                flakes,
            } => {
                look.tint = rgb(paint, 3.0);
                look.cut[1] = f32::from(u8::from(flakes));
                look.cut[2] = swatches;
                look.cut[3] = row;
            }
            // The program cuts where alpha (0.76 + 0.24 noise) is under 0.585, the
            // noise a dither; at the noise's middle, alpha under 0.585 / 0.88.
            Shading::Vista => look.cut = [0.585 / 0.88, 1.0, 0.0, 0.0],
            // The program cuts where alpha − 0.5 is under 0.
            Shading::Structure => look.cut = [0.5, 2.0, 0.0, 0.0],
            Shading::Trunk(t) => {
                look.tint = rgb(t.tint, 6.0);
                let ([tu, tv], [du, dv]) = (t.tiling, t.detail_tiling);
                look.tiling = [tu, tv, du, dv];
                let on = |b: bool| f32::from(u8::from(b));
                look.blend = [t.relief[0], t.relief[1], on(t.blend), 0.0];
                look.detail[0] = rgb(t.break_tint, on(t.broken));
                look.detail[1] = [t.break_tiling[0], t.break_tiling[1], 0.0, 0.0];
            }
            Shading::TwoLayer(t) => {
                look.tint = rgb(t.foreground, 7.0);
                look.tint_bg = rgb(t.background[0], t.opacity);
                look.detail[0] = rgb(t.background[1], 0.0);
                look.tiling[0] = t.tiling;
            }
            Shading::Lettered(l) => {
                look.tint = rgb(l.tint, 8.0);
                look.tint_bg = [l.studs, l.far, f32::from(u8::from(l.masked)), 0.0];
                look.tiling = [l.tiling[0], l.tiling[1], l.fade[0], l.fade[1]];
            }
            Shading::Parallax(p) => {
                look.parallax = [p.height, p.steps[0], p.steps[1], p.neutral];
                look.tint = rgb(p.tint, 0.0);
                if let Some(c) = p.cover {
                    look.select = [c.select[0], c.select[1], 1.0, 0.0];
                    look.opacity[0] = c.opacity;
                    look.tint_bg = rgb(c.pool, 1.0);
                }
            }
            Shading::CopLight(c) => look.glow = c.glow(),
            Shading::CatEye { switch } => {
                look.select[2] = 2.0;
                look.opacity[0] = switch;
            }
            Shading::Asphalt(a) => {
                look.tint = rgb(a.tint[0], 1.0);
                look.tint_bg = rgb(a.tint[1], 0.0);
                let [[fu, fv], [bu, bv]] = a.tiling;
                look.tiling = [fu, fv, bu, bv];
                look.blend = [a.blend[0], a.blend[1], a.tyre[0], a.tyre[1]];
                look.tyre_tint = rgb(a.tyre_tint, a.bias);
                look.detail = a.detail.map(|c| rgb(c, 0.0));
                if let Some(e) = a.edge {
                    look.edge = [e.tiling[0], e.tiling[1], 1.0, 0.0];
                    look.dirt = rgb(e.dirt, 0.0);
                }
                if let Some(d) = a.dirt {
                    look.edge = [d.tiling[0], d.tiling[1], 2.0, 0.0];
                    look.dirt = rgb(d.height, 0.0);
                    look.colour = rgb(d.tint, 0.0);
                }
            }
            Shading::Glass { tint } => look.opacity[1] = tint,
            // By the texture's alpha, in its own colour.
            Shading::Blend => {
                look.select = [0.0, 1.0, 0.0, 0.0];
                look.colour = [1.0, 1.0, 1.0, 2.0];
            }
            Shading::Decal {
                select,
                opacity,
                colour,
                wet,
            } => {
                look.select = [select[0], select[1], 0.0, 0.0];
                look.opacity = [opacity, wet.smoothness, wet.threshold, 0.0];
                if let Some(pool) = wet.pool {
                    look.tint_bg = rgb(pool, 1.0);
                }
                if let Some(c) = colour {
                    look.colour = [c[0], c[1], c[2], 1.0];
                }
            }
        }
        look
    }
}

/// What moved since the last frame ([`ZoneRenderer::take_moves`]): instances by
/// their part's zone (`None`: what is in none) and index, moving lights by their index among
/// [`Scene::moving_lights`], and the models whose lights went out, by their origins.
#[derive(Debug, Default)]
pub struct Moves {
    pub instances: BTreeMap<(Option<u32>, usize), Instance>,
    pub lights: Vec<(usize, Lamp)>,
    pub put_out: Vec<[f32; 3]>,
    /// The times of day's fogs, all of them, when they changed ([`ZoneRenderer::set_fogs`]).
    pub fogs: Option<Vec<crate::fog::Fog>>,
}

/// The shader's push constants (128 bytes, the most Vulkan 1.3 guarantees).
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct Push {
    view_proj: [[f32; 4]; 4],
    eye: [f32; 4],
    sun: [f32; 4],
    /// The ground's light in `w`.
    sun_light: [f32; 4],
    /// The lamps' scale in `w` ([`Light::lamps`]).
    sky: [f32; 4],
}

// `eye.w` and `sun.w` carry the grading ([`Light::grade`]): the two times' LUTs as
// first + 4 × second, and the second's share.

/// A time of day's light, as the shader takes it: already exposed, so 1 is white
/// before the tonemap.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    /// Towards the sun.
    pub sun: [f32; 3],
    /// What a white surface facing the sun gives back of it.
    pub sun_light: [f32; 3],
    /// What the sky and the ground give back from above and below (grey below).
    pub sky: [f32; 3],
    pub ground: f32,
    /// What a lamp's illuminance (lux) is multiplied by to give a white surface's
    /// light: the exposure over π, while the lamps are on ([`lamps_on`]); 0 by day,
    /// so the shader skips them.
    pub lamps: f32,
    /// The colour grading: the two times of day whose LUTs ([`Scene::grades`]) are
    /// blended, and how much of the second (0: the first alone).
    pub grade: (u32, u32, f32),
    /// The water on the world, Heat's `WaterCycle` x ([`frostbite::weather::Weather::water`]):
    /// 0 dry, 1 in rain, 1.2 once it has stopped, under 2 (zone.wgsl, `water_shade`).
    pub wet: f32,
    /// Whether the sun casts shadows ([`ZoneRenderer::shadows`]): it is up and brighter
    /// than [`SHADOW_LUX`]; the moon casts none.
    pub shadows: bool,
}

/// The least sun (lux) that casts shadows: the low sun at dusk gives 800, the moon
/// well under 1.
pub const SHADOW_LUX: f32 = 100.0;

/// The sun's light on a white surface facing it at midday (170,000 lux at EV 15),
/// exposed: what the sky's light is measured against.
const MIDDAY_SUN: f32 = 170_000.0 / std::f32::consts::PI / (1.2 * 32_768.0);

/// The illuminance (lux) of ground lit brightly by a lamp, 3 m under a 26,000 lm
/// one: where that would not show, no lamp's light does.
const LAMP_LIT: f32 = 26_000.0 / std::f32::consts::PI / 9.0;

/// How much the lamps are on under a sun (or moon) of `lux`: fully at dusk and
/// night (up to 1,000 lux: the low sun gives 800), off by 10,000, between them
/// geometrically. Heat's zones route each lamp's colour and intensity from the
/// level as it runs (their interface values are not in the data), which is read as
/// the time of day switching them; this stands in until that logic is read.
pub fn lamps_on(lux: f32) -> f32 {
    if !lux.is_finite() {
        return 0.0;
    }
    (1.0 - (lux.max(1.0).log10() - 3.0)).clamp(0.0, 1.0)
}

impl Light {
    /// The sun is as bright as its illuminance makes a white diffuse surface
    /// (E / π), times the exposure. How bright the sky's light is has not been worked
    /// out (the sky's `LuminanceScale` is not in known units), so its colours are
    /// what it gives back under midday's sun, and the sky follows the sun from there:
    /// both times' skies scatter the sun (or moon) through the same atmosphere.
    pub fn new(l: &Lighting) -> Self {
        let exposed = l.sun_intensity / std::f32::consts::PI * l.exposure();
        let sky = exposed / MIDDAY_SUN;
        let g = l.ground_colour;
        let lamps = l.exposure() / std::f32::consts::PI * lamps_on(l.sun_intensity);
        Self {
            sun: l.sun_direction(),
            sun_light: l.sun_colour.map(|c| c * exposed),
            sky: l.sky_colour.map(|c| c * sky),
            ground: (g[0] + g[1] + g[2]) / 3.0 * sky,
            lamps: if LAMP_LIT * lamps < 0.5 / 255.0 {
                0.0
            } else {
                lamps
            },
            grade: (0, 0, 0.0),
            wet: 0.0,
            shadows: l.sun_intensity >= SHADOW_LUX && l.sun_direction()[1] > 0.0,
        }
    }
}

/// The Vulkan format with the same blocks (or pixels) as Heat's format `code`, where
/// it is worked out. Plain BC1 has no alpha; BC1 with 1-bit alpha keeps it.
pub fn vk_format(code: u32) -> Option<vk::Format> {
    use vk::Format as F;
    Some(match code {
        frostbite::texture::R8G8B8A8_SRGB => F::R8G8B8A8_SRGB,
        frostbite::texture::R8G8B8A8_UNORM => F::R8G8B8A8_UNORM,
        0x36 => F::BC1_RGB_UNORM_BLOCK,
        0x37 => F::BC1_RGB_SRGB_BLOCK,
        0x38 => F::BC1_RGBA_UNORM_BLOCK,
        0x39 => F::BC1_RGBA_SRGB_BLOCK,
        0x3C => F::BC3_UNORM_BLOCK,
        0x3D => F::BC3_SRGB_BLOCK,
        0x3E => F::BC4_UNORM_BLOCK,
        0x3F => F::BC5_UNORM_BLOCK,
        0x40 => F::BC6H_UFLOAT_BLOCK,
        0x42 => F::BC7_UNORM_BLOCK,
        0x43 => F::BC7_SRGB_BLOCK,
        _ => return None,
    })
}

/// The Vulkan format `texture` is sampled in, if it is worked out and this device
/// samples it with filtering.
pub fn sampled_format(gpu: &Gpu, texture: &Texture) -> std::result::Result<vk::Format, String> {
    let Some(format) = vk_format(texture.format) else {
        return Err(format!("format {:#04x} not worked out", texture.format));
    };
    let wanted =
        vk::FormatFeatureFlags::SAMPLED_IMAGE | vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR;
    let props = unsafe {
        gpu.instance
            .get_physical_device_format_properties(gpu.physical, format)
    };
    if !props.optimal_tiling_features.contains(wanted) {
        return Err(format!("{format:?} can't be sampled on this device"));
    }
    Ok(format)
}

/// Where each mip of a flat texture is in its chunk `data`, if they are all there.
pub fn mips(t: &Texture, data_len: usize) -> std::result::Result<Vec<Mip>, String> {
    if t.kind != Kind::Flat {
        return Err(format!("a {:?} texture, not a flat one", t.kind));
    }
    (0..t.mips())
        .map(|level| {
            let range = t
                .mip(level, 0)
                .filter(|r| r.end <= data_len)
                .ok_or_else(|| format!("mip {level} is past the chunk"))?;
            let (width, height) = t.mip_extent(level);
            Ok(Mip {
                offset: range.start as u64,
                width,
                height,
            })
        })
        .collect()
}

/// An array texture's chunk `data` laid out a layer after another, each with all its
/// mips (as [`Image::sampled_array`] takes them; the chunk holds a mip of every
/// layer after another): the first layer's mips, the layers, a layer's bytes, and
/// the bytes.
pub fn array_layers(
    t: &Texture,
    data: &[u8],
) -> std::result::Result<(Vec<Mip>, u32, u64, Vec<u8>), String> {
    if t.kind != Kind::Array || t.layers == 0 {
        return Err(format!(
            "a {:?} texture of {} layers, not an array",
            t.kind, t.layers
        ));
    }
    let mut bytes = Vec::new();
    let mut first = None;
    for layer in 0..t.layers {
        let (flat, b) = t
            .layer(data, layer)
            .ok_or_else(|| format!("layer {layer} is past the chunk"))?;
        if first.is_none() {
            first = Some(mips(&flat, b.len())?);
        }
        bytes.extend_from_slice(&b);
    }
    let layer_bytes = bytes.len() as u64 / u64::from(t.layers);
    Ok((
        first.unwrap_or_default(),
        u32::from(t.layers),
        layer_bytes,
        bytes,
    ))
}

/// A texture's name, its header and its chunk's bytes.
pub type Loaded = (String, Texture, Bytes);

/// A ground detail layer's textures: its diffuse map, and its normal map if it has
/// one ([`crate::scene::Detail`]).
pub struct DetailTextures {
    pub diffuse: frostbite::Result<Loaded>,
    pub normal: Option<frostbite::Result<Loaded>>,
}

/// The ground's detail as the shader takes it: each slot's scale, its average
/// colour's inverse with whether it has a normal map, and its far detail and the
/// channel of it the colour takes ([`Look`]).
type DetailLook = ([[f32; 4]; 2], [[f32; 4]; 8], [[f32; 4]; 8], [[f32; 4]; 8]);

pub struct ZoneRenderer {
    gpu: Arc<Gpu>,
    /// One per [`Pass`], in its order.
    pipelines: [vk::Pipeline; PASSES],
    /// The sun's shadow map's: what is solid, and cut-outs ([`ZoneRenderer::shadows`]).
    shadow_pipelines: [vk::Pipeline; 2],
    layout: vk::PipelineLayout,
    /// What makes its parts, and the layouts all is drawn with.
    maker: Maker,
    lamps: Option<Lamps>,
    /// The pass after the scene ([`ZoneRenderer::post`]): its pipeline, and its set
    /// (the scene's light and depth), with the views it was last written with.
    post_pipeline: vk::Pipeline,
    post_set: vk::DescriptorSet,
    post_inputs: Mutex<Option<Inputs>>,
    /// The sea the pass after draws ([`crate::sea`]): its map and its tint's,
    /// ripples', the shore's and its mask's images (grey for one not made), bound in the post set; and the seconds
    /// its ripples have drifted for ([`ZoneRenderer::set_clock`]), as f32 bits.
    _sea: Option<(Buffer, [Arc<Image>; 5])>,
    clock: AtomicU32,
    /// The sun's shadow slices drawn in earlier frames, and how many frames have drawn
    /// shadows ([`crate::shadow::schedule`]).
    shadows_kept: Mutex<(
        [Option<crate::shadow::Cascade>; crate::shadow::CASCADES],
        u64,
    )>,
    pool: vk::DescriptorPool,
    /// The scene's zones' ([`Scene::zones`]), after one for what is in none (the cars),
    /// whose instances are those that move; that one alone when none is in a zone.
    /// With them those that came since ([`ZoneMaker`]), each with its zone.
    parts: Vec<(Option<u32>, Part)>,
    /// The parts' textures, by partition, and ground details, for a [`ZoneMaker`].
    textures: HashMap<[u8; 16], Weak<Image>>,
    details: Vec<(Vec<scene::Detail>, Weak<GroundDetail>)>,
    /// The zones coming, with a [`ZoneMaker`].
    coming: Option<Coming>,
    /// The frames recorded so far, and what was last drawn at each, kept until no frame
    /// in flight reads it.
    frame: AtomicU64,
    retired: Vec<(u64, Trash)>,
    /// Instances moved since the last [`ZoneRenderer::upload_moves`], by index.
    moved: BTreeMap<(Option<u32>, usize), Instance>,
    /// The moving lights moved since the last upload, by their index among them.
    moved_lights: Vec<(usize, Lamp)>,
    /// The models whose lights went out since then, by their origins.
    put_out: Vec<[f32; 3]>,
    /// The times' fogs set since then.
    fogs: Option<Vec<crate::fog::Fog>>,
    /// Textures drawn grey, with why.
    pub missing: Vec<(String, String)>,
    /// The pixels uploaded, in bytes, and the time their images took to make and fill.
    pub texture_bytes: u64,
    pub texture_upload: Duration,
}

/// The sets' layouts, shared with the thread that makes the zones that stream.
struct Layouts {
    gpu: Arc<Gpu>,
    sampler: vk::Sampler,
    /// The shadow map's: a depth test, between texels ([`crate::shadow`]).
    shadow_test: vk::Sampler,
    /// A draw's images ([`ImageSet`]).
    set: vk::DescriptorSetLayout,
    /// The looks' set: one dynamic uniform buffer.
    look: vk::DescriptorSetLayout,
    /// The lamps' set ([`Lamps`]).
    lamp: vk::DescriptorSetLayout,
    post: vk::DescriptorSetLayout,
}

impl Drop for Layouts {
    fn drop(&mut self) {
        // Destroying a null handle does nothing, so half-made ones are fine.
        let d = &self.gpu.device;
        unsafe {
            for l in [self.set, self.look, self.lamp, self.post] {
                d.destroy_descriptor_set_layout(l, None);
            }
            d.destroy_sampler(self.sampler, None);
            d.destroy_sampler(self.shadow_test, None);
        }
    }
}

/// What the lamps' set binds besides the lamps: the times of day's fogs and local light,
/// their grading and the fogs' gradients.
struct TimesOfDay {
    buffers: [Arc<Buffer>; 2],
    /// Each fog's sky gradient made (one a fog, in the buffer's order); a fog whose
    /// gradient didn't make it in takes the light in the air.
    gradients_made: Vec<bool>,
    grades: Image,
    gradients: Image,
    /// The puddles' noise ([`crate::scene::WATER_NOISE`]), one layer.
    water_noise: Image,
    /// The sun's shadows: what the shaders read of them ([`crate::shadow::Shadows`]),
    /// and their map, drawn each frame ([`ZoneRenderer::shadows`]).
    shadows: Buffer,
    shadow_map: Image,
}

/// The zones' lights as one, their grid ([`crate::lamps`]) and their set.
struct Lamps {
    gpu: Arc<Gpu>,
    pool: vk::DescriptorPool,
    set: vk::DescriptorSet,
    buffers: [Arc<Buffer>; 2],
    /// Where the moving lights start in the lamps buffer, and how many there are.
    moving: (usize, usize),
    /// The model each of the zones' lights is part of ([`crate::lamps::models`]).
    models: Vec<[f32; 3]>,
    times: Arc<TimesOfDay>,
    /// The IES profiles the lights may name, the scene's: zones that come later use them.
    profiles: Arc<crate::lamps::Profiles>,
}

impl Drop for Lamps {
    fn drop(&mut self) {
        unsafe { self.gpu.device.destroy_descriptor_pool(self.pool, None) };
    }
}

/// The ground's detail layers' diffuse, normal and far detail maps (texture arrays), and
/// how they are drawn.
struct GroundDetail {
    images: [Arc<Image>; 3],
    look: DetailLook,
}

/// What makes parts: the layouts their sets are of, the grey image for what has no
/// texture, and what its uploads came to.
struct Maker {
    layouts: Arc<Layouts>,
    grey: Option<Arc<Image>>,
    missing: Vec<(String, String)>,
    texture_bytes: u64,
    texture_upload: Duration,
}

/// The renderer's end of a [`ZoneMaker`].
struct Coming {
    pieces: Receiver<Piece<Arrival>>,
    /// Gives the pieces' staging memory back.
    back: SyncSender<Buffer>,
    /// The next piece, and whether a frame has recorded it.
    next: Option<Piece<Arrival>>,
    recorded: AtomicBool,
    /// Those recorded, each with the last frame that may be copying from it.
    flying: Vec<(u64, Piece<Arrival>)>,
}

/// A zone whose last piece this is, and the lamps with its own.
struct Arrival {
    zone: u32,
    part: Part,
    lamps: Lamps,
}

/// What no frame draws any more: to be dropped off the frame loop's thread, which freeing
/// a zone would hold up.
pub struct Trash {
    _part: Option<Part>,
    _lamps: Option<Lamps>,
}

/// A zone made ([`ZoneMaker::make`]): what was drawn grey, with why, and what it takes in
/// the GPU's memory, in bytes: without textures, those no zone drawn had, and its ground
/// detail's, 0 when a zone drawn has the same.
#[derive(Debug, Default, PartialEq)]
pub struct Made {
    pub missing: Vec<(String, String)>,
    pub bytes: u64,
    pub texture_bytes: u64,
    pub detail_bytes: u64,
}

/// Makes zones for a [`ZoneRenderer`] on a thread of its own: their textures and buffers
/// go up a piece a frame ([`crate::pieces`]), then the zone is drawn.
pub struct ZoneMaker {
    maker: Maker,
    pieces: Pieces<Arrival>,
    /// The textures of the zones drawn, by partition: a zone takes those that are there.
    textures: HashMap<[u8; 16], Weak<Image>>,
    /// The ground details of the zones drawn.
    details: Vec<(Vec<scene::Detail>, Weak<GroundDetail>)>,
    /// Each zone's lights, and those that move.
    lights: Vec<(u32, Vec<frostbite::lights::Light>)>,
    moving: Vec<frostbite::lights::Light>,
    times: Arc<TimesOfDay>,
    profiles: Arc<crate::lamps::Profiles>,
}

/// What draws one zone of the scene, or what is in none: all that comes and goes with
/// it. Its pipelines, textures and lights are the [`ZoneRenderer`]'s.
struct Part {
    gpu: Arc<Gpu>,
    pool: vk::DescriptorPool,
    /// One per combination of images the draws use ([`ImageSet`]).
    sets: Vec<vk::DescriptorSet>,
    look_set: vk::DescriptorSet,
    /// By pass; opaque and cut out draws sorted by their images, decals in the
    /// scene's order, so the later of two overlapping decals is drawn over the
    /// earlier.
    draws: Vec<PartDraw>,
    /// Where each [`Pass`]'s draws are in `draws`.
    passes: [Range<usize>; PASSES],
    /// Each instance's box in world space, for culling ([`cull::instance_bounds`]).
    bounds: Vec<Option<Bounds>>,
    /// Each instance's LODs ([`Scene::lods`]), as many as its boxes.
    lods: Vec<Lods>,
    /// Those that break, as placed ([`ZoneRenderer::fell`]).
    breaks: Vec<Breaks>,
    /// The instances held for what they break into ([`ZoneRenderer::place_shard`]).
    shards: Vec<Shard>,
    /// `None` when it draws nothing (Vulkan has no empty buffers to bind).
    buffers: Option<[Arc<Buffer>; 10]>,
    /// The looks, each at a multiple of [`LOOK_STRIDE`].
    looks: Option<Arc<Buffer>>,
    /// The ground's map (a texture array), and its size in bytes.
    map: Arc<Image>,
    map_bytes: u64,
    /// The images its sets bind, shared with the other zones that draw them.
    images: Vec<Arc<Image>>,
    detail: Arc<GroundDetail>,
}

/// What recording a [`scene::Draw`] reads of it, every frame and for every draw in the part,
/// seen or not: small, so that going over them stays in the CPU's cache.
struct PartDraw {
    first_index: u32,
    index_count: u32,
    vertex_offset: i32,
    first_instance: u32,
    instance_count: u32,
    /// Its look's offset in the looks buffer.
    look: u32,
    /// Its images, in [`Part::sets`].
    set: u32,
    lod: u8,
    /// Whether it casts the sun's shadow: what is solid and cut-outs, not the ground,
    /// roads, decals, windows or far vegetation's cards.
    casts: bool,
}

/// An instance that breaks, where it was placed and its box there.
struct Breaks {
    index: usize,
    standing: Transform,
    bounds: Option<Bounds>,
}

impl Breaks {
    fn origin(&self) -> [f32; 3] {
        self.standing.trans
    }

    /// Those of `scene`, whose instances have the boxes `bounds`.
    fn of(scene: &Scene, bounds: &[Option<Bounds>]) -> Vec<Self> {
        let breaks = scene.meets.iter().zip(&scene.instances).zip(bounds);
        (breaks.enumerate())
            .filter(|(_, ((meets, _), _))| matches!(meets, Meets::Breaks(_)))
            .map(|(index, ((_, instance), bounds))| Self {
                index,
                standing: scene::transform(instance),
                bounds: *bounds,
            })
            .collect()
    }
}

/// An instance held for a piece of something broken ([`Meets::Piece`]): which pieces
/// blueprint's, which of its parts, and its box in its own space.
struct Shard {
    index: usize,
    pieces: [u8; 16],
    part: u16,
    local: Option<Bounds>,
}

impl Shard {
    /// Those of `scene`, in its order.
    fn of(scene: &Scene) -> Vec<Self> {
        let mut local: HashMap<([u8; 16], u16), Option<Bounds>> = HashMap::new();
        (scene.meets.iter().enumerate())
            .filter_map(|(index, m)| match *m {
                Meets::Piece { pieces, part } => Some(Self {
                    index,
                    pieces,
                    part,
                    local: *(local.entry((pieces, part)))
                        .or_insert_with(|| cull::local_bounds(scene, index)),
                }),
                _ => None,
            })
            .collect()
    }
}

impl Part {
    /// What it takes in the GPU's memory, in bytes, without the textures it shares.
    fn bytes(&self) -> u64 {
        let buffers = self.buffers.iter().flatten().chain(&self.looks);
        buffers.map(|b| b.size).sum::<u64>() + self.map_bytes
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        unsafe { self.gpu.device.destroy_descriptor_pool(self.pool, None) };
    }
}

/// Each of the texture uploader's two staging halves, in bytes: a texture larger than
/// this goes up on its own.
const UPLOAD_HALF: u64 = 32 << 20;

/// A draw's images, as indices into those its part is made with: its colour (binding 0),
/// asphalt's other layers (bindings 2 to 7) and its normal map (10), grey (a flat
/// normal) where it has none. Every set also binds the ground's map (8) and detail
/// layers' diffuse (9), normal (11) and far detail maps (12).
type ImageSet = [usize; 8];

/// The bindings of an [`ImageSet`]'s images.
const SET_BINDINGS: [u32; 8] = [0, 2, 3, 4, 5, 6, 7, 10];

pub(crate) fn shader_module(gpu: &Gpu, spirv: &[u8]) -> Result<vk::ShaderModule> {
    let words = ash::util::read_spv(&mut std::io::Cursor::new(spirv))
        .map_err(|e| Error(format!("bad SPIR-V: {e}")))?;
    Ok(unsafe {
        gpu.device
            .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None)?
    })
}

/// Each of `0..count` once: those in `order` first, as `order` has them, then the rest
/// in turn; indices out of range or repeated are passed over.
fn load_order(order: &[usize], count: usize) -> Vec<usize> {
    let mut seen = vec![false; count];
    let mut out = Vec::with_capacity(count);
    for i in order.iter().copied().chain(0..count) {
        if i < count && !seen[i] {
            seen[i] = true;
            out.push(i);
        }
    }
    out
}

impl Layouts {
    fn new(gpu: &Arc<Gpu>) -> Result<Self> {
        let d = &gpu.device;
        // As the renderer: whatever was made is destroyed by its Drop on failure.
        let mut r = Self {
            gpu: gpu.clone(),
            sampler: vk::Sampler::null(),
            shadow_test: vk::Sampler::null(),
            set: vk::DescriptorSetLayout::null(),
            look: vk::DescriptorSetLayout::null(),
            lamp: vk::DescriptorSetLayout::null(),
            post: vk::DescriptorSetLayout::null(),
        };
        let mut sampler = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
            .address_mode_u(vk::SamplerAddressMode::REPEAT)
            .address_mode_v(vk::SamplerAddressMode::REPEAT)
            .address_mode_w(vk::SamplerAddressMode::REPEAT)
            .max_lod(vk::LOD_CLAMP_NONE);
        if let Some(max) = gpu.max_anisotropy {
            sampler = sampler.anisotropy_enable(true).max_anisotropy(max.min(8.0));
        }
        r.sampler = unsafe { d.create_sampler(&sampler, None)? };
        // Lit where the tested depth is as near the sun as the map's or nearer (the
        // map's depth is 1 nearest it); outside the map, lit.
        let shadow_test = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_BORDER)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_BORDER)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_BORDER)
            .border_color(vk::BorderColor::FLOAT_OPAQUE_BLACK)
            .compare_enable(true)
            .compare_op(vk::CompareOp::GREATER_OR_EQUAL);
        r.shadow_test = unsafe { d.create_sampler(&shadow_test, None)? };
        let samplers = [r.sampler];
        let image = |binding| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(binding)
                .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT)
        };
        let bindings = [
            image(0),
            vk::DescriptorSetLayoutBinding::default()
                .binding(1)
                .descriptor_type(vk::DescriptorType::SAMPLER)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT)
                .immutable_samplers(&samplers),
            image(2),
            image(3),
            image(4),
            image(5),
            image(6),
            image(7),
            image(8),
            image(9),
            image(10),
            image(11),
            image(12),
        ];
        r.set = unsafe {
            d.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                None,
            )?
        };
        let look_bindings = [vk::DescriptorSetLayoutBinding::default()
            .binding(0)
            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::FRAGMENT)];
        r.look = unsafe {
            d.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&look_bindings),
                None,
            )?
        };
        let storage = |binding| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(binding)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT)
        };
        let image = |binding| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(binding)
                .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT)
        };
        let shadow_tests = [r.shadow_test];
        let lamp_bindings = [
            storage(0),
            storage(1),
            storage(3),
            storage(5),
            storage(6),
            image(2),
            image(4),
            image(7),
            image(9),
            vk::DescriptorSetLayoutBinding::default()
                .binding(8)
                .descriptor_type(vk::DescriptorType::SAMPLER)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT)
                .immutable_samplers(&shadow_tests),
        ];
        r.lamp = unsafe {
            d.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&lamp_bindings),
                None,
            )?
        };
        // The scene's light and depth; the sea's map, tint and ripples, the shore's
        // waves' frames and foam, and the sea's mask (crate::sea).
        let post_bindings = [
            image(0),
            image(1),
            storage(2),
            image(3),
            image(4),
            image(5),
            image(6),
            image(7),
        ];
        r.post = unsafe {
            d.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&post_bindings),
                None,
            )?
        };
        Ok(r)
    }
}

impl ZoneRenderer {
    /// Uploads `scene` and its textures, each from `load` (by `TextureAsset`
    /// partition), and the ground's detail layers' textures `detail` (one per
    /// [`Scene::detail`]) and their far detail maps `far` (one per
    /// [`crate::scene::far_maps`]), and makes the pipelines for drawing into
    /// `color_format` (the scene's draws into [`LIGHT_FORMAT`], the pass after them
    /// into `color_format`). The scene's textures load in the order of their indices in
    /// `order` (the packs' order, for a disk's sake), then those it leaves out in the
    /// scene's order. A texture that can't be loaded or sampled is drawn grey, a
    /// detail layer's left out, and listed in `missing`.
    pub fn new(
        gpu: &Arc<Gpu>,
        scene: &Scene,
        color_format: vk::Format,
        mut load: impl FnMut(&[u8; 16]) -> frostbite::Result<Loaded>,
        order: &[usize],
        detail: Vec<DetailTextures>,
        far: Vec<frostbite::Result<Loaded>>,
    ) -> Result<Self> {
        let d = &gpu.device;
        // Everything is made into `r`, so whatever was made is destroyed by its Drop
        // if a later step fails.
        let mut r = Self {
            gpu: gpu.clone(),
            pipelines: [vk::Pipeline::null(); PASSES],
            shadow_pipelines: [vk::Pipeline::null(); 2],
            layout: vk::PipelineLayout::null(),
            maker: Maker {
                layouts: Arc::new(Layouts::new(gpu)?),
                grey: None,
                missing: Vec::new(),
                texture_bytes: 0,
                texture_upload: Duration::ZERO,
            },
            lamps: None,
            post_pipeline: vk::Pipeline::null(),
            post_set: vk::DescriptorSet::null(),
            post_inputs: Mutex::new(None),
            _sea: None,
            clock: AtomicU32::new(0),
            shadows_kept: Mutex::new(([None; crate::shadow::CASCADES], 0)),
            pool: vk::DescriptorPool::null(),
            parts: Vec::new(),
            textures: HashMap::new(),
            details: Vec::new(),
            coming: None,
            frame: AtomicU64::new(0),
            retired: Vec::new(),
            moved: BTreeMap::new(),
            moved_lights: Vec::new(),
            fogs: None,
            put_out: Vec::new(),
            missing: Vec::new(),
            texture_bytes: 0,
            texture_upload: Duration::ZERO,
        };
        let ranges = [vk::PushConstantRange {
            stage_flags: vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
            offset: 0,
            size: size_of::<Push>() as u32,
        }];
        let l = r.maker.layouts.clone();
        let set_layouts = [l.set, l.look, l.lamp, l.post];
        r.layout = unsafe {
            d.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(&set_layouts)
                    .push_constant_ranges(&ranges),
                None,
            )?
        };
        for (at, (fragment, pass)) in [
            (FRAG, Pass::Opaque),
            (ASPHALT, Pass::Asphalt),
            (GROUND, Pass::Ground),
            (CUTOUT, Pass::Cutout),
            (DECAL, Pass::Decal),
            (GLASS, Pass::Glass),
            (SHORE, Pass::Shore),
        ]
        .into_iter()
        .enumerate()
        {
            // The shore is drawn over the graded frame, after the pass after the scene.
            let format = if pass == Pass::Shore {
                color_format
            } else {
                LIGHT_FORMAT
            };
            r.pipelines[at] = pipeline(gpu, r.layout, format, fragment, pass)?;
        }
        r.post_pipeline = post_pipeline(gpu, r.layout, color_format)?;
        r.shadow_pipelines = [
            shadow_pipeline(gpu, r.layout, None)?,
            shadow_pipeline(gpu, r.layout, Some(SHADOW_CUT))?,
        ];

        // Grey (0.5, as linear values) for what has no texture.
        let grey = Mip {
            offset: 0,
            width: 1,
            height: 1,
        };
        let grey = Image::sampled(
            gpu,
            vk::Format::R8G8B8A8_UNORM,
            &[grey],
            &[128, 128, 128, 255],
        )?;
        r.maker.grey = Some(Arc::new(grey));
        // Declared after `r`, so dropped first on failure: it waits for its copies
        // before their images go.
        let mut uploader = Uploader::new(gpu, UPLOAD_HALF)?;
        // The ground's detail first: read first, it would otherwise hold the start of
        // the staging ring (`Bytes::Staged`) while the scene's textures go up.
        let detail =
            Arc::new((r.maker).upload_detail(&mut uploader, &scene.detail, detail, far)?);
        let maker = &mut r.maker;
        let textures = maker.textures(
            &mut uploader,
            &scene.textures,
            order,
            &mut r.textures,
            &mut load,
        );
        (r.details).push((scene.detail.clone(), Arc::downgrade(&detail)));
        // Each part's own copy of its share of the scene, made on a thread one ahead of
        // the upload, goes once it is uploaded.
        std::thread::scope(|s| -> Result<()> {
            let (made, parts) = std::sync::mpsc::sync_channel(0);
            s.spawn(move || {
                if scene.zones.is_empty() {
                    let _ = made.send((None, Cow::Borrowed(scene)));
                    return;
                }
                let zones = scene::zones(scene).into_iter().map(Some);
                for zone in std::iter::once(None).chain(zones) {
                    // The upload failed: no more are wanted.
                    if made
                        .send((zone, Cow::Owned(scene::part(scene, zone))))
                        .is_err()
                    {
                        return;
                    }
                }
            });
            for (zone, own) in parts {
                let part = (r.maker).part(&mut uploader, &own, &textures, detail.clone())?;
                r.parts.push((zone, part));
            }
            Ok(())
        })?;
        let start = Instant::now();
        uploader.finish()?;
        r.maker.texture_upload += start.elapsed();

        // The scene's light and depth for the pass after, and the sea it draws.
        let sizes = [
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::SAMPLED_IMAGE,
                descriptor_count: 7,
            },
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::STORAGE_BUFFER,
                descriptor_count: 1,
            },
        ];
        (r.pool, r.post_set) = set_of(gpu, l.post, &sizes)?;
        r._sea = Some(r.maker.sea(r.post_set, scene.sea.as_ref(), &mut load)?);

        // The lamps: always a set, with one dark light where the zone has none; and
        // the times' fogs beside them, with no fog where there are none.
        let mut fogs = if scene.fogs.is_empty() {
            vec![crate::fog::Fog::NONE]
        } else {
            scene.fogs.clone()
        };
        // Their sky gradients, a layer each; a fog whose gradient didn't make it in
        // takes the light in the air.
        let loaded: Vec<Option<Loaded>> = (0..fogs.len())
            .map(|i| {
                let guid = scene.fog_gradients.get(i).copied().flatten()?;
                fogs[i].sky[2].gt(&0.0).then_some(())?;
                load(&guid)
                    .map_err(|e| r.maker.missing.push(("fog gradient".into(), e.0)))
                    .ok()
            })
            .collect();
        let (gradients, made) = crate::fog::gradients(gpu, &loaded, &mut r.maker.missing)?;
        for (fog, &made) in fogs.iter_mut().zip(&made) {
            if !made {
                fog.sky[2] = 0.0;
            }
        }
        // The puddles' noise, made as a gradient is: one layer, its top mip, black for none.
        let noise = scene.water_noise.and_then(|guid| {
            load(&guid)
                .map_err(|e| r.maker.missing.push(("water noise".into(), e.0)))
                .ok()
        });
        let (water_noise, _) = crate::fog::gradients(gpu, &[noise], &mut r.maker.missing)?;
        // The times' local light grids, one unlit point where there are none.
        let local: &[[f32; 4]] = if scene.local_light.is_empty() {
            &[[0.0; 4]]
        } else {
            &scene.local_light
        };
        let usage = vk::BufferUsageFlags::STORAGE_BUFFER;
        let none = crate::shadow::Shadows::of(None, [0.0; 3]);
        let [fogs, local, shadows] = Buffer::upload_all(
            gpu,
            [
                (usage, bytemuck::cast_slice(&fogs)),
                (usage, bytemuck::cast_slice(local)),
                (usage, bytemuck::bytes_of(&none)),
            ],
        )?;
        let buffers = [fogs, local];
        let times = TimesOfDay {
            buffers: buffers.map(Arc::new),
            gradients_made: made,
            grades: crate::grade::image(gpu, &scene.grades)?,
            gradients,
            water_noise,
            shadows,
            shadow_map: Image::new(
                gpu,
                vk::Extent2D {
                    width: 2 * crate::shadow::TILE,
                    height: 2 * crate::shadow::TILE,
                },
                SHADOW_FORMAT,
                vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED,
                vk::ImageAspectFlags::DEPTH,
            )?,
        };
        // Its map ready to be read before any frame draws it (no shader tests it while
        // the sun casts none).
        gpu.submit_and_wait(|cmd| {
            use vk::ImageLayout as L;
            let to_read = [crate::resource::barrier(
                times.shadow_map.image,
                vk::ImageAspectFlags::DEPTH,
                (
                    L::UNDEFINED,
                    vk::PipelineStageFlags2::NONE,
                    vk::AccessFlags2::NONE,
                ),
                (
                    L::DEPTH_STENCIL_READ_ONLY_OPTIMAL,
                    vk::PipelineStageFlags2::FRAGMENT_SHADER,
                    vk::AccessFlags2::SHADER_SAMPLED_READ,
                ),
            )];
            unsafe {
                d.cmd_pipeline_barrier2(
                    cmd,
                    &vk::DependencyInfo::default().image_memory_barriers(&to_read),
                );
            }
        })?;
        let lamps = Lamps::new(
            &l,
            &scene.lights,
            &scene.moving_lights,
            Arc::new(times),
            Arc::new(crate::lamps::Profiles::new(&scene.profiles)),
            |data| Ok(Buffer::upload_all(gpu, data)?.map(Arc::new)),
        )?;
        r.lamps = Some(lamps);
        r.missing = std::mem::take(&mut r.maker.missing);
        (r.texture_bytes, r.texture_upload) = (r.maker.texture_bytes, r.maker.texture_upload);
        Ok(r)
    }

    /// What makes zones to draw beside `scene`'s, on a thread of its own, each then taken
    /// in by [`Self::advance`]. `lights` are `scene`'s, by the zone they go with
    /// ([`Scene::zones`]). One maker a renderer: a second takes the first's place.
    pub fn zone_maker(
        &mut self,
        scene: &Scene,
        lights: Vec<(u32, Vec<frostbite::lights::Light>)>,
    ) -> Result<ZoneMaker> {
        let lamps = (self.lamps.as_ref()).ok_or_else(|| Error("no lamps".into()))?;
        // One piece waits while the last is in flight; the thread fills the next.
        let (send, pieces) = sync_channel(1);
        let (back, returned) = sync_channel(crate::pieces::STAGINGS);
        self.coming = Some(Coming {
            pieces,
            back,
            next: None,
            recorded: AtomicBool::new(false),
            flying: Vec::new(),
        });
        Ok(ZoneMaker {
            maker: Maker {
                layouts: self.maker.layouts.clone(),
                grey: self.maker.grey.clone(),
                missing: Vec::new(),
                texture_bytes: 0,
                texture_upload: Duration::ZERO,
            },
            pieces: Pieces::new(&self.gpu, send, returned),
            textures: self.textures.clone(),
            details: self.details.clone(),
            lights,
            moving: scene.moving_lights.clone(),
            times: lamps.times.clone(),
            profiles: lamps.profiles.clone(),
        })
    }

    /// Goes on with the zone that is coming, once a frame before it is recorded: the next
    /// piece is taken for [`Self::upload_moves`] to record, and a zone whose last was
    /// recorded is drawn from this frame on. Never waits. The zone that came, if one did,
    /// and what no frame in flight reads any more, to be dropped on another thread.
    pub fn advance(&mut self) -> (Option<u32>, Vec<Trash>) {
        let frame = *self.frame.get_mut();
        let mut came = None;
        if let Some(c) = &mut self.coming {
            if *c.recorded.get_mut()
                && let Some(mut piece) = c.next.take()
            {
                *c.recorded.get_mut() = false;
                if let Some(Arrival { zone, part, lamps }) = piece.done.take() {
                    self.parts.push((Some(zone), part));
                    let before = self.lamps.replace(lamps);
                    self.retired.push((frame, Trash::of(None, before)));
                    came = Some(zone);
                }
                c.flying.push((frame, piece));
            }
            while let Some(i) = c.flying.iter().position(|(at, _)| done(*at, frame)) {
                // The maker is gone: its memory goes here.
                let _ = c.back.try_send(c.flying.swap_remove(i).1.into_staging());
            }
            if c.next.is_none() {
                c.next = c.pieces.try_recv().ok();
            }
        }
        let mut trash = Vec::new();
        while let Some(i) = self.retired.iter().position(|(at, _)| done(*at, frame)) {
            trash.push(self.retired.swap_remove(i).1);
        }
        (came, trash)
    }

    /// Draws the zone `zone` no more ([`Scene::zones`], or one that came): its memory
    /// comes back from [`Self::advance`] once no frame in flight reads it. Its lights go
    /// with the next zone's coming, which makes their grid again.
    pub fn drop_zone(&mut self, zone: u32) {
        let frame = *self.frame.get_mut();
        while let Some(i) = self.parts.iter().position(|(z, _)| *z == Some(zone)) {
            let (_, part) = self.parts.remove(i);
            self.retired.push((frame, Trash::of(Some(part), None)));
        }
    }

    /// The GPU memory allocated, and all it has ([`Gpu::room`]).
    pub fn room(&self) -> (u64, u64) {
        self.gpu.room()
    }

    /// The zones drawn, in the order they are.
    pub fn zones(&self) -> impl Iterator<Item = u32> {
        self.parts.iter().filter_map(|(z, _)| *z)
    }
}

/// Whether no frame in flight reads what the `at`th was the last to, the `frame`th being
/// the last recorded: it waited for the one [`FRAMES_IN_FLIGHT`] before it to be done.
fn done(at: u64, frame: u64) -> bool {
    frame >= at + FRAMES_IN_FLIGHT as u64
}

/// A descriptor set of `layout` and the pool of `sizes` it is alone in.
fn set_of(
    gpu: &Gpu,
    layout: vk::DescriptorSetLayout,
    sizes: &[vk::DescriptorPoolSize],
) -> Result<(vk::DescriptorPool, vk::DescriptorSet)> {
    let d = &gpu.device;
    let info = vk::DescriptorPoolCreateInfo::default()
        .max_sets(1)
        .pool_sizes(sizes);
    let layouts = [layout];
    unsafe {
        let pool = d.create_descriptor_pool(&info, None)?;
        let info = vk::DescriptorSetAllocateInfo::default()
            .descriptor_pool(pool)
            .set_layouts(&layouts);
        match d.allocate_descriptor_sets(&info) {
            Ok(sets) => Ok((pool, sets[0])),
            Err(e) => {
                d.destroy_descriptor_pool(pool, None);
                Err(e.into())
            }
        }
    }
}

impl Trash {
    fn of(part: Option<Part>, lamps: Option<Lamps>) -> Self {
        Self {
            _part: part,
            _lamps: lamps,
        }
    }
}

impl Lamps {
    /// The lights of `lit` ([`crate::lamps::grid`]) and those that move after them, their
    /// buffers made by `upload`, with what `times` binds beside them.
    fn new(
        layouts: &Layouts,
        lit: &[frostbite::lights::Light],
        moving: &[frostbite::lights::Light],
        times: Arc<TimesOfDay>,
        profiles: Arc<crate::lamps::Profiles>,
        upload: impl FnOnce([(vk::BufferUsageFlags, &[u8]); 2]) -> Result<[Arc<Buffer>; 2]>,
    ) -> Result<Self> {
        let (gpu, d) = (&layouts.gpu, &layouts.gpu.device);
        let (mut lamps, mut grid) = crate::lamps::grid(lit, &profiles);
        crate::lamps::with_moving(&mut lamps, &mut grid, moving);
        let n = moving.len().min(crate::lamps::MOST_MOVING);
        let usage = vk::BufferUsageFlags::STORAGE_BUFFER;
        let buffers = upload([
            (usage, bytemuck::cast_slice(&lamps)),
            (usage, bytemuck::cast_slice(&grid)),
        ])?;
        let size = |ty, count| vk::DescriptorPoolSize {
            ty,
            descriptor_count: count,
        };
        let sizes = [
            size(vk::DescriptorType::SAMPLED_IMAGE, 4),
            size(vk::DescriptorType::STORAGE_BUFFER, 5),
            size(vk::DescriptorType::SAMPLER, 1),
        ];
        let (pool, set) = set_of(gpu, layouts.lamp, &sizes)?;
        let all = (buffers.iter().chain(&times.buffers)).map(|b| &**b);
        for (binding, b) in [0, 1, 3, 5, 6].into_iter().zip(all.chain([&times.shadows])) {
            let info = [vk::DescriptorBufferInfo::default()
                .buffer(b.buffer)
                .offset(0)
                .range(vk::WHOLE_SIZE)];
            let write = vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(binding)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .buffer_info(&info);
            unsafe { d.update_descriptor_sets(&[write], &[]) };
        }
        // The grading's LUTs and the fogs' gradients, beside the lamps.
        let read = vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL;
        let depth = vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL;
        let images = [
            (2, &times.grades, read),
            (4, &times.gradients, read),
            (9, &times.water_noise, read),
            (7, &times.shadow_map, depth),
        ];
        for (binding, image, layout) in images {
            let info = [vk::DescriptorImageInfo::default()
                .image_view(image.view)
                .image_layout(layout)];
            let write = vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(binding)
                .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                .image_info(&info);
            unsafe { d.update_descriptor_sets(&[write], &[]) };
        }
        Ok(Self {
            gpu: gpu.clone(),
            pool,
            set,
            buffers,
            moving: (lamps.len() - n, n),
            models: crate::lamps::models(lit),
            times,
            profiles,
        })
    }
}

impl ZoneMaker {
    /// Makes `scene`, a zone's alone, to be drawn as `zone` once the frame loop has taken
    /// all of it in, beside the zones `held` (the others' lights go out). `load` reads a
    /// texture no zone drawn has, in `order` first as for [`ZoneRenderer::new`]; `detail`
    /// the ground detail's ([`Scene::detail`], [`crate::scene::far_maps`]), if none drawn
    /// has the same. Waits for the frames to take its
    /// pieces; on failure the zone never comes, and another may be made.
    pub fn make(
        &mut self,
        zone: u32,
        scene: &Scene,
        held: &[u32],
        load: impl FnMut(&[u8; 16]) -> frostbite::Result<Loaded>,
        order: &[usize],
        detail: impl FnOnce() -> (Vec<DetailTextures>, Vec<frostbite::Result<Loaded>>),
    ) -> Result<Made> {
        self.maker.texture_bytes = 0;
        let mut sizes = Made::default();
        let made = self.arrival(zone, scene, held, load, order, detail, &mut sizes);
        match made.and_then(|a| self.pieces.finish(a)) {
            Ok(()) => Ok(Made {
                missing: std::mem::take(&mut self.maker.missing),
                ..sizes
            }),
            Err(e) => {
                self.pieces.abandon();
                self.maker.missing.clear();
                Err(e)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn arrival(
        &mut self,
        zone: u32,
        scene: &Scene,
        held: &[u32],
        load: impl FnMut(&[u8; 16]) -> frostbite::Result<Loaded>,
        order: &[usize],
        detail: impl FnOnce() -> (Vec<DetailTextures>, Vec<frostbite::Result<Loaded>>),
        sizes: &mut Made,
    ) -> Result<Arrival> {
        self.textures.retain(|_, t| t.strong_count() > 0);
        self.details.retain(|(_, d)| d.strong_count() > 0);
        let (maker, fill) = (&mut self.maker, &mut self.pieces);
        let same = (self.details.iter()).find(|(layers, _)| *layers == scene.detail);
        let ground = match same.and_then(|(_, d)| d.upgrade()) {
            Some(d) => d,
            None => {
                let (textures, far) = detail();
                let made = maker.upload_detail(fill, &scene.detail, textures, far)?;
                let made = Arc::new(made);
                (self.details).push((scene.detail.clone(), Arc::downgrade(&made)));
                made
            }
        };
        sizes.detail_bytes = maker.texture_bytes;
        let textures = maker.textures(fill, &scene.textures, order, &mut self.textures, load);
        sizes.texture_bytes = maker.texture_bytes - sizes.detail_bytes;
        let part = maker.part(fill, scene, &textures, ground)?;
        sizes.bytes = part.bytes();
        self.lights.retain(|(z, _)| *z != zone && held.contains(z));
        self.lights.push((zone, scene.lights.clone()));
        let all: Vec<_> = (self.lights.iter().flat_map(|(_, l)| l)).copied().collect();
        let times = self.times.clone();
        let profiles = self.profiles.clone();
        let lamps = Lamps::new(
            &maker.layouts,
            &all,
            &self.moving,
            times,
            profiles,
            |data| fill.buffers(data),
        )?;
        Ok(Arrival { zone, part, lamps })
    }
}

impl Maker {
    /// The sea's map, as a buffer, its tint's and ripples' images, the shore's waves'
    /// frames (an array) and foam, and the sea's mask, `load`ed and written into the
    /// post set `set` (bindings 2 to 7); a texture that can't be made is grey (the frames a grey
    /// array of one), listed in `missing` and left out of the map's flags.
    fn sea(
        &mut self,
        set: vk::DescriptorSet,
        sea: Option<&crate::sea::Sea>,
        mut load: impl FnMut(&[u8; 16]) -> frostbite::Result<Loaded>,
    ) -> Result<(Buffer, [Arc<Image>; 5])> {
        let gpu = self.layouts.gpu.clone();
        let grey = (self.grey.clone()).ok_or_else(|| Error("no grey image".into()))?;
        let one = [Mip {
            offset: 0,
            width: 1,
            height: 1,
        }];
        let grey_array = Arc::new(Image::sampled_array(
            &gpu,
            vk::Format::R8G8B8A8_UNORM,
            &one,
            (1, 4),
            &[128, 128, 0, 0],
        )?);
        let mut flags = 0;
        let mut image = |guid: Option<[u8; 16]>, flag: u32| -> Arc<Image> {
            let array = flag == crate::sea::HAS_FRAMES;
            let fallback = if array { &grey_array } else { &grey };
            let Some(guid) = guid else {
                return fallback.clone();
            };
            let made = load(&guid).map_err(|e| ("sea".to_owned(), e.0)).and_then(
                |(name, texture, data)| {
                    let make = || -> std::result::Result<Image, String> {
                        let format = sampled_format(&gpu, &texture)?;
                        if !array {
                            let m = mips(&texture, data.len())?;
                            return Image::sampled(&gpu, format, &m, &data)
                                .map_err(|e| e.to_string());
                        }
                        let (m, layers, layer_bytes, bytes) = array_layers(&texture, &data)?;
                        Image::sampled_array(&gpu, format, &m, (layers, layer_bytes), &bytes)
                            .map_err(|e| e.to_string())
                    };
                    make().map_err(|why| (name, why))
                },
            );
            match made {
                Ok(i) => {
                    flags |= flag;
                    Arc::new(i)
                }
                Err(m) => {
                    self.missing.push(m);
                    fallback.clone()
                }
            }
        };
        let tint = image(sea.and_then(|s| s.tint), crate::sea::HAS_TINT);
        let ripples = image(sea.and_then(|s| s.ripples), crate::sea::HAS_RIPPLES);
        let frames = image(sea.and_then(|s| s.frames), crate::sea::HAS_FRAMES);
        let foam = image(sea.and_then(|s| s.foam), crate::sea::HAS_FOAM);
        let mask = image(sea.and_then(|s| s.mask), crate::sea::HAS_MASK);
        let words = crate::sea::words(sea.map(|s| &s.water), flags);
        let usage = vk::BufferUsageFlags::STORAGE_BUFFER;
        let map = Buffer::upload(&gpu, usage, bytemuck::cast_slice(&words))?;
        let d = &gpu.device;
        let info = [vk::DescriptorBufferInfo::default()
            .buffer(map.buffer)
            .offset(0)
            .range(vk::WHOLE_SIZE)];
        let write = vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(2)
            .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
            .buffer_info(&info);
        unsafe { d.update_descriptor_sets(&[write], &[]) };
        for (binding, image) in [
            (3, &tint),
            (4, &ripples),
            (5, &frames),
            (6, &foam),
            (7, &mask),
        ] {
            let info = [vk::DescriptorImageInfo::default()
                .image_view(image.view)
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
            let write = vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(binding)
                .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                .image_info(&info);
            unsafe { d.update_descriptor_sets(&[write], &[]) };
        }
        Ok((map, [tint, ripples, frames, foam, mask]))
    }

    /// The image of each of `guids`:the one in `have`, or `load`ed and uploaded, those in
    /// `order` first, and added there; none for those that failed, listed in `missing`.
    fn textures(
        &mut self,
        fill: &mut impl Fill,
        guids: &[[u8; 16]],
        order: &[usize],
        have: &mut HashMap<[u8; 16], Weak<Image>>,
        mut load: impl FnMut(&[u8; 16]) -> frostbite::Result<Loaded>,
    ) -> Vec<Option<Arc<Image>>> {
        let mut images: Vec<Option<Arc<Image>>> = vec![None; guids.len()];
        let mut failed = Vec::new();
        for i in load_order(order, guids.len()) {
            let guid = &guids[i];
            images[i] = have.get(guid).and_then(Weak::upgrade);
            if images[i].is_some() {
                continue;
            }
            match self.upload(fill, load(guid)) {
                Ok(image) => {
                    have.insert(*guid, Arc::downgrade(&image));
                    images[i] = Some(image);
                }
                Err((name, why)) => failed.push((i, name.unwrap_or_else(|| hex(guid)), why)),
            }
        }
        // Listed in the scene's order.
        failed.sort_by_key(|f| f.0);
        (self.missing).extend(failed.into_iter().map(|(_, name, why)| (name, why)));
        images
    }

    /// What draws `scene`, a share of the renderer's, filled by `fill`: its textures'
    /// images `textures` by their index in [`Scene::textures`] (grey for none), over the
    /// ground's `detail`.
    fn part(
        &mut self,
        fill: &mut impl Fill,
        scene: &Scene,
        textures: &[Option<Arc<Image>>],
        detail: Arc<GroundDetail>,
    ) -> Result<Part> {
        let (map, map_look, map_bytes) = self.upload_ground_map(fill, scene.ground_map.as_ref())?;
        let layouts = self.layouts.clone();
        let (gpu, d) = (&layouts.gpu, &layouts.gpu.device);
        let grey = (self.grey.as_ref()).ok_or_else(|| Error("no grey image".into()))?;
        let mut lods = scene.lods.clone();
        lods.resize(scene.instances.len(), Lods::ONE);
        let bounds = cull::instance_bounds(scene);
        // As the renderer: whatever was made is destroyed by its Drop on failure.
        let mut part = Part {
            gpu: gpu.clone(),
            pool: vk::DescriptorPool::null(),
            sets: Vec::new(),
            look_set: vk::DescriptorSet::null(),
            draws: Vec::new(),
            passes: Default::default(),
            breaks: Breaks::of(scene, &bounds),
            shards: Shard::of(scene),
            bounds,
            lods,
            buffers: None,
            looks: None,
            map,
            map_bytes,
            images: Vec::new(),
            detail,
        };
        if scene.draws.is_empty() {
            return Ok(part);
        }
        let vertex = vk::BufferUsageFlags::VERTEX_BUFFER;
        let index = vk::BufferUsageFlags::INDEX_BUFFER;
        part.buffers = Some(fill.buffers([
            (vertex, bytemuck::cast_slice(&scene.positions)),
            (vertex, bytemuck::cast_slice(&scene.instances)),
            (vertex, bytemuck::cast_slice(&scene.uvs)),
            (vertex, bytemuck::cast_slice(&scene.colours)),
            (vertex, bytemuck::cast_slice(&scene.uvs2)),
            (vertex, bytemuck::cast_slice(&scene.colours2)),
            (vertex, bytemuck::cast_slice(&scene.uvs3)),
            (vertex, bytemuck::cast_slice(&scene.normals)),
            (vertex, bytemuck::cast_slice(&scene.tangents)),
            (index, bytemuck::cast_slice(&scene.indices)),
        ])?);

        let image_of = |t: Option<u32>| {
            // Numbered as the scene has them, after the grey one: the draws are sorted
            // by their images, and the order of draws that tie in depth shows.
            t.filter(|&t| matches!(textures.get(t as usize), Some(Some(_))))
                .map_or(0, |t| t as usize + 1)
        };
        let image_sets: Vec<ImageSet> = scene
            .draws
            .iter()
            .map(|draw| {
                let mut set = [0; 8];
                set[0] = image_of(draw.texture);
                for (at, layer) in set[1..7].iter_mut().zip(draw.layers) {
                    *at = image_of(layer);
                }
                set[7] = image_of(draw.normal_map);
                set
            })
            .collect();
        let mut distinct = image_sets.clone();
        distinct.sort_unstable();
        distinct.dedup();

        let count = distinct.len() as u32;
        let sizes = [
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::SAMPLED_IMAGE,
                descriptor_count: count * 12,
            },
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::SAMPLER,
                descriptor_count: count,
            },
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC,
                descriptor_count: 1,
            },
        ];
        part.pool = unsafe {
            d.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default()
                    .max_sets(count + 1)
                    .pool_sizes(&sizes),
                None,
            )?
        };
        let set_layouts = vec![layouts.set; distinct.len()];
        part.sets = unsafe {
            d.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(part.pool)
                    .set_layouts(&set_layouts),
            )?
        };
        let image = |i: usize| match i.checked_sub(1).and_then(|t| textures.get(t)) {
            Some(Some(image)) => image,
            _ => grey,
        };
        let mut used: Vec<usize> = distinct.iter().flatten().copied().collect();
        used.sort_unstable();
        used.dedup();
        part.images = used.into_iter().map(|i| image(i).clone()).collect();
        for (set, images) in part.sets.iter().zip(&distinct) {
            let shared = [
                (8, &part.map),
                (9, &part.detail.images[0]),
                (11, &part.detail.images[1]),
                (12, &part.detail.images[2]),
            ];
            let own = images.iter().map(|&i| image(i));
            for (binding, image) in SET_BINDINGS.into_iter().zip(own).chain(shared) {
                let info = [vk::DescriptorImageInfo::default()
                    .image_view(image.view)
                    .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
                let write = vk::WriteDescriptorSet::default()
                    .dst_set(*set)
                    .dst_binding(binding)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(&info);
                unsafe { d.update_descriptor_sets(&[write], &[]) };
            }
        }

        // Each distinct look once (a zone has a few dozen), at its offset.
        let mut looks: Vec<Look> = Vec::new();
        let mut draws: Vec<(Pass, PartDraw)> = scene
            .draws
            .iter()
            .zip(&image_sets)
            .map(|(draw, images)| {
                let pass = Pass::of(&draw.shading);
                let mut look = Look::new(&draw.shading);
                // The ground, and what gives way to it, draw its detail.
                let edge = crate::scene::reads_ground_map(&draw.shading);
                if draw.shading == Shading::Ground || edge {
                    (look.scale, look.inverse_mean, look.far, look.far_channel) = part.detail.look;
                }
                if edge {
                    look.ground_map = map_look;
                }
                let index = looks.iter().position(|l| *l == look).unwrap_or_else(|| {
                    looks.push(look);
                    looks.len() - 1
                });
                let set = distinct.binary_search(images).unwrap_or(0);
                let draw = PartDraw {
                    first_index: draw.first_index,
                    index_count: draw.index_count,
                    vertex_offset: draw.vertex_offset,
                    first_instance: draw.first_instance,
                    instance_count: draw.instance_count,
                    look: (index * LOOK_STRIDE) as u32,
                    set: set as u32,
                    lod: draw.lod,
                    casts: matches!(pass, Pass::Opaque) || matches!(draw.shading, Shading::Cutout),
                };
                (pass, draw)
            })
            .collect();
        draws.sort_by_key(|(pass, d)| (*pass, (*pass < Pass::Decal).then_some(d.set)));
        part.passes = std::array::from_fn(|p| {
            draws.partition_point(|(pass, _)| (*pass as usize) < p)
                ..draws.partition_point(|(pass, _)| *pass as usize <= p)
        });
        part.draws = draws.into_iter().map(|(_, d)| d).collect();
        let mut bytes = vec![0u8; looks.len() * LOOK_STRIDE];
        for (look, at) in looks.iter().zip(bytes.chunks_mut(LOOK_STRIDE)) {
            at[..size_of::<Look>()].copy_from_slice(bytemuck::bytes_of(look));
        }
        let [buffer] = fill.buffers([(vk::BufferUsageFlags::UNIFORM_BUFFER, &bytes)])?;
        let set_layouts = [layouts.look];
        part.look_set = unsafe {
            d.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(part.pool)
                    .set_layouts(&set_layouts),
            )?[0]
        };
        let info = [vk::DescriptorBufferInfo::default()
            .buffer(buffer.buffer)
            .offset(0)
            .range(size_of::<Look>() as u64)];
        let write = vk::WriteDescriptorSet::default()
            .dst_set(part.look_set)
            .dst_binding(0)
            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
            .buffer_info(&info);
        unsafe { d.update_descriptor_sets(&[write], &[]) };
        part.looks = Some(buffer);
        Ok(part)
    }

    /// The Vulkan format `texture` is sampled in, if this device can filter it.
    fn sampled_format(&self, texture: &Texture) -> std::result::Result<vk::Format, String> {
        sampled_format(&self.layouts.gpu, texture)
    }

    /// Uploads the ground's detail layers' diffuse maps as one array and their normal
    /// maps as another, a layer per slot, and their far detail maps `far` as a third,
    /// one layer each; with each slot's look: its scale, its average colour's inverse
    /// and whether it has a normal map, and its far detail. A diffuse map that can't be
    /// read, or is not BC1, leaves its slot without detail (scale 0), a normal map that
    /// can't be read its slot flat, and a far detail map that can't its slots without
    /// one; each is listed in `missing`.
    fn upload_detail(
        &mut self,
        uploader: &mut impl Fill,
        layers: &[scene::Detail],
        detail: Vec<DetailTextures>,
        far: Vec<frostbite::Result<Loaded>>,
    ) -> Result<GroundDetail> {
        let mut look: DetailLook = ([[0.0; 4]; 2], [[0.0; 4]; 8], [[0.0; 4]; 8], [[0.0; 4]; 8]);
        let (diffuse, normals): (Vec<_>, Vec<_>) = layers
            .iter()
            .zip(detail)
            .take(8)
            .map(|(d, t)| {
                let normal = d.normal.clone().zip(t.normal);
                ((d.texture.clone(), t.diffuse), normal)
            })
            .unzip();
        let mut means = [None; 8];
        let (diffuse, drawn) =
            self.upload_layers(uploader, diffuse.into_iter().map(Some), |slot, t, data| {
                means[slot] = Some(bc1_mean(t, data).ok_or("not BC1: no average colour")?);
                Ok(())
            })?;
        let (normals, bent) = self.upload_layers(
            uploader,
            normals
                .into_iter()
                .zip(&drawn)
                .map(|(n, &drawn)| n.filter(|_| drawn)),
            |_, _, _| Ok(()),
        )?;
        let maps = crate::scene::far_maps(layers);
        let (far, far_drawn) = self.upload_layers(
            uploader,
            maps.iter().cloned().zip(far).map(Some),
            |_, _, _| Ok(()),
        )?;
        for (slot, (d, mean)) in layers.iter().zip(means).enumerate() {
            if let Some(mean) = mean.filter(|_| drawn[slot]) {
                look.0[slot / 4][slot % 4] = d.scale;
                let [r, g, b] = mean.map(|m| 1.0 / m.max(1e-3));
                look.1[slot] = [r, g, b, if bent[slot] { 1.0 } else { 0.0 }];
                let map = d
                    .far
                    .as_ref()
                    .and_then(|f| Some((f, maps.iter().position(|m| *m == f.texture)?)))
                    .filter(|&(_, at)| far_drawn.get(at) == Some(&true));
                if let Some((f, at)) = map {
                    // A colour channel past blue takes none.
                    let (channel, colour) = f.colour;
                    let colour = if channel < 3 { colour } else { 0.0 };
                    look.2[slot] = [f.scale, at as f32, f.normal, colour];
                    look.3[slot][usize::from(channel.min(3))] = 1.0;
                }
            }
        }
        Ok(GroundDetail {
            images: [diffuse, normals, far],
            look,
        })
    }

    /// Uploads `slots` as one texture array, a layer per slot, each checked by
    /// `check` (given its slot) and like the first that uploads (the same format,
    /// mips and size); with whether each slot uploaded. A slot that has no texture,
    /// or one that fails (listed in `missing`), is zeros. With none, one grey layer.
    fn upload_layers(
        &mut self,
        uploader: &mut impl Fill,
        slots: impl Iterator<Item = Option<(String, frostbite::Result<Loaded>)>>,
        mut check: impl FnMut(usize, &Texture, &[u8]) -> std::result::Result<(), String>,
    ) -> Result<(Arc<Image>, Vec<bool>)> {
        // The first usable layer's format, mips and size; then every slot's bytes.
        let mut like: Option<(vk::Format, Vec<Mip>, usize)> = None;
        let mut layers: Vec<Option<Bytes>> = Vec::new();
        for (slot, texture) in slots.enumerate() {
            let Some((name, loaded)) = texture else {
                layers.push(None);
                continue;
            };
            let read = loaded.map_err(|e| e.0).and_then(|(_, texture, data)| {
                let format = self.sampled_format(&texture)?;
                let mips = mips(&texture, data.len())?;
                check(slot, &texture, &data)?;
                if let Some((f, m, size)) = &like
                    && (*f, m, *size) != (format, &mips, data.len())
                {
                    return Err(format!("{format:?} {mips:?}, unlike the first layer"));
                }
                like.get_or_insert((format, mips, data.len()));
                Ok(data)
            });
            match read {
                Ok(data) => layers.push(Some(data)),
                Err(why) => {
                    self.missing.push((name, why));
                    layers.push(None);
                }
            }
        }
        let uploaded = layers.iter().map(Option::is_some).collect();
        let Some((format, mips, size)) = like else {
            let grey = [Mip {
                offset: 0,
                width: 1,
                height: 1,
            }];
            let data = [128, 128, 128, 255];
            let image = uploader.array(vk::Format::R8G8B8A8_UNORM, &grey, (1, 4), &data)?;
            return Ok((image, uploaded));
        };
        let mut data = Vec::with_capacity(size * layers.len());
        for layer in layers {
            match layer {
                Some(bytes) => data.extend_from_slice(&bytes),
                None => data.resize(data.len() + size, 0),
            }
        }
        let count = (data.len() / size) as u32;
        let start = Instant::now();
        let image = uploader.array(format, &mips, (count, size as u64), &data)?;
        self.texture_upload += start.elapsed();
        self.texture_bytes += data.len() as u64;
        Ok((image, uploaded))
    }

    /// Uploads the ground's map as a five-layer array: its colours, its weights (four
    /// in each of two layers), its normals, then its heights; with its look: its corner
    /// and one over its size; and its bytes. Without a map, one grey texel without
    /// weights, a normal or a height.
    fn upload_ground_map(
        &mut self,
        uploader: &mut impl Fill,
        map: Option<&GroundMap>,
    ) -> Result<(Arc<Image>, [f32; 4], u64)> {
        let format = vk::Format::R8G8B8A8_UNORM;
        let Some(m) = map.filter(|m| m.width > 0 && m.height > 0) else {
            let one = [Mip {
                offset: 0,
                width: 1,
                height: 1,
            }];
            let data = [
                128, 128, 128, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            ];
            return Ok((
                uploader.array(format, &one, (5, 4), &data)?,
                [0.0; 4],
                data.len() as u64,
            ));
        };
        let texels = m.width * m.height;
        let mut data: Vec<u8> = Vec::with_capacity(texels * 20);
        data.extend(m.colours.iter().flatten());
        data.resize(texels * 4, 0);
        for half in [0, 4] {
            data.extend(m.weights.iter().flat_map(|w| &w[half..half + 4]));
            data.resize(data.len().next_multiple_of(texels * 4), 0);
        }
        data.extend(m.normals.iter().flatten());
        data.resize(texels * 16, 0);
        data.extend(m.heights.iter().flatten());
        data.resize(texels * 20, 0);
        let mip = [Mip {
            offset: 0,
            width: m.width as u32,
            height: m.height as u32,
        }];
        let image = uploader.array(format, &mip, (5, texels as u64 * 4), &data)?;
        let bytes = data.len() as u64;
        self.texture_bytes += bytes;
        let size = [m.width, m.height].map(|n| n as f32 * m.texel);
        let look = [m.min[0], m.min[1], 1.0 / size[0], 1.0 / size[1]];
        Ok((image, look, bytes))
    }

    /// Uploads one loaded texture; on failure, its name if known and why.
    fn upload(
        &mut self,
        uploader: &mut impl Fill,
        loaded: frostbite::Result<Loaded>,
    ) -> std::result::Result<Arc<Image>, (Option<String>, String)> {
        let (name, mut texture, mut data) = loaded.map_err(|e| (None, e.0))?;
        let fail = |why: String| (Some(name.clone()), why);
        // An array draws as its first layer: the paint's flakes, of which every car
        // item's type reads that one (scene.rs, CAR_PAINT_FLAKES).
        if texture.kind == Kind::Array {
            let (flat, bytes) = (texture.layer(&data, 0))
                .ok_or_else(|| fail("the array's first layer is past the chunk".into()))?;
            (texture, data) = (flat, Bytes::Heap(bytes));
        }
        let format = self.sampled_format(&texture).map_err(fail)?;
        let mips = mips(&texture, data.len()).map_err(fail)?;
        let (start, bytes) = (Instant::now(), data.len() as u64);
        let image = uploader
            .texture(format, &mips, data)
            .map_err(|e| fail(e.0))?;
        self.texture_upload += start.elapsed();
        self.texture_bytes += bytes;
        Ok(image)
    }
}

impl ZoneRenderer {
    /// What each part takes in the GPU's memory, in bytes, without the textures they
    /// share: first what is in no zone, then each of [`scene::zones`].
    pub fn part_bytes(&self) -> Vec<u64> {
        self.parts.iter().map(|(_, p)| p.bytes()).collect()
    }

    /// Moves instance `i` (a car) to `instance`, its box `local` in its own space
    /// ([`cull::local_bounds`]): culled there from the next frame, and drawn there
    /// once [`Self::take_moves`] and [`Self::upload_moves`] have recorded the change.
    /// One past the scene's instances is passed over, as is one in a zone
    /// ([`Scene::zones`]): zones' stay put.
    pub fn move_instance(&mut self, i: usize, instance: Instance, local: &Bounds) {
        self.move_in(None, i, instance, local);
    }

    /// Moves instance `i` of the part drawn as `part` ([`Scene::zones`], or one that came;
    /// `None`: the scene's own, what is in no zone) as [`Self::move_instance`] does: a car
    /// drawn as a part of its own. One the part hasn't, or a part not drawn, is passed over.
    pub fn move_in(&mut self, part: Option<u32>, i: usize, instance: Instance, local: &Bounds) {
        let Some(b) = (self.parts.iter_mut())
            .find(|(z, _)| *z == part)
            .and_then(|(_, p)| p.bounds.get_mut(i))
        else {
            return;
        };
        *b = Some(cull::place(local, &instance));
        self.moved.insert((part, i), instance);
    }

    /// Draws what breaks ([`Meets::Breaks`]) and stands with its origin at `origin`,
    /// in whichever zone, turned by `fall` from where it was placed, from the next
    /// [`Self::upload_moves`] on, and puts its lights out. A zone that comes after
    /// ([`Self::advance`]) brings it standing again, and all the zones' lights lit.
    pub fn fell(&mut self, origin: [f32; 3], fall: &Transform) {
        for (zone, part) in &mut self.parts {
            for b in part.breaks.iter().filter(|b| b.origin() == origin) {
                if let Some(at) = part.bounds.get_mut(b.index) {
                    *at = b
                        .bounds
                        .map(|standing| cull::place(&standing, &scene::instance(fall)));
                }
                self.moved
                    .insert((*zone, b.index), scene::instance(&b.standing.then(fall)));
            }
        }
        self.put_out.push(origin);
    }

    /// How many of each part of the pieces blueprint `pieces` can be drawn at once
    /// for what breaks and stands at `origin` ([`Self::place_shard`]): those its own
    /// zone holds; none where that zone holds none, or nothing stands there.
    pub fn shards_held(&self, origin: [f32; 3], pieces: [u8; 16]) -> usize {
        (self.parts.iter())
            .find(|(_, p)| p.breaks.iter().any(|b| b.origin() == origin))
            .map_or(0, |(_, p)| {
                (p.shards.iter())
                    .filter(|s| s.pieces == pieces && s.part == 0)
                    .count()
            })
    }

    /// Draws the `slot`th piece held for part `part` of the pieces blueprint `pieces`,
    /// in the zone of what stands at `origin`, placed by `t` (its mesh's space to the
    /// world; [`scene::HIDDEN`] puts it away), from the next [`Self::upload_moves`] on.
    /// One not held is passed over.
    pub fn place_shard(
        &mut self,
        origin: [f32; 3],
        pieces: [u8; 16],
        part: u16,
        slot: usize,
        t: &Transform,
    ) {
        let Some((zone, p)) =
            (self.parts.iter_mut()).find(|(_, p)| p.breaks.iter().any(|b| b.origin() == origin))
        else {
            return;
        };
        let Some(s) = (p.shards.iter())
            .filter(|s| s.pieces == pieces && s.part == part)
            .nth(slot)
        else {
            return;
        };
        let instance = scene::instance(t);
        if let Some(b) = p.bounds.get_mut(s.index) {
            *b = s.local.map(|l| cull::place(&l, &instance));
        }
        self.moved.insert((*zone, s.index), instance);
    }

    /// Moves the scene's moving light `i` ([`Scene::moving_lights`]) to `light`; one
    /// it doesn't have is ignored.
    pub fn move_light(&mut self, i: usize, light: &frostbite::lights::Light) {
        if self.lamps.as_ref().is_none_or(|l| i >= l.moving.1) {
            return;
        }
        self.moved_lights.retain(|&(at, _)| at != i);
        self.moved_lights.push((i, Lamp::of(light)));
    }

    /// The instances and lights moved since the last call, for [`Self::upload_moves`].
    pub fn take_moves(&mut self) -> Moves {
        Moves {
            instances: std::mem::take(&mut self.moved),
            lights: std::mem::take(&mut self.moved_lights),
            put_out: std::mem::take(&mut self.put_out),
            fogs: self.fogs.take(),
        }
    }

    /// The times of day's fogs from the next upload on, in the order the scene gave
    /// them ([`Scene::fogs`]); as many as it gave, or they are left as they are.
    pub fn set_fogs(&mut self, fogs: Vec<crate::fog::Fog>) {
        self.fogs = Some(fogs);
    }

    /// Records `moves` into the instance buffer, in the command stream's order: frames
    /// still in flight draw the instances where they were, the frames after where
    /// they are. Outside rendering (a buffer update can't be made inside it).
    /// With them goes the next piece of a zone that is coming ([`ZoneRenderer::advance`]).
    pub fn upload_moves(&self, cmd: vk::CommandBuffer, moves: &Moves) {
        self.frame.fetch_add(1, Ordering::Relaxed);
        if let Some(c) = &self.coming
            && let Some(piece) = &c.next
            && !c.recorded.swap(true, Ordering::Relaxed)
        {
            piece.record(cmd);
        }
        self.upload_lights(cmd, moves);
        if let Some(fogs) = &moves.fogs {
            self.upload_fogs(cmd, fogs);
        }
        let moves = &moves.instances;
        if moves.is_empty() {
            return;
        }
        let d = &self.gpu.device;
        let barrier = |src: (vk::PipelineStageFlags2, vk::AccessFlags2),
                       dst: (vk::PipelineStageFlags2, vk::AccessFlags2)| {
            [vk::MemoryBarrier2::default()
                .src_stage_mask(src.0)
                .src_access_mask(src.1)
                .dst_stage_mask(dst.0)
                .dst_access_mask(dst.1)]
        };
        let vertex = (
            vk::PipelineStageFlags2::VERTEX_ATTRIBUTE_INPUT,
            vk::AccessFlags2::VERTEX_ATTRIBUTE_READ,
        );
        // A buffer update is a transfer command (a clear, some drivers say).
        let transfer = (
            vk::PipelineStageFlags2::ALL_TRANSFER,
            vk::AccessFlags2::TRANSFER_WRITE,
        );
        let size = std::mem::size_of::<Instance>() as u64;
        unsafe {
            // The frames before have read the old place before it is written...
            let before = barrier(vertex, transfer);
            d.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().memory_barriers(&before));
            for ((zone, i), instance) in moves {
                let part = self.parts.iter().find(|(z, _)| z == zone);
                let Some([_, instances, ..]) = part.and_then(|(_, p)| p.buffers.as_ref()) else {
                    continue;
                };
                let offset = *i as u64 * size;
                if offset + size <= instances.size {
                    d.cmd_update_buffer(
                        cmd,
                        instances.buffer,
                        offset,
                        bytemuck::bytes_of(instance),
                    );
                }
            }
            // ...and this frame reads the new one.
            let after = barrier(transfer, vertex);
            d.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().memory_barriers(&after));
        }
    }

    /// Records the times' fogs into their buffer, as [`Self::upload_lights`] does the
    /// lamps; a fog whose sky gradient isn't in takes the light in the air, as when
    /// the renderer was made. Nothing when they aren't as many as it holds.
    fn upload_fogs(&self, cmd: vk::CommandBuffer, fogs: &[crate::fog::Fog]) {
        let Some(times) = self.lamps.as_ref().map(|l| &l.times) else {
            return;
        };
        let buffer = &times.buffers[0];
        let size = std::mem::size_of_val(fogs) as u64;
        if fogs.len() != times.gradients_made.len() || size != buffer.size || size > 65_536 {
            return;
        }
        let mut fogs = fogs.to_vec();
        for (fog, &made) in fogs.iter_mut().zip(&times.gradients_made) {
            if !made {
                fog.sky[2] = 0.0;
            }
        }
        let d = &self.gpu.device;
        let barrier = |src: (vk::PipelineStageFlags2, vk::AccessFlags2),
                       dst: (vk::PipelineStageFlags2, vk::AccessFlags2)| {
            [vk::MemoryBarrier2::default()
                .src_stage_mask(src.0)
                .src_access_mask(src.1)
                .dst_stage_mask(dst.0)
                .dst_access_mask(dst.1)]
        };
        let read = (
            vk::PipelineStageFlags2::VERTEX_SHADER | vk::PipelineStageFlags2::FRAGMENT_SHADER,
            vk::AccessFlags2::SHADER_STORAGE_READ,
        );
        let transfer = (
            vk::PipelineStageFlags2::ALL_TRANSFER,
            vk::AccessFlags2::TRANSFER_WRITE,
        );
        unsafe {
            let before = barrier(read, transfer);
            d.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().memory_barriers(&before));
            d.cmd_update_buffer(cmd, buffer.buffer, 0, bytemuck::cast_slice(&fogs));
            let after = barrier(transfer, read);
            d.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().memory_barriers(&after));
        }
    }

    /// Records the moved lights into the lamps buffer, as [`Self::upload_moves`] does
    /// the instances: the frames before read them where they were.
    fn upload_lights(&self, cmd: vk::CommandBuffer, moves: &Moves) {
        let Some((lamps, lit)) = self.lamps.as_ref().map(|l| (&l.buffers[0], l)) else {
            return;
        };
        let moving = (moves.lights.iter())
            .filter(|(i, _)| *i < lit.moving.1)
            .map(|&(i, lamp)| (lit.moving.0 + i, lamp));
        let out = (lit.models.iter().enumerate())
            .filter(|(_, m)| moves.put_out.contains(m))
            .map(|(i, _)| (i, Lamp::of(&crate::lamps::DARK)));
        let moved: Vec<(usize, Lamp)> = moving.chain(out).collect();
        if moved.is_empty() {
            return;
        }
        let d = &self.gpu.device;
        let barrier = |src: (vk::PipelineStageFlags2, vk::AccessFlags2),
                       dst: (vk::PipelineStageFlags2, vk::AccessFlags2)| {
            [vk::MemoryBarrier2::default()
                .src_stage_mask(src.0)
                .src_access_mask(src.1)
                .dst_stage_mask(dst.0)
                .dst_access_mask(dst.1)]
        };
        let read = (
            vk::PipelineStageFlags2::FRAGMENT_SHADER,
            vk::AccessFlags2::SHADER_STORAGE_READ,
        );
        let transfer = (
            vk::PipelineStageFlags2::ALL_TRANSFER,
            vk::AccessFlags2::TRANSFER_WRITE,
        );
        let size = std::mem::size_of::<Lamp>() as u64;
        unsafe {
            let before = barrier(read, transfer);
            d.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().memory_barriers(&before));
            for (i, lamp) in moved {
                let offset = i as u64 * size;
                if offset + size <= lamps.size {
                    d.cmd_update_buffer(cmd, lamps.buffer, offset, bytemuck::bytes_of(&lamp));
                }
            }
            let after = barrier(transfer, read);
            d.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().memory_barriers(&after));
        }
    }

    /// Records the scene's draws, giving their exposed light (fog, tonemap and
    /// grading come after, in [`Self::post`]).
    pub fn record(
        &self,
        cmd: vk::CommandBuffer,
        camera: &Camera,
        extent: vk::Extent2D,
        light: &Light,
    ) {
        let Some(lamps) = &self.lamps else {
            return;
        };
        let d = &self.gpu.device;
        let push = push(camera.view_proj(), camera, light);
        unsafe {
            whole(d, cmd, extent);
            d.cmd_push_constants(
                cmd,
                self.layout,
                vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
                0,
                bytemuck::bytes_of(&push),
            );
            d.cmd_bind_descriptor_sets(
                cmd,
                vk::PipelineBindPoint::GRAPHICS,
                self.layout,
                2,
                &[lamps.set],
                &[],
            );
            // Each placement's LOD, or none: out of view or too small. The part in no
            // zone last, so the cars' windows blend over the zones' decals.
            let frustum = Frustum::new(&push.view_proj);
            let parts: Vec<(&Part, Vec<Option<u8>>)> = (self.parts.iter().skip(1))
                .chain(self.parts.first())
                .map(|(_, part)| (part, chosen(part, &frustum, camera)))
                .collect();
            // Each pass over every part before the next: what blends lies over all
            // the zones' opaque surfaces, not its own zone's alone.
            for (pass, &pipeline) in self.pipelines.iter().enumerate() {
                if pass == Pass::Shore as usize {
                    continue;
                }
                let mut bound = false;
                for (part, chosen) in &parts {
                    if part.passes[pass].is_empty() {
                        continue;
                    }
                    if !bound {
                        d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, pipeline);
                        bound = true;
                    }
                    self.record_pass(cmd, part, pass, chosen);
                }
            }
        }
    }

    /// Records `part`'s draws of `pass`, whose pipeline is bound, each instance at the
    /// LOD `chosen` for it.
    unsafe fn record_pass(
        &self,
        cmd: vk::CommandBuffer,
        part: &Part,
        pass: usize,
        chosen: &[Option<u8>],
    ) {
        let Some(buffers) = &part.buffers else {
            return;
        };
        let d = &self.gpu.device;
        let [vertex @ .., indices] = buffers;
        let (mut first, mut set, mut look) = (true, None, None);
        for draw in &part.draws[part.passes[pass].clone()] {
            // An instance past the end has no LODs to choose from: its first.
            let drawn =
                |i: u32| chosen.get(i as usize).copied().unwrap_or(Some(0)) == Some(draw.lod);
            let mut runs = cull::runs(draw.first_instance, draw.instance_count, drawn).peekable();
            if runs.peek().is_none() {
                continue;
            }
            unsafe {
                if first {
                    let vertex: [vk::Buffer; 9] = std::array::from_fn(|i| vertex[i].buffer);
                    d.cmd_bind_vertex_buffers(cmd, 0, &vertex, &[0; 9]);
                    d.cmd_bind_index_buffer(cmd, indices.buffer, 0, vk::IndexType::UINT32);
                    first = false;
                }
                let bind = |at, set, offsets: &[u32]| {
                    let point = vk::PipelineBindPoint::GRAPHICS;
                    d.cmd_bind_descriptor_sets(cmd, point, self.layout, at, &[set], offsets);
                };
                if look != Some(draw.look) {
                    bind(1, part.look_set, &[draw.look]);
                    look = Some(draw.look);
                }
                if set != Some(draw.set) {
                    bind(0, part.sets[draw.set as usize], &[]);
                    set = Some(draw.set);
                }
                for (first_instance, instance_count) in runs {
                    d.cmd_draw_indexed(
                        cmd,
                        draw.index_count,
                        instance_count,
                        draw.first_index,
                        draw.vertex_offset,
                        first_instance,
                    );
                }
            }
        }
    }

    /// Draws the sun's shadow map for `camera` under `light` ([`crate::shadow`]), and
    /// what the shaders read of it: outside rendering, after [`Self::upload_moves`] and
    /// before [`Self::record`]. The slices after the first are drawn in turn and kept
    /// in between ([`crate::shadow::schedule`]). When the sun casts none (it is down,
    /// or dim as the moon), nothing is drawn and the shaders leave the sun's light as
    /// it is.
    pub fn shadows(&self, cmd: vk::CommandBuffer, camera: &Camera, light: &Light) {
        let Some(lamps) = &self.lamps else {
            return;
        };
        let times = &lamps.times;
        let now = (light.shadows)
            .then(|| crate::shadow::cascades(camera, light.sun))
            .flatten();
        let (cascades, draw) = {
            let mut kept = self.shadows_kept.lock().unwrap_or_else(|e| e.into_inner());
            let (slices, frame) = &mut *kept;
            match &now {
                Some(now) => {
                    let (used, draw) = crate::shadow::schedule(slices, now, *frame);
                    *frame += 1;
                    (Some(used), draw)
                }
                None => {
                    *slices = [None; crate::shadow::CASCADES];
                    (None, 0)
                }
            }
        };
        let data = crate::shadow::Shadows::of(cascades.as_ref(), camera.axes()[0]);
        let d = &self.gpu.device;
        use vk::AccessFlags2 as A;
        use vk::ImageLayout as L;
        use vk::PipelineStageFlags2 as S;
        let memory = |src: (S, A), dst: (S, A)| {
            [vk::MemoryBarrier2::default()
                .src_stage_mask(src.0)
                .src_access_mask(src.1)
                .dst_stage_mask(dst.0)
                .dst_access_mask(dst.1)]
        };
        let read = (S::FRAGMENT_SHADER, A::SHADER_STORAGE_READ);
        let transfer = (S::ALL_TRANSFER, A::TRANSFER_WRITE);
        let tests = S::EARLY_FRAGMENT_TESTS | S::LATE_FRAGMENT_TESTS;
        let aspect = vk::ImageAspectFlags::DEPTH;
        let map = &times.shadow_map;
        // The frames before have tested against it before it is drawn again; the tiles
        // not drawn this frame are kept.
        let to_draw = [crate::resource::barrier(
            map.image,
            aspect,
            (
                L::DEPTH_STENCIL_READ_ONLY_OPTIMAL,
                S::FRAGMENT_SHADER,
                A::NONE,
            ),
            (
                L::DEPTH_ATTACHMENT_OPTIMAL,
                tests,
                A::DEPTH_STENCIL_ATTACHMENT_WRITE | A::DEPTH_STENCIL_ATTACHMENT_READ,
            ),
        )];
        let to_read = [crate::resource::barrier(
            map.image,
            aspect,
            (
                L::DEPTH_ATTACHMENT_OPTIMAL,
                tests,
                A::DEPTH_STENCIL_ATTACHMENT_WRITE,
            ),
            (
                L::DEPTH_STENCIL_READ_ONLY_OPTIMAL,
                S::FRAGMENT_SHADER,
                A::SHADER_SAMPLED_READ,
            ),
        )];
        let depth = vk::RenderingAttachmentInfo::default()
            .image_view(map.view)
            .image_layout(L::DEPTH_ATTACHMENT_OPTIMAL)
            .load_op(vk::AttachmentLoadOp::LOAD)
            .store_op(vk::AttachmentStoreOp::STORE);
        unsafe {
            let before = memory(read, transfer);
            d.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().memory_barriers(&before));
            d.cmd_update_buffer(cmd, times.shadows.buffer, 0, bytemuck::bytes_of(&data));
            let after = memory(transfer, read);
            d.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().memory_barriers(&after));
            d.cmd_pipeline_barrier2(
                cmd,
                &vk::DependencyInfo::default().image_memory_barriers(&to_draw),
            );
            d.cmd_begin_rendering(
                cmd,
                &vk::RenderingInfo::default()
                    .render_area(vk::Rect2D {
                        offset: vk::Offset2D::default(),
                        extent: map.extent,
                    })
                    .layer_count(1)
                    .depth_attachment(&depth),
            );
            if let Some(cascades) = &cascades {
                // The tiles drawn this frame, cleared first.
                let tile = crate::shadow::TILE;
                let rects: Vec<vk::ClearRect> = (0..crate::shadow::CASCADES)
                    .filter(|i| draw & (1 << i) != 0)
                    .map(|i| {
                        let [x, y] = crate::shadow::tile_corner(i);
                        vk::ClearRect {
                            rect: vk::Rect2D {
                                offset: vk::Offset2D {
                                    x: x as i32,
                                    y: y as i32,
                                },
                                extent: vk::Extent2D {
                                    width: tile,
                                    height: tile,
                                },
                            },
                            base_array_layer: 0,
                            layer_count: 1,
                        }
                    })
                    .collect();
                let clear = [vk::ClearAttachment {
                    aspect_mask: aspect,
                    color_attachment: 0,
                    clear_value: vk::ClearValue {
                        depth_stencil: vk::ClearDepthStencilValue {
                            depth: 0.0,
                            stencil: 0,
                        },
                    },
                }];
                d.cmd_clear_attachments(cmd, &clear, &rects);
                self.record_shadows(cmd, camera, light, lamps.set, cascades, draw);
            }
            d.cmd_end_rendering(cmd);
            d.cmd_pipeline_barrier2(
                cmd,
                &vk::DependencyInfo::default().image_memory_barriers(&to_read),
            );
        }
    }

    /// Records each of `cascades` that `draw` names (a bit each) into its tile: what
    /// casts a shadow, seen from the sun, at the LOD the eye sees it at, where the
    /// slice's box holds it.
    unsafe fn record_shadows(
        &self,
        cmd: vk::CommandBuffer,
        camera: &Camera,
        light: &Light,
        lamp_set: vk::DescriptorSet,
        cascades: &[crate::shadow::Cascade; crate::shadow::CASCADES],
        draw: u8,
    ) {
        let d = &self.gpu.device;
        let frusta = cascades.map(|c| Frustum::ortho(&c.view_proj));
        let tangents = camera.tangents();
        // Each instance's LOD, and the slices that hold it (a bit each).
        let parts: Vec<(&Part, Vec<(u8, u8)>)> = (self.parts.iter())
            .map(|(_, part)| {
                let chosen = (part.bounds.iter().zip(&part.lods))
                    .map(|(b, lods)| match b {
                        Some(b) if b[0] == b[1] => (0, 0),
                        _ => {
                            let mut seen = 0u8;
                            for (i, (f, c)) in frusta.iter().zip(cascades).enumerate() {
                                if draw & (1 << i) == 0 {
                                    continue;
                                }
                                if b.as_ref().is_none_or(|b| f.sees(b) && c.reaches(b)) {
                                    seen |= 1 << i;
                                }
                            }
                            match (
                                seen,
                                cull::choose(b.as_ref(), lods, camera.origin, tangents),
                            ) {
                                (0, _) | (_, None) => (0, 0),
                                (seen, Some(lod)) => (seen, lod),
                            }
                        }
                    })
                    .collect();
                (part, chosen)
            })
            .collect();
        unsafe {
            d.cmd_bind_descriptor_sets(
                cmd,
                vk::PipelineBindPoint::GRAPHICS,
                self.layout,
                2,
                &[lamp_set],
                &[],
            );
            for (i, c) in cascades.iter().enumerate() {
                if draw & (1 << i) == 0 {
                    continue;
                }
                let [x, y] = crate::shadow::tile_corner(i);
                let tile = crate::shadow::TILE;
                d.cmd_set_viewport(
                    cmd,
                    0,
                    &[vk::Viewport {
                        x: x as f32,
                        y: y as f32,
                        width: tile as f32,
                        height: tile as f32,
                        min_depth: 0.0,
                        max_depth: 1.0,
                    }],
                );
                d.cmd_set_scissor(
                    cmd,
                    0,
                    &[vk::Rect2D {
                        offset: vk::Offset2D {
                            x: x as i32,
                            y: y as i32,
                        },
                        extent: vk::Extent2D {
                            width: tile,
                            height: tile,
                        },
                    }],
                );
                let push = push(c.view_proj, camera, light);
                d.cmd_push_constants(
                    cmd,
                    self.layout,
                    vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
                    0,
                    bytemuck::bytes_of(&push),
                );
                let bit = 1u8 << i;
                for (pipeline, pass) in self
                    .shadow_pipelines
                    .iter()
                    .zip([Pass::Opaque, Pass::Cutout])
                {
                    d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, *pipeline);
                    for (part, chosen) in &parts {
                        let chosen = |i: u32| match chosen.get(i as usize) {
                            Some(&(seen, lod)) if seen & bit != 0 => Some(lod),
                            Some(_) => None,
                            None => Some(0),
                        };
                        self.record_shadow_pass(cmd, part, pass as usize, chosen);
                    }
                }
            }
        }
    }

    /// Records `part`'s draws of `pass` that cast a shadow, whose shadow pipeline is
    /// bound, each instance at the LOD `chosen` gives it (`None`: not drawn).
    unsafe fn record_shadow_pass(
        &self,
        cmd: vk::CommandBuffer,
        part: &Part,
        pass: usize,
        chosen: impl Fn(u32) -> Option<u8>,
    ) {
        let Some(buffers) = &part.buffers else {
            return;
        };
        let d = &self.gpu.device;
        let [vertex @ .., indices] = buffers;
        let (mut first, mut set, mut look) = (true, None, None);
        for draw in &part.draws[part.passes[pass].clone()] {
            if !draw.casts {
                continue;
            }
            let drawn = |i: u32| chosen(i) == Some(draw.lod);
            let mut runs = cull::runs(draw.first_instance, draw.instance_count, drawn).peekable();
            if runs.peek().is_none() {
                continue;
            }
            unsafe {
                if first {
                    let vertex: [vk::Buffer; 9] = std::array::from_fn(|i| vertex[i].buffer);
                    d.cmd_bind_vertex_buffers(cmd, 0, &vertex, &[0; 9]);
                    d.cmd_bind_index_buffer(cmd, indices.buffer, 0, vk::IndexType::UINT32);
                    first = false;
                }
                let bind = |at, set, offsets: &[u32]| {
                    let point = vk::PipelineBindPoint::GRAPHICS;
                    d.cmd_bind_descriptor_sets(cmd, point, self.layout, at, &[set], offsets);
                };
                if look != Some(draw.look) {
                    bind(1, part.look_set, &[draw.look]);
                    look = Some(draw.look);
                }
                if set != Some(draw.set) {
                    bind(0, part.sets[draw.set as usize], &[]);
                    set = Some(draw.set);
                }
                for (first_instance, instance_count) in runs {
                    d.cmd_draw_indexed(
                        cmd,
                        draw.index_count,
                        instance_count,
                        draw.first_index,
                        draw.vertex_offset,
                        first_instance,
                    );
                }
            }
        }
    }

    /// Sets how many seconds the sea's ripples have drifted for: a window's frames
    /// set it by the clock, a shot leaves it at 0 so it comes out the same each time.
    pub fn set_clock(&self, seconds: f32) {
        // Wrapped well inside f32's precision; the ripples' tiles repeat sooner.
        let s = if seconds.is_finite() {
            seconds.rem_euclid(3600.0)
        } else {
            0.0
        };
        self.clock.store(s.to_bits(), Ordering::Relaxed);
    }

    fn clock(&self) -> f32 {
        f32::from_bits(self.clock.load(Ordering::Relaxed))
    }

    /// The pass after the scene, inside the rendering [`crate::frame::Layers::record`]
    /// begins after it: each pixel the scene drew, read from `inputs`, fogged,
    /// tonemapped and graded as `light` has it from `camera`, into the target; where
    /// it drew nothing, the sky drawn before it, only the sea is drawn (its plane past
    /// the last streamed zone).
    pub fn post(
        &self,
        cmd: vk::CommandBuffer,
        camera: &Camera,
        extent: vk::Extent2D,
        light: &Light,
        inputs: Inputs,
    ) {
        // Nothing to draw: every pixel is the sky's. Its sets 0 and 1 are needed too:
        // it reads none of theirs, but Intel's driver reads every set its layout has
        // when it draws, and crashes on one never bound.
        let any = |(_, p): &(Option<u32>, Part)| p.sets.first().map(|&images| (images, p.look_set));
        let Some((images, look_set)) = self.parts.iter().find_map(any) else {
            return;
        };
        let Some(lamps) = &self.lamps else {
            return;
        };
        let d = &self.gpu.device;
        let mut written = lock(&self.post_inputs);
        if *written != Some(inputs) {
            // A frame still in flight may read the set: rewritten only once none is
            // (new views come with a new size or target, rarely).
            if written.is_some() {
                self.gpu.wait_idle();
            }
            let views = [
                (0, inputs.light, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL),
                (
                    1,
                    inputs.depth,
                    vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL,
                ),
            ];
            for (binding, view, layout) in views {
                let info = [vk::DescriptorImageInfo::default()
                    .image_view(view)
                    .image_layout(layout)];
                let write = vk::WriteDescriptorSet::default()
                    .dst_set(self.post_set)
                    .dst_binding(binding)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(&info);
                unsafe { d.update_descriptor_sets(&[write], &[]) };
            }
            *written = Some(inputs);
        }
        drop(written);
        // The rays to the pixels, not the matrix (fs_post): the point comes back
        // relative to the eye, where f32 keeps its precision far from the origin.
        let [f, r, u] = camera.axes();
        let [tx, ty] = camera.tangents();
        let rays = [
            [f[0], f[1], f[2], 0.0],
            [r[0] * tx, r[1] * tx, r[2] * tx, 0.0],
            [u[0] * ty, u[1] * ty, u[2] * ty, 0.0],
            [camera.z_near, self.clock(), 0.0, 0.0],
        ];
        let push = push(rays, camera, light);
        unsafe {
            whole(d, cmd, extent);
            d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, self.post_pipeline);
            d.cmd_push_constants(
                cmd,
                self.layout,
                vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
                0,
                bytemuck::bytes_of(&push),
            );
            d.cmd_bind_descriptor_sets(
                cmd,
                vk::PipelineBindPoint::GRAPHICS,
                self.layout,
                0,
                &[images, look_set, lamps.set, self.post_set],
                &[0],
            );
            d.cmd_draw(cmd, 3, 1, 0, 0);
        }
        // The shore's waves over the sea, with the same rays (vs_shore places them by
        // them, so the clock rides along).
        let shore = Pass::Shore as usize;
        let frustum = Frustum::new(&camera.view_proj());
        let mut bound = false;
        for (_, part) in &self.parts {
            if part.passes[shore].is_empty() {
                continue;
            }
            if !bound {
                unsafe {
                    d.cmd_bind_pipeline(
                        cmd,
                        vk::PipelineBindPoint::GRAPHICS,
                        self.pipelines[shore],
                    );
                }
                bound = true;
            }
            unsafe { self.record_pass(cmd, part, shore, &chosen(part, &frustum, camera)) };
        }
    }
}

/// Each of `part`'s placements' LOD seen from `camera`, or none: out of `frustum`, too
/// small, or a piece put away (a box that is a point, [`scene::HIDDEN`]).
fn chosen(part: &Part, frustum: &Frustum, camera: &Camera) -> Vec<Option<u8>> {
    let tangents = camera.tangents();
    (part.bounds.iter().zip(&part.lods))
        .map(|(b, lods)| match b {
            Some(b) if !frustum.sees(b) || b[0] == b[1] => None,
            b => cull::choose(b.as_ref(), lods, camera.origin, tangents),
        })
        .collect()
}

/// What the zone's shaders are pushed: `view_proj` (the scene's matrix, or the post
/// pass's rays), the eye, and `light` with its grading.
fn push(view_proj: [[f32; 4]; 4], camera: &Camera, light: &Light) -> Push {
    let [s, l, k] = [light.sun, light.sun_light, light.sky];
    let (first, second, share) = light.grade;
    // The water rides in the times' fraction, halved so it never rounds up into them.
    let wet = if light.wet.is_finite() {
        light.wet.clamp(0.0, 1.99)
    } else {
        0.0
    };
    let times = (first.min(3) + 4 * second.min(3)) as f32 + wet * 0.5;
    let share = if share.is_finite() {
        share.clamp(0.0, 1.0)
    } else {
        0.0
    };
    Push {
        view_proj,
        eye: [camera.origin[0], camera.origin[1], camera.origin[2], times],
        sun: [s[0], s[1], s[2], share],
        sun_light: [l[0], l[1], l[2], light.ground],
        sky: [k[0], k[1], k[2], light.lamps],
    }
}

/// Sets the viewport and scissor to the whole of `extent`.
unsafe fn whole(d: &ash::Device, cmd: vk::CommandBuffer, extent: vk::Extent2D) {
    unsafe {
        d.cmd_set_viewport(
            cmd,
            0,
            &[vk::Viewport {
                x: 0.0,
                y: 0.0,
                width: extent.width as f32,
                height: extent.height as f32,
                min_depth: 0.0,
                max_depth: 1.0,
            }],
        );
        d.cmd_set_scissor(
            cmd,
            0,
            &[vk::Rect2D {
                offset: vk::Offset2D::default(),
                extent,
            }],
        );
    }
}

fn hex(guid: &[u8; 16]) -> String {
    guid.iter().map(|b| format!("{b:02x}")).collect()
}

impl Drop for ZoneRenderer {
    fn drop(&mut self) {
        // Destroying a null handle does nothing, so a half-made renderer is fine.
        let d = &self.gpu.device;
        unsafe {
            d.destroy_descriptor_pool(self.pool, None);
            for p in self.pipelines.into_iter().chain(self.shadow_pipelines) {
                d.destroy_pipeline(p, None);
            }
            d.destroy_pipeline_layout(self.layout, None);
            d.destroy_pipeline(self.post_pipeline, None);
        }
    }
}

/// Triangle lists: positions, three sets of texture coordinates and two colours per
/// vertex, the transform per instance; depth test (reversed depth) and write; no culling, since
/// transforms may mirror. `fragment` is the fragment shader's SPIR-V and entry point.
/// The ground has its own vertex shader, in world space, which reads the texture
/// coordinates' 8 bytes as two sets of four weights, and its normals.
/// A decal blends by its alpha, doesn't write depth, and is pulled a little towards
/// the eye so it stays over the road it lies on. A window adds its light (the
/// fragment's colour, premultiplied) to what is behind it, kept as much as one less
/// its alpha says, and doesn't write depth either.
fn pipeline(
    gpu: &Gpu,
    layout: vk::PipelineLayout,
    color_format: vk::Format,
    (fragment, entry): (&[u8], &CStr),
    pass: Pass,
) -> Result<vk::Pipeline> {
    let d = &gpu.device;
    let (vertex, vertex_entry) = match pass {
        Pass::Ground => GROUND_VERT,
        Pass::Shore => SHORE_VERT,
        _ => VERT,
    };
    let vs = shader_module(gpu, vertex)?;
    let fs = match shader_module(gpu, fragment) {
        Ok(fs) => fs,
        Err(e) => {
            unsafe { d.destroy_shader_module(vs, None) };
            return Err(e);
        }
    };
    let stages = [
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::VERTEX)
            .module(vs)
            .name(vertex_entry),
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::FRAGMENT)
            .module(fs)
            .name(entry),
    ];
    let bindings = [
        vk::VertexInputBindingDescription {
            binding: 0,
            stride: 12,
            input_rate: vk::VertexInputRate::VERTEX,
        },
        vk::VertexInputBindingDescription {
            binding: 1,
            stride: size_of::<Instance>() as u32,
            input_rate: vk::VertexInputRate::INSTANCE,
        },
        vk::VertexInputBindingDescription {
            binding: 2,
            stride: 8,
            input_rate: vk::VertexInputRate::VERTEX,
        },
        vk::VertexInputBindingDescription {
            binding: 3,
            stride: 4,
            input_rate: vk::VertexInputRate::VERTEX,
        },
        vk::VertexInputBindingDescription {
            binding: 4,
            stride: 8,
            input_rate: vk::VertexInputRate::VERTEX,
        },
        vk::VertexInputBindingDescription {
            binding: 5,
            stride: 4,
            input_rate: vk::VertexInputRate::VERTEX,
        },
        vk::VertexInputBindingDescription {
            binding: 6,
            stride: 8,
            input_rate: vk::VertexInputRate::VERTEX,
        },
        vk::VertexInputBindingDescription {
            binding: 7,
            stride: 4,
            input_rate: vk::VertexInputRate::VERTEX,
        },
        vk::VertexInputBindingDescription {
            binding: 8,
            stride: 4,
            input_rate: vk::VertexInputRate::VERTEX,
        },
    ];
    let attribute = |location, binding, format, offset| vk::VertexInputAttributeDescription {
        location,
        binding,
        format,
        offset,
    };
    let row = vk::Format::R32G32B32A32_SFLOAT;
    let bytes = vk::Format::R8G8B8A8_UNORM;
    let mesh = [
        attribute(0, 0, vk::Format::R32G32B32_SFLOAT, 0),
        attribute(1, 1, row, 0),
        attribute(2, 1, row, 16),
        attribute(3, 1, row, 32),
        attribute(4, 2, vk::Format::R32G32_SFLOAT, 0),
        attribute(5, 3, bytes, 0),
        attribute(7, 4, vk::Format::R32G32_SFLOAT, 0),
        attribute(8, 5, bytes, 0),
        attribute(9, 6, vk::Format::R32G32_SFLOAT, 0),
        attribute(10, 7, vk::Format::R8G8B8A8_SNORM, 0),
        attribute(11, 8, vk::Format::R8G8B8A8_SNORM, 0),
    ];
    let ground = [
        attribute(0, 0, vk::Format::R32G32B32_SFLOAT, 0),
        attribute(4, 2, bytes, 0),
        attribute(5, 3, bytes, 0),
        attribute(6, 2, bytes, 4),
        attribute(10, 7, vk::Format::R8G8B8A8_SNORM, 0),
    ];
    let attributes: &[_] = if pass == Pass::Ground { &ground } else { &mesh };
    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default()
        .vertex_binding_descriptions(&bindings)
        .vertex_attribute_descriptions(attributes);
    let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
        .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
    let viewport = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1);
    // The shore blends by its alpha as a decal does, over the graded frame.
    let decal = pass == Pass::Decal || pass == Pass::Shore;
    let glass = pass == Pass::Glass;
    // With reversed depth, a positive bias moves towards the eye.
    let raster = vk::PipelineRasterizationStateCreateInfo::default()
        .polygon_mode(vk::PolygonMode::FILL)
        .cull_mode(vk::CullModeFlags::NONE)
        .depth_bias_enable(decal)
        .depth_bias_constant_factor(if decal { 4.0 } else { 0.0 })
        .depth_bias_slope_factor(if decal { 2.0 } else { 0.0 })
        .line_width(1.0);
    let multisample = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::TYPE_1);
    let depth = vk::PipelineDepthStencilStateCreateInfo::default()
        .depth_test_enable(true)
        .depth_write_enable(!decal && !glass)
        .depth_compare_op(vk::CompareOp::GREATER_OR_EQUAL);
    let blend_attachments = [vk::PipelineColorBlendAttachmentState::default()
        .color_write_mask(vk::ColorComponentFlags::RGBA)
        .blend_enable(decal || glass)
        .src_color_blend_factor(if glass {
            vk::BlendFactor::ONE
        } else {
            vk::BlendFactor::SRC_ALPHA
        })
        .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .color_blend_op(vk::BlendOp::ADD)
        .src_alpha_blend_factor(vk::BlendFactor::ZERO)
        .dst_alpha_blend_factor(vk::BlendFactor::ONE)
        .alpha_blend_op(vk::BlendOp::ADD)];
    let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&blend_attachments);
    let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
    let color_formats = [color_format];
    let mut rendering = vk::PipelineRenderingCreateInfo::default()
        .color_attachment_formats(&color_formats)
        .depth_attachment_format(DEPTH_FORMAT);
    let info = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertex_input)
        .input_assembly_state(&assembly)
        .viewport_state(&viewport)
        .rasterization_state(&raster)
        .multisample_state(&multisample)
        .depth_stencil_state(&depth)
        .color_blend_state(&blend)
        .dynamic_state(&dynamic)
        .layout(layout)
        .push_next(&mut rendering);
    let made = unsafe { d.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None) };
    unsafe {
        d.destroy_shader_module(vs, None);
        d.destroy_shader_module(fs, None);
    }
    Ok(made.map_err(|(_, e)| Error::from(e))?[0])
}

/// The sun's shadow map's draws: positions and the colour's coordinates alone, depth
/// only (reversed: 1 nearest the sun), both sides, pushed a little away from the sun
/// on slopes; `cut` the fragment shader that leaves out what a cut-out's alpha does,
/// none for what is solid.
fn shadow_pipeline(
    gpu: &Gpu,
    layout: vk::PipelineLayout,
    cut: Option<(&[u8], &CStr)>,
) -> Result<vk::Pipeline> {
    let d = &gpu.device;
    let vs = shader_module(gpu, SHADOW_VERT.0)?;
    let fs = match cut.map(|(spirv, _)| shader_module(gpu, spirv)).transpose() {
        Ok(fs) => fs,
        Err(e) => {
            unsafe { d.destroy_shader_module(vs, None) };
            return Err(e);
        }
    };
    let mut stages = vec![
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::VERTEX)
            .module(vs)
            .name(SHADOW_VERT.1),
    ];
    if let (Some(fs), Some((_, entry))) = (fs, cut) {
        stages.push(
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::FRAGMENT)
                .module(fs)
                .name(entry),
        );
    }
    let bindings = [
        vk::VertexInputBindingDescription {
            binding: 0,
            stride: 12,
            input_rate: vk::VertexInputRate::VERTEX,
        },
        vk::VertexInputBindingDescription {
            binding: 1,
            stride: size_of::<Instance>() as u32,
            input_rate: vk::VertexInputRate::INSTANCE,
        },
        vk::VertexInputBindingDescription {
            binding: 2,
            stride: 8,
            input_rate: vk::VertexInputRate::VERTEX,
        },
    ];
    let attribute = |location, binding, format, offset| vk::VertexInputAttributeDescription {
        location,
        binding,
        format,
        offset,
    };
    let row = vk::Format::R32G32B32A32_SFLOAT;
    let attributes = [
        attribute(0, 0, vk::Format::R32G32B32_SFLOAT, 0),
        attribute(1, 1, row, 0),
        attribute(2, 1, row, 16),
        attribute(3, 1, row, 32),
        attribute(4, 2, vk::Format::R32G32_SFLOAT, 0),
    ];
    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default()
        .vertex_binding_descriptions(&bindings)
        .vertex_attribute_descriptions(&attributes);
    let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
        .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
    let viewport = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1);
    // With reversed depth, a negative bias moves away from the sun.
    let raster = vk::PipelineRasterizationStateCreateInfo::default()
        .polygon_mode(vk::PolygonMode::FILL)
        .cull_mode(vk::CullModeFlags::NONE)
        .depth_bias_enable(true)
        .depth_bias_constant_factor(-2.0)
        .depth_bias_slope_factor(-1.5)
        .line_width(1.0);
    let multisample = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::TYPE_1);
    let depth = vk::PipelineDepthStencilStateCreateInfo::default()
        .depth_test_enable(true)
        .depth_write_enable(true)
        .depth_compare_op(vk::CompareOp::GREATER_OR_EQUAL);
    let blend = vk::PipelineColorBlendStateCreateInfo::default();
    let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
    let mut rendering =
        vk::PipelineRenderingCreateInfo::default().depth_attachment_format(SHADOW_FORMAT);
    let info = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertex_input)
        .input_assembly_state(&assembly)
        .viewport_state(&viewport)
        .rasterization_state(&raster)
        .multisample_state(&multisample)
        .depth_stencil_state(&depth)
        .color_blend_state(&blend)
        .dynamic_state(&dynamic)
        .layout(layout)
        .push_next(&mut rendering);
    let made = unsafe { d.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None) };
    unsafe {
        d.destroy_shader_module(vs, None);
        if let Some(fs) = fs {
            d.destroy_shader_module(fs, None);
        }
    }
    Ok(made.map_err(|(_, e)| Error::from(e))?[0])
}

/// The pass after the scene: one triangle over the screen, no vertex input, at depth
/// 0 tested less than the scene's (reversed depth: only where it drew), not written,
/// into `color_format` unblended.
fn post_pipeline(
    gpu: &Gpu,
    layout: vk::PipelineLayout,
    color_format: vk::Format,
) -> Result<vk::Pipeline> {
    let d = &gpu.device;
    let vs = shader_module(gpu, POST_VERT.0)?;
    let fs = match shader_module(gpu, POST.0) {
        Ok(fs) => fs,
        Err(e) => {
            unsafe { d.destroy_shader_module(vs, None) };
            return Err(e);
        }
    };
    let stages = [
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::VERTEX)
            .module(vs)
            .name(POST_VERT.1),
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::FRAGMENT)
            .module(fs)
            .name(POST.1),
    ];
    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
    let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
        .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
    let viewport = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1);
    let raster = vk::PipelineRasterizationStateCreateInfo::default()
        .polygon_mode(vk::PolygonMode::FILL)
        .cull_mode(vk::CullModeFlags::NONE)
        .line_width(1.0);
    let multisample = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::TYPE_1);
    let depth = vk::PipelineDepthStencilStateCreateInfo::default()
        .depth_test_enable(true)
        .depth_write_enable(false)
        .depth_compare_op(vk::CompareOp::ALWAYS);
    let blend_attachments = [vk::PipelineColorBlendAttachmentState::default()
        .color_write_mask(vk::ColorComponentFlags::RGBA)];
    let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&blend_attachments);
    let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
    let color_formats = [color_format];
    let mut rendering = vk::PipelineRenderingCreateInfo::default()
        .color_attachment_formats(&color_formats)
        .depth_attachment_format(DEPTH_FORMAT);
    let info = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertex_input)
        .input_assembly_state(&assembly)
        .viewport_state(&viewport)
        .rasterization_state(&raster)
        .multisample_state(&multisample)
        .depth_stencil_state(&depth)
        .color_blend_state(&blend)
        .dynamic_state(&dynamic)
        .layout(layout)
        .push_next(&mut rendering);
    let made = unsafe { d.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None) };
    unsafe {
        d.destroy_shader_module(vs, None);
        d.destroy_shader_module(fs, None);
    }
    Ok(made.map_err(|(_, e)| Error::from(e))?[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_array_is_laid_out_a_layer_after_another_with_its_mips() {
        // Two mips of 8 and 4 bytes a layer, three layers: the chunk holds mip 0 of
        // each layer, then mip 1 of each.
        let t = Texture {
            kind: Kind::Array,
            format: 0x36,
            flags: 0,
            width: 8,
            height: 4,
            layers: 3,
            mip_sizes: vec![8, 4],
            streamed: 0,
            chunk: [0; 16],
            group: String::new(),
        };
        let mut chunk = Vec::new();
        for (mip, size) in [(0u8, 8), (1, 4)] {
            for layer in 0..3u8 {
                chunk.extend(std::iter::repeat_n(mip * 10 + layer, size));
            }
        }
        let (mips, layers, layer_bytes, bytes) = array_layers(&t, &chunk).unwrap();
        assert_eq!((layers, layer_bytes, mips.len()), (3, 12, 2));
        assert_eq!([mips[0].offset, mips[1].offset], [0, 8]);
        assert_eq!(&bytes[..12], &[0, 0, 0, 0, 0, 0, 0, 0, 10, 10, 10, 10]);
        assert_eq!(&bytes[24..], &[2, 2, 2, 2, 2, 2, 2, 2, 12, 12, 12, 12]);
        // A flat texture, or a chunk cut short, is refused.
        assert!(
            array_layers(
                &Texture {
                    kind: Kind::Flat,
                    ..t.clone()
                },
                &chunk
            )
            .is_err()
        );
        assert!(array_layers(&t, &chunk[..30]).is_err());
    }

    #[test]
    fn textures_load_in_the_order_given_then_the_rest() {
        assert_eq!(load_order(&[], 3), [0, 1, 2]);
        assert_eq!(load_order(&[2, 0, 1], 3), [2, 0, 1]);
        assert_eq!(load_order(&[3, 1, 1, 9], 4), [3, 1, 0, 2]);
        assert_eq!(load_order(&[5], 0), [] as [usize; 0]);
    }

    #[test]
    fn the_sun_is_exposed_and_the_sky_follows_it() {
        let l = Lighting {
            sun_colour: [1.0, 0.5, 0.25],
            sun_intensity: std::f32::consts::PI * 1000.0,
            sun_rotation: [0.0, 90.0],
            sky_colour: [0.3, 0.3, 0.4],
            ground_colour: [0.1, 0.2, 0.3],
            ev: [10.0, 10.0],
            exposure_compensation: 0.0,
            retro_reflect: 0.0,
        };
        let light = Light::new(&l);
        // 1000 cd/m² for white, at 1 / (1.2 × 1024).
        let white = 1000.0 / 1228.8;
        for (got, want) in light
            .sun_light
            .iter()
            .zip([white, white / 2.0, white / 4.0])
        {
            assert!((got - want).abs() < 1e-5, "{got} {want}");
        }
        assert!((light.sun[1] - 1.0).abs() < 1e-6);
        // The sky as bright against the sun as at midday, where white is 1.376.
        let sky = white / 1.376_19;
        for (got, want) in light.sky.iter().zip([0.3 * sky, 0.3 * sky, 0.4 * sky]) {
            assert!((got - want).abs() < 1e-4, "{got} {want}");
        }
        assert!((light.ground - 0.2 * sky).abs() < 1e-4);
        // Midday's sun (170,000 lux at EV 15) leaves the sky's colours as they are.
        let midday = Light::new(&Lighting {
            sun_intensity: 170_000.0,
            ev: [15.0, 15.0],
            ..l
        });
        assert_eq!(
            midday.sky.map(|c| (c * 1e5).round()),
            [30_000.0, 30_000.0, 40_000.0]
        );
        // The lamps: off at midday; on under the moon (6 lux), at the exposure over π.
        assert_eq!(midday.lamps, 0.0);
        let night = Light::new(&Lighting {
            sun_intensity: 6.0,
            ev: [2.0, 2.0],
            ..l
        });
        assert!((night.lamps - 1.0 / (1.2 * 4.0) / std::f32::consts::PI).abs() < 1e-6);
    }

    #[test]
    fn lamps_come_on_as_the_sun_goes_down() {
        assert_eq!(lamps_on(170_000.0), 0.0);
        assert_eq!(lamps_on(10_000.0), 0.0);
        assert!((lamps_on(3162.28) - 0.5).abs() < 1e-4);
        assert_eq!(lamps_on(1000.0), 1.0);
        assert_eq!(lamps_on(800.0), 1.0);
        assert_eq!(lamps_on(6.0), 1.0);
        assert_eq!(lamps_on(0.0), 1.0);
        assert_eq!(lamps_on(f32::NAN), 0.0);
    }

    #[test]
    fn formats_map_to_vulkan_blocks() {
        assert_eq!(vk_format(0x37), Some(vk::Format::BC1_RGB_SRGB_BLOCK));
        assert_eq!(vk_format(0x39), Some(vk::Format::BC1_RGBA_SRGB_BLOCK));
        assert_eq!(vk_format(0x43), Some(vk::Format::BC7_SRGB_BLOCK));
        assert_eq!(vk_format(0x14), Some(vk::Format::R8G8B8A8_SRGB));
        assert_eq!(vk_format(0x12), Some(vk::Format::R8G8B8A8_UNORM));
        assert_eq!(vk_format(0x3A), None);
        // Every format the reader names has a Vulkan one.
        for f in frostbite::texture::FORMATS {
            assert!(vk_format(f.code).is_some(), "{}", f.name);
        }
    }
}
