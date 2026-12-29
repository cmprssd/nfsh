//! Text over the frame: a font's printable ASCII rasterized once into a coverage
//! atlas ([`Glyphs`]), lines laid out on the CPU into one quad per glyph, each drawn
//! with its corners in push constants, a drop shadow under it. Kerning isn't applied.
//! Solid [`Shape`]s (lines and boxes, the map's) are drawn the same way, before the text.

use std::ffi::CStr;
use std::sync::Arc;

use ash::vk;

use crate::gpu::{Error, Gpu, Result};
use crate::resource::{DEPTH_FORMAT, Image, Mip};
use crate::zone::shader_module;

const VERT: (&[u8], &CStr) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/text.vs_text.spv")),
    c"vs_text",
);
const FRAG: (&[u8], &CStr) = (
    include_bytes!(concat!(env!("OUT_DIR"), "/text.fs_text.spv")),
    c"fs_text",
);

/// The characters rasterized: printable ASCII.
const FIRST: char = ' ';
const LAST: char = '~';
/// The atlas's width in texels; its height is what the glyphs need.
const ATLAS_WIDTH: u32 = 512;
/// Empty texels around each glyph, so sampling one never picks up its neighbour.
const PAD: u32 = 1;

/// One character's place in the atlas and on the line, in pixels at the size
/// rasterized.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Glyph {
    /// How far the pen moves after it.
    pub advance: f32,
    /// Its bitmap's left top from the pen on the baseline (y down).
    pub offset: [f32; 2],
    /// Its bitmap's width and height.
    pub size: [f32; 2],
    /// Its bitmap in the atlas: left top, right bottom, 0 to 1.
    pub uv: [f32; 4],
}

/// One glyph's quad: its corners on the screen in pixels (left top, right bottom),
/// and in the atlas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quad {
    pub rect: [f32; 4],
    pub uv: [f32; 4],
}

/// Where a line is put from its anchor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
    /// Centred on the anchor.
    Center,
}

/// A line of text to draw: its anchor on the baseline in pixels, its height (the
/// font's size) in pixels, and which way it runs from the anchor.
#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub text: String,
    pub at: [f32; 2],
    pub size: f32,
    pub align: Align,
}

/// A solid shape over the frame, in pixels: a line from `from` to `to`, `width` across,
/// squared off half that past each end (a dot where they meet); or, with no width, the
/// box with those corners. In a linear `colour` and opacity, cut to `clip` (left top,
/// right bottom) when it has one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub width: f32,
    pub colour: [f32; 4],
    pub clip: Option<[f32; 4]>,
}

/// The scissor that keeps to `clip` within `extent`: the whole frame without one.
fn scissor(clip: Option<[f32; 4]>, extent: vk::Extent2D) -> vk::Rect2D {
    let Some([l, t, r, b]) = clip else {
        return vk::Rect2D {
            offset: vk::Offset2D::default(),
            extent,
        };
    };
    let x = |v: f32| v.clamp(0.0, extent.width as f32) as u32;
    let y = |v: f32| v.clamp(0.0, extent.height as f32) as u32;
    let (l, t) = (x(l), y(t));
    vk::Rect2D {
        offset: vk::Offset2D {
            x: l as i32,
            y: t as i32,
        },
        extent: vk::Extent2D {
            width: x(r).saturating_sub(l),
            height: y(b).saturating_sub(t),
        },
    }
}

/// A font's characters as rasterized at `size` pixels: what layout needs.
#[derive(Debug, Clone, PartialEq)]
pub struct Glyphs {
    pub size: f32,
    /// [`FIRST`] to [`LAST`], in order.
    pub glyphs: Vec<Glyph>,
}

impl Glyphs {
    fn get(&self, c: char) -> Option<&Glyph> {
        let i = (c as u32).checked_sub(FIRST as u32)?;
        self.glyphs.get(i as usize)
    }

    /// The glyph drawn for `c`: its own, or `?` for a character not rasterized.
    fn of(&self, c: char) -> Option<&Glyph> {
        self.get(c).or_else(|| self.get('?'))
    }

