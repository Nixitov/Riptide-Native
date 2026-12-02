//! Host D3D12 rendering and presentation.

pub mod barrier;
pub mod indirect;
pub mod pso;

#[cfg(any(windows, test))]
mod pacing;
#[cfg(windows)]
mod swapchain;

#[cfg(windows)]
pub use pacing::PresentFrame;
#[cfg(windows)]
pub use swapchain::{BackBuffer, PresentResult, Swapchain, SwapchainDesc};
