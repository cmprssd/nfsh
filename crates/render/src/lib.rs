//! nfsh's Vulkan renderer: device bring-up, a window's swapchain and frame loop, an
//! offscreen target for screenshots, and a zone drawn textured and lit.

pub mod camera;
pub mod cull;
pub mod fog;
pub mod frame;
pub mod gpu;
pub mod grade;
pub mod lamps;
pub mod particles;
pub mod pieces;
pub mod resource;
pub mod rime;
pub mod rime_layout;
pub mod rime_text;
pub mod scene;
pub mod sea;
pub mod shadow;
pub mod sky;
pub mod swapchain;
pub mod text;
pub mod text_effect;
pub mod zone;

pub use ash::vk;
pub use camera::Camera;
pub use frame::{FRAMES_IN_FLIGHT, FrameLoop, Presented};
pub use gpu::{DeviceKind, Error, Gpu, Result};
pub use resource::{Buffer, Image, Mip, Target, Uploader};
pub use rime::Rime;
pub use scene::Scene;
pub use sky::Sky;
pub use swapchain::Swapchain;
pub use text::{Align, Label, Shape, Text};
pub use zone::{Light, ZoneRenderer};
