//! The host GPU's wave width.
//!
//! D3D12 refuses a pipeline whose DXIL declares `WaveSize(64)` on a device whose
//! waves hold at most 32 lanes (NVIDIA) with `E_INVALIDARG` (`0x80070057`), before
//! the shader is compiled. The translator can lower a console wave64 program to
//! host waves of 32, but only when it is told the host's limit
//! (`riptide_shader::emit::set_host_max_wave`). The limit joins the translator's
//! fingerprint, so the offline pack builder and the runtime must derive it the
//! same way: from the default adapter's vendor.

/// NVIDIA's PCI vendor ID: 32-lane waves only, so `WaveSize(64)` is refused.
pub const VENDOR_NVIDIA: u32 = 0x10de;
/// AMD's PCI vendor ID: RDNA runs waves of 32 or 64.
pub const VENDOR_AMD: u32 = 0x1002;
/// Intel's PCI vendor ID: waves of at most 32.
pub const VENDOR_INTEL: u32 = 0x8086;

/// What the translator is told about one host adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostWaves {
    pub vendor: u32,
    /// The widest wave the host runs, or 0 when the vendor is not known.
    pub max: u32,
    pub nvidia: bool,
    pub rdna: bool,
}

/// The wave profile for a PCI vendor ID. Unknown vendors keep the translator's
/// no-host-specific default (0), which emits the console's own wave size.
pub fn waves_for_vendor(vendor: u32) -> HostWaves {
    match vendor {
        VENDOR_NVIDIA => HostWaves {
            vendor,
            max: 32,
            nvidia: true,
            rdna: false,
        },
        VENDOR_AMD => HostWaves {
            vendor,
            max: 64,
            nvidia: false,
            rdna: true,
        },
        VENDOR_INTEL => HostWaves {
            vendor,
            max: 32,
            nvidia: false,
            rdna: false,
        },
        _ => HostWaves {
            vendor,
            max: 0,
            nvidia: false,
            rdna: false,
        },
    }
}

/// Give the translator one host's settings.
///
/// Only the wave cap is applied here. The vendor's float forms
/// (`set_host_nvidia`/`set_host_rdna`) are a separate choice: this branch
/// changes the wave-cap one, so the existing translations keep their float
/// lowering and only the wave64 programs change.
pub fn apply(profile: HostWaves) -> HostWaves {
    riptide_shader::emit::set_host_max_wave(profile.max);
    profile
}

/// Apply one adapter's vendor and report the profile it selected.
pub fn configure_vendor(vendor: u32) -> HostWaves {
    let profile = apply(waves_for_vendor(vendor));
    eprintln!(
        "WAVE-HOST vendor={vendor:#06x} max={} nvidia={} rdna={}",
        profile.max, profile.nvidia, profile.rdna
    );
    profile
}

/// Read the default adapter's vendor (the adapter `D3D12CreateDevice(NULL, ..)`
/// uses) and apply its profile. Offline pack builds and the live loader both go
/// through this so their pack keys agree.
pub fn configure_default() -> Option<HostWaves> {
    let vendor = default_adapter_vendor()?;
    Some(configure_vendor(vendor))
}

