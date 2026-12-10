//! What a streamed zone uploads, cut into pieces small enough to record one a frame: its
//! thread makes the buffers and images and fills staging memory ([`Pieces`]); the frame
//! loop only records each [`Piece`]'s copies, in order, and never waits on them.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError};

use ash::vk;
use frostbite::staging::Bytes;
use gpu_allocator::MemoryLocation;

use crate::gpu::{Error, Gpu, Result};
use crate::resource::{Buffer, Image, Mip, STAGING_ALIGN, Uploader, barrier, subresource};

/// A piece's staging memory, in bytes: the most a frame copies.
pub const PIECE: u64 = 8 << 20;
/// The pieces' staging buffers: those of the frames in flight, one recorded next, one
/// being filled.
pub(crate) const STAGINGS: usize = crate::frame::FRAMES_IN_FLIGHT + 2;

/// What fills buffers and images: at the load, the [`Uploader`] and waits for the GPU;
/// for a streamed zone, [`Pieces`].
pub trait Fill {
    fn buffers<const N: usize>(
        &mut self,
        data: [(vk::BufferUsageFlags, &[u8]); N],
    ) -> Result<[Arc<Buffer>; N]>;
    /// As [`Image::sampled`].
    fn texture(&mut self, format: vk::Format, mips: &[Mip], data: Bytes) -> Result<Arc<Image>>;
    /// As [`Image::sampled_array`].
    fn array(
        &mut self,
        format: vk::Format,
        mips: &[Mip],
        layers: (u32, u64),
        data: &[u8],
    ) -> Result<Arc<Image>>;
}

impl Fill for Uploader {
    fn buffers<const N: usize>(
        &mut self,
        data: [(vk::BufferUsageFlags, &[u8]); N],
    ) -> Result<[Arc<Buffer>; N]> {
        Ok(Buffer::upload_all(self.gpu(), data)?.map(Arc::new))
    }

    fn texture(&mut self, format: vk::Format, mips: &[Mip], data: Bytes) -> Result<Arc<Image>> {
        self.sampled(format, mips, data).map(Arc::new)
    }

    fn array(
        &mut self,
        format: vk::Format,
        mips: &[Mip],
        layers: (u32, u64),
        data: &[u8],
    ) -> Result<Arc<Image>> {
        self.sampled_array(format, mips, layers, data).map(Arc::new)
    }
}

/// One step of a piece. Each keeps what it writes alive, whatever becomes of the zone.
enum Step {
    Buffer(Arc<Buffer>, vk::BufferCopy),
    /// Before an image's first rows, and after its last.
    Begin(Arc<Image>, vk::ImageSubresourceRange),
    Rows(Arc<Image>, vk::BufferImageCopy),
    End(Arc<Image>, vk::ImageSubresourceRange),
}

/// Copies for one frame to record, from staging memory already filled.
pub struct Piece<T> {
    gpu: Arc<Gpu>,
    staging: Buffer,
    used: u64,
    steps: Vec<Step>,
    /// With the last piece, what all of them were for.
    pub(crate) done: Option<T>,
}

impl<T> Piece<T> {
    /// Its staging memory, to fill again, once no frame copies from it.
    pub(crate) fn into_staging(self) -> Buffer {
        self.staging
    }

    /// Records the copies, outside rendering; what they fill may be read by the draws
    /// recorded after them.
    pub(crate) fn record(&self, cmd: vk::CommandBuffer) {
        use vk::AccessFlags2 as A;
        use vk::ImageLayout as L;
        use vk::PipelineStageFlags2 as S;
        let d = &self.gpu.device;
        let turn = |image: &Image, range: &vk::ImageSubresourceRange, from, to| {
            let one = [barrier(image.image, vk::ImageAspectFlags::COLOR, from, to)
                .subresource_range(*range)];
            let info = vk::DependencyInfo::default().image_memory_barriers(&one);
            unsafe { d.cmd_pipeline_barrier2(cmd, &info) };
        };
        let copied = (L::TRANSFER_DST_OPTIMAL, S::COPY, A::TRANSFER_WRITE);
        for step in &self.steps {
            match step {
                Step::Buffer(to, copy) => unsafe {
                    d.cmd_copy_buffer(cmd, self.staging.buffer, to.buffer, &[*copy]);
                },
                Step::Begin(image, range) => {
                    turn(image, range, (L::UNDEFINED, S::NONE, A::NONE), copied);
                }
                Step::Rows(image, copy) => unsafe {
                    let layout = L::TRANSFER_DST_OPTIMAL;
                    d.cmd_copy_buffer_to_image(
                        cmd,
                        self.staging.buffer,
                        image.image,
                        layout,
                        &[*copy],
                    );
                },
                Step::End(image, range) => {
                    let read = (
                        L::SHADER_READ_ONLY_OPTIMAL,
                        S::FRAGMENT_SHADER,
                        A::SHADER_SAMPLED_READ,
                    );
                    turn(image, range, copied, read);
                }
            }
        }
        let filled = [vk::MemoryBarrier2::default()
            .src_stage_mask(S::COPY)
            .src_access_mask(A::TRANSFER_WRITE)
            .dst_stage_mask(S::VERTEX_INPUT | S::FRAGMENT_SHADER)
            .dst_access_mask(
                A::VERTEX_ATTRIBUTE_READ | A::INDEX_READ | A::UNIFORM_READ | A::SHADER_STORAGE_READ,
            )];
        let info = vk::DependencyInfo::default().memory_barriers(&filled);
        unsafe { d.cmd_pipeline_barrier2(cmd, &info) };
    }
}

