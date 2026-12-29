//! Draws Heat's screens: the [`Quad`]s `rime_layout.rs` makes of them, each a draw with its
//! place in push constants, through one pipeline a blend mode.

use std::collections::HashMap;
use std::ffi::CStr;
use std::sync::Arc;

use ash::vk;
use frostbite::rime::{Address, BlendMode};

use crate::gpu::{Gpu, Result};
use crate::resource::{Image, Mip};
use crate::rime_layout::Quad;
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

/// `mode`'s blending. No fixed blend does `HardLight`, which two of Heat's elements have,
/// nor `Overlay` and `Difference`, which none has: they draw as `Normal`.
fn blend(mode: BlendMode) -> Blend {
    match mode {
        BlendMode::Normal | BlendMode::Overlay | BlendMode::HardLight | BlendMode::Difference => {
            Blend::Normal
        }
        BlendMode::Solid => Blend::Solid,
        BlendMode::Darken => Blend::Darken,
        BlendMode::Multiply => Blend::Multiply,
        BlendMode::Subtract => Blend::Subtract,
        BlendMode::Lighten => Blend::Lighten,
        BlendMode::Screen => Blend::Screen,
        BlendMode::Add => Blend::Add,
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
    white: [f32; 4],
}

/// The pass and the textures it draws from.
pub struct Rime {
    gpu: Arc<Gpu>,
    /// One for each of [`BLENDS`].
    pipelines: Vec<vk::Pipeline>,
    layout: vk::PipelineLayout,
    /// The texture's set, then the sampler's.
    set_layouts: [vk::DescriptorSetLayout; 2],
    /// By [`address`] across, then down.
    samplers: Vec<vk::Sampler>,
    sampler_sets: Vec<vk::DescriptorSet>,
    pool: vk::DescriptorPool,
    /// What a solid samples.
    white: vk::DescriptorSet,
    sets: HashMap<[u8; 16], vk::DescriptorSet>,
    _images: Vec<Image>,
}

impl Rime {
    /// The pass for drawing into `color_format` from `textures`, each by its partition.
    pub fn new(
        gpu: &Arc<Gpu>,
        color_format: vk::Format,
        textures: Vec<([u8; 16], Image)>,
    ) -> Result<Self> {
        let d = &gpu.device;
        // Made into `r`, so that its Drop frees what was made if a later step fails.
        let mut r = Self {
            gpu: gpu.clone(),
            pipelines: Vec::new(),
            layout: vk::PipelineLayout::null(),
            set_layouts: [vk::DescriptorSetLayout::null(); 2],
            samplers: Vec::new(),
            sampler_sets: Vec::new(),
            pool: vk::DescriptorPool::null(),
            white: vk::DescriptorSet::null(),
            sets: HashMap::new(),
            _images: Vec::new(),
        };
        let kinds = [
            vk::DescriptorType::SAMPLED_IMAGE,
            vk::DescriptorType::SAMPLER,
        ];
        for (set, kind) in r.set_layouts.iter_mut().zip(kinds) {
            let bindings = [vk::DescriptorSetLayoutBinding::default()
                .binding(0)
                .descriptor_type(kind)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT)];
            let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
            *set = unsafe { d.create_descriptor_set_layout(&info, None)? };
        }
        let ranges = [vk::PushConstantRange {
            stage_flags: STAGES,
            offset: 0,
            size: size_of::<Push>() as u32,
        }];
        let info = vk::PipelineLayoutCreateInfo::default()
            .set_layouts(&r.set_layouts)
            .push_constant_ranges(&ranges);
        r.layout = unsafe { d.create_pipeline_layout(&info, None)? };
        for blend in BLENDS {
            let made = overlay_pipeline(gpu, r.layout, color_format, (VERT, FRAG), blend.state());
            r.pipelines.push(made?);
        }

        let images = textures.len() as u32 + 1;
        let samplers = (ADDRESSES.len() * ADDRESSES.len()) as u32;
        let sizes = [(kinds[0], images), (kinds[1], samplers)].map(|(ty, descriptor_count)| {
            vk::DescriptorPoolSize {
                ty,
                descriptor_count,
            }
        });
        let info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(images + samplers)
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
        Ok(r)
    }

    fn image_set(&mut self, image: Image) -> Result<vk::DescriptorSet> {
        let info = vk::DescriptorImageInfo::default()
            .image_view(image.view)
            .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
        self._images.push(image);
        self.set(0, vk::DescriptorType::SAMPLED_IMAGE, info)
    }

    /// A set of the layout `layout` holding `info`.
    fn set(
        &self,
        layout: usize,
        ty: vk::DescriptorType,
        info: vk::DescriptorImageInfo,
    ) -> Result<vk::DescriptorSet> {
        let d = &self.gpu.device;
        let layouts = [self.set_layouts[layout]];
        let asked = vk::DescriptorSetAllocateInfo::default()
            .descriptor_pool(self.pool)
            .set_layouts(&layouts);
        let set = unsafe { d.allocate_descriptor_sets(&asked)?[0] };
        let info = [info];
        let write = vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(0)
            .descriptor_type(ty)
            .image_info(&info);
        unsafe { d.update_descriptor_sets(&[write], &[]) };
        Ok(set)
    }

    /// Draws `quads` in order over what was drawn, inside rendering begun at `extent`; one
    /// whose texture the pass wasn't given is left out.
    pub fn record(&self, cmd: vk::CommandBuffer, extent: vk::Extent2D, quads: &[Quad]) {
        if quads.is_empty() || extent.width == 0 || extent.height == 0 {
            return;
        }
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
            let set = match q.texture {
                None => self.white,
                Some(t) => match self.sets.get(&t) {
                    Some(&set) => set,
                    None => continue,
                },
            };
            let blend = blend(q.blend);
            let [across, down] = q.address.map(address);
            let sampler = self.sampler_sets[across * ADDRESSES.len() + down];
            let fades_to_white = matches!(blend, Blend::Multiply | Blend::Darken);
            let ([rx, ry], [dx, dy], [x, y]) = (q.place.x, q.place.y, q.place.origin);
            let push = Push {
                edges: [rx, ry, dx, dy],
                corner: [x, y, width, height],
                uv: q.uv,
                colour: q.color,
                white: [f32::from(u8::from(fades_to_white)), 0.0, 0.0, 0.0],
            };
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
                    &[set, sampler],
                    &[],
                );
                d.cmd_push_constants(cmd, self.layout, STAGES, 0, bytemuck::bytes_of(&push));
                d.cmd_draw(cmd, 6, 1, 0, 0);
            }
        }
    }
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

    #[test]
    fn each_blend_draws_through_its_own_pipeline() {
        for (i, b) in BLENDS.into_iter().enumerate() {
            assert_eq!(b as usize, i, "{b:?}");
        }
    }
}