#[cfg(windows)]
pub fn default_adapter_vendor() -> Option<u32> {
    use std::ffi::c_void;
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleHandleW, GetProcAddress, LoadLibraryW,
    };

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    const IID_IDXGI_FACTORY1: Guid = Guid {
        data1: 0x770a_ae78,
        data2: 0xf26f,
        data3: 0x4dba,
        data4: [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
    };

    type CreateFactory = unsafe extern "system" fn(*const Guid, *mut *mut c_void) -> i32;
    type EnumAdapters1 = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
    type GetDesc1 = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
    type Release = unsafe extern "system" fn(*mut c_void) -> u32;

    let wide: Vec<u16> = "dxgi.dll\0".encode_utf16().collect();
    // SAFETY: a NUL-terminated module name.
    let mut module = unsafe { GetModuleHandleW(wide.as_ptr()) };
    if module.is_null() {
        // SAFETY: as above.
        module = unsafe { LoadLibraryW(wide.as_ptr()) };
    }
    if module.is_null() {
        return None;
    }
    // SAFETY: the DXGI export, loaded by name.
    let create = unsafe { GetProcAddress(module, c"CreateDXGIFactory1".as_ptr().cast()) }?;
    let create: CreateFactory = unsafe { std::mem::transmute(create) };
    let mut factory: *mut c_void = std::ptr::null_mut();
    // SAFETY: the factory IID and our out pointer.
    let hr = unsafe { create(&IID_IDXGI_FACTORY1, &mut factory) };
    if hr < 0 || factory.is_null() {
        return None;
    }
    // SAFETY: a live factory; slot 12 is EnumAdapters1.
    let enum_adapters = unsafe {
        let table = *(factory as *mut *const usize);
        std::mem::transmute::<usize, EnumAdapters1>(*table.add(12))
    };
    let mut adapter: *mut c_void = std::ptr::null_mut();
    // SAFETY: the factory, its method and our out pointer.
    let hr = unsafe { enum_adapters(factory, 0, &mut adapter) };
    // SAFETY: the factory is a live COM object we own.
    unsafe {
        let release: Release = std::mem::transmute(*((*(factory as *mut *const usize)).add(2)));
        release(factory);
    }
    if hr < 0 || adapter.is_null() {
        return None;
    }
    // SAFETY: a live adapter; slot 10 is GetDesc1.
    let get_desc = unsafe {
        let table = *(adapter as *mut *const usize);
        std::mem::transmute::<usize, GetDesc1>(*table.add(10))
    };
    let mut desc = [0u8; 0x138];
    // SAFETY: the adapter, its method and our description buffer.
    let hr = unsafe { get_desc(adapter, desc.as_mut_ptr().cast()) };
    // SAFETY: the adapter is a live COM object we own.
    unsafe {
        let release: Release = std::mem::transmute(*((*(adapter as *mut *const usize)).add(2)));
        release(adapter);
    }
    if hr < 0 {
        return None;
    }
    Some(u32::from_le_bytes(desc[0x100..0x104].try_into().ok()?))
}

#[cfg(not(windows))]
pub fn default_adapter_vendor() -> Option<u32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The settings are process-wide; keep the other tests in this binary out.
    static HOST: Mutex<()> = Mutex::new(());

    #[test]
    fn vendor_wave_caps_match_what_each_gpu_supports() {
        let nvidia = waves_for_vendor(VENDOR_NVIDIA);
        assert_eq!((nvidia.max, nvidia.nvidia, nvidia.rdna), (32, true, false));
        let amd = waves_for_vendor(VENDOR_AMD);
        assert_eq!((amd.max, amd.nvidia, amd.rdna), (64, false, true));
        let intel = waves_for_vendor(VENDOR_INTEL);
        assert_eq!((intel.max, intel.nvidia, intel.rdna), (32, false, false));
        let unknown = waves_for_vendor(0xffff);
        assert_eq!(
            (unknown.max, unknown.nvidia, unknown.rdna),
            (0, false, false)
        );
    }

    #[test]
    fn the_pack_key_carries_the_host_wave_limit() {
        let _guard = HOST.lock().unwrap_or_else(|error| error.into_inner());
        let before = riptide_shader::emit::host_settings();
        configure_vendor(VENDOR_NVIDIA);
        let nvidia =
            crate::roots::native_pack_key(riptide_shader::HwStage::Cs, b"container", 1, 0).unwrap();
        configure_vendor(VENDOR_AMD);
        let amd =
            crate::roots::native_pack_key(riptide_shader::HwStage::Cs, b"container", 1, 0).unwrap();
        assert_ne!(
            nvidia.hash, amd.hash,
            "the pack builder and the runtime must derive the same host"
        );
        riptide_shader::emit::set_host_max_wave(before[0]);
    }

    #[test]
    fn applying_a_profile_sets_the_translator_and_its_pack_key() {
        let _guard = HOST.lock().unwrap_or_else(|error| error.into_inner());
        let before = riptide_shader::emit::host_settings();
        let unknown = riptide_shader::emit::translation_fingerprint();
        configure_vendor(VENDOR_NVIDIA);
        assert_eq!(riptide_shader::emit::host_settings()[0], 32);
        let nvidia = riptide_shader::emit::translation_fingerprint();
        assert_ne!(
            nvidia, unknown,
            "a different host must miss the other's pack"
        );
        configure_vendor(VENDOR_AMD);
        assert_eq!(riptide_shader::emit::host_settings()[0], 64);
        assert_ne!(
            riptide_shader::emit::translation_fingerprint(),
            nvidia,
            "an AMD pack must not be served on an NVIDIA host"
        );
        riptide_shader::emit::set_host_max_wave(before[0]);
    }
}
