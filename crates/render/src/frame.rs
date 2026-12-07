//! Presenting to a window: up to [`FRAMES_IN_FLIGHT`] frames recorded ahead, each
//! drawn into shared [`Layers`] (the scene's light and depth), then into a swapchain
//! image by the pass after, and timed on the GPU.

use std::sync::Arc;

use ash::vk;

use crate::gpu::{Gpu, Result, lock};
use crate::resource::{Image, barrier};
use crate::swapchain::Swapchain;

pub const FRAMES_IN_FLIGHT: usize = 2;

/// The longest a frame's GPU time can be: the OS resets a GPU that takes longer
/// (Windows after 2 s), so a longer reading is a misread counter, not a frame.
const LONGEST_GPU_MS: f32 = 2000.0;

/// The GPU time between two timestamps of a counter `valid_bits` wide (it wraps there)
/// ticking every `period` ns, in ms; `None` when it is longer than a frame can be.
fn gpu_ms(start: u64, end: u64, valid_bits: u32, period: f32) -> Option<f32> {
    let mask = u64::MAX.checked_shr(64 - valid_bits.min(64)).unwrap_or(0);
    let ms = (end.wrapping_sub(start) & mask) as f64 * f64::from(period) / 1e6;
    (ms <= f64::from(LONGEST_GPU_MS)).then_some(ms as f32)
}

/// Begins rendering into `color` (cleared to black) and `depth` (cleared to 0, the
/// far end of reversed depth), both already in attachment layouts.
pub fn begin_rendering(
    d: &ash::Device,
    cmd: vk::CommandBuffer,
    color: vk::ImageView,
    depth: vk::ImageView,
    extent: vk::Extent2D,
) {
    let depth = vk::RenderingAttachmentInfo::default()
        .image_view(depth)
        .image_layout(vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL)
        .load_op(vk::AttachmentLoadOp::CLEAR)
        .store_op(vk::AttachmentStoreOp::DONT_CARE)
        .clear_value(vk::ClearValue {
            depth_stencil: vk::ClearDepthStencilValue {
                depth: 0.0,
                stencil: 0,
            },
        });
    begin(d, cmd, color, depth, extent);
}

/// Begins rendering into `color`, cleared to black, with `depth` as it says.
fn begin(
    d: &ash::Device,
    cmd: vk::CommandBuffer,
    color: vk::ImageView,
    depth: vk::RenderingAttachmentInfo,
    extent: vk::Extent2D,
) {
    let colors = [vk::RenderingAttachmentInfo::default()
        .image_view(color)
        .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
        .load_op(vk::AttachmentLoadOp::CLEAR)
        .store_op(vk::AttachmentStoreOp::STORE)
        .clear_value(vk::ClearValue {
            color: vk::ClearColorValue {
                float32: [0.0, 0.0, 0.0, 1.0],
            },
        })];
    unsafe {
        d.cmd_begin_rendering(
            cmd,
            &vk::RenderingInfo::default()
                .render_area(vk::Rect2D {
                    offset: vk::Offset2D::default(),
                    extent,
                })
                .layer_count(1)
                .color_attachments(&colors)
                .depth_attachment(&depth),
        );
    }
}

/// What the scene is drawn into before the pass after it: its light, before fog,
/// tonemap and grading ([`crate::resource::LIGHT_FORMAT`]), and its depth.
pub struct Layers {
    pub light: Image,
    pub depth: Image,
}

/// The views the pass after the scene reads, the light in
/// `SHADER_READ_ONLY_OPTIMAL` and the depth in `DEPTH_STENCIL_READ_ONLY_OPTIMAL`
/// (also the depth attachment's layout while it runs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inputs {
    pub light: vk::ImageView,
    pub depth: vk::ImageView,
}

impl Layers {
    pub fn new(gpu: &Arc<Gpu>, extent: vk::Extent2D) -> Result<Self> {
        Ok(Self {
            light: Image::light(gpu, extent)?,
            depth: Image::depth(gpu, extent)?,
        })
    }

    pub fn extent(&self) -> vk::Extent2D {
        self.light.extent
    }

