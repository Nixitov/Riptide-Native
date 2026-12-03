use crate::pacing::{FramePacing, PresentFrame};
use crate::present_stats::PresentStats;
use std::cell::OnceCell;
use std::ffi::c_void;
use std::ptr::{NonNull, null, null_mut};
use std::time::Instant;
use thiserror::Error;
use windows_sys::Win32::Foundation::{E_INVALIDARG, E_POINTER, HWND};
use windows_sys::core::{GUID, HRESULT, IID_IUnknown};

const IID_IDXGI_FACTORY2: GUID = GUID::from_u128(0x50c83a1c_e072_4c48_87b0_3630fa36a6d0);
const IID_IDXGI_SWAPCHAIN3: GUID = GUID::from_u128(0x94d99bdb_f1f8_4ab0_b236_7da0170edab1);
const IID_ID3D12_RESOURCE: GUID = GUID::from_u128(0x696442be_a72e_4059_bc79_5b5c98040fad);
const DXGI_ERROR_DEVICE_REMOVED: HRESULT = 0x887a_0005_u32 as HRESULT;
const DXGI_ERROR_DEVICE_RESET: HRESULT = 0x887a_0007_u32 as HRESULT;

// Host COM slots in the order declared by dxgi1_2.h, dxgi1_4.h and d3d12.h.
mod pc {
    pub const QUERY_INTERFACE: usize = 0;
    pub const RELEASE: usize = 2;
    pub const GET_DEVICE: usize = 7; // ID3D12DeviceChild
    pub const GET_DEVICE_REMOVED_REASON: usize = 37; // ID3D12Device
    pub const MAKE_WINDOW_ASSOCIATION: usize = 8; // IDXGIFactory
    pub const CREATE_SWAPCHAIN_FOR_HWND: usize = 15; // IDXGIFactory2
    pub const PRESENT: usize = 8; // IDXGISwapChain
    pub const GET_BUFFER: usize = 9;
    pub const RESIZE_BUFFERS: usize = 13;
    pub const GET_CURRENT_BACK_BUFFER_INDEX: usize = 36; // IDXGISwapChain3
}

// DXGI_SWAP_CHAIN_DESC1, including its two-member DXGI_SAMPLE_DESC.
#[repr(C)]
struct DxgiSwapchainDesc {
    width: u32,
    height: u32,
    format: u32,
    stereo: i32,
    sample_count: u32,
    sample_quality: u32,
    buffer_usage: u32,
    buffer_count: u32,
    scaling: u32,
    swap_effect: u32,
    alpha_mode: u32,
    flags: u32,
}

#[link(name = "dxgi")]
unsafe extern "system" {
    fn CreateDXGIFactory2(flags: u32, iid: *const GUID, output: *mut *mut c_void) -> HRESULT;
}

unsafe fn host_method<F>(object: *mut c_void, slot: usize) -> F {
    // SAFETY: the caller supplies a live interface, a valid slot, and its exact signature.
    unsafe {
        let table = *object.cast::<*const usize>();
        std::mem::transmute_copy(&*table.add(slot))
    }
}

fn check(status: HRESULT) -> Result<HRESULT, HRESULT> {
    if status < 0 { Err(status) } else { Ok(status) }
}

struct ComPtr(NonNull<c_void>);

