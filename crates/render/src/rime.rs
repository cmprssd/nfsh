//! Draws Heat's screens: the [`Quad`]s `rime_layout.rs` makes of them, each a draw with its
//! place in push constants, through one pipeline a blend mode; the masks they show through
//! and the glyphs of their texts in buffers the shader reads.

use std::collections::HashMap;
use std::ffi::CStr;
use std::sync::Arc;

use ash::vk;
use frostbite::rime::{Address, BlendMode};
use gpu_allocator::MemoryLocation;

use crate::frame::FRAMES_IN_FLIGHT;
use crate::gpu::{Gpu, Result};
use crate::resource::{Buffer, Image, Mip};
use crate::rime_layout::{Drawing, Mask, Quad};
use crate::rime_text::HALF;
use crate::text::overlay_pipeline;

const VERT: (&[u8], &CStr) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/rime.vs_rime.spv")),
    c"vs_rime",
);
const FRAG: (&[u8], &CStr) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/rime.fs_rime.spv")),
    c"fs_rime",
);
const STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(
    vk::ShaderStageFlags::VERTEX.as_raw() | vk::ShaderStageFlags::FRAGMENT.as_raw(),
);

/// How a sampler goes past a texture's edge, each way of `Address`. Mirroring once needs a
/// feature not every device has, so it mirrors on.
const ADDRESSES: [vk::SamplerAddressMode; 4] = [
    vk::SamplerAddressMode::REPEAT,
    vk::SamplerAddressMode::MIRRORED_REPEAT,
    vk::SamplerAddressMode::CLAMP_TO_EDGE,
    vk::SamplerAddressMode::CLAMP_TO_BORDER,
];

fn address(a: Address) -> usize {
    match a {
        Address::Wrap => 0,
        Address::Mirror | Address::MirrorOnce => 1,
        Address::Clamp => 2,
        Address::Border => 3,
    }
}

/// The ways of blending a pipeline each is made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Blend {
    Normal,
    Solid,
    Darken,
    Multiply,
    Subtract,
    Lighten,
    Screen,
    Add,
}

const BLENDS: [Blend; 8] = [
    Blend::Normal,
    Blend::Solid,
    Blend::Darken,
    Blend::Multiply,
    Blend::Subtract,
    Blend::Lighten,
    Blend::Screen,
    Blend::Add,
];

/// What the shader makes of a colour for its blend: rime.wgsl's `FADE_…`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fade {
    None,
    White,
    HardMultiply,
    HardAdd,
}

/// The draws that make `mode`'s blending. Hard light, `2sd` for a colour `s` under a half
/// and `1 - 2(1 - s)(1 - d)` over it, is `d` times something plus something, so it takes
/// two. `Overlay` and `Difference`, which no element of Heat's has, draw as `Normal`.
fn draws(mode: BlendMode) -> &'static [(Blend, Fade)] {
    match mode {
        BlendMode::Normal | BlendMode::Overlay | BlendMode::Difference => {
            &[(Blend::Normal, Fade::None)]
        }
        BlendMode::HardLight => &[
            (Blend::Multiply, Fade::HardMultiply),
            (Blend::Add, Fade::HardAdd),
        ],
        BlendMode::Solid => &[(Blend::Solid, Fade::None)],
        BlendMode::Darken => &[(Blend::Darken, Fade::White)],
        BlendMode::Multiply => &[(Blend::Multiply, Fade::White)],
        BlendMode::Subtract => &[(Blend::Subtract, Fade::None)],
        BlendMode::Lighten => &[(Blend::Lighten, Fade::None)],
        BlendMode::Screen => &[(Blend::Screen, Fade::None)],
        BlendMode::Add => &[(Blend::Add, Fade::None)],
    }
}

