//! The `XUser` provider, served offline only when `RIPTIDE_XUSER` is set: one
//! local user, always signed in, with a gamertag. The title's player-select
//! prompt needs a signed-in user and its gamertag (the team reference records
//! this), so without it the prompt cannot advance.
//!
//! Slot order follows the reference `runtime/shims/xgameruntime_user.cpp`
//! (`kUserVtable`, 50 slots; IUnknown at 0-2, `IXUserImpl` from slot 3). The
//! gamertag face (`IXUserGamertagImpl`) is reached through `QueryInterface`
//! with `GAMERTAG_IID`.

use std::collections::HashSet;
use std::ffi::c_char;
use std::sync::{Mutex, OnceLock};

use super::xasync::{
    AsyncBlock, E_INVALIDARG, OP_BEGIN, OP_DO_WORK, OP_GET_RESULT, ProviderData, XAsyncBegin,
    XAsyncComplete, XAsyncGetResult, XAsyncSchedule,
};
use super::xgameruntime::{Guid, Methods, Object, add_ref, missing};

type HResult = i32;
const S_OK: HResult = 0;
const E_FAIL: HResult = 0x8000_4005_u32 as i32;
const E_POINTER: HResult = 0x8000_4003_u32 as i32;
const E_NOINTERFACE: HResult = 0x8000_4002_u32 as i32;
const E_INSUFFICIENT_BUFFER: HResult = 0x8007_007A_u32 as i32;

const XUSER_CLASS: Guid = Guid::new(
    0x01ac_d177,
    0x91f9,
    0x4763,
    [0xa3, 0x8e, 0xcc, 0xbb, 0x55, 0xce, 0x32, 0xe0],
);
const GAMERTAG_IID: Guid = Guid::new(
    0xcef4_fac0,
    0x7676,
    0x4a94,
    [0xa1, 0x19, 0x4c, 0x43, 0xf9, 0xeb, 0x5b, 0x74],
);
const IID_IUNKNOWN: Guid = Guid::new(
    0x0000_0000,
    0x0000,
    0x0000,
    [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
);

const XUID: u64 = 0x0001_0000_0000_0001;
const LOCAL_ID: u64 = 1;

fn gamertag() -> &'static [u8] {
    static TAG: OnceLock<Vec<u8>> = OnceLock::new();
    TAG.get_or_init(|| {
        let text = std::env::var("RIPTIDE_GAMERTAG").ok().unwrap_or_default();
        let valid =
            !text.is_empty() && text.len() <= 15 && text.bytes().all(|b| (0x20..0x7f).contains(&b));
        if valid {
            text.into_bytes()
        } else {
            b"Player".to_vec()
        }
    })
}

// ---- Handles: one allocation per add, validated by a live set ----

#[repr(C)]
struct UserHandle {
    magic: u64,
}
const HANDLE_MAGIC: u64 = 0x5553_4552_4841_4e44;

fn handles() -> &'static Mutex<HashSet<usize>> {
    static LIVE: OnceLock<Mutex<HashSet<usize>>> = OnceLock::new();
    LIVE.get_or_init(|| Mutex::new(HashSet::new()))
}
fn new_handle() -> *mut core::ffi::c_void {
    let raw = Box::into_raw(Box::new(UserHandle {
        magic: HANDLE_MAGIC,
    }));
    handles()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(raw as usize);
    raw as *mut core::ffi::c_void
}
fn valid(handle: *mut core::ffi::c_void) -> bool {
    !handle.is_null()
        && handles()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .contains(&(handle as usize))
}
fn close_handle(handle: *mut core::ffi::c_void) {
    if handle.is_null() {
        return;
    }
    let removed = handles()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .remove(&(handle as usize));
    if removed {
        // SAFETY: we allocated it and just took it out of the live set.
        unsafe { drop(Box::from_raw(handle as *mut UserHandle)) };
    }
}

// ---- XUserAddAsync: complete through XAsync with a new handle ----

static ADD_IDENTITY: u8 = 0;
fn add_identity() -> *const core::ffi::c_void {
    &ADD_IDENTITY as *const u8 as *const core::ffi::c_void
}