impl ComPtr {
    fn receive(call: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Result<Self, HRESULT> {
        let mut out = null_mut();
        check(call(&mut out))?;
        NonNull::new(out).map(Self).ok_or(E_POINTER)
    }

    fn as_raw(&self) -> *mut c_void {
        self.0.as_ptr()
    }

    fn query(&self, iid: &GUID) -> Result<Self, HRESULT> {
        // SAFETY: this owns a live COM interface.
        unsafe { query_interface(self.as_raw(), iid) }
    }
}

type InterfaceQuery =
    unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;

unsafe fn query_interface(object: *mut c_void, iid: &GUID) -> Result<ComPtr, HRESULT> {
    // SAFETY: the caller supplies a live COM interface; slot 0 is QueryInterface.
    let query = unsafe { host_method::<InterfaceQuery>(object, pc::QUERY_INTERFACE) };
    ComPtr::receive(|out| unsafe { query(object, iid, out) })
}

fn release(object: NonNull<c_void>) -> u32 {
    type Release = unsafe extern "system" fn(*mut c_void) -> u32;
    // SAFETY: the owner passes a live COM reference for release at IUnknown slot 2.
    unsafe { host_method::<Release>(object.as_ptr(), pc::RELEASE)(object.as_ptr()) }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        release(self.0);
    }
}

/// Options for a windowed flip-discard swapchain.
pub struct SwapchainDesc {
    /// Width in pixels, or zero to use the client width.
    pub width: u32,
    /// Height in pixels, or zero to use the client height.
    pub height: u32,
    /// A DXGI_FORMAT supported by flip-model swapchains.
    pub format: u32,
    /// Number of buffers, in the DXGI range 2 through 16.
    pub buffer_count: u32,
}

/// A swapchain-owned ID3D12Resource reference.
pub struct BackBuffer(ComPtr);

impl BackBuffer {
    /// Borrows the ID3D12Resource pointer. Do not release the borrowed
    /// reference or use the pointer after the borrow ends.
    pub fn as_raw(&self) -> *mut c_void {
        self.0.as_raw()
    }
}

/// The DXGI result and the optional host frame-pacing sample.
#[derive(Debug)]
pub struct PresentResult {
    /// DXGI's non-error HRESULT, including any status such as occlusion.
    pub status: HRESULT,
    /// `None` for test presents and for statuses other than `S_OK`.
    pub frame: Option<PresentFrame>,
}

/// A failed host `Present`.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PresentError {
    /// DXGI reported removal or reset. The device supplies a separate reason.
    #[error("Present failed ({present_hr:#010x}); device removal reason: {reason_hr:#010x}")]
    DeviceRemoved {
        /// The original DXGI `Present` HRESULT.
        present_hr: HRESULT,
        /// The HRESULT from `ID3D12Device::GetDeviceRemovedReason`.
        reason_hr: HRESULT,
    },
    /// Any other failure, with its original HRESULT.
    #[error("Present failed ({0:#010x})")]
    Other(HRESULT),
}

impl PresentError {
    /// Returns the original DXGI `Present` HRESULT.
    pub fn present_hr(&self) -> HRESULT {
        match *self {
            Self::DeviceRemoved { present_hr, .. } | Self::Other(present_hr) => present_hr,
        }
    }

    /// Returns the removal reason for device removal or reset.
    pub fn reason_hr(&self) -> Option<HRESULT> {
        match *self {
            Self::DeviceRemoved { reason_hr, .. } => Some(reason_hr),
            Self::Other(_) => None,
        }
    }
}

/// An IDXGISwapChain3 for one HWND and one direct D3D12 queue.
pub struct Swapchain {
    buffers: Vec<OnceCell<BackBuffer>>, // Drop these references before the chain.
    chain: ComPtr,
    device: *mut c_void, // Borrowed ID3D12Device; see `new`'s safety contract.
    pacing: FramePacing,
}

