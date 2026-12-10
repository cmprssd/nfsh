//! Draws a [`Scene`] on the GPU: its buffers and textures uploaded once, one instanced
//! draw per mesh section, lit by a time of day's [`Light`]; opaque draws first, then
//! the ground, cut out, then decals blended over them, then cars' windows. Each frame draws only the
//! placements whose box is in view ([`crate::cull`]). A scene split by zone
//! ([`Scene::zones`]) is drawn as a [`Part`] for each, with what they share once.

use std::borrow::Cow;
use std::ffi::CStr;
use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ash::vk;
use frostbite::lighting::Lighting;
use frostbite::staging::Bytes;
use frostbite::terrain::GroundMap;
use frostbite::texture::{Kind, Texture, bc1_mean};

use crate::cull::{self, Bounds, Frustum};

use crate::Camera;
use crate::frame::Inputs;
use crate::gpu::{Error, Gpu, Result, lock};
use crate::lamps::Lamp;
use crate::resource::{Buffer, DEPTH_FORMAT, Image, LIGHT_FORMAT, Mip, Uploader};
use crate::scene::{self, Instance, Lods, Scene, Shading};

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
const ASPHALT: (&[u8], &CStr) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/zone.fs_asphalt.spv")),
    c"fs_asphalt",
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
}

impl Pass {
    fn of(shading: &Shading) -> Self {
        match shading {
            Shading::Colour
            | Shading::Grey { .. }
            | Shading::Solid { .. }
            | Shading::Livery { .. }
            | Shading::Swatch
            | Shading::Tyre { .. }
            | Shading::Parallax(_)
            | Shading::CopLight(_) => Self::Opaque,
            Shading::Asphalt(_) => Self::Asphalt,
            Shading::Ground => Self::Ground,
            Shading::Cutout | Shading::Vista => Self::Cutout,
            Shading::Decal { .. } | Shading::Blend => Self::Decal,
            Shading::Glass { .. } => Self::Glass,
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
    /// tyre's metal map and this its base colour ([`Shading::Tyre`]).
    tint: [f32; 4],
    /// A decal's opacity: the texture's blue and alpha weighted by this's `x` and `y`…
    select: [f32; 4],
    /// …times `opacity[0]`. A window's tint ([`Shading::Glass`]) in `opacity[1]`.
    opacity: [f32; 4],
    /// What a decal's texture's red is multiplied by: this when `w` is 1, else the
    /// vertex colour; `w` 2 for [`Shading::Blend`]: the texture's own colour, its
    /// opacity not weighed by the vertex colour.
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
    /// layer's tint…
    tint_bg: [f32; 4],
    /// …both layers' tiling (clean, damaged)…
    tiling: [f32; 4],
    /// …the layers' blend and the wheel paths' (offset, contrast each)…
    blend: [f32; 4],
    /// …the wheel paths' tint, with the bias both blends add in `w`…
    tyre_tint: [f32; 4],
    /// …the detail colours…
    detail: [[f32; 4]; 5],
    /// …and its edge ([`crate::scene::Edge`]): the shoulder's tiling, with 1 in `z`
    /// where the road gives way to the ground…
    edge: [f32; 4],
    /// …the dirt's offset, contrast and paint boost…
    dirt: [f32; 4],
    /// …and where the ground map lies: its corner (x, z) and one over its size.
    ground_map: [f32; 4],
    /// A cut-out draw's: the alpha under which a pixel is not drawn, and 1 in `y`
    /// for [`Shading::Vista`]'s normals (blue stored, mirrored behind) or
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
            Shading::Colour | Shading::Cutout | Shading::Ground => {}
            Shading::Grey { tint } => look.tint = rgb(tint, 1.0),
            Shading::Solid { colour } => look.tint = rgb(colour, 2.0),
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
            Shading::Parallax(p) => {
                look.parallax = [p.height, p.steps[0], p.steps[1], p.neutral];
            }
            Shading::CopLight(c) => look.glow = c.glow(),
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
            } => {
                look.select = [select[0], select[1], 0.0, 0.0];
                look.opacity[0] = opacity;
                if let Some(c) = colour {
                    look.colour = [c[0], c[1], c[2], 1.0];
                }
            }
        }
        look
    }
}