/// Fills pieces and sends each as it is full. It waits for the frame loop to give
/// staging memory back; once the loop is gone, it fails.
pub struct Pieces<T> {
    gpu: Arc<Gpu>,
    send: SyncSender<Piece<T>>,
    back: Receiver<Buffer>,
    /// The staging buffers made so far.
    made: usize,
    filling: Option<Piece<T>>,
}

impl<T> Pieces<T> {
    /// Sends pieces to `send` and takes their staging memory back from `back`.
    pub(crate) fn new(gpu: &Arc<Gpu>, send: SyncSender<Piece<T>>, back: Receiver<Buffer>) -> Self {
        Self {
            gpu: gpu.clone(),
            send,
            back,
            made: 0,
            filling: None,
        }
    }

    /// Sends what is left, with `done`.
    pub(crate) fn finish(&mut self, done: T) -> Result<()> {
        self.room()?.done = Some(done);
        self.send()
    }

    /// Forgets the copies not sent yet: what they were for failed. Those sent are still
    /// recorded, and what they fill is freed after.
    pub(crate) fn abandon(&mut self) {
        if let Some(piece) = &mut self.filling {
            piece.steps.clear();
            piece.used = 0;
        }
    }

    fn send(&mut self) -> Result<()> {
        match self.filling.take() {
            Some(piece) => self.send.send(piece).map_err(|_| gone()),
            None => Ok(()),
        }
    }

    /// The piece being filled, or a new one.
    fn room(&mut self) -> Result<&mut Piece<T>> {
        if self.filling.is_none() {
            let staging = match self.back.try_recv() {
                Ok(b) => b,
                Err(TryRecvError::Disconnected) => return Err(gone()),
                Err(TryRecvError::Empty) if self.made < STAGINGS => {
                    let usage = vk::BufferUsageFlags::TRANSFER_SRC;
                    let b = Buffer::new(&self.gpu, usage, PIECE, MemoryLocation::CpuToGpu)?;
                    self.made += 1;
                    b
                }
                Err(TryRecvError::Empty) => self.back.recv().map_err(|_| gone())?,
            };
            self.filling = Some(Piece {
                gpu: self.gpu.clone(),
                staging,
                used: 0,
                steps: Vec::new(),
                done: None,
            });
        }
        (self.filling.as_mut()).ok_or_else(|| Error("no piece to fill".into()))
    }

    /// Copies as much of `data` as fits into the piece being filled, in whole `unit`s,
    /// starting a new piece when none does; where it starts there, and how much.
    fn stage(&mut self, data: &[u8], unit: usize) -> Result<(u64, usize)> {
        if unit == 0 || unit as u64 > PIECE {
            return Err(Error(format!("{unit} bytes don't fit a piece")));
        }
        let at = self.room()?.used.next_multiple_of(STAGING_ALIGN);
        if at + (unit.min(data.len()) as u64) > PIECE {
            self.send()?;
        }
        let piece = self.room()?;
        let at = piece.used.next_multiple_of(STAGING_ALIGN);
        let room = (PIECE - at) as usize / unit * unit;
        let take = data.len().min(room);
        let to = at as usize;
        piece.staging.mapped_mut()?[to..to + take].copy_from_slice(&data[..take]);
        piece.used = at + take as u64;
        Ok((at, take))
    }

