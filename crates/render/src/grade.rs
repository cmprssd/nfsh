//! The colour grading's LUTs on the GPU: each time of day's 33×33×33 LUT
//! ([`frostbite::lighting::Grading::bake`]) as 33 layers of a texture array, one per
//! blue step, the times one after another; the shaders read them after the tonemap
//! (zone.wgsl and sky.wgsl, `graded`).

use std::sync::Arc;

use ash::vk;
use frostbite::lighting::{Grading, LUT_SIZE, LUT_TEXELS};

use crate::gpu::{Gpu, Result};
use crate::resource::{Image, Mip};

/// The texels' format: Heat's 10:10:10:2, red in the low bits.
pub const FORMAT: vk::Format = vk::Format::A2B10G10R10_UNORM_PACK32;

/// `luts` (whole LUTs one after another, as `bake` packs them) as the texture array the
/// shaders read; no grading where they are none or not whole LUTs.
pub fn image(gpu: &Arc<Gpu>, luts: &[u32]) -> Result<Image> {
    let neutral;
    let luts = if luts.is_empty() || !luts.len().is_multiple_of(LUT_TEXELS) {
        neutral = Grading::NEUTRAL.bake(None);
        &neutral[..]
    } else {
        luts
    };
    let n = LUT_SIZE as u32;
    let layer = u64::from(n * n * 4);
    let mip = Mip {
        offset: 0,
        width: n,
        height: n,
    };
    let layers = (luts.len() / (LUT_SIZE * LUT_SIZE)) as u32;
    Image::sampled_array(
        gpu,
        FORMAT,
        &[mip],
        (layers, layer),
        bytemuck::cast_slice(luts),
    )
}