    /// Records a frame in two renderings: `scene` into the light and depth (both
    /// cleared), then `over` into `color` (cleared; already in
    /// `COLOR_ATTACHMENT_OPTIMAL`), reading them, with the depth still attached, read
    /// only, so a draw can test against it. The layers may still be in use by the
    /// frame before, in this queue: their first barrier waits for it.
    pub fn record(
        &self,
        d: &ash::Device,
        cmd: vk::CommandBuffer,
        color: vk::ImageView,
        scene: impl FnOnce(vk::CommandBuffer),
        over: impl FnOnce(vk::CommandBuffer, Inputs),
    ) {
        use vk::AccessFlags2 as A;
        use vk::ImageLayout as L;
        use vk::PipelineStageFlags2 as S;
        let extent = self.extent();
        let tests = S::EARLY_FRAGMENT_TESTS | S::LATE_FRAGMENT_TESTS;
        let colour = vk::ImageAspectFlags::COLOR;
        let depth_aspect = vk::ImageAspectFlags::DEPTH;
        let to_draw = [
            barrier(
                self.light.image,
                colour,
                (
                    L::UNDEFINED,
                    S::FRAGMENT_SHADER | S::COLOR_ATTACHMENT_OUTPUT,
                    A::COLOR_ATTACHMENT_WRITE,
                ),
                (
                    L::COLOR_ATTACHMENT_OPTIMAL,
                    S::COLOR_ATTACHMENT_OUTPUT,
                    A::COLOR_ATTACHMENT_WRITE | A::COLOR_ATTACHMENT_READ,
                ),
            ),
            barrier(
                self.depth.image,
                depth_aspect,
                (
                    L::UNDEFINED,
                    tests | S::FRAGMENT_SHADER,
                    A::DEPTH_STENCIL_ATTACHMENT_WRITE,
                ),
                (
                    L::DEPTH_ATTACHMENT_OPTIMAL,
                    tests,
                    A::DEPTH_STENCIL_ATTACHMENT_WRITE | A::DEPTH_STENCIL_ATTACHMENT_READ,
                ),
            ),
        ];
        let to_read = [
            barrier(
                self.light.image,
                colour,
                (
                    L::COLOR_ATTACHMENT_OPTIMAL,
                    S::COLOR_ATTACHMENT_OUTPUT,
                    A::COLOR_ATTACHMENT_WRITE,
                ),
                (
                    L::SHADER_READ_ONLY_OPTIMAL,
                    S::FRAGMENT_SHADER,
                    A::SHADER_SAMPLED_READ,
                ),
            ),
            barrier(
                self.depth.image,
                depth_aspect,
                (
                    L::DEPTH_ATTACHMENT_OPTIMAL,
                    tests,
                    A::DEPTH_STENCIL_ATTACHMENT_WRITE,
                ),
                (
                    L::DEPTH_STENCIL_READ_ONLY_OPTIMAL,
                    tests | S::FRAGMENT_SHADER,
                    A::DEPTH_STENCIL_ATTACHMENT_READ | A::SHADER_SAMPLED_READ,
                ),
            ),
        ];
        unsafe {
            d.cmd_pipeline_barrier2(
                cmd,
                &vk::DependencyInfo::default().image_memory_barriers(&to_draw),
            );
            let depth = vk::RenderingAttachmentInfo::default()
                .image_view(self.depth.view)
                .image_layout(L::DEPTH_ATTACHMENT_OPTIMAL)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .store_op(vk::AttachmentStoreOp::STORE)
                .clear_value(vk::ClearValue {
                    depth_stencil: vk::ClearDepthStencilValue {
                        depth: 0.0,
                        stencil: 0,
                    },
                });
            begin(d, cmd, self.light.view, depth, extent);
            scene(cmd);
            d.cmd_end_rendering(cmd);
            d.cmd_pipeline_barrier2(
                cmd,
                &vk::DependencyInfo::default().image_memory_barriers(&to_read),
            );
            let depth = vk::RenderingAttachmentInfo::default()
                .image_view(self.depth.view)
                .image_layout(L::DEPTH_STENCIL_READ_ONLY_OPTIMAL)
                .load_op(vk::AttachmentLoadOp::LOAD)
                .store_op(vk::AttachmentStoreOp::NONE);
            begin(d, cmd, color, depth, extent);
            over(
                cmd,
                Inputs {
                    light: self.light.view,
                    depth: self.depth.view,
                },
            );
            d.cmd_end_rendering(cmd);
        }
    }
}

/// What presenting a frame came to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Presented {
    /// Drawn and queued; with how long the GPU took on the last frame drawn in this
    /// slot, in ms, when the device has timestamps.
    Drawn { gpu_ms: Option<f32> },
    /// The swapchain no longer fits the window: resize it (the frame may or may not
    /// have been shown).
    Resize,
}

#[derive(Clone, Copy)]
struct Slot {
    cmd: vk::CommandBuffer,
    fence: vk::Fence,
    acquired: vk::Semaphore,
    /// Whether this slot's timestamps hold a finished frame.
    timed: bool,
}

pub struct FrameLoop {
    gpu: Arc<Gpu>,
    pool: vk::CommandPool,
    slots: Vec<Slot>,
    next: usize,
    /// Two timestamps per slot; `None` when the queue has no timestamps.
    queries: Option<vk::QueryPool>,
    /// How many of a timestamp's low bits count (the counter wraps there).
    valid_bits: u32,
    layers: Option<Layers>,
}

