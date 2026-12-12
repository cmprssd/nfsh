//! Particles over the graded frame (`shaders/particles.wgsl`): every [`Particle`] a
//! quad in one instanced draw from a buffer of fixed size, written each frame in the
//! command stream before the frame's rendering ([`Particles::upload`]), so frames in
//! flight keep what they drew and nothing is allocated per frame. Drawn after the
//! sky, tested against the scene's depth (read only), blended premultiplied.

use std::ffi::CStr;
use std::sync::Arc;

use ash::vk;
use gpu_allocator::MemoryLocation;

use crate::camera::Camera;
use crate::gpu::{Error, Gpu, Result};
use crate::resource::{Buffer, DEPTH_FORMAT};
use crate::zone::shader_module;

const VERT: (&[u8], &CStr) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/particles.vs_particle.spv")),
    c"vs_particle",
);
const FRAG: (&[u8], &CStr) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/particles.fs_particle.spv")),
    c"fs_particle",
);

/// One particle as the shader takes it.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Particle {
    /// Its centre, or a streak's start, in the world.
    pub at: [f32; 3],
    /// Half its size across, metres.
    pub size: f32,
    /// A streak's way from its start, metres; zero, a quad facing the camera.
    pub stretch: [f32; 3],
    pub _pad: f32,
    /// Linear colour already times its opacity, then the opacity: 0 adds the colour.
    pub colour: [f32; 4],
}

/// The most bytes one buffer update takes (Vulkan's limit for `vkCmdUpdateBuffer`).
const UPDATE_MOST: usize = 65_536;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Push {
    view_proj: [[f32; 4]; 4],
    eye: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
}

const STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::VERTEX;

/// The particle pass: its pipeline and the buffer its instances are written into.
pub struct Particles {
    gpu: Arc<Gpu>,
    pipeline: vk::Pipeline,
    layout: vk::PipelineLayout,
    buffer: Option<Buffer>,
    /// How many particles the buffer holds.
    pub most: usize,
}

impl Particles {
    /// The pass drawing into `color_format`, at most `most` particles a frame.
    pub fn new(gpu: &Arc<Gpu>, color_format: vk::Format, most: usize) -> Result<Self> {
        let d = &gpu.device;
        let mut p = Self {
            gpu: gpu.clone(),
            pipeline: vk::Pipeline::null(),
            layout: vk::PipelineLayout::null(),
            buffer: None,
            most,
        };
        let ranges = [vk::PushConstantRange {
            stage_flags: STAGES,
            offset: 0,
            size: size_of::<Push>() as u32,
        }];
        p.layout = unsafe {
            d.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&ranges),
                None,
            )?
        };
        p.pipeline = pipeline(gpu, p.layout, color_format)?;
        p.buffer = Some(Buffer::new(
            gpu,
            vk::BufferUsageFlags::VERTEX_BUFFER | vk::BufferUsageFlags::TRANSFER_DST,
            (most.max(1) * size_of::<Particle>()) as u64,
            MemoryLocation::GpuOnly,
        )?);
        Ok(p)
    }

    /// Records `particles` into the buffer, the first [`Self::most`] of them, in the
    /// command stream's order (the frame before draws what it wrote), outside
    /// rendering; how many the frame's [`Self::record`] draws.
    pub fn upload(&self, cmd: vk::CommandBuffer, particles: &[Particle]) -> u32 {
        let Some(buffer) = &self.buffer else {
            return 0;
        };
        let n = particles.len().min(self.most);
        if n == 0 {
            return 0;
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
        let transfer = (
            vk::PipelineStageFlags2::ALL_TRANSFER,
            vk::AccessFlags2::TRANSFER_WRITE,
        );
        let bytes: &[u8] = bytemuck::cast_slice(&particles[..n]);
        unsafe {
            let before = barrier(vertex, transfer);
            d.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().memory_barriers(&before));
            for (k, chunk) in bytes.chunks(UPDATE_MOST).enumerate() {
                d.cmd_update_buffer(cmd, buffer.buffer, (k * UPDATE_MOST) as u64, chunk);
            }
            let after = barrier(transfer, vertex);
            d.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().memory_barriers(&after));
        }
        n as u32
    }

    /// Draws the first `count` particles uploaded this frame, seen by `camera`, inside
    /// rendering at `extent` with the scene's depth attached.
    pub fn record(
        &self,
        cmd: vk::CommandBuffer,
        camera: &Camera,
        extent: vk::Extent2D,
        count: u32,
    ) {
        let Some(buffer) = &self.buffer else {
            return;
        };
        let count = count.min(self.most as u32);
        if count == 0 || extent.width == 0 || extent.height == 0 {
            return;
        }
        let [_, right, up] = camera.axes();
        let o = camera.origin;
        let push = Push {
            view_proj: camera.view_proj(),
            eye: [o[0], o[1], o[2], 1.0],
            right: [right[0], right[1], right[2], 0.0],
            up: [up[0], up[1], up[2], 0.0],
        };
        let d = &self.gpu.device;
        unsafe {
            d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, self.pipeline);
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
            d.cmd_push_constants(cmd, self.layout, STAGES, 0, bytemuck::bytes_of(&push));
            d.cmd_bind_vertex_buffers(cmd, 0, &[buffer.buffer], &[0]);
            d.cmd_draw(cmd, 6, count, 0, 0);
        }
    }
}

impl Drop for Particles {
    fn drop(&mut self) {
        let d = &self.gpu.device;
        unsafe {
            d.destroy_pipeline(self.pipeline, None);
            d.destroy_pipeline_layout(self.layout, None);
        }
    }
}

/// Quads from instances, tested against reversed depth (nearer is greater) without
/// writing it, blended premultiplied.
fn pipeline(
    gpu: &Gpu,
    layout: vk::PipelineLayout,
    color_format: vk::Format,
) -> Result<vk::Pipeline> {
    let d = &gpu.device;
    let vs = shader_module(gpu, VERT.0)?;
    let fs = match shader_module(gpu, FRAG.0) {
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
            .name(VERT.1),
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::FRAGMENT)
            .module(fs)
            .name(FRAG.1),
    ];
    let bindings = [vk::VertexInputBindingDescription {
        binding: 0,
        stride: size_of::<Particle>() as u32,
        input_rate: vk::VertexInputRate::INSTANCE,
    }];
    let attributes = [0u32, 1, 2].map(|k| vk::VertexInputAttributeDescription {
        location: k,
        binding: 0,
        format: vk::Format::R32G32B32A32_SFLOAT,
        offset: k * 16,
    });
    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default()
        .vertex_binding_descriptions(&bindings)
        .vertex_attribute_descriptions(&attributes);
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
        .depth_compare_op(vk::CompareOp::GREATER_OR_EQUAL);
    let blend_attachments = [vk::PipelineColorBlendAttachmentState::default()
        .blend_enable(true)
        .src_color_blend_factor(vk::BlendFactor::ONE)
        .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .color_blend_op(vk::BlendOp::ADD)
        .src_alpha_blend_factor(vk::BlendFactor::ZERO)
        .dst_alpha_blend_factor(vk::BlendFactor::ONE)
        .alpha_blend_op(vk::BlendOp::ADD)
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
    fn a_particle_is_three_vec4s_as_the_shader_reads_it() {
        assert_eq!(size_of::<Particle>(), 48);
        // A full frame's particles go in a few buffer updates.
        assert!(2304 * size_of::<Particle>() / UPDATE_MOST < 2);
    }
}