/// What moved since the last frame ([`ZoneRenderer::take_moves`]): instances by
/// index, and moving lights by their index among [`Scene::moving_lights`].
#[derive(Debug, Default)]
pub struct Moves {
    pub instances: Vec<(usize, Instance)>,
    pub lights: Vec<(usize, Lamp)>,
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
}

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
    pipelines: [vk::Pipeline; 6],
    layout: vk::PipelineLayout,
    set_layout: vk::DescriptorSetLayout,
    /// The looks' set: one dynamic uniform buffer.
    look_layout: vk::DescriptorSetLayout,
    /// The lamps' set: their lights and their grid ([`crate::lamps`]), two storage
    /// buffers.
    lamp_layout: vk::DescriptorSetLayout,
    lamp_set: vk::DescriptorSet,
    lamp_buffers: Option<[Buffer; 4]>,
    /// The pass after the scene ([`ZoneRenderer::post`]): its pipeline, and its set
    /// (the scene's light and depth), with the views it was last written with.
    post_pipeline: vk::Pipeline,
    post_layout: vk::DescriptorSetLayout,
    post_set: vk::DescriptorSet,
    post_inputs: Mutex<Option<Inputs>>,
    sampler: vk::Sampler,
    pool: vk::DescriptorPool,
    /// The grey one first, then each texture that uploaded, then the ground's detail
    /// layers' diffuse, normal and far detail maps (texture arrays), the grading and
    /// the fogs' gradients.
    images: Vec<Image>,
    /// The scene's zones' ([`Scene::zones`]), after one for what is in none (the cars),
    /// whose instances are those that move; that one alone when none is in a zone.
    parts: Vec<Part>,
    /// Instances moved since the last [`ZoneRenderer::upload_moves`], by index.
    moved: Vec<(usize, Instance)>,
    /// Where the moving lights start in the lamps buffer, how many there are, and
    /// those moved since the last upload, by their index among them.
    moving: (usize, usize),
    moved_lights: Vec<(usize, Lamp)>,
    /// Textures drawn grey, with why.
    pub missing: Vec<(String, String)>,
    /// The pixels uploaded, in bytes, and the time their images took to make and fill.
    pub texture_bytes: u64,
    pub texture_upload: Duration,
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
    passes: [Range<usize>; 6],
    /// Each instance's box in world space, for culling ([`cull::instance_bounds`]).
    bounds: Vec<Option<Bounds>>,
    /// Each instance's LODs ([`Scene::lods`]), as many as its boxes.
    lods: Vec<Lods>,
    /// `None` when it draws nothing (Vulkan has no empty buffers to bind).
    buffers: Option<[Buffer; 10]>,
    /// The looks, each at a multiple of [`LOOK_STRIDE`].
    looks: Option<Buffer>,
    /// The ground's map (a texture array), and its size in bytes.
    map: Image,
    map_bytes: u64,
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