impl Swapchain {
    /// Creates a windowed swapchain. `device` and `queue` must be host interfaces.
    ///
    /// # Safety
    ///
    /// `device` must point to a live ID3D12Device and `queue` to a live
    /// ID3D12CommandQueue. Keep the device, queue and `hwnd` alive until the
    /// swapchain drops. The queue must be a direct queue on that device.
    pub unsafe fn new(
        hwnd: HWND,
        device: *mut c_void,
        queue: *mut c_void,
        desc: SwapchainDesc,
    ) -> Result<Self, HRESULT> {
        type Create = unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            HWND,
            *const DxgiSwapchainDesc,
            *const c_void,
            *mut c_void,
            *mut *mut c_void,
        ) -> HRESULT;
        type AssociateWindow = unsafe extern "system" fn(*mut c_void, HWND, u32) -> HRESULT;
        const DXGI_MWA_NO_ALT_ENTER: u32 = 2;
        if hwnd.is_null() || device.is_null() || queue.is_null() {
            return Err(E_INVALIDARG);
        }
        if !(2..=16).contains(&desc.buffer_count) {
            return Err(E_INVALIDARG);
        }
        // SAFETY: the queue is an ID3D12DeviceChild. Compare COM identities,
        // not ID3D12Device interface addresses.
        let get_device = unsafe { host_method::<InterfaceQuery>(queue, pc::GET_DEVICE) };
        let queue_device = ComPtr::receive(|out| unsafe { get_device(queue, &IID_IUnknown, out) })?;
        let device_identity = unsafe { query_interface(device, &IID_IUnknown) }?;
        if queue_device.0 != device_identity.0 {
            return Err(E_INVALIDARG);
        }

