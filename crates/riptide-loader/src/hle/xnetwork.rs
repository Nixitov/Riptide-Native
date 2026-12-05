//! The `XNetworking` provider, served offline only when `RIPTIDE_XNETWORKING`
//! is set: there is no network, so the connectivity hint says so (level None,
//! initialized) and every query that would need the network fails with
//! `ERROR_NETWORK_UNREACHABLE`. Slot order follows the reference
//! `runtime/shims/xgameruntime.cpp` (`kNetworkingVtable`, 21 slots; the
//! connectivity hint is slot 15).

use std::ffi::c_void;

use super::xasync::{AsyncBlock, E_INVALIDARG, XAsyncGetStatus, XAsyncRun};
use super::xgameruntime::{Guid, Methods, Object, add_ref, missing};

type HResult = i32;
const S_OK: HResult = 0;
const E_POINTER: HResult = 0x8000_4003_u32 as i32;
const E_NOINTERFACE: HResult = 0x8000_4002_u32 as i32;
/// `HRESULT_FROM_WIN32(ERROR_NETWORK_UNREACHABLE)` (1232).
const E_NETWORK_UNREACHABLE: HResult = 0x8007_04D0_u32 as i32;

const NETWORKING_CLASS: Guid = Guid::new(
    0x37e5_6907,
    0x2f10,
    0x41e8,
    [0xb7, 0x2f, 0x36, 0xed, 0xb1, 0x85, 0x33, 0x1a],
);
const NETWORKING2_IID: Guid = Guid::new(
    0xbf23_46b2,
    0x39af,
    0x4658,
    [0xb5, 0xea, 0x44, 0x71, 0x3c, 0x7e, 0x83, 0xb3],
);
const IID_IUNKNOWN: Guid = Guid::new(
    0x0000_0000,
    0x0000,
    0x0000,
    [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
);

/// `XNetworkingConnectivityHint`: level, cost, IANA interface type, then four
/// bools (16 bytes).
#[repr(C)]
struct ConnectivityHint {
    connectivity_level: u32,
    connectivity_cost: u32,
    iana_interface_type: u32,
    network_initialized: u8,
    approaching_data_limit: u8,
    over_data_limit: u8,
    roaming: u8,
}

extern "system" fn net_query_port(_: *const Object, port: *mut u16) -> HResult {
    crate::hle::census::note("XNET.Port");
    if port.is_null() {
        return E_POINTER;
    }
    // SAFETY: caller passes room for the port.
    unsafe { *port = 0 };
    eprintln!("XNETWORK query-port -> no network");
    E_NETWORK_UNREACHABLE
}

/// The offline work of `XNetworkingQueryPreferredLocalUdpMultiplayerPortAsync`:
/// there is no network, so the call completes with `ERROR_NETWORK_UNREACHABLE`.
extern "system" fn fail_no_network(_: *mut AsyncBlock) -> HResult {
    E_NETWORK_UNREACHABLE
}

extern "system" fn net_query_port_async(_: *const Object, block: *mut AsyncBlock) -> HResult {
    crate::hle::census::note("XNET.PortAsync");
    if block.is_null() {
        return E_POINTER;
    }
    let hr = XAsyncRun(block, Some(fail_no_network));
    eprintln!("XNETWORK port-async hr={hr:#010x}");
    hr
}

extern "system" fn net_query_port_result(
    _: *const Object,
    block: *mut AsyncBlock,
    port: *mut u16,
) -> HResult {
    crate::hle::census::note("XNET.PortResult");
    if block.is_null() || port.is_null() {
        return E_POINTER;
    }
    // SAFETY: caller passes room for the port.
    unsafe { *port = 0 };
    let hr = XAsyncGetStatus(block, false);
    eprintln!("XNETWORK port-result port=0 hr={hr:#010x}");
    hr
}

extern "system" fn net_fail(_: *const Object) -> HResult {
    crate::hle::census::note("XNET.Fail");
    static FIRST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
    if FIRST.swap(false, std::sync::atomic::Ordering::Relaxed) {
        eprintln!("XNETWORK fail -> E_NETWORK_UNREACHABLE");
    }
    E_NETWORK_UNREACHABLE
}

extern "system" fn net_connectivity_hint(_: *const Object, hint: *mut ConnectivityHint) -> HResult {
    if hint.is_null() {
        return E_POINTER;
    }
    crate::hle::census::note("XNET.Hint");
    static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    let level = configured_level();
    if n == 1 || n.is_multiple_of(1000) {
        eprintln!("XNETWORK connectivity-hint n={n} -> level {level}, initialized");
    }
    // SAFETY: caller passes room for the hint.
    unsafe {
        *hint = ConnectivityHint {
            connectivity_level: level,
            connectivity_cost: 0,
            iana_interface_type: 0,
            network_initialized: 1,
            approaching_data_limit: 0,
            over_data_limit: 0,
            roaming: 0,
        }
    };
    S_OK
}

/// `GameInputConnectivityLevel`: None = 1, Local = 2, Internet = 3.
fn level_for(spec: Option<&str>) -> u32 {
    match spec.map(str::to_ascii_lowercase).as_deref() {
        Some("internet") => 3,
        Some("local") => 2,
        _ => 1,
    }
}

/// `RIPTIDE_XNETWORK_LEVEL=internet|local`; absent keeps the default None.
fn configured_level() -> u32 {
    let spec = std::env::var("RIPTIDE_XNETWORK_LEVEL").ok();
    level_for(spec.as_deref())
}

extern "system" fn query_interface(
    this: *const Object,
    iid: *const Guid,
    out: *mut *mut c_void,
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
    if *iid == NETWORKING2_IID || *iid == NETWORKING_CLASS || *iid == IID_IUNKNOWN {
        // SAFETY: checked non-null.
        unsafe { *out = this as *mut c_void };
        return S_OK;
    }
    E_NOINTERFACE
}

pub static OBJECT: Object = Object::new("XNetworking", &VTABLE);

/// Served by `query_api_impl` only when `RIPTIDE_XNETWORKING` is set.
pub const INTERFACES: &[(Guid, Guid, &Object)] = &[(NETWORKING_CLASS, NETWORKING2_IID, &OBJECT)];

static VTABLE: Methods<21> = Methods([
    query_interface as *const (),       // 0  QueryInterface
    add_ref as *const (),               // 1  AddRef
    add_ref as *const (),               // 2  Release
    net_query_port as *const (),        // 3  QueryPreferredLocalUdpMultiplayerPort
    net_query_port_async as *const (),  // 4  ...Async
    net_query_port_result as *const (), // 5  ...AsyncResult
    missing::<6> as *const (),          // 6  RegisterPortChanged
    missing::<7> as *const (),          // 7  UnregisterPortChanged
    net_fail as *const (),              // 8  QuerySecurityInformationForUrlAsync
    net_fail as *const (),              // 9  ...AsyncResultSize
    net_fail as *const (),              // 10 ...AsyncResult
    net_fail as *const (),              // 11 ...Utf16Async
    net_fail as *const (),              // 12 ...Utf16AsyncResultSize
    net_fail as *const (),              // 13 ...Utf16AsyncResult
    net_fail as *const (),              // 14 VerifyServerCertificate
    net_connectivity_hint as *const (), // 15 GetConnectivityHint
    missing::<16> as *const (),         // 16 RegisterConnectivityHintChanged
    missing::<17> as *const (),         // 17 UnregisterConnectivityHintChanged
    missing::<18> as *const (),         // 18 QueryConfigurationSetting
    missing::<19> as *const (),         // 19 SetConfigurationSetting
    missing::<20> as *const (),         // 20 QueryStatistics
]);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_offline_hint_says_no_connectivity_and_is_initialized() {
        let mut hint = ConnectivityHint {
            connectivity_level: 9,
            connectivity_cost: 9,
            iana_interface_type: 9,
            network_initialized: 0,
            approaching_data_limit: 1,
            over_data_limit: 1,
            roaming: 1,
        };
        assert_eq!(net_connectivity_hint(std::ptr::null(), &mut hint), S_OK);
        assert_eq!(hint.connectivity_level, 1);
        assert_eq!(hint.network_initialized, 1);
        assert_eq!(hint.over_data_limit, 0);

        let mut port = 9u16;
        assert_eq!(
            net_query_port(std::ptr::null(), &mut port),
            E_NETWORK_UNREACHABLE
        );
        assert_eq!(port, 0);
    }

    #[test]
    fn the_connectivity_level_maps_the_knob() {
        assert_eq!(level_for(None), 1);
        assert_eq!(level_for(Some("internet")), 3);
        assert_eq!(level_for(Some("local")), 2);
        assert_eq!(level_for(Some("INTERNET")), 3);
        assert_eq!(level_for(Some("bogus")), 1);
    }

    #[test]
    fn the_port_async_fails_offline_and_the_result_is_zero() {
        let mut block: crate::hle::xasync::AsyncBlock = unsafe { std::mem::zeroed() };
        let hr = net_query_port_async(std::ptr::null(), &mut block);
        assert!(
            hr == S_OK || hr == E_NETWORK_UNREACHABLE,
            "port-async hr={hr:#x}"
        );
        assert_eq!(
            crate::hle::xasync::XAsyncGetStatus(&mut block, true),
            E_NETWORK_UNREACHABLE
        );
        let mut port = 9u16;
        let result = net_query_port_result(std::ptr::null(), &mut block, &mut port);
        assert_eq!(port, 0);
        assert_eq!(result, E_NETWORK_UNREACHABLE);
        assert_eq!(
            net_query_port_async(std::ptr::null(), std::ptr::null_mut()),
            E_POINTER
        );
        assert_eq!(
            net_query_port_result(std::ptr::null(), std::ptr::null_mut(), &mut port),
            E_POINTER
        );
    }
}
