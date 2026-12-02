//! Host D3D12 rendering and presentation.

#[cfg(any(windows, test))]
mod pacing;
#[cfg(windows)]
mod swapchain;

#[cfg(windows)]
pub use pacing::PresentFrame;
#[cfg(windows)]
pub use swapchain::{BackBuffer, PresentResult, Swapchain, SwapchainDesc};