impl Blend {
    /// The factors of the shader's colour and of what is under it, and how they join. The
    /// frame's own alpha is left alone.
    fn state(self) -> vk::PipelineColorBlendAttachmentState {
        use vk::{BlendFactor as F, BlendOp as O};
        let (src, dst, op) = match self {
            Self::Normal => (F::ONE, F::ONE_MINUS_SRC_ALPHA, O::ADD),
            Self::Solid => (F::ONE, F::ZERO, O::ADD),
            Self::Darken => (F::ONE, F::ONE, O::MIN),
            Self::Multiply => (F::DST_COLOR, F::ZERO, O::ADD),
            Self::Subtract => (F::ONE, F::ONE, O::REVERSE_SUBTRACT),
            Self::Lighten => (F::ONE, F::ONE, O::MAX),
            Self::Screen => (F::ONE, F::ONE_MINUS_SRC_COLOR, O::ADD),
            Self::Add => (F::ONE, F::ONE, O::ADD),
        };
        vk::PipelineColorBlendAttachmentState::default()
            .blend_enable(true)
            .src_color_blend_factor(src)
            .dst_color_blend_factor(dst)
            .color_blend_op(op)
            .src_alpha_blend_factor(F::ZERO)
            .dst_alpha_blend_factor(F::ONE)
            .alpha_blend_op(O::ADD)
            .color_write_mask(
                vk::ColorComponentFlags::R
                    | vk::ColorComponentFlags::G
                    | vk::ColorComponentFlags::B,
            )
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Push {
    edges: [f32; 4],
    corner: [f32; 4],
    uv: [f32; 4],
    colour: [f32; 4],
    sector: [f32; 4],
    how: [u32; 4],
    glyph: [u32; 4],
    far: [f32; 4],
}

/// What every device of Vulkan's takes.
const _: () = assert!(size_of::<Push>() <= 128);

/// rime.wgsl's `NONE`.
const NONE: u32 = u32::MAX;
/// The most masks and mask quads a frame draws with. The deepest of Heat's own nest 3.
const MAX_MASKS: usize = 1024;
const MAX_SHAPES: usize = 2048;
/// How many textures [`Rime::add`] has room for, those just taken away among them.
const MAX_ADDED: u32 = 48;

/// rime.wgsl's `Mask`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct GpuMask {
    ramp: [f32; 2],
    first: u32,
    count: u32,
    within: u32,
    invert: u32,
    pad: [u32; 2],
}

/// rime.wgsl's `Shape`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct Shape {
    across: [f32; 4],
    down: [f32; 4],
    uv: [f32; 4],
    opacity: [f32; 4],
}

const MASKS_SIZE: usize = MAX_MASKS * size_of::<GpuMask>();
const SHAPES_SIZE: usize = MAX_SHAPES * size_of::<Shape>();
const GLYPHS_SIZE: usize = 2 * HALF * size_of::<[u8; 4]>();

/// As many of `masks` as fit, for the shader. A quad that covers nothing is left out, and a
/// glyph: no mask of Heat's has text.
fn packed(masks: &[Mask]) -> (Vec<GpuMask>, Vec<Shape>) {
    let (mut packed, mut shapes) = (Vec::new(), Vec::new());
    for mask in masks.iter().take(MAX_MASKS) {
        let first = shapes.len();
        for q in mask.quads.iter().filter(|q| q.glyph.is_none()) {
            let Some([across, down, far]) = q.place.inverse() else {
                continue;
            };
            let sampled = match q.texture {
                None => 0.0,
                Some(_) if q.red => 2.0,
                Some(_) => 1.0,
            };
            shapes.push(Shape {
                across: [across[0], across[1], across[2], 0.0],
                down: [down[0], down[1], down[2], sampled],
                uv: q.uv,
                opacity: [q.color[3], far[0], far[1], far[2]],
            });
        }
        if shapes.len() > MAX_SHAPES {
            break;
        }
        packed.push(GpuMask {
            ramp: mask.ramp,
            first: first as u32,
            count: (shapes.len() - first) as u32,
            within: mask.within.map_or(NONE, |i| i as u32),
            invert: u32::from(mask.invert),
            pad: [0; 2],
        });
    }
    shapes.truncate(MAX_SHAPES);
    (packed, shapes)
}

/// The texture the mask at `innermost` or one round it has: Heat's have one at most.
fn mask_texture(masks: &[Mask], innermost: Option<usize>) -> Option<[u8; 16]> {
    let mut at = innermost;
    while let Some(mask) = at.and_then(|i| masks.get(i)) {
        if let Some(texture) = mask.quads.iter().find_map(|q| q.texture) {
            return Some(texture);
        }
        at = mask.within.filter(|&i| Some(i) < at);
    }
    None
}