extern "system" fn add_provider(op: u32, data: *const ProviderData) -> HResult {
    // SAFETY: the runtime passes valid provider data.
    let data = unsafe { &*data };
    match op {
        OP_BEGIN => XAsyncSchedule(data.block, 0),
        OP_DO_WORK => {
            XAsyncComplete(
                data.block,
                S_OK,
                std::mem::size_of::<*mut core::ffi::c_void>(),
            );
            S_OK
        }
        OP_GET_RESULT => {
            if data.buffer.is_null()
                || data.buffer_size < std::mem::size_of::<*mut core::ffi::c_void>()
            {
                return E_INVALIDARG;
            }
            // SAFETY: checked the buffer holds one pointer.
            unsafe { *(data.buffer as *mut *mut core::ffi::c_void) = new_handle() };
            S_OK
        }
        _ => S_OK,
    }
}

// ---- IXUserImpl slots ----

extern "system" fn user_duplicate(
    _: *const Object,
    handle: *mut core::ffi::c_void,
    out: *mut *mut core::ffi::c_void,
) -> HResult {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: caller passes room for a pointer.
    unsafe { *out = std::ptr::null_mut() };
    if !valid(handle) {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null.
    unsafe { *out = new_handle() };
    S_OK
}

extern "system" fn user_close(_: *const Object, handle: *mut core::ffi::c_void) {
    close_handle(handle);
}

extern "system" fn user_compare(
    _: *const Object,
    a: *mut core::ffi::c_void,
    b: *mut core::ffi::c_void,
) -> i32 {
    let (va, vb) = (valid(a), valid(b));
    if va && vb {
        0
    } else if va {
        1
    } else if vb {
        -1
    } else if a == b {
        0
    } else if (a as usize) < (b as usize) {
        -1
    } else {
        1
    }
}

extern "system" fn user_max_users(_: *const Object, out: *mut u32) -> HResult {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: caller passes room for a u32.
    unsafe { *out = 1 };
    S_OK
}

extern "system" fn user_add_async(
    _: *const Object,
    _options: u32,
    block: *mut AsyncBlock,
) -> HResult {
    static FIRST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
    if FIRST.swap(false, std::sync::atomic::Ordering::Relaxed) {
        eprintln!("XUSER add-async first call -> offline user");
    }
    if block.is_null() {
        return E_POINTER;
    }
    XAsyncBegin(
        block,
        std::ptr::null_mut(),
        add_identity(),
        c"XUserAddAsync".as_ptr().cast(),
        Some(add_provider),
    )
}

extern "system" fn user_add_result(
    _: *const Object,
    block: *mut AsyncBlock,
    out: *mut *mut core::ffi::c_void,
) -> HResult {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: caller passes room for a pointer.
    unsafe { *out = std::ptr::null_mut() };
    XAsyncGetResult(
        block,
        add_identity(),
        std::mem::size_of::<*mut core::ffi::c_void>(),
        out.cast(),
        std::ptr::null_mut(),
    )
}

extern "system" fn user_get_local_id(
    _: *const Object,
    handle: *mut core::ffi::c_void,
    out: *mut u64,
) -> HResult {
    if out.is_null() {
        return E_POINTER;
    }
    if !valid(handle) {
        return E_INVALIDARG;
    }
    // SAFETY: caller passes room for the id.
    unsafe { *out = LOCAL_ID };
    S_OK
}

extern "system" fn user_find_by_local_id(
    _: *const Object,
    id: u64,
    out: *mut *mut core::ffi::c_void,
) -> HResult {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: caller passes room for a pointer.
    unsafe { *out = std::ptr::null_mut() };
    if id != LOCAL_ID {
        return E_FAIL;
    }
    // SAFETY: checked non-null.
    unsafe { *out = new_handle() };
    S_OK
}

extern "system" fn user_get_id(
    _: *const Object,
    handle: *mut core::ffi::c_void,
    out: *mut u64,
) -> HResult {
    if out.is_null() {
        return E_POINTER;
    }
    if !valid(handle) {
        return E_INVALIDARG;
    }
    // SAFETY: caller passes room for the id.
    unsafe { *out = XUID };
    static FIRST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
    if FIRST.swap(false, std::sync::atomic::Ordering::Relaxed) {
        eprintln!("XUSER get-id first call");
    }
    S_OK
}

extern "system" fn user_find_by_id(
    _: *const Object,
    id: u64,
    out: *mut *mut core::ffi::c_void,
) -> HResult {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: caller passes room for a pointer.
    unsafe { *out = std::ptr::null_mut() };
    if id != XUID {
        return E_FAIL;
    }
    // SAFETY: checked non-null.
    unsafe { *out = new_handle() };
    S_OK
}

extern "system" fn user_is_guest(
    _: *const Object,
    handle: *mut core::ffi::c_void,
    out: *mut u8,
) -> HResult {
    if out.is_null() {
        return E_POINTER;
    }
    if !valid(handle) {
        return E_INVALIDARG;
    }
    // SAFETY: caller passes room for a bool.
    unsafe { *out = 0 };
    S_OK
}

extern "system" fn user_state(
    _: *const Object,
    handle: *mut core::ffi::c_void,
    out: *mut u32,
) -> HResult {
    if out.is_null() {
        return E_POINTER;
    }
    if !valid(handle) {
        return E_INVALIDARG;
    }
    // SAFETY: caller passes room for the enum. SignedIn = 0.
    unsafe { *out = 0 };
    static FIRST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
    if FIRST.swap(false, std::sync::atomic::Ordering::Relaxed) {
        eprintln!("XUSER get-state first call -> SignedIn");
    }
    S_OK
}

extern "system" fn user_age_group(
    _: *const Object,
    handle: *mut core::ffi::c_void,
    out: *mut u32,
) -> HResult {
    if out.is_null() {
        return E_POINTER;
    }
    if !valid(handle) {
        return E_INVALIDARG;
    }
    // SAFETY: caller passes room for the enum. Adult = 3.
    unsafe { *out = 3 };
    S_OK
}

extern "system" fn user_check_privilege(
    _: *const Object,
    handle: *mut core::ffi::c_void,
    _options: u32,
    _privilege: u32,
    has: *mut u8,
    reason: *mut u32,
) -> HResult {
    if has.is_null() {
        return E_POINTER;
    }
    if !valid(handle) {
        return E_INVALIDARG;
    }
    // SAFETY: caller passes room for the bool.
    unsafe { *has = 1 };
    if !reason.is_null() {
        // SAFETY: caller passes room for the reason. None = 0.
        unsafe { *reason = 0 };
    }
    static FIRST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
    if FIRST.swap(false, std::sync::atomic::Ordering::Relaxed) {
        eprintln!("XUSER check-privilege first call -> granted");
    }
    S_OK
}

extern "system" fn user_is_store_user(_: *const Object, _handle: *mut core::ffi::c_void) -> u8 {
    1
}

extern "system" fn user_register_change(
    _: *const Object,
    _queue: *mut core::ffi::c_void,
    _context: *mut core::ffi::c_void,
    callback: *const core::ffi::c_void,
    token: *mut u64,
) -> HResult {
    static FIRST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
    if callback.is_null() || token.is_null() {
        return E_POINTER;
    }
    // SAFETY: caller passes room for the registration token.
    unsafe { *token = 1 };
    if FIRST.swap(false, std::sync::atomic::Ordering::Relaxed) {
        eprintln!(
            "XUSER register-for-change first call -> token 1 (never fires: the user never changes)"
        );
    }
    S_OK
}

extern "system" fn user_unregister_change(_: *const Object, _token: u64, _wait: u8) -> u8 {
    static FIRST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
    if FIRST.swap(false, std::sync::atomic::Ordering::Relaxed) {
        eprintln!("XUSER unregister-for-change first call -> true");
    }
    1
}

extern "system" fn fail(_: *const Object) -> HResult {
    E_FAIL
}

extern "system" fn signout_present(_: *const Object) -> u64 {
    0
}

// ---- IXUserGamertagImpl slot 3 ----

extern "system" fn user_get_gamertag(
    _: *const Object,
    handle: *mut core::ffi::c_void,
    _component: u32,
    size: usize,
    out: *mut c_char,
    used: *mut usize,
) -> HResult {
    if used.is_null() {
        return E_POINTER;
    }
    if !valid(handle) {
        return E_INVALIDARG;
    }
    let tag = gamertag();
    static FIRST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
    if FIRST.swap(false, std::sync::atomic::Ordering::Relaxed) {
        eprintln!("XUSER get-gamertag first call");
    }
    let needed = tag.len() + 1;
    // SAFETY: caller passes room for the size.
    unsafe { *used = needed };
    if out.is_null() {
        return S_OK;
    }
    if size < needed {
        return E_INSUFFICIENT_BUFFER;
    }
    // SAFETY: the caller's buffer holds `size` bytes and size >= needed.
    unsafe {
        std::ptr::copy_nonoverlapping(tag.as_ptr().cast::<c_char>(), out, tag.len());
        *out.add(tag.len()) = 0;
    }
    S_OK
}

// ---- Objects and interfaces ----

extern "system" fn query_interface(
    this: *const Object,
    iid: *const Guid,
    out: *mut *mut core::ffi::c_void,
) -> HResult {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: caller passes room for a pointer.
    unsafe { *out = std::ptr::null_mut() };
    // SAFETY: the title passes a GUID; null is refused.
    let Some(iid) = (unsafe { iid.as_ref() }) else {
        return E_INVALIDARG;
    };
    if *iid == GAMERTAG_IID {
        // SAFETY: checked non-null.
        unsafe { *out = &GAMERTAG_OBJECT as *const Object as *mut core::ffi::c_void };
        return S_OK;
    }
    if *iid == XUSER_CLASS || *iid == IID_IUNKNOWN {
        // SAFETY: checked non-null.
        unsafe { *out = this as *mut core::ffi::c_void };
        return S_OK;
    }
    E_NOINTERFACE
}

pub static OBJECT: Object = Object::new("XUser", &VTABLE);
pub static GAMERTAG_OBJECT: Object = Object::new("XUser gamertag", &GAMERTAG_VTABLE);

/// `(provider, interface, object)`; served by `query_api_impl` only when
/// `RIPTIDE_XUSER` is set.
pub const INTERFACES: &[(Guid, Guid, &Object)] = &[
    (XUSER_CLASS, XUSER_CLASS, &OBJECT),
    (XUSER_CLASS, GAMERTAG_IID, &GAMERTAG_OBJECT),
];

static GAMERTAG_VTABLE: Methods<4> = Methods([
    query_interface as *const (),
    add_ref as *const (),
    add_ref as *const (),
    user_get_gamertag as *const (),
]);

static VTABLE: Methods<50> = Methods([
    query_interface as *const (),        // 0  QueryInterface
    add_ref as *const (),                // 1  AddRef
    add_ref as *const (),                // 2  Release (static)
    user_duplicate as *const (),         // 3  XUserDuplicateHandle
    user_close as *const (),             // 4  XUserCloseHandle
    user_compare as *const (),           // 5  XUserCompare
    user_max_users as *const (),         // 6  XUserGetMaxUsers
    user_add_async as *const (),         // 7  XUserAddAsync
    user_add_result as *const (),        // 8  XUserAddResult
    user_get_local_id as *const (),      // 9  XUserGetLocalId
    user_find_by_local_id as *const (),  // 10 XUserFindUserByLocalId
    user_get_id as *const (),            // 11 XUserGetId
    user_find_by_id as *const (),        // 12 XUserFindUserById
    user_is_guest as *const (),          // 13 XUserGetIsGuest
    user_state as *const (),             // 14 XUserGetState
    missing::<15> as *const (),          // 15 unknown in the docs
    fail as *const (),                   // 16 XUserGetGamerPictureAsync
    fail as *const (),                   // 17 ...ResultSize
    fail as *const (),                   // 18 ...Result
    user_age_group as *const (),         // 19 XUserGetAgeGroup
    user_check_privilege as *const (),   // 20 XUserCheckPrivilege
    missing::<21> as *const (),          // 21 XUserResolvePrivilegeWithUiAsync
    missing::<22> as *const (),          // 22 ...Result
    fail as *const (),                   // 23 XUserGetTokenAndSignatureAsync
    fail as *const (),                   // 24 ...ResultSize
    fail as *const (),                   // 25 ...Result
    fail as *const (),                   // 26 ...Utf16Async
    fail as *const (),                   // 27 ...Utf16ResultSize
    fail as *const (),                   // 28 ...Utf16Result
    fail as *const (),                   // 29 XUserResolveIssueWithUiAsync
    fail as *const (),                   // 30 ...Result
    fail as *const (),                   // 31 ...Utf16Async
    fail as *const (),                   // 32 ...Utf16Result
    user_register_change as *const (),   // 33 XUserRegisterForChangeEvent
    user_unregister_change as *const (), // 34 XUserUnregisterForChangeEvent
    missing::<35> as *const (),          // 35 XUserGetSignOutDeferral
    missing::<36> as *const (),          // 36 XUserCloseSignOutDeferralHandle
    missing::<37> as *const (),          // 37 XUserAddByIdWithUiAsync (2)
    missing::<38> as *const (),          // 38 ...Result (2)
    fail as *const (),                   // 39 XUserGetMsaTokenSilentlyAsync (3)
    fail as *const (),                   // 40 ...Result (3)
    fail as *const (),                   // 41 ...ResultSize (3)
    user_is_store_user as *const (),     // 42 XUserIsStoreUser (4)
    fail as *const (),                   // 43 PC remote connect (5)
    fail as *const (),                   // 44 PC remote connect (5)
    fail as *const (),                   // 45 PC spop (5)
    fail as *const (),                   // 46 PC spop (5)
    signout_present as *const (),        // 47 XUserIsSignOutPresent (6)
    missing::<48> as *const (),          // 48 XUserSignOutAsync (6)
    missing::<49> as *const (),          // 49 XUserSignOutResult (6)
]);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_offline_user_answers_the_essential_slots() {
        let handle = new_handle();
        assert!(valid(handle));

        let mut id = 0u64;
        assert_eq!(user_get_id(std::ptr::null(), handle, &mut id), S_OK);
        assert_eq!(id, XUID);

        let mut local = 0u64;
        assert_eq!(
            user_get_local_id(std::ptr::null(), handle, &mut local),
            S_OK
        );
        assert_eq!(local, LOCAL_ID);

        let mut state = 9u32;
        assert_eq!(user_state(std::ptr::null(), handle, &mut state), S_OK);
        assert_eq!(state, 0);

        let mut guest = 9u8;
        assert_eq!(user_is_guest(std::ptr::null(), handle, &mut guest), S_OK);
        assert_eq!(guest, 0);

        let mut age = 9u32;
        assert_eq!(user_age_group(std::ptr::null(), handle, &mut age), S_OK);
        assert_eq!(age, 3);

        let mut has = 0u8;
        let mut reason = 9u32;
        assert_eq!(
            user_check_privilege(std::ptr::null(), handle, 0, 0, &mut has, &mut reason),
            S_OK
        );
        assert_eq!((has, reason), (1, 0));

        let mut tag = [0 as c_char; 15];
        let mut used = 0usize;
        assert_eq!(
            user_get_gamertag(
                std::ptr::null(),
                handle,
                0,
                tag.len(),
                tag.as_mut_ptr(),
                &mut used
            ),
            S_OK
        );
        assert!(used >= 2);

        let mut dup: *mut core::ffi::c_void = std::ptr::null_mut();
        assert_eq!(user_duplicate(std::ptr::null(), handle, &mut dup), S_OK);
        assert!(valid(dup));
        assert_eq!(user_compare(std::ptr::null(), handle, dup), 0);
        user_close(std::ptr::null(), dup);
        assert!(!valid(dup));

        user_close(std::ptr::null(), handle);
        assert!(!valid(handle));
        // Closing again is a no-op.
        user_close(std::ptr::null(), handle);
    }

    #[test]
    fn change_registration_succeeds() {
        let mut token = 0u64;
        let callback = 1usize as *const core::ffi::c_void;
        assert_eq!(
            user_register_change(
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                callback,
                &mut token
            ),
            S_OK
        );
        assert_eq!(token, 1);
        assert_eq!(user_unregister_change(std::ptr::null(), token, 0), 1);
    }
}