    /// How wide `text` is at `size` pixels: the sum of its advances.
    pub fn width(&self, text: &str, size: f32) -> f32 {
        let scale = size / self.size;
        text.chars()
            .filter_map(|c| self.of(c))
            .map(|g| g.advance * scale)
            .sum()
    }

    /// The quads that draw `label`, glyphs with nothing to draw (spaces) left out.
    pub fn layout(&self, label: &Label) -> Vec<Quad> {
        let scale = label.size / self.size;
        let [x, y] = label.at;
        let mut pen = match label.align {
            Align::Left => x,
            Align::Right => x - self.width(&label.text, label.size),
            Align::Center => x - self.width(&label.text, label.size) / 2.0,
        };
        let mut quads = Vec::new();
        for g in label.text.chars().filter_map(|c| self.of(c)) {
            if g.size[0] > 0.0 && g.size[1] > 0.0 {
                let left = pen + g.offset[0] * scale;
                let top = y + g.offset[1] * scale;
                quads.push(Quad {
                    rect: [left, top, left + g.size[0] * scale, top + g.size[1] * scale],
                    uv: g.uv,
                });
            }
            pen += g.advance * scale;
        }
        quads
    }
}

/// Rasterizes the TrueType or OpenType file `font`'s printable ASCII at `size`
/// pixels into an atlas [`ATLAS_WIDTH`] wide, one coverage byte a texel: the glyphs,
/// the atlas's height and its texels.
pub fn rasterize(font: &[u8], size: f32) -> Result<(Glyphs, u32, Vec<u8>)> {
    let font = fontdue::Font::from_bytes(font, fontdue::FontSettings::default())
        .map_err(|e| Error(format!("font: {e}")))?;
    let bitmaps: Vec<_> = (FIRST..=LAST).map(|c| font.rasterize(c, size)).collect();
    // Shelves left to right, a new one when the row is full.
    let (mut x, mut y, mut row) = (PAD, PAD, 0);
    let mut places = Vec::with_capacity(bitmaps.len());
    for (m, _) in &bitmaps {
        let (w, h) = (m.width as u32, m.height as u32);
        if w + 2 * PAD > ATLAS_WIDTH {
            return Err(Error(format!("font: a glyph {w} wide at {size} px")));
        }
        if x + w + PAD > ATLAS_WIDTH {
            (x, y, row) = (PAD, y + row + PAD, 0);
        }
        places.push((x, y));
        x += w + PAD;
        row = row.max(h);
    }
    let height = (y + row + PAD).next_power_of_two();
    let mut texels = vec![0u8; (ATLAS_WIDTH * height) as usize];
    let mut glyphs = Vec::with_capacity(bitmaps.len());
    for ((m, bitmap), (x, y)) in bitmaps.iter().zip(places) {
        for (r, line) in bitmap.chunks_exact(m.width.max(1)).enumerate() {
            let at = ((y + r as u32) * ATLAS_WIDTH + x) as usize;
            texels[at..at + line.len()].copy_from_slice(line);
        }
        let (w, h) = (m.width as f32, m.height as f32);
        let (aw, ah) = (ATLAS_WIDTH as f32, height as f32);
        glyphs.push(Glyph {
            advance: m.advance_width,
            // fontdue's ymin is the bitmap's bottom above the baseline.
            offset: [m.xmin as f32, -(m.ymin as f32 + h)],
            size: [w, h],
            uv: [
                x as f32 / aw,
                y as f32 / ah,
                (x as f32 + w) / aw,
                (y as f32 + h) / ah,
            ],
        });
    }
    Ok((Glyphs { size, glyphs }, height, texels))
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Push {
    rect: [f32; 4],
    uv: [f32; 4],
    colour: [f32; 4],
    screen: [f32; 4],
}

/// The text pass: a font's atlas on the GPU and the pipeline that draws from it.
pub struct Text {
    gpu: Arc<Gpu>,
    pub glyphs: Glyphs,
    pipeline: vk::Pipeline,
    layout: vk::PipelineLayout,
    set_layout: vk::DescriptorSetLayout,
    sampler: vk::Sampler,
    pool: vk::DescriptorPool,
    set: vk::DescriptorSet,
    _atlas: Option<Image>,
}

impl Text {
    /// Rasterizes `font` at `size` pixels, uploads its atlas and makes the pipeline
    /// for drawing into `color_format`.
    pub fn new(gpu: &Arc<Gpu>, color_format: vk::Format, font: &[u8], size: f32) -> Result<Self> {
        let (glyphs, height, texels) = rasterize(font, size)?;
        let d = &gpu.device;
        // Made into `t`, so that its Drop frees what was made if a later step fails.
        let mut t = Self {
            gpu: gpu.clone(),
            glyphs,
            pipeline: vk::Pipeline::null(),
            layout: vk::PipelineLayout::null(),
            set_layout: vk::DescriptorSetLayout::null(),
            sampler: vk::Sampler::null(),
            pool: vk::DescriptorPool::null(),
            set: vk::DescriptorSet::null(),
            _atlas: None,
        };
        t.sampler = unsafe {
            d.create_sampler(
                &vk::SamplerCreateInfo::default()
                    .mag_filter(vk::Filter::LINEAR)
                    .min_filter(vk::Filter::LINEAR)
                    .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                    .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                    .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE),
                None,
            )?
        };
        let samplers = [t.sampler];
        let bindings = [
            vk::DescriptorSetLayoutBinding::default()
                .binding(0)
                .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT),
            vk::DescriptorSetLayoutBinding::default()
                .binding(1)
                .descriptor_type(vk::DescriptorType::SAMPLER)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT)
                .immutable_samplers(&samplers),
        ];
        t.set_layout = unsafe {
            d.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                None,
            )?
        };
        let ranges = [vk::PushConstantRange {
            stage_flags: STAGES,
            offset: 0,
            size: size_of::<Push>() as u32,
        }];
        let set_layouts = [t.set_layout];
        t.layout = unsafe {
            d.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(&set_layouts)
                    .push_constant_ranges(&ranges),
                None,
            )?
        };
        let by_coverage = vk::PipelineColorBlendAttachmentState::default()
            .blend_enable(true)
            .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
            .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
            .color_blend_op(vk::BlendOp::ADD)
            .src_alpha_blend_factor(vk::BlendFactor::ONE)
            .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
            .alpha_blend_op(vk::BlendOp::ADD)
            .color_write_mask(vk::ColorComponentFlags::RGBA);
        t.pipeline = overlay_pipeline(gpu, t.layout, color_format, (VERT, FRAG), by_coverage)?;
        let sizes = [
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::SAMPLED_IMAGE,
                descriptor_count: 1,
            },
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::SAMPLER,
                descriptor_count: 1,
            },
        ];
        t.pool = unsafe {
            d.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default()
                    .max_sets(1)
                    .pool_sizes(&sizes),
                None,
            )?
        };
        let mips = [Mip {
            offset: 0,
            width: ATLAS_WIDTH,
            height,
        }];
        let atlas = Image::sampled(gpu, vk::Format::R8_UNORM, &mips, &texels)?;
        t.set = unsafe {
            d.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(t.pool)
                    .set_layouts(&set_layouts),
            )?[0]
        };
        let info = [vk::DescriptorImageInfo::default()
            .image_view(atlas.view)
            .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
        let write = vk::WriteDescriptorSet::default()
            .dst_set(t.set)
            .dst_binding(0)
            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
            .image_info(&info);
        unsafe { d.update_descriptor_sets(&[write], &[]) };
        t._atlas = Some(atlas);
        Ok(t)
    }

    /// Draws `shapes`, then `labels`, over what was drawn, inside rendering begun at
    /// `extent`: the labels white, each over a soft black shadow a little below and to
    /// the right.
    pub fn record(
        &self,
        cmd: vk::CommandBuffer,
        extent: vk::Extent2D,
        shapes: &[Shape],
        labels: &[Label],
    ) {
        if (labels.is_empty() && shapes.is_empty()) || extent.width == 0 || extent.height == 0 {
            return;
        }
        let d = &self.gpu.device;
        let screen = [extent.width as f32, extent.height as f32, 0.0, 0.0];
        unsafe {
            d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, self.pipeline);
            d.cmd_set_viewport(
                cmd,
                0,
                &[vk::Viewport {
                    x: 0.0,
                    y: 0.0,
                    width: screen[0],
                    height: screen[1],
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
            d.cmd_bind_descriptor_sets(
                cmd,
                vk::PipelineBindPoint::GRAPHICS,
                self.layout,
                0,
                &[self.set],
                &[],
            );
        }
        let mut clip = None;
        for shape in shapes {
            if shape.clip != clip {
                clip = shape.clip;
                unsafe { d.cmd_set_scissor(cmd, 0, &[scissor(clip, extent)]) };
            }
            let push = Push {
                rect: [shape.from[0], shape.from[1], shape.to[0], shape.to[1]],
                uv: [0.0; 4],
                colour: shape.colour,
                screen: [screen[0], screen[1], shape.width.max(0.0) / 2.0, 1.0],
            };
            if push.rect.iter().all(|v| v.is_finite()) {
                unsafe {
                    d.cmd_push_constants(cmd, self.layout, STAGES, 0, bytemuck::bytes_of(&push));
                    d.cmd_draw(cmd, 6, 1, 0, 0);
                }
            }
        }
        if clip.is_some() {
            unsafe { d.cmd_set_scissor(cmd, 0, &[scissor(None, extent)]) };
        }
        for label in labels {
            let quads = self.glyphs.layout(label);
            let shift = (label.size * SHADOW).max(1.0);
            for (offset, colour) in [(shift, [0.0, 0.0, 0.0, 0.6]), (0.0, [1.0; 4])] {
                for q in &quads {
                    let [l, t, r, b] = q.rect;
                    let push = Push {
                        rect: [l + offset, t + offset, r + offset, b + offset],
                        uv: q.uv,
                        colour,
                        screen,
                    };
                    unsafe {
                        d.cmd_push_constants(
                            cmd,
                            self.layout,
                            STAGES,
                            0,
                            bytemuck::bytes_of(&push),
                        );
                        d.cmd_draw(cmd, 6, 1, 0, 0);
                    }
                }
            }
        }
    }
}

/// The shadow's offset, as a share of the text's size.
const SHADOW: f32 = 0.05;
const STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(
    vk::ShaderStageFlags::VERTEX.as_raw() | vk::ShaderStageFlags::FRAGMENT.as_raw(),
);

impl Drop for Text {
    fn drop(&mut self) {
        // Destroying a null handle does nothing, so a half-made pass is fine.
        let d = &self.gpu.device;
        unsafe {
            d.destroy_descriptor_pool(self.pool, None);
            d.destroy_pipeline(self.pipeline, None);
            d.destroy_pipeline_layout(self.layout, None);
            d.destroy_descriptor_set_layout(self.set_layout, None);
            d.destroy_sampler(self.sampler, None);
        }
    }
}

/// A shader's SPIR-V and its entry point.
type Shader<'a> = (&'a [u8], &'a CStr);

/// Quads over everything, no vertex input, no depth test, by a vertex and a
/// fragment shader and blended as `blend` says.
pub(crate) fn overlay_pipeline(
    gpu: &Gpu,
    layout: vk::PipelineLayout,
    color_format: vk::Format,
    (vert, frag): (Shader, Shader),
    blend: vk::PipelineColorBlendAttachmentState,
) -> Result<vk::Pipeline> {
    let d = &gpu.device;
    let vs = shader_module(gpu, vert.0)?;
    let fs = match shader_module(gpu, frag.0) {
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
            .name(vert.1),
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::FRAGMENT)
            .module(fs)
            .name(frag.1),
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
        .depth_test_enable(false)
        .depth_write_enable(false);
    let blend_attachments = [blend];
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

    /// A font of three glyphs at 10 px: `?` and `A` 6 wide, space 4 wide and blank.
    fn glyphs() -> Glyphs {
        let mut glyphs = vec![Glyph::default(); (LAST as usize) - (FIRST as usize) + 1];
        let ink = Glyph {
            advance: 6.0,
            offset: [1.0, -8.0],
            size: [4.0, 8.0],
            uv: [0.0, 0.0, 0.5, 1.0],
        };
        glyphs[0].advance = 4.0;
        glyphs[('?' as usize) - (FIRST as usize)] = ink;
        glyphs[('A' as usize) - (FIRST as usize)] = Glyph {
            uv: [0.5, 0.0, 1.0, 1.0],
            ..ink
        };
        Glyphs { size: 10.0, glyphs }
    }

    fn label(text: &str, size: f32, align: Align) -> Label {
        Label {
            text: text.into(),
            at: [100.0, 50.0],
            size,
            align,
        }
    }

    #[test]
    fn a_shapes_clip_is_kept_within_the_frame() {
        let extent = vk::Extent2D {
            width: 1280,
            height: 720,
        };
        let r = scissor(Some([-10.0, 600.0, 300.5, 900.0]), extent);
        assert_eq!((r.offset.x, r.offset.y), (0, 600));
        assert_eq!((r.extent.width, r.extent.height), (300, 120));
        let backwards = scissor(Some([500.0, 500.0, 100.0, 100.0]), extent);
        assert_eq!((backwards.extent.width, backwards.extent.height), (0, 0));
        assert_eq!(scissor(None, extent).extent, extent);
    }

    #[test]
    fn glyphs_follow_the_pen_from_the_baseline() {
        let g = glyphs();
        let quads = g.layout(&label("A A", 10.0, Align::Left));
        // The space draws nothing but moves the pen.
        assert_eq!(
            quads,
            [
                Quad {
                    rect: [101.0, 42.0, 105.0, 50.0],
                    uv: [0.5, 0.0, 1.0, 1.0]
                },
                Quad {
                    rect: [111.0, 42.0, 115.0, 50.0],
                    uv: [0.5, 0.0, 1.0, 1.0]
                },
            ]
        );
        assert_eq!(g.width("A A", 10.0), 16.0);
    }

    #[test]
    fn a_label_scales_and_aligns_right_and_unknown_characters_are_a_question_mark() {
        let g = glyphs();
        // Twice the size: 12 wide a glyph, so "AÅ" (Å drawn as ?) ends at the anchor.
        let quads = g.layout(&label("AÅ", 20.0, Align::Right));
        assert_eq!(quads.len(), 2);
        assert_eq!(quads[0].rect, [78.0, 34.0, 86.0, 50.0]);
        assert_eq!(quads[1].rect, [90.0, 34.0, 98.0, 50.0]);
        assert_eq!(quads[1].uv, [0.0, 0.0, 0.5, 1.0]);
        assert!(g.layout(&label("", 10.0, Align::Right)).is_empty());
        // Centred: "A A" is 16 wide, so it starts 8 left of the anchor.
        let quads = g.layout(&label("A A", 10.0, Align::Center));
        assert_eq!(quads[0].rect, [93.0, 42.0, 97.0, 50.0]);
    }

    #[test]
    fn heats_hud_font_rasterizes_into_the_atlas() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = frostbite::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let font = frostbite::font::ttf(&store, frostbite::font::HUD).unwrap();
        let (g, height, texels) = rasterize(&font, 48.0).unwrap();
        assert_eq!(texels.len(), (ATLAS_WIDTH * height) as usize);
        assert!(height <= 512, "{height}");
        // Digits are tabular, as a HUD's numbers want; capitals sit on the baseline.
        let digit = |c: char| *g.get(c).unwrap();
        assert!((1..10).all(|n| digit(char::from(b'0' + n)).advance == digit('0').advance));
        let h = digit('H');
        assert!((h.offset[1] + h.size[1]).abs() <= 1.0, "{h:?}");
        assert!(h.size[1] > 20.0 && h.size[1] < 48.0, "{h:?}");
        assert!(texels.contains(&255));
        assert!(rasterize(b"not a font", 48.0).is_err());
    }
}
