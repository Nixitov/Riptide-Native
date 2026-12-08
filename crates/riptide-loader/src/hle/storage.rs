//! Persistent local storage: a drive root the title writes its own data to.
//!
//! The title asks the storage provider for a path (a drive root, `X:\`), a
//! space record and a quota prompt. This port answers with the temp drive the
//! loader already mounts, a fixed quota and a prompt that is granted when the
//! request fits.
//!
//! Enabled by `RIPTIDE_STORAGE`.

use std::ffi::c_char;

use super::xasync::{
    AsyncBlock, E_ABORT, OP_BEGIN, ProviderData, XAsyncBegin, XAsyncComplete, XAsyncGetResult,
};
use super::xgameruntime::{Guid, HRESULT, Methods, Object, S_OK, add_ref};

pub const PROVIDER: Guid = Guid::new(
    0xf4fa_f4d4,
    0x2d04,
    0x4fce,
    [0xb3, 0xe0, 0x47, 0x4a, 0x71, 0x3a, 0x3e, 0x84],
);
pub const IID: Guid = Guid::new(
    0xd294_11df,
    0x0794,
    0x4553,
    [0x8b, 0x27, 0x95, 0xfc, 0x02, 0xd0, 0xf7, 0x5d],
);
/// As the title (2026) asks for it.
pub const IID_2026: Guid = Guid::new(
    0x41a4_e10c,
    0x5a7e,
    0x41d9,
    [0x8c, 0x37, 0x37, 0xbd, 0xe6, 0x2a, 0x07, 0xd6],
);

pub static OBJECT: Object = Object::new("persistent local storage", &VTABLE);
pub const INTERFACES: &[(Guid, Guid, &Object)] =
    &[(PROVIDER, IID, &OBJECT), (PROVIDER, IID_2026, &OBJECT)];

/// The drive root the title may write to: `S:`, which the runner mounts on a
/// folder outside its cache (`mounts::storage_root`), so it outlives a run.
const PATH: &[u8] = b"S:\\\0";
/// The storage quota, and therefore the "space" the title sees.
const QUOTA: u64 = 64 * 1024 * 1024 * 1024;
const E_POINTER: HRESULT = 0x8000_4003_u32 as i32;
const E_FAIL: HRESULT = 0x8000_4005_u32 as i32;

fn put_text(text: &[u8], size: usize, buffer: *mut c_char, used: *mut usize) -> HRESULT {
    if used.is_null() {
        return E_POINTER;
    }
    // SAFETY: the caller passes room for the size.
    unsafe { *used = text.len() };
    if buffer.is_null() {
        return S_OK;
    }
    if size < text.len() {
        return E_FAIL;
    }
    // SAFETY: the caller's buffer holds `size` bytes and size >= text.len().
    unsafe { std::ptr::copy_nonoverlapping(text.as_ptr().cast::<c_char>(), buffer, text.len()) };
    S_OK
}

/// `XPersistentLocalStorageGetPathSize`.
extern "system" fn path_size(_: *const Object, out: *mut usize) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: checked non-null above.
    unsafe { *out = PATH.len() };
    S_OK
}

/// `XPersistentLocalStorageGetPath`.
extern "system" fn path(
    _: *const Object,
    size: usize,
    buffer: *mut c_char,
    used: *mut usize,
) -> HRESULT {
    put_text(PATH, size, buffer, used)
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SpaceInfo {
    /// Writable now.
    pub available_free: u64,
    /// Left in the quota.
    pub total_free: u64,
    pub used: u64,
    /// The quota.
    pub total: u64,
}

fn space() -> SpaceInfo {
    SpaceInfo {
        available_free: QUOTA,
        total_free: QUOTA,
        used: 0,
        total: QUOTA,
    }
}

/// `XPersistentLocalStorageGetSpaceInfo`.
extern "system" fn space_info(_: *const Object, out: *mut SpaceInfo) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: checked non-null above.
    unsafe { out.write(space()) };
    S_OK
}

static PROMPT_IDENTITY: u8 = 0;
/// The decision the provider completes with.
static PROMPT_HR: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(S_OK);

extern "system" fn prompt_provider(op: u32, data: *const ProviderData) -> HRESULT {
    // SAFETY: the async runtime passes valid provider data.
    let data = unsafe { &*data };
    if op == OP_BEGIN {
        XAsyncComplete(
            data.block,
            PROMPT_HR.load(std::sync::atomic::Ordering::Relaxed),
            0,
        );
    }
    S_OK
}

fn prompt_identity() -> *const core::ffi::c_void {
    &PROMPT_IDENTITY as *const u8 as *const core::ffi::c_void
}

/// `XPersistentLocalStoragePromptForSpaceAsync`: granted when it fits.
extern "system" fn prompt_for_space(
    _: *const Object,
    bytes: u64,
    block: *mut AsyncBlock,
) -> HRESULT {
    if block.is_null() {
        return E_POINTER;
    }
    PROMPT_HR.store(
        if bytes <= QUOTA { S_OK } else { E_ABORT },
        std::sync::atomic::Ordering::Relaxed,
    );
    XAsyncBegin(
        block,
        std::ptr::null_mut(),
        prompt_identity(),
        c"XPersistentLocalStoragePromptForSpaceAsync"
            .as_ptr()
            .cast(),
        Some(prompt_provider),
    )
}

/// `XPersistentLocalStoragePromptForSpaceResult`: no data.
extern "system" fn prompt_result(_: *const Object, block: *mut AsyncBlock) -> HRESULT {
    let none = std::ptr::null_mut();
    XAsyncGetResult(block, prompt_identity(), 0, none, none.cast())
}

const IID_IUNKNOWN: Guid = Guid::new(
    0x0000_0000,
    0x0000,
    0x0000,
    [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
);

extern "system" fn query_interface(
    _: *const Object,
    iid: *const Guid,
    out: *mut *mut core::ffi::c_void,
) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: the caller passes room for a pointer and a GUID.
    let iid = unsafe { iid.as_ref() }.copied();
    // SAFETY: checked non-null above.
    unsafe { out.write(std::ptr::null_mut()) };
    if iid.is_some_and(|iid| iid == IID || iid == IID_2026 || iid == IID_IUNKNOWN) {
        // SAFETY: the object is a static with our table.
        unsafe { out.write((&raw const OBJECT).cast_mut().cast()) };
        return S_OK;
    }
    0x8000_4002_u32 as i32 // E_NOINTERFACE
}

static VTABLE: Methods<8> = Methods([
    query_interface as *const (),  // QueryInterface
    add_ref as *const (),          // AddRef
    add_ref as *const (),          // Release
    path_size as *const (),        // 0x18
    path as *const (),             // 0x20
    space_info as *const (),       // 0x28
    prompt_for_space as *const (), // 0x30
    prompt_result as *const (),    // 0x38
]);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_is_a_drive_root_and_the_quota_is_whole() {
        assert!(PATH.ends_with(&[0]));
        // Persistent storage outlives a run: it is its own drive, not the
        // per-run temp drive `T:` that the runner clears at every start.
        assert!(PATH.starts_with(b"S:"));
        let space = space();
        assert_eq!(space.total, QUOTA);
        assert_eq!(space.used, 0);
        assert_eq!(space.available_free, QUOTA);
    }
}
