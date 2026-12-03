//! Host D3D12 rendering and presentation.

pub mod barrier;
pub mod compare;
pub mod host;
pub mod indirect;
pub mod indirect_exec;
pub mod pipeline_source;
pub mod present_stats;
pub mod presentx;
pub mod pso;
pub mod roots;

#[cfg(any(windows, test))]
mod pacing;
#[cfg(windows)]
mod swapchain;

#[cfg(windows)]
pub use pacing::PresentFrame;
#[cfg(windows)]
pub use swapchain::{BackBuffer, PresentResult, Swapchain, SwapchainDesc};