/// Whether a texture of `format` holding `data` is white and opaque all over, as the two
/// that Heat's fills and masks are made with: both BC1.
pub fn is_white(format: vk::Format, data: &[u8]) -> bool {
    use vk::Format as F;
    let bc1 = matches!(format, F::BC1_RGB_SRGB_BLOCK | F::BC1_RGBA_SRGB_BLOCK);
    // Both ends white, and no texel the fourth colour, black or clear.
    let white = |block: &[u8]| {
        block[..4] == [255; 4] && (block[4..].iter()).all(|b| (0..4).all(|i| b >> (2 * i) & 3 != 3))
    };
    bc1 && !data.is_empty() && data.len().is_multiple_of(8) && data.chunks(8).all(white)
}

/// The pass and the textures it draws from.
pub struct Rime {
    gpu: Arc<Gpu>,
    /// One for each of [`BLENDS`].
    pipelines: Vec<vk::Pipeline>,
    layout: vk::PipelineLayout,
    /// The texture's set (the mask's too), the sampler's, then the masks'.
    set_layouts: [vk::DescriptorSetLayout; 3],
    /// By [`address`] across, then down.
    samplers: Vec<vk::Sampler>,
    sampler_sets: Vec<vk::DescriptorSet>,
    pool: vk::DescriptorPool,
    /// What a solid samples.
    white: vk::DescriptorSet,
    sets: HashMap<[u8; 16], vk::DescriptorSet>,
    /// The glyphs' texels, in two halves (`rime_text.rs`).
    glyphs: Buffer,
    /// A frame's masks, then their quads: a buffer and its set for each frame in flight.
    masks: Vec<(Buffer, vk::DescriptorSet)>,
    /// Which of them the next frame takes.
    next: usize,
    _images: Vec<Image>,
    /// What [`Rime::add`] brought.
    added: HashMap<[u8; 16], (vk::DescriptorSet, Image)>,
    /// What was taken away, a frame in flight may still draw, and at which frame.
    gone: Vec<(u64, vk::DescriptorSet, Image)>,
    /// How many frames were recorded.
    frame: u64,
}

impl Rime {
    /// The pass for drawing into `color_format` from `textures`, each by its partition.
    pub fn new(
        gpu: &Arc<Gpu>,
        color_format: vk::Format,
        textures: Vec<([u8; 16], Image)>,
    ) -> Result<Self> {
        let d = &gpu.device;
        let glyphs = Buffer::new(
            gpu,
            vk::BufferUsageFlags::STORAGE_BUFFER,
            GLYPHS_SIZE as u64,
            MemoryLocation::CpuToGpu,
        )?;
        // Made into `r`, so that its Drop frees what was made if a later step fails.
        let mut r = Self {
            gpu: gpu.clone(),
            pipelines: Vec::new(),
            layout: vk::PipelineLayout::null(),
            set_layouts: [vk::DescriptorSetLayout::null(); 3],
            samplers: Vec::new(),
            sampler_sets: Vec::new(),
            pool: vk::DescriptorPool::null(),
            white: vk::DescriptorSet::null(),
            sets: HashMap::new(),
            glyphs,
            masks: Vec::new(),
            next: 0,
            _images: Vec::new(),
            added: HashMap::new(),
            gone: Vec::new(),
            frame: 0,
        };
        let kinds = [
            vk::DescriptorType::SAMPLED_IMAGE,
            vk::DescriptorType::SAMPLER,
        ];
        let buffer = vk::DescriptorType::STORAGE_BUFFER;
        let bindings: [&[_]; 3] = [
            &kinds[..1],
            &kinds[1..],
            &[buffer, buffer, kinds[1], buffer],
        ];
        for (set, kinds) in r.set_layouts.iter_mut().zip(bindings) {
            let bindings = kinds.iter().enumerate().map(|(i, &kind)| {
                vk::DescriptorSetLayoutBinding::default()
                    .binding(i as u32)
                    .descriptor_type(kind)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::FRAGMENT)
            });
            let bindings: Vec<_> = bindings.collect();
            let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
            *set = unsafe { d.create_descriptor_set_layout(&info, None)? };
        }
        // In the shader's order: the quad's texture and sampler, the mask's texture, the masks.
        let sets = [0, 1, 0, 2].map(|i| r.set_layouts[i]);
        let ranges = [vk::PushConstantRange {
            stage_flags: STAGES,
            offset: 0,
            size: size_of::<Push>() as u32,
        }];
        let info = vk::PipelineLayoutCreateInfo::default()
            .set_layouts(&sets)
            .push_constant_ranges(&ranges);
        r.layout = unsafe { d.create_pipeline_layout(&info, None)? };
        for blend in BLENDS {
            let made = overlay_pipeline(gpu, r.layout, color_format, (VERT, FRAG), blend.state());
            r.pipelines.push(made?);
        }