        let dxgi_desc = DxgiSwapchainDesc {
            width: desc.width,
            height: desc.height,
            format: desc.format,
            stereo: 0,
            sample_count: 1,
            sample_quality: 0,
            buffer_usage: 0x20, // DXGI_USAGE_RENDER_TARGET_OUTPUT
            buffer_count: desc.buffer_count,
            scaling: 0,     // DXGI_SCALING_STRETCH
            swap_effect: 4, // DXGI_SWAP_EFFECT_FLIP_DISCARD
            alpha_mode: 0,  // DXGI_ALPHA_MODE_UNSPECIFIED
            flags: 0,
        };
        let factory =
            ComPtr::receive(|out| unsafe { CreateDXGIFactory2(0, &IID_IDXGI_FACTORY2, out) })?;
        // SAFETY: the factory is IDXGIFactory2. For D3D12 the device parameter
        // of CreateSwapChainForHwnd is the direct queue.
        let create =
            unsafe { host_method::<Create>(factory.as_raw(), pc::CREATE_SWAPCHAIN_FOR_HWND) };
        let chain1 = ComPtr::receive(|out| unsafe {
            create(
                factory.as_raw(),
                queue,
                hwnd,
                &dxgi_desc,
                null(),
                null_mut(),
                out,
            )
        })?;
        // Disable DXGI's automatic full-screen toggle for this windowed chain.
        // SAFETY: IDXGIFactory2 includes IDXGIFactory::MakeWindowAssociation.
        let associate = unsafe {
            host_method::<AssociateWindow>(factory.as_raw(), pc::MAKE_WINDOW_ASSOCIATION)
        };
        check(unsafe { associate(factory.as_raw(), hwnd, DXGI_MWA_NO_ALT_ENTER) })?;
        Ok(Self {
            buffers: (0..desc.buffer_count).map(|_| OnceCell::new()).collect(),
            chain: chain1.query(&IID_IDXGI_SWAPCHAIN3)?,
            device,
            pacing: FramePacing::default(),
        })
    }

    /// Gets a back buffer by index. The swapchain owns the resource reference.
    pub fn back_buffer(&self, index: u32) -> Result<&BackBuffer, HRESULT> {
        type GetBuffer =
            unsafe extern "system" fn(*mut c_void, u32, *const GUID, *mut *mut c_void) -> HRESULT;
        let buffer = self.buffers.get(index as usize).ok_or(E_INVALIDARG)?;
        if let Some(resource) = buffer.get() {
            return Ok(resource);
        }
        let chain = self.chain.as_raw();
        // SAFETY: IDXGISwapChain3 includes IDXGISwapChain::GetBuffer.
        let get = unsafe { host_method::<GetBuffer>(chain, pc::GET_BUFFER) };
        let resource =
            ComPtr::receive(|out| unsafe { get(chain, index, &IID_ID3D12_RESOURCE, out) })?;
        Ok(buffer.get_or_init(|| BackBuffer(resource)))
    }

    /// Returns DXGI's current back buffer index.
    pub fn current_back_buffer_index(&self) -> u32 {
        type CurrentIndex = unsafe extern "system" fn(*mut c_void) -> u32;
        let chain = self.chain.as_raw();
        // SAFETY: this is IDXGISwapChain3.
        unsafe { host_method::<CurrentIndex>(chain, pc::GET_CURRENT_BACK_BUFFER_INDEX)(chain) }
    }

    /// Calls DXGI `Present` with the interval in vertical blanks and the
    /// supplied DXGI_PRESENT flags. This reports submission, not scanout.
    /// On device removal or reset, the error also reports the device's reason.
    pub fn present(
        &mut self,
        sync_interval: u32,
        flags: u32,
    ) -> Result<PresentResult, PresentError> {
        type Present = unsafe extern "system" fn(*mut c_void, u32, u32) -> HRESULT;
        type GetDeviceRemovedReason = unsafe extern "system" fn(*mut c_void) -> HRESULT;
        let chain = self.chain.as_raw();
        // SAFETY: IDXGISwapChain3 includes IDXGISwapChain::Present.
        let status =
            unsafe { host_method::<Present>(chain, pc::PRESENT)(chain, sync_interval, flags) };
        if matches!(status, DXGI_ERROR_DEVICE_REMOVED | DXGI_ERROR_DEVICE_RESET) {
            // SAFETY: the constructor requires a live ID3D12Device for the
            // lifetime of the swapchain.
            let reason_hr = unsafe {
                host_method::<GetDeviceRemovedReason>(self.device, pc::GET_DEVICE_REMOVED_REASON)(
                    self.device,
                )
            };
            return Err(PresentError::DeviceRemoved {
                present_hr: status,
                reason_hr,
            });
        }
        let status = check(status).map_err(PresentError::Other)?;
        let frame = self
            .pacing
            .record(status, sync_interval, flags, Instant::now());
        Ok(PresentResult { status, frame })
    }

    /// Calls [`Self::present`] and, when `stats` is `Some`, records accepted frames.
    /// `accepted_at_ns` is when the host accepted the present, in nanoseconds
    /// from a common monotonic origin. An out-of-order timestamp does not
    /// update the statistics or change the DXGI result.
    pub fn present_with_stats(
        &mut self,
        sync_interval: u32,
        flags: u32,
        accepted_at_ns: u64,
        stats: Option<&mut PresentStats>,
    ) -> Result<PresentResult, PresentError> {
        let result = self.present(sync_interval, flags)?;
        // DXGI_STATUS_OCCLUDED does not submit a frame, so it adds no sample.
        if result.frame.is_some()
            && let Some(stats) = stats
        {
            let _ = stats.record(accepted_at_ns);
        }
        Ok(result)
    }

    /// Releases cached back buffers and resizes in pixels. Zero uses the
    /// corresponding client dimension. The count and format are unchanged.
    ///
    /// # Safety
    ///
    /// Wait for all GPU work that uses the buffers and release any references
    /// to them not owned by this swapchain before calling this method.
    pub unsafe fn resize(&mut self, width: u32, height: u32) -> Result<(), HRESULT> {
        type Resize = unsafe extern "system" fn(*mut c_void, u32, u32, u32, u32, u32) -> HRESULT;
        for buffer in &mut self.buffers {
            let _ = buffer.take();
        }
        let chain = self.chain.as_raw();
        // SAFETY: IDXGISwapChain3 includes IDXGISwapChain::ResizeBuffers.
        // Count 0 and DXGI_FORMAT_UNKNOWN preserve the current settings.
        check(unsafe {
            host_method::<Resize>(chain, pc::RESIZE_BUFFERS)(chain, 0, width, height, 0, 0)
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