    fn image(
        &mut self,
        format: vk::Format,
        mips: &[Mip],
        (layers, layer_bytes): (u32, u64),
        data: &[u8],
        array: bool,
    ) -> Result<Arc<Image>> {
        let (side, block) = blocks(format)?;
        let image = Arc::new(Image::for_sampling(&self.gpu, format, mips, layers, array)?);
        let all = vk::ImageSubresourceRange {
            level_count: mips.len() as u32,
            layer_count: layers,
            ..subresource(vk::ImageAspectFlags::COLOR)
        };
        self.room()?.steps.push(Step::Begin(image.clone(), all));
        for layer in 0..layers {
            for (level, m) in (0u32..).zip(mips) {
                let row = m.width.div_ceil(side) as usize * block;
                let rows = m.height.div_ceil(side);
                let from = (m.offset + u64::from(layer) * layer_bytes) as usize;
                let mut rest = data
                    .get(from..from + row * rows as usize)
                    .ok_or_else(|| Error(format!("mip {level} is past the bytes")))?;
                let mut y = 0;
                while !rest.is_empty() {
                    let (at, took) = self.stage(rest, row)?;
                    rest = &rest[took..];
                    let height = ((took / row) as u32 * side).min(m.height - y);
                    let copy = vk::BufferImageCopy::default()
                        .buffer_offset(at)
                        .image_subresource(vk::ImageSubresourceLayers {
                            aspect_mask: vk::ImageAspectFlags::COLOR,
                            mip_level: level,
                            base_array_layer: layer,
                            layer_count: 1,
                        })
                        .image_offset(vk::Offset3D {
                            x: 0,
                            y: y as i32,
                            z: 0,
                        })
                        .image_extent(vk::Extent3D {
                            width: m.width,
                            height,
                            depth: 1,
                        });
                    y += height;
                    self.room()?.steps.push(Step::Rows(image.clone(), copy));
                }
            }
        }
        self.room()?.steps.push(Step::End(image.clone(), all));
        Ok(image)
    }
}

impl<T> Fill for Pieces<T> {
    fn buffers<const N: usize>(
        &mut self,
        data: [(vk::BufferUsageFlags, &[u8]); N],
    ) -> Result<[Arc<Buffer>; N]> {
        let mut made = Vec::with_capacity(N);
        for (usage, mut rest) in data {
            let usage = usage | vk::BufferUsageFlags::TRANSFER_DST;
            let size = rest.len() as u64;
            let buffer = Buffer::new(&self.gpu, usage, size, MemoryLocation::GpuOnly)?;
            let buffer = Arc::new(buffer);
            let mut to = 0;
            while !rest.is_empty() {
                let (at, took) = self.stage(rest, 1)?;
                rest = &rest[took..];
                let copy = vk::BufferCopy::default()
                    .src_offset(at)
                    .dst_offset(to)
                    .size(took as u64);
                to += took as u64;
                self.room()?.steps.push(Step::Buffer(buffer.clone(), copy));
            }
            made.push(buffer);
        }
        (made.try_into()).map_err(|_| Error("a buffer was not made".into()))
    }

    fn texture(&mut self, format: vk::Format, mips: &[Mip], data: Bytes) -> Result<Arc<Image>> {
        self.image(format, mips, (1, 0), &data, false)
    }

    fn array(
        &mut self,
        format: vk::Format,
        mips: &[Mip],
        layers: (u32, u64),
        data: &[u8],
    ) -> Result<Arc<Image>> {
        self.image(format, mips, layers, data, true)
    }
}

fn gone() -> Error {
    Error("the frame loop is gone".into())
}

/// The texels a side of `format`'s blocks, and a block's bytes: of those
/// [`crate::zone::vk_format`] gives.
fn blocks(format: vk::Format) -> Result<(u32, usize)> {
    use vk::Format as F;
    Ok(match format {
        F::R8G8B8A8_SRGB | F::R8G8B8A8_UNORM => (1, 4),
        F::BC1_RGB_UNORM_BLOCK
        | F::BC1_RGB_SRGB_BLOCK
        | F::BC1_RGBA_UNORM_BLOCK
        | F::BC1_RGBA_SRGB_BLOCK
        | F::BC4_UNORM_BLOCK => (4, 8),
        F::BC3_UNORM_BLOCK
        | F::BC3_SRGB_BLOCK
        | F::BC5_UNORM_BLOCK
        | F::BC6H_UFLOAT_BLOCK
        | F::BC7_UNORM_BLOCK
        | F::BC7_SRGB_BLOCK => (4, 16),
        _ => return Err(Error(format!("{format:?} doesn't stream"))),
    })
}