        let images = textures.len() as u32 + 1 + MAX_ADDED;
        let samplers = (ADDRESSES.len() * ADDRESSES.len()) as u32;
        let frames = FRAMES_IN_FLIGHT as u32;
        let sizes = [
            (kinds[0], images),
            (kinds[1], samplers + frames),
            (buffer, 3 * frames),
        ];
        let sizes = sizes.map(|(ty, descriptor_count)| vk::DescriptorPoolSize {
            ty,
            descriptor_count,
        });
        let info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(images + samplers + frames)
            .pool_sizes(&sizes);
        r.pool = unsafe { d.create_descriptor_pool(&info, None)? };
        for across in ADDRESSES {
            for down in ADDRESSES {
                let info = vk::SamplerCreateInfo::default()
                    .mag_filter(vk::Filter::LINEAR)
                    .min_filter(vk::Filter::LINEAR)
                    .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
                    .max_lod(vk::LOD_CLAMP_NONE)
                    .border_color(vk::BorderColor::FLOAT_TRANSPARENT_BLACK)
                    .address_mode_u(across)
                    .address_mode_v(down)
                    .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE);
                let sampler = unsafe { d.create_sampler(&info, None)? };
                r.samplers.push(sampler);
                let info = vk::DescriptorImageInfo::default().sampler(sampler);
                let set = r.set(1, kinds[1], info)?;
                r.sampler_sets.push(set);
            }
        }
        let texel = [Mip {
            offset: 0,
            width: 1,
            height: 1,
        }];
        let white = Image::sampled(gpu, vk::Format::R8G8B8A8_UNORM, &texel, &[255; 4])?;
        r.white = r.image_set(white)?;
        for (partition, image) in textures {
            let set = r.image_set(image)?;
            r.sets.insert(partition, set);
        }
        for _ in 0..FRAMES_IN_FLIGHT {
            let frame = r.mask_set()?;
            r.masks.push(frame);
        }
        Ok(r)
    }

    fn image_set(&mut self, image: Image) -> Result<vk::DescriptorSet> {
        let info = vk::DescriptorImageInfo::default()
            .image_view(image.view)
            .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
        self._images.push(image);
        self.set(0, vk::DescriptorType::SAMPLED_IMAGE, info)
    }

    /// Has `image` be the texture `key` from the next frame on, until it is taken away.
    pub fn add(&mut self, key: [u8; 16], image: Image) -> Result<()> {
        self.remove(&key);
        let ty = vk::DescriptorType::SAMPLED_IMAGE;
        let info = vk::DescriptorImageInfo::default()
            .image_view(image.view)
            .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
        let done = |at: u64| self.frame > at + FRAMES_IN_FLIGHT as u64;
        let set = match self.gone.iter().position(|g| done(g.0)) {
            Some(i) => {
                let (_, set, _) = self.gone.swap_remove(i);
                self.write(set, ty, info);
                set
            }
            None => self.set(0, ty, info)?,
        };
        self.added.insert(key, (set, image));
        Ok(())
    }

    /// Takes away the texture `key` that [`Rime::add`] brought.
    pub fn remove(&mut self, key: &[u8; 16]) {
        if let Some((set, image)) = self.added.remove(key) {
            self.gone.push((self.frame, set, image));
        }
    }

    /// A frame's room for its masks.
    fn mask_set(&self) -> Result<(Buffer, vk::DescriptorSet)> {
        let d = &self.gpu.device;
        let buffer = Buffer::new(
            &self.gpu,
            vk::BufferUsageFlags::STORAGE_BUFFER,
            (MASKS_SIZE + SHAPES_SIZE) as u64,
            MemoryLocation::CpuToGpu,
        )?;
        let set = self.allocate(2)?;
        let part = |of: &Buffer, offset: usize, range: usize| {
            [vk::DescriptorBufferInfo::default()
                .buffer(of.buffer)
                .offset(offset as u64)
                .range(range as u64)]
        };
        let masks = part(&buffer, 0, MASKS_SIZE);
        let shapes = part(&buffer, MASKS_SIZE, SHAPES_SIZE);
        let glyphs = part(&self.glyphs, 0, GLYPHS_SIZE);
        let clamp = address(Address::Clamp);
        let sampler = self.samplers[clamp * ADDRESSES.len() + clamp];
        let sampler = [vk::DescriptorImageInfo::default().sampler(sampler)];
        let write = vk::WriteDescriptorSet::default().dst_set(set);
        let buffers = write.descriptor_type(vk::DescriptorType::STORAGE_BUFFER);
        let writes = [
            buffers.dst_binding(0).buffer_info(&masks),
            buffers.dst_binding(1).buffer_info(&shapes),
            buffers.dst_binding(3).buffer_info(&glyphs),
            write
                .descriptor_type(vk::DescriptorType::SAMPLER)
                .dst_binding(2)
                .image_info(&sampler),
        ];
        unsafe { d.update_descriptor_sets(&writes, &[]) };
        Ok((buffer, set))
    }

    fn allocate(&self, layout: usize) -> Result<vk::DescriptorSet> {
        let layouts = [self.set_layouts[layout]];
        let asked = vk::DescriptorSetAllocateInfo::default()
            .descriptor_pool(self.pool)
            .set_layouts(&layouts);
        Ok(unsafe { self.gpu.device.allocate_descriptor_sets(&asked)?[0] })
    }

    /// A set of the layout `layout` holding `info`.
    fn set(
        &self,
        layout: usize,
        ty: vk::DescriptorType,
        info: vk::DescriptorImageInfo,
    ) -> Result<vk::DescriptorSet> {
        let set = self.allocate(layout)?;
        self.write(set, ty, info);
        Ok(set)
    }

    /// Has `set`, which no frame in flight uses, hold `info`.
    fn write(&self, set: vk::DescriptorSet, ty: vk::DescriptorType, info: vk::DescriptorImageInfo) {
        let info = [info];
        let write = vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(0)
            .descriptor_type(ty)
            .image_info(&info);
        unsafe { self.gpu.device.update_descriptor_sets(&[write], &[]) };
    }

    /// Draws `drawing` over what was drawn, inside rendering begun at `extent`, once a
    /// frame. A quad whose texture the pass wasn't given, or whose mask there is no room
    /// for, is left out.
    pub fn record(
        &mut self,
        cmd: vk::CommandBuffer,
        extent: vk::Extent2D,
        drawing: &Drawing,
    ) -> Result<()> {
        self.frame += 1;
        let Drawing {
            quads,
            masks,
            texels,
        } = drawing;
        if !texels.is_empty() {
            let to = self.glyphs.mapped_mut()?;
            for t in texels {
                let from: &[u8] = bytemuck::cast_slice(&t.texels);
                let first = t.first as usize * size_of::<[u8; 4]>();
                if let Some(to) = to.get_mut(first..first + from.len()) {
                    to.copy_from_slice(from);
                }
            }
        }
        if quads.is_empty() || extent.width == 0 || extent.height == 0 {
            return Ok(());
        }
        let frame = self.next;
        self.next = (frame + 1) % self.masks.len();
        let (packed, shapes) = packed(masks);
        let (buffer, mask_set) = &mut self.masks[frame];
        let mask_set = *mask_set;
        let (masks_to, shapes_to) = buffer.mapped_mut()?.split_at_mut(MASKS_SIZE);
        let (packed_bytes, shapes) = (bytemuck::cast_slice(&packed), bytemuck::cast_slice(&shapes));
        masks_to[..packed_bytes.len()].copy_from_slice(packed_bytes);
        shapes_to[..shapes.len()].copy_from_slice(shapes);
        let d = &self.gpu.device;
        let [width, height] = [extent.width as f32, extent.height as f32];
        let viewport = vk::Viewport {
            x: 0.0,
            y: 0.0,
            width,
            height,
            min_depth: 0.0,
            max_depth: 1.0,
        };
        let scissor = vk::Rect2D {
            offset: vk::Offset2D::default(),
            extent,
        };
        unsafe {
            d.cmd_set_viewport(cmd, 0, &[viewport]);
            d.cmd_set_scissor(cmd, 0, &[scissor]);
        }
        let mut bound = None;
        for q in quads {
            if let Some(push) = push(q, [width, height], packed.len())
                && let Some(set) = self.texture(q.texture)
                && let Some(mask) = self.texture(mask_texture(masks, q.mask))
            {
                let [across, down] = q.address.map(address);
                let sampler = self.sampler_sets[across * ADDRESSES.len() + down];
                let sets = [set, sampler, mask, mask_set];
                for &(blend, fade) in draws(q.blend) {
                    let mut push = push;
                    push.how[0] = fade as u32;
                    unsafe {
                        if bound != Some(blend) {
                            bound = Some(blend);
                            let pipeline = self.pipelines[blend as usize];
                            d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, pipeline);
                        }
                        d.cmd_bind_descriptor_sets(
                            cmd,
                            vk::PipelineBindPoint::GRAPHICS,
                            self.layout,
                            0,
                            &sets,
                            &[],
                        );
                        let bytes = bytemuck::bytes_of(&push);
                        d.cmd_push_constants(cmd, self.layout, STAGES, 0, bytes);
                        d.cmd_draw(cmd, 6, 1, 0, 0);
                    }
                }
            }
        }
        Ok(())
    }

    /// The set of `texture`, white for none.
    fn texture(&self, texture: Option<[u8; 16]>) -> Option<vk::DescriptorSet> {
        let Some(t) = texture else {
            return Some(self.white);
        };
        let added = || self.added.get(&t).map(|a| a.0);
        self.sets.get(&t).copied().or_else(added)
    }
}