impl FrameLoop {
    pub fn new(gpu: &Arc<Gpu>) -> Result<Self> {
        let d = &gpu.device;
        let pool = unsafe {
            d.create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(gpu.queue_family)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )?
        };
        // Built as it goes, so a failure part way drops what was made.
        let mut frames = Self {
            gpu: gpu.clone(),
            pool,
            slots: Vec::new(),
            next: 0,
            queries: None,
            valid_bits: 0,
            layers: None,
        };
        let cmds = unsafe {
            d.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(pool)
                    .command_buffer_count(FRAMES_IN_FLIGHT as u32),
            )?
        };
        for cmd in cmds {
            let fence = unsafe {
                d.create_fence(
                    &vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED),
                    None,
                )?
            };
            let acquired = unsafe { d.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) };
            let acquired = match acquired {
                Ok(s) => s,
                Err(e) => {
                    unsafe { d.destroy_fence(fence, None) };
                    return Err(e.into());
                }
            };
            frames.slots.push(Slot {
                cmd,
                fence,
                acquired,
                timed: false,
            });
        }
        let families = unsafe {
            gpu.instance
                .get_physical_device_queue_family_properties(gpu.physical)
        };
        frames.valid_bits = families
            .get(gpu.queue_family as usize)
            .map_or(0, |f| f.timestamp_valid_bits);
        if frames.valid_bits > 0 {
            frames.queries = Some(unsafe {
                d.create_query_pool(
                    &vk::QueryPoolCreateInfo::default()
                        .query_type(vk::QueryType::TIMESTAMP)
                        .query_count(2 * FRAMES_IN_FLIGHT as u32),
                    None,
                )?
            });
        }
        Ok(frames)
    }

    /// Draws one frame and presents it: `scene` into the layers, then `over` into the
    /// swapchain's image reading them ([`Layers::record`]), both at the swapchain's
    /// size; `prepare` records first, before the rendering (buffer updates, which
    /// can't be made inside it).
    pub fn present(
        &mut self,
        swapchain: &Swapchain,
        prepare: impl FnOnce(vk::CommandBuffer),
        scene: impl FnOnce(vk::CommandBuffer, vk::Extent2D),
        over: impl FnOnce(vk::CommandBuffer, vk::Extent2D, Inputs),
    ) -> Result<Presented> {
        let gpu = self.gpu.clone();
        let d = &gpu.device;
        let index = self.next;
        let slot = self.slots[index];
        unsafe { d.wait_for_fences(&[slot.fence], true, u64::MAX)? };
        let gpu_ms = match (self.queries, slot.timed) {
            (Some(pool), true) => {
                let mut t = [0u64; 2];
                unsafe {
                    d.get_query_pool_results(
                        pool,
                        2 * index as u32,
                        &mut t,
                        vk::QueryResultFlags::TYPE_64,
                    )
                }
                .ok()
                .and_then(|()| gpu_ms(t[0], t[1], self.valid_bits, gpu.timestamp_period))
            }
            _ => None,
        };
        let acquired = unsafe {
            swapchain.swapchain_fn.acquire_next_image(
                swapchain.swapchain,
                u64::MAX,
                slot.acquired,
                vk::Fence::null(),
            )
        };
        let (image, suboptimal) = match acquired {
            Ok(a) => a,
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => return Ok(Presented::Resize),
            Err(e) => return Err(e.into()),
        };
        let extent = swapchain.extent;
        if self.layers.as_ref().is_none_or(|l| l.extent() != extent) {
            self.layers = None;
            self.layers = Some(Layers::new(&gpu, extent)?);
        }
        let Some(layers) = &self.layers else {
            return Ok(Presented::Resize);
        };
        let i = image as usize;
        let (color_image, color_view, rendered) = (
            swapchain.images[i],
            swapchain.views[i],
            swapchain.rendered[i],
        );

        let cmd = slot.cmd;
        unsafe {
            d.reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty())?;
            d.begin_command_buffer(
                cmd,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
            if let Some(pool) = self.queries {
                d.cmd_reset_query_pool(cmd, pool, 2 * index as u32, 2);
                d.cmd_write_timestamp2(
                    cmd,
                    vk::PipelineStageFlags2::TOP_OF_PIPE,
                    pool,
                    2 * index as u32,
                );
            }
            use vk::AccessFlags2 as A;
            use vk::ImageLayout as L;
            use vk::PipelineStageFlags2 as S;
            // Waits for the acquire semaphore, which is waited at this stage.
            let to_draw = [barrier(
                color_image,
                vk::ImageAspectFlags::COLOR,
                (L::UNDEFINED, S::COLOR_ATTACHMENT_OUTPUT, A::NONE),
                (
                    L::COLOR_ATTACHMENT_OPTIMAL,
                    S::COLOR_ATTACHMENT_OUTPUT,
                    A::COLOR_ATTACHMENT_WRITE,
                ),
            )];
            prepare(cmd);
            d.cmd_pipeline_barrier2(
                cmd,
                &vk::DependencyInfo::default().image_memory_barriers(&to_draw),
            );
            layers.record(
                d,
                cmd,
                color_view,
                |cmd| scene(cmd, extent),
                |cmd, inputs| over(cmd, extent, inputs),
            );
            let to_present = [barrier(
                color_image,
                vk::ImageAspectFlags::COLOR,
                (
                    L::COLOR_ATTACHMENT_OPTIMAL,
                    S::COLOR_ATTACHMENT_OUTPUT,
                    A::COLOR_ATTACHMENT_WRITE,
                ),
                (L::PRESENT_SRC_KHR, S::NONE, A::NONE),
            )];
            d.cmd_pipeline_barrier2(
                cmd,
                &vk::DependencyInfo::default().image_memory_barriers(&to_present),
            );
            if let Some(pool) = self.queries {
                d.cmd_write_timestamp2(
                    cmd,
                    vk::PipelineStageFlags2::BOTTOM_OF_PIPE,
                    pool,
                    2 * index as u32 + 1,
                );
            }
            d.end_command_buffer(cmd)?;
        }

        let waits = [vk::SemaphoreSubmitInfo::default()
            .semaphore(slot.acquired)
            .stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)];
        let signals = [vk::SemaphoreSubmitInfo::default()
            .semaphore(rendered)
            .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
        let cmds = [vk::CommandBufferSubmitInfo::default().command_buffer(cmd)];
        let swapchains = [swapchain.swapchain];
        let images = [image];
        let wait_rendered = [rendered];
        let queue = lock(&gpu.queue);
        let presented = unsafe {
            d.reset_fences(&[slot.fence])?;
            d.queue_submit2(
                *queue,
                &[vk::SubmitInfo2::default()
                    .wait_semaphore_infos(&waits)
                    .command_buffer_infos(&cmds)
                    .signal_semaphore_infos(&signals)],
                slot.fence,
            )?;
            swapchain.swapchain_fn.queue_present(
                *queue,
                &vk::PresentInfoKHR::default()
                    .wait_semaphores(&wait_rendered)
                    .swapchains(&swapchains)
                    .image_indices(&images),
            )
        };
        drop(queue);
        self.slots[index].timed = true;
        self.next = (index + 1) % FRAMES_IN_FLIGHT;
        match presented {
            Ok(false) if !suboptimal => Ok(Presented::Drawn { gpu_ms }),
            Ok(_) | Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => Ok(Presented::Resize),
            Err(e) => Err(e.into()),
        }
    }

    /// Waits until no frame is in flight (before resizing or closing).
    pub fn finish(&self) {
        self.gpu.wait_idle();
    }
}