/// A draw's images, as indices into [`ZoneRenderer`]'s: its colour (binding 0),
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
            pipelines: [vk::Pipeline::null(); 6],
            layout: vk::PipelineLayout::null(),
            set_layout: vk::DescriptorSetLayout::null(),
            look_layout: vk::DescriptorSetLayout::null(),
            lamp_layout: vk::DescriptorSetLayout::null(),
            lamp_set: vk::DescriptorSet::null(),
            lamp_buffers: None,
            post_pipeline: vk::Pipeline::null(),
            post_layout: vk::DescriptorSetLayout::null(),
            post_set: vk::DescriptorSet::null(),
            post_inputs: Mutex::new(None),
            sampler: vk::Sampler::null(),
            pool: vk::DescriptorPool::null(),
            images: Vec::new(),
            parts: Vec::new(),
            moved: Vec::new(),
            moving: (0, 0),
            moved_lights: Vec::new(),
            missing: Vec::new(),
            texture_bytes: 0,
            texture_upload: Duration::ZERO,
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
        r.set_layout = unsafe {
            d.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                None,
            )?
        };
        let ranges = [vk::PushConstantRange {
            stage_flags: vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
            offset: 0,
            size: size_of::<Push>() as u32,
        }];
        let look_bindings = [vk::DescriptorSetLayoutBinding::default()
            .binding(0)
            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::FRAGMENT)];
        r.look_layout = unsafe {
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
        let lamp_bindings = [
            storage(0),
            storage(1),
            storage(3),
            storage(5),
            image(2),
            image(4),
        ];
        r.lamp_layout = unsafe {
            d.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&lamp_bindings),
                None,
            )?
        };
        let post_bindings = [image(0), image(1)];
        r.post_layout = unsafe {
            d.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&post_bindings),
                None,
            )?
        };
        let set_layouts = [r.set_layout, r.look_layout, r.lamp_layout, r.post_layout];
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
        ]
        .into_iter()
        .enumerate()
        {
            r.pipelines[at] = pipeline(gpu, r.layout, LIGHT_FORMAT, fragment, pass)?;
        }
        r.post_pipeline = post_pipeline(gpu, r.layout, color_format)?;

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
        r.images.push(grey);
        // Declared after `r`, so dropped first on failure: it waits for its copies
        // before their images go.
        let mut uploader = Uploader::new(gpu, UPLOAD_HALF)?;
        // The ground's detail first: read first, it would otherwise hold the start of
        // the staging ring (`Bytes::Staged`) while the scene's textures go up.
        let ([ground, ground_normals, ground_far], detail_look) =
            r.upload_detail(&mut uploader, scene, detail, far)?;
        // Each of the scene's textures' image; the grey one for those that failed.
        // Loaded in `order`, they are numbered and listed in the scene's: the draws are
        // sorted by their images, and the order of draws that tie in depth shows.
        let mut uploaded: Vec<Option<_>> = scene.textures.iter().map(|_| None).collect();
        for i in load_order(order, scene.textures.len()) {
            uploaded[i] = Some(r.upload(&mut uploader, load(&scene.textures[i])));
        }
        let mut texture_images = Vec::with_capacity(uploaded.len());
        for (guid, upload) in scene.textures.iter().zip(uploaded) {
            match upload {
                Some(Ok(image)) => {
                    texture_images.push(r.images.len());
                    r.images.push(image);
                }
                Some(Err((name, why))) => {
                    let name = name.unwrap_or_else(|| hex(guid));
                    r.missing.push((name, why));
                    texture_images.push(0);
                }
                None => texture_images.push(0),
            }
        }
        let ground_image = r.images.len();
        r.images.push(ground);
        r.images.push(ground_normals);
        r.images.push(ground_far);
        // Each part's own copy of its share of the scene, made on a thread one ahead of
        // the upload, goes once it is uploaded.
        std::thread::scope(|s| -> Result<()> {
            let (made, parts) = std::sync::mpsc::sync_channel(0);
            s.spawn(move || {
                if scene.zones.is_empty() {
                    let _ = made.send(Cow::Borrowed(scene));
                    return;
                }
                let zones = scene::zones(scene).into_iter().map(Some);
                for zone in std::iter::once(None).chain(zones) {
                    // The upload failed: no more are wanted.
                    if made.send(Cow::Owned(scene::part(scene, zone))).is_err() {
                        return;
                    }
                }
            });
            for own in parts {
                let map = r.upload_ground_map(&mut uploader, own.ground_map.as_ref())?;
                let part = r.part(&own, map, &texture_images, ground_image, &detail_look)?;
                r.parts.push(part);
            }
            Ok(())
        })?;
        let start = Instant::now();
        uploader.finish()?;
        r.texture_upload += start.elapsed();

        let sizes = [
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::SAMPLED_IMAGE,
                // The grading's and the fogs' gradients, and the scene's light and
                // depth for the pass after.
                descriptor_count: 4,
            },
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::STORAGE_BUFFER,
                descriptor_count: 4,
            },
        ];
        r.pool = unsafe {
            d.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default()
                    .max_sets(2)
                    .pool_sizes(&sizes),
                None,
            )?
        };

        // The lamps: always a set, with one dark light where the zone has none; and
        // the times' fogs beside them, with no fog where there are none.
        let (mut lamps, mut grid) = crate::lamps::grid(&scene.lights);
        crate::lamps::with_moving(&mut lamps, &mut grid, &scene.moving_lights);
        let n = scene.moving_lights.len().min(crate::lamps::MOST_MOVING);
        r.moving = (lamps.len() - n, n);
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
                    .map_err(|e| r.missing.push(("fog gradient".into(), e.0)))
                    .ok()
            })
            .collect();
        let (gradients, made) = crate::fog::gradients(gpu, &loaded, &mut r.missing)?;
        for (fog, made) in fogs.iter_mut().zip(made) {
            if !made {
                fog.sky[2] = 0.0;
            }
        }
        // The times' local light grids, one unlit point where there are none.
        let local: &[[f32; 4]] = if scene.local_light.is_empty() {
            &[[0.0; 4]]
        } else {
            &scene.local_light
        };
        let usage = vk::BufferUsageFlags::STORAGE_BUFFER;
        let buffers = [
            Buffer::upload(gpu, usage, bytemuck::cast_slice(&lamps))?,
            Buffer::upload(gpu, usage, bytemuck::cast_slice(&grid))?,
            Buffer::upload(gpu, usage, bytemuck::cast_slice(&fogs))?,
            Buffer::upload(gpu, usage, bytemuck::cast_slice(local))?,
        ];
        let layouts = [r.lamp_layout, r.post_layout];
        [r.lamp_set, r.post_set] = unsafe {
            let sets = d.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(r.pool)
                    .set_layouts(&layouts),
            )?;
            [sets[0], sets[1]]
        };
        for (binding, b) in [0, 1, 3, 5].into_iter().zip(&buffers) {
            let info = [vk::DescriptorBufferInfo::default()
                .buffer(b.buffer)
                .offset(0)
                .range(vk::WHOLE_SIZE)];
            let write = vk::WriteDescriptorSet::default()
                .dst_set(r.lamp_set)
                .dst_binding(binding)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .buffer_info(&info);
            unsafe { d.update_descriptor_sets(&[write], &[]) };
        }
        r.lamp_buffers = Some(buffers);
        // The grading's LUTs and the fogs' gradients, beside the lamps.
        r.images.push(crate::grade::image(gpu, &scene.grades)?);
        r.images.push(gradients);
        let n = r.images.len();
        for (binding, image) in [(2, n - 2), (4, n - 1)] {
            let info = [vk::DescriptorImageInfo::default()
                .image_view(r.images[image].view)
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
            let write = vk::WriteDescriptorSet::default()
                .dst_set(r.lamp_set)
                .dst_binding(binding)
                .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                .image_info(&info);
            unsafe { d.update_descriptor_sets(&[write], &[]) };
        }
        Ok(r)
    }

    /// Uploads what draws `scene`, a share of the renderer's: its ground map `map`
    /// already (with its look and bytes, [`Self::upload_ground_map`]), its textures'
    /// images `texture_images` by their index in [`Scene::textures`], the ground
    /// detail's three from `ground_image` on, drawn as `detail_look` has it.
    fn part(
        &self,
        scene: &Scene,
        (map, map_look, map_bytes): (Image, [f32; 4], u64),
        texture_images: &[usize],
        ground_image: usize,
        detail_look: &DetailLook,
    ) -> Result<Part> {
        let (gpu, d) = (&self.gpu, &self.gpu.device);
        let mut lods = scene.lods.clone();
        lods.resize(scene.instances.len(), Lods::ONE);
        // As the renderer: whatever was made is destroyed by its Drop on failure.
        let mut part = Part {
            gpu: gpu.clone(),
            pool: vk::DescriptorPool::null(),
            sets: Vec::new(),
            look_set: vk::DescriptorSet::null(),
            draws: Vec::new(),
            passes: Default::default(),
            bounds: cull::instance_bounds(scene),
            lods,
            buffers: None,
            looks: None,
            map,
            map_bytes,
        };
        if scene.draws.is_empty() {
            return Ok(part);
        }
        let vertex = vk::BufferUsageFlags::VERTEX_BUFFER;
        let index = vk::BufferUsageFlags::INDEX_BUFFER;
        part.buffers = Some(Buffer::upload_all(
            gpu,
            [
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
            ],
        )?);

        let image_of = |t: Option<u32>| {
            t.and_then(|t| texture_images.get(t as usize).copied())
                .unwrap_or(0)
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
        let layouts = vec![self.set_layout; distinct.len()];
        part.sets = unsafe {
            d.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(part.pool)
                    .set_layouts(&layouts),
            )?
        };
        for (set, images) in part.sets.iter().zip(&distinct) {
            let shared = [
                (8, &part.map),
                (9, &self.images[ground_image]),
                (11, &self.images[ground_image + 1]),
                (12, &self.images[ground_image + 2]),
            ];
            let own = images.iter().map(|&i| &self.images[i]);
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
                // The ground, and asphalt where it gives way to it, draw its detail.
                let edge = matches!(draw.shading, Shading::Asphalt(a) if a.edge.is_some());
                if draw.shading == Shading::Ground || edge {
                    (look.scale, look.inverse_mean, look.far, look.far_channel) = *detail_look;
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
        let buffer = Buffer::upload(gpu, vk::BufferUsageFlags::UNIFORM_BUFFER, &bytes)?;
        let layouts = [self.look_layout];
        part.look_set = unsafe {
            d.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(part.pool)
                    .set_layouts(&layouts),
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

    /// What each part takes in the GPU's memory, in bytes, without the textures they
    /// share: first what is in no zone, then each of [`scene::zones`].
    pub fn part_bytes(&self) -> Vec<u64> {
        self.parts.iter().map(Part::bytes).collect()
    }

    /// The Vulkan format `texture` is sampled in, if this device can filter it.
    fn sampled_format(&self, texture: &Texture) -> std::result::Result<vk::Format, String> {
        sampled_format(&self.gpu, texture)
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
        uploader: &mut Uploader,
        scene: &Scene,
        detail: Vec<DetailTextures>,
        far: Vec<frostbite::Result<Loaded>>,
    ) -> Result<([Image; 3], DetailLook)> {
        let mut look: DetailLook = ([[0.0; 4]; 2], [[0.0; 4]; 8], [[0.0; 4]; 8], [[0.0; 4]; 8]);
        let (diffuse, normals): (Vec<_>, Vec<_>) = scene
            .detail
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
        let maps = crate::scene::far_maps(&scene.detail);
        let (far, far_drawn) = self.upload_layers(
            uploader,
            maps.iter().cloned().zip(far).map(Some),
            |_, _, _| Ok(()),
        )?;
        for (slot, (d, mean)) in scene.detail.iter().zip(means).enumerate() {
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
        Ok(([diffuse, normals, far], look))
    }

    /// Uploads `slots` as one texture array, a layer per slot, each checked by
    /// `check` (given its slot) and like the first that uploads (the same format,
    /// mips and size); with whether each slot uploaded. A slot that has no texture,
    /// or one that fails (listed in `missing`), is zeros. With none, one grey layer.
    fn upload_layers(
        &mut self,
        uploader: &mut Uploader,
        slots: impl Iterator<Item = Option<(String, frostbite::Result<Loaded>)>>,
        mut check: impl FnMut(usize, &Texture, &[u8]) -> std::result::Result<(), String>,
    ) -> Result<(Image, Vec<bool>)> {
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
            let image = uploader.sampled_array(vk::Format::R8G8B8A8_UNORM, &grey, (1, 4), &data)?;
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
        let image = uploader.sampled_array(format, &mips, (count, size as u64), &data)?;
        self.texture_upload += start.elapsed();
        self.texture_bytes += data.len() as u64;
        Ok((image, uploaded))
    }

    /// Uploads the ground's map as a four-layer array: its colours, its weights (four
    /// in each of two layers), then its normals; with its look: its corner and one
    /// over its size; and its bytes. Without a map, one grey texel without weights or a normal.
    fn upload_ground_map(
        &mut self,
        uploader: &mut Uploader,
        map: Option<&GroundMap>,
    ) -> Result<(Image, [f32; 4], u64)> {
        let format = vk::Format::R8G8B8A8_UNORM;
        let Some(m) = map.filter(|m| m.width > 0 && m.height > 0) else {
            let one = [Mip {
                offset: 0,
                width: 1,
                height: 1,
            }];
            let data = [128, 128, 128, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            return Ok((
                uploader.sampled_array(format, &one, (4, 4), &data)?,
                [0.0; 4],
                data.len() as u64,
            ));
        };
        let texels = m.width * m.height;
        let mut data: Vec<u8> = Vec::with_capacity(texels * 16);
        data.extend(m.colours.iter().flatten());
        data.resize(texels * 4, 0);
        for half in [0, 4] {
            data.extend(m.weights.iter().flat_map(|w| &w[half..half + 4]));
            data.resize(data.len().next_multiple_of(texels * 4), 0);
        }
        data.extend(m.normals.iter().flatten());
        data.resize(texels * 16, 0);
        let mip = [Mip {
            offset: 0,
            width: m.width as u32,
            height: m.height as u32,
        }];
        let image = uploader.sampled_array(format, &mip, (4, texels as u64 * 4), &data)?;
        let bytes = data.len() as u64;
        self.texture_bytes += bytes;
        let size = [m.width, m.height].map(|n| n as f32 * m.texel);
        let look = [m.min[0], m.min[1], 1.0 / size[0], 1.0 / size[1]];
        Ok((image, look, bytes))
    }

    /// Uploads one loaded texture; on failure, its name if known and why.
    fn upload(
        &mut self,
        uploader: &mut Uploader,
        loaded: frostbite::Result<Loaded>,
    ) -> std::result::Result<Image, (Option<String>, String)> {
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
            .sampled(format, &mips, data)
            .map_err(|e| fail(e.0))?;
        self.texture_upload += start.elapsed();
        self.texture_bytes += bytes;
        Ok(image)
    }

    /// Records the zone's draws, inside rendering begun at `extent`.
    /// Moves instance `i` (a car) to `instance`, its box `local` in its own space
    /// ([`cull::local_bounds`]): culled there from the next frame, and drawn there
    /// once [`Self::take_moves`] and [`Self::upload_moves`] have recorded the change.
    /// One past the scene's instances is passed over, as is one in a zone
    /// ([`Scene::zones`]): zones' stay put.
    pub fn move_instance(&mut self, i: usize, instance: Instance, local: &Bounds) {
        let Some(b) = self.parts.first_mut().and_then(|p| p.bounds.get_mut(i)) else {
            return;
        };
        *b = Some(cull::place(local, &instance));
        self.moved.retain(|&(at, _)| at != i);
        self.moved.push((i, instance));
    }

    /// Moves the scene's moving light `i` ([`Scene::moving_lights`]) to `light`; one
    /// it doesn't have is ignored.
    pub fn move_light(&mut self, i: usize, light: &frostbite::lights::Light) {
        if i >= self.moving.1 {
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
        }
    }

    /// Records `moves` into the instance buffer, in the command stream's order: frames
    /// still in flight draw the instances where they were, the frames after where
    /// they are. Outside rendering (a buffer update can't be made inside it).
    pub fn upload_moves(&self, cmd: vk::CommandBuffer, moves: &Moves) {
        self.upload_lights(cmd, &moves.lights);
        let moves = &moves.instances;
        let Some([_, instances, ..]) = self.parts.first().and_then(|p| p.buffers.as_ref()) else {
            return;
        };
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
            for (i, instance) in moves {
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

    /// Records the moved lights into the lamps buffer, as [`Self::upload_moves`] does
    /// the instances: the frames before read them where they were.
    fn upload_lights(&self, cmd: vk::CommandBuffer, moved: &[(usize, Lamp)]) {
        let Some([lamps, ..]) = &self.lamp_buffers else {
            return;
        };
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
                let offset = (self.moving.0 + i) as u64 * size;
                if *i < self.moving.1 && offset + size <= lamps.size {
                    d.cmd_update_buffer(cmd, lamps.buffer, offset, bytemuck::bytes_of(lamp));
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
                &[self.lamp_set],
                &[],
            );
            // Each placement's LOD, or none: out of view or too small. The part in no
            // zone last, so the cars' windows blend over the zones' decals.
            let frustum = Frustum::new(&push.view_proj);
            let tangents = camera.tangents();
            let parts: Vec<(&Part, Vec<Option<u8>>)> = (self.parts.iter().skip(1))
                .chain(self.parts.first())
                .map(|part| {
                    let chosen = (part.bounds.iter().zip(&part.lods))
                        .map(|(b, lods)| match b {
                            Some(b) if !frustum.sees(b) => None,
                            b => cull::choose(b.as_ref(), lods, camera.origin, tangents),
                        })
                        .collect();
                    (part, chosen)
                })
                .collect();
            // Each pass over every part before the next: what blends lies over all
            // the zones' opaque surfaces, not its own zone's alone.
            for (pass, &pipeline) in self.pipelines.iter().enumerate() {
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

    /// The pass after the scene, inside the rendering [`crate::frame::Layers::record`]
    /// begins after it: each pixel the scene drew, read from `inputs`, fogged,
    /// tonemapped and graded as `light` has it from `camera`, into the target; where
    /// it drew nothing is left for the sky.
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
        let any = |p: &Part| p.sets.first().map(|&images| (images, p.look_set));
        let Some((images, look_set)) = self.parts.iter().find_map(any) else {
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
            [camera.z_near, 0.0, 0.0, 0.0],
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
                &[images, look_set, self.lamp_set, self.post_set],
                &[0],
            );
            d.cmd_draw(cmd, 3, 1, 0, 0);
        }
    }
}

/// What the zone's shaders are pushed: `view_proj` (the scene's matrix, or the post
/// pass's rays), the eye, and `light` with its grading.
fn push(view_proj: [[f32; 4]; 4], camera: &Camera, light: &Light) -> Push {
    let [s, l, k] = [light.sun, light.sun_light, light.sky];
    let (first, second, share) = light.grade;
    let times = (first.min(3) + 4 * second.min(3)) as f32;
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
            for p in self.pipelines {
                d.destroy_pipeline(p, None);
            }
            d.destroy_pipeline_layout(self.layout, None);
            d.destroy_descriptor_set_layout(self.set_layout, None);
            d.destroy_descriptor_set_layout(self.look_layout, None);
            d.destroy_descriptor_set_layout(self.lamp_layout, None);
            d.destroy_pipeline(self.post_pipeline, None);

            d.destroy_descriptor_set_layout(self.post_layout, None);
            d.destroy_sampler(self.sampler, None);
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
    let (vertex, vertex_entry) = if pass == Pass::Ground {
        GROUND_VERT
    } else {
        VERT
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
    let decal = pass == Pass::Decal;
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
        .depth_compare_op(vk::CompareOp::LESS);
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