/// `q`'s push constants on a `frame` that has room for `masks` masks, but how it fades.
fn push(q: &Quad, [width, height]: [f32; 2], masks: usize) -> Option<Push> {
    let ([rx, ry, rw], [dx, dy, dw], [x, y, w]) = (q.place.x, q.place.y, q.place.origin);
    let mask = match q.mask {
        Some(i) if i >= masks => return None,
        mask => mask.map_or(NONE, |i| i as u32),
    };
    let (sector, meter) = q.sector.map_or(([0.0; 4], 0), |s| {
        let [cx, cy] = s.center;
        ([cx, cy, s.from, s.sweep], 1 + u32::from(s.fuzzy))
    });
    Some(Push {
        edges: [rx, ry, dx, dy],
        corner: [x, y, width, height],
        uv: q.uv,
        colour: q.color,
        sector,
        how: [0, meter, mask, 0],
        glyph: q
            .glyph
            .map_or([0; 4], |g| [g.first, g.size[0], g.size[1], 0]),
        far: [rw, dw, w, 0.0],
    })
}

impl Drop for Rime {
    fn drop(&mut self) {
        // Destroying a null handle does nothing, so a half-made pass is fine.
        let d = &self.gpu.device;
        unsafe {
            d.destroy_descriptor_pool(self.pool, None);
            for &p in &self.pipelines {
                d.destroy_pipeline(p, None);
            }
            d.destroy_pipeline_layout(self.layout, None);
            for &l in &self.set_layouts {
                d.destroy_descriptor_set_layout(l, None);
            }
            for &s in &self.samplers {
                d.destroy_sampler(s, None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rime_layout::Place;

    #[test]
    fn each_blend_draws_through_its_own_pipeline() {
        for (i, b) in BLENDS.into_iter().enumerate() {
            assert_eq!(b as usize, i, "{b:?}");
        }
    }

    #[test]
    fn hard_lights_two_draws_make_its_formula() {
        // What rime.wgsl's fades and the two pipelines make of `s` over `d`, opacity `a`.
        let drawn = |s: f32, d: f32, a: f32| {
            let under = d * ((2.0 * s).min((2.0 - 2.0 * s).max(0.0)) * a + 1.0 - a);
            under + (2.0 * s - 1.0).max(0.0) * a
        };
        for (s, d, a, wanted) in [
            (0.25, 0.5, 1.0, 0.25),
            (0.75, 0.5, 1.0, 0.75),
            (0.75, 0.5, 0.5, 0.625),
            (1.0, 0.2, 1.0, 1.0),
            (0.5, 0.3, 1.0, 0.3),
        ] {
            assert!((drawn(s, d, a) - wanted).abs() < 1e-6, "{s} over {d}");
        }
        assert_eq!(draws(BlendMode::HardLight).len(), 2);
    }

    #[test]
    fn only_a_white_opaque_texture_is_white() {
        let srgb = vk::Format::BC1_RGB_SRGB_BLOCK;
        let white = [255, 255, 255, 255, 0xAA, 0xAA, 0xAA, 0xAA];
        assert!(is_white(srgb, &white.repeat(2)));
        let mut black_texel = white;
        black_texel[6] = 0xAB;
        assert!(!is_white(srgb, &[white, black_texel].concat()));
        assert!(!is_white(srgb, &[0; 8]));
        assert!(!is_white(srgb, &[]));
        assert!(!is_white(vk::Format::BC3_SRGB_BLOCK, &white));
    }

    fn quad(texture: Option<[u8; 16]>, width: f32) -> Quad {
        Quad {
            place: Place {
                x: [width, 0.0, 0.0],
                y: [0.0, 50.0, 0.0],
                ..Place::flat(1.0, [10.0, 20.0])
            },
            uv: [0.0, 0.0, 1.0, 1.0],
            color: [0.0, 0.0, 0.0, 0.5],
            blend: BlendMode::Normal,
            texture,
            glyph: None,
            address: [Address::Clamp; 2],
            sector: None,
            mask: None,
            red: false,
        }
    }

    fn mask(quads: Vec<Quad>, within: Option<usize>) -> Mask {
        Mask {
            quads,
            ramp: [0.5; 2],
            invert: false,
            within,
        }
    }

    #[test]
    fn masks_are_packed_with_their_quads_undone() {
        let picture = quad(Some([1; 16]), 100.0);
        let red = Quad {
            red: true,
            ..picture
        };
        let masks = [
            mask(vec![quad(None, 0.0)], None),
            mask(vec![quad(None, 100.0), picture, red], Some(0)),
        ];
        let (packed, shapes) = packed(&masks);
        let runs: Vec<_> = (packed.iter())
            .map(|m| (m.first, m.count, m.within))
            .collect();
        // One flattened to nothing covers nothing.
        assert_eq!(runs, [(0, 0, NONE), (0, 3, 0)]);
        // The pixel (60, 45) is the middle of a quad at (10, 20), 100 by 50.
        let at = |row: [f32; 4]| row[0] * 60.0 + row[1] * 45.0 + row[2];
        assert!((at(shapes[0].across) - 0.5).abs() < 1e-6);
        assert!((at(shapes[0].down) - 0.5).abs() < 1e-6);
        assert_eq!([0, 1, 2].map(|i| shapes[i].down[3]), [0.0, 1.0, 2.0]);
        assert_eq!(shapes[0].opacity, [0.5, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn a_mask_with_no_room_hides_its_quad_and_one_round_it_lends_its_texture() {
        let many = vec![mask(vec![quad(None, 1.0); 3], None); MAX_MASKS];
        let (packed, shapes) = packed(&many);
        assert_eq!((packed.len(), shapes.len()), (MAX_SHAPES / 3, MAX_SHAPES));
        let mut q = quad(None, 1.0);
        q.mask = Some(packed.len());
        assert!(push(&q, [1.0; 2], packed.len()).is_none());

        let nested = [
            mask(vec![quad(Some([7; 16]), 1.0)], None),
            mask(vec![quad(None, 1.0)], Some(0)),
        ];
        assert_eq!(mask_texture(&nested, Some(1)), Some([7; 16]));
        assert_eq!(mask_texture(&nested[1..], None), None);
    }
}