impl Drop for FrameLoop {
    fn drop(&mut self) {
        let d = &self.gpu.device;
        self.gpu.wait_idle();
        unsafe {
            for s in &self.slots {
                d.destroy_fence(s.fence, None);
                d.destroy_semaphore(s.acquired, None);
            }
            if let Some(pool) = self.queries {
                d.destroy_query_pool(pool, None);
            }
            d.destroy_command_pool(self.pool, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::gpu_ms;

    #[test]
    fn gpu_time_is_the_difference_in_ms() {
        // Intel's period: 83.333 ns a tick; 400,000 ticks are 33.33 ms.
        assert_eq!(gpu_ms(1_000, 401_000, 36, 83.333), Some(33.3332));
        assert_eq!(gpu_ms(5, 5, 64, 1.0), Some(0.0));
    }

    #[test]
    fn a_counter_that_wraps_between_the_stamps_still_reads_right() {
        // A 36-bit counter: 100 ticks before the wrap to 300 after it is 400 ticks.
        let top = (1u64 << 36) - 100;
        assert_eq!(gpu_ms(top, 300, 36, 1_000.0), Some(0.4));
    }

    #[test]
    fn readings_longer_than_a_frame_can_be_are_dropped() {
        // An end before the start on a 64-bit counter: billions of years, not a frame.
        assert_eq!(gpu_ms(1_000, 999, 64, 83.333), None);
        // 2.5 s.
        assert_eq!(gpu_ms(0, 2_500_000_000, 64, 1.0), None);
        assert_eq!(gpu_ms(0, 2_000_000_000, 64, 1.0), Some(2000.0));
    }
}
