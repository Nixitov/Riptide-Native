//! `GameInput.dll`: the console input object.
//!
//! `GameInputCreate` is ordinal 1. The title calls it before the world and treats a
//! failed create as fatal, so the function returns `S_OK` and a real static COM
//! object with the console's 22-slot `IGameInput` layout. `QueryInterface`, `AddRef`,
//! `Release` and the timestamp behave; every input method returns a named failure and
//! is logged, never fabricated. See ADR 0009: this is a boot instrument, not the
//! input layer.
//!
//! Behavioural reference: `victory-hle/src/modules/gameinput.rs:765-777, 1099-1122`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::System::SystemInformation::GetTickCount64;

use super::gameinput_live;
use super::{HleExport, HleModule};

pub const S_OK: i32 = 0;
pub const E_INVALIDARG: i32 = 0x8007_0057_u32 as i32;
/// `HRESULT_FROM_WIN32(ERROR_NOT_FOUND)`.
pub const E_NOTFOUND: i32 = 0x8007_0490_u32 as i32;
pub const E_NOINTERFACE: i32 = 0x8000_4002_u32 as i32;
pub const E_NOTIMPL: i32 = 0x8000_4001_u32 as i32;
/// `GAMEINPUT_E_READING_NOT_FOUND`: no reading after the reference (the
/// reference shim's answer, 0x838A0003).
pub const GAMEINPUT_E_READING_NOT_FOUND: i32 = 0x838A_0003_u32 as i32;
const SLOTS: usize = 22;

/// The object the title sees: its first word is the method table.
#[repr(C)]
pub struct Object {
    vtable: *const usize,
}

// SAFETY: the table is a static array of function addresses; the object has no
// mutable state.
unsafe impl Send for Object {}
// SAFETY: as above.
unsafe impl Sync for Object {}

struct VTable([usize; SLOTS]);

// SAFETY: function addresses only.
unsafe impl Sync for VTable {}

static VTABLE: OnceLock<VTable> = OnceLock::new();
static OBJECT: OnceLock<Object> = OnceLock::new();
static MISSING: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();

fn note_missing(method: &'static str) {
    let first = MISSING
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(method);
    if first {
        let caller = crate::thunks::caller();
        let from = if crate::boot::describe(caller).starts_with("0x") {
            "unknown".to_string()
        } else {
            crate::boot::describe(caller)
        };
        eprintln!("MISSING-GAMEINPUT {method} from {from} -> failure");
        tracing::error!(method, from = %from, "MISSING-GAMEINPUT");
    }
    if super::failure::enabled() {
        super::failure::note(method, E_NOTIMPL, crate::thunks::caller());
    }
}

extern "system" fn query_interface(
    _this: *const Object,
    iid: *const [u8; 16],
    out: *mut *const c_void,
) -> i32 {
    if !out.is_null() {
        // SAFETY: checked non-null; the title passes room for a pointer.
        unsafe { out.write(std::ptr::null()) };
    }
    if !iid.is_null() {
        // SAFETY: checked non-null; a COM IID is 16 bytes.
        let iid = unsafe { *iid };
        note_missing("QueryInterface");
        let text: String = iid.iter().map(|byte| format!("{byte:02x}")).collect();
        tracing::warn!(iid = %text, "GameInput QueryInterface");
    }
    E_NOINTERFACE
}

extern "system" fn add_ref(_this: *const Object) -> u32 {
    1
}

extern "system" fn release(_this: *const Object) -> u32 {
    0
}

extern "system" fn timestamp(_this: *const Object) -> u64 {
    // SAFETY: plain monotonic tick counter; microseconds is the console's unit.
    (unsafe { GetTickCount64() }) * 1000
}

macro_rules! missing_method {
    ($name:ident, $label:literal, $failure:expr) => {
        extern "system" fn $name(
            _this: *const Object,
            _a: usize,
            _b: usize,
            _c: usize,
            _d: usize,
            _e: usize,
            _f: usize,
        ) -> u64 {
            note_missing($label);
            $failure
        }
    };
}

const MISSING_HRESULT: u64 = E_NOTIMPL as u32 as u64;

missing_method!(temporal_reading, "GetTemporalReading", MISSING_HRESULT);
missing_method!(register_reading, "RegisterReadingCallback", MISSING_HRESULT);
missing_method!(
    register_guide,
    "RegisterSystemButtonCallback",
    MISSING_HRESULT
);
missing_method!(
    register_keyboard,
    "RegisterKeyboardLayoutCallback",
    MISSING_HRESULT
);
missing_method!(stop_callback, "StopCallback", 0);
missing_method!(unregister_callback, "UnregisterCallback", 0);
missing_method!(create_dispatcher, "CreateDispatcher", MISSING_HRESULT);
missing_method!(create_aggregate, "CreateAggregate", MISSING_HRESULT);
missing_method!(find_by_object, "FindDeviceFromObject", 0);
missing_method!(find_by_handle, "FindDeviceFromPlatformHandle", 0);
missing_method!(find_by_string, "FindDeviceFromPlatformString", 0);
missing_method!(enable_oem, "EnableOemDevice", MISSING_HRESULT);
missing_method!(set_focus_policy, "SetFocusPolicy", 0);

// ---- Virtual pad (`RIPTIDE_VINPUT`): a connected gamepad with a scripted press ----
//
// The title's player-select prompt is input-gated (the reference saw it need
// many slow presses), and its only input path is GameInput: `GameInputCreate`,
// `RegisterDeviceCallback`, then `GetCurrentReading`/`GetNextReading` and the
// reading's `GetGamepadState`. Off by default; nothing is injected otherwise.

const GAMEINPUT_KIND_GAMEPAD: u32 = 0x0004_0000;
pub(crate) const GAMEPAD_MENU: u32 = 0x0000_0001; // Start
pub(crate) const GAMEPAD_VIEW: u32 = 0x0000_0002;
pub(crate) const GAMEPAD_A: u32 = 0x0000_0004;
pub(crate) const GAMEPAD_B: u32 = 0x0000_0008;
pub(crate) const GAMEPAD_X: u32 = 0x0000_0010;
pub(crate) const GAMEPAD_Y: u32 = 0x0000_0020;
// GameInputGamepadButtons (GameInput.h); 0x400/0x800 are the shoulders and
// 0x1000/0x2000 the thumbstick clicks.
pub(crate) const GAMEPAD_DPAD_UP: u32 = 0x0000_0040;
pub(crate) const GAMEPAD_DPAD_DOWN: u32 = 0x0000_0080;
pub(crate) const GAMEPAD_DPAD_LEFT: u32 = 0x0000_0100;
pub(crate) const GAMEPAD_DPAD_RIGHT: u32 = 0x0000_0200;
pub(crate) const GAMEPAD_LEFT_SHOULDER: u32 = 0x0000_0400;
pub(crate) const GAMEPAD_RIGHT_SHOULDER: u32 = 0x0000_0800;
pub(crate) const GAMEPAD_LEFT_THUMBSTICK: u32 = 0x0000_1000;
pub(crate) const GAMEPAD_RIGHT_THUMBSTICK: u32 = 0x0000_2000;
const DEVICE_CONNECTED: u32 = 0x0000_0001;

fn vinput() -> bool {
    std::env::var_os("RIPTIDE_VINPUT").is_some() || gameinput_live::enabled()
}

/// `RIPTIDE_VINPUT_DEVICE=gamepad` advertises only the gamepad kind, so the
/// keyboard registration no longer matches and every reading is gamepad-typed.
/// Absent or any other value keeps the original combined device.
const VINPUT_DEVICE_ENV: &str = "RIPTIDE_VINPUT_DEVICE";

fn device_kind_for(setting: Option<&str>) -> u32 {
    if setting.is_some_and(|value| value.eq_ignore_ascii_case("gamepad")) {
        GAMEINPUT_KIND_GAMEPAD
    } else {
        GAMEINPUT_KIND_GAMEPAD | KEYBOARD_KIND
    }
}

fn device_kind() -> u32 {
    let setting = std::env::var(VINPUT_DEVICE_ENV).ok();
    device_kind_for(setting.as_deref())
}

/// `RIPTIDE_VINPUT_DEVICE=gamepad-read`: keep both registrations so the title's
/// keyboard callback starts polling, but type the reading as a gamepad so it
/// can reach `GetGamepadState`.
fn gamepad_read_for(setting: Option<&str>) -> bool {
    setting.is_some_and(|value| value.eq_ignore_ascii_case("gamepad-read"))
}

fn gamepad_read_mode() -> bool {
    let setting = std::env::var(VINPUT_DEVICE_ENV).ok();
    gamepad_read_for(setting.as_deref())
}

/// `RIPTIDE_VINPUT_UINAV=gamepad`: serve a gamepad UI-navigation state.
fn uinav_state_for(setting: Option<&str>) -> u32 {
    if setting.is_some_and(|value| value.eq_ignore_ascii_case("gamepad")) {
        1
    } else {
        0
    }
}

fn uinav_state() -> u32 {
    let setting = std::env::var("RIPTIDE_VINPUT_UINAV").ok();
    uinav_state_for(setting.as_deref())
}
fn timestamp_now() -> u64 {
    // SAFETY: plain monotonic tick counter; microseconds is the console's unit.
    (unsafe { GetTickCount64() }) * 1000
}
fn elapsed_ms() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis() as u64
}
/// From 2 s on, an 8 s cycle: `Y` for 2 s (the account picker's accept button,
/// per its on-screen `(Y)` label), then `A` for 2 s (the player row's `(A)`),
/// then nothing - so a poller that only starts minutes in still sees fresh
/// down edges on both buttons.
fn scripted_buttons(elapsed: u64) -> u32 {
    if std::env::var_os("RIPTIDE_VINPUT_SWEEP").is_some() {
        return sweep_buttons(elapsed);
    }
    let walk_from = std::env::var("RIPTIDE_VINPUT_WALK_FROM")
        .ok()
        .and_then(|value| value.parse::<u64>().ok());
    if walk_from.is_some_and(|from| crate::hle::d3d12_xs::frame_count() >= from) {
        // A one-shot sequence counts from the first poll at the walk frame.
        static SEQUENCE: OnceLock<Option<(Vec<u32>, u64)>> = OnceLock::new();
        let sequence = SEQUENCE.get_or_init(|| {
            std::env::var("RIPTIDE_VINPUT_WALK_SEQ")
                .ok()
                .and_then(|text| parse_walk_sequence(&text))
                .map(|steps| (steps, elapsed))
        });
        if let Some((steps, start)) = sequence {
            return walk_sequence_buttons(steps, elapsed.saturating_sub(*start));
        }
        return menu_walk_buttons(elapsed);
    }
    scripted_buttons_with(elapsed, std::env::var_os("RIPTIDE_VINPUT_MENU").is_some())
}

/// The scripted schedule only contributes while live input has not taken over;
/// with live input on, a walk script can still ask for both (then they OR).
fn effective_buttons(at_ms: u64) -> u32 {
    if gameinput_live::scripted_allowed() {
        scripted_buttons(at_ms)
    } else {
        0
    }
}

/// `RIPTIDE_VINPUT_SWEEP=1`: press every pad button in turn, 2 s down and 2 s
/// up each, so a screen dismissed by anything other than Y/A still sees it.
fn sweep_buttons(elapsed: u64) -> u32 {
    const SWEEP: [u32; 10] = [
        GAMEPAD_MENU,
        GAMEPAD_VIEW,
        GAMEPAD_A,
        GAMEPAD_B,
        GAMEPAD_X,
        GAMEPAD_Y,
        GAMEPAD_DPAD_UP,
        GAMEPAD_DPAD_DOWN,
        GAMEPAD_DPAD_LEFT,
        GAMEPAD_DPAD_RIGHT,
    ];
    if elapsed < 2000 {
        return 0;
    }
    let step = (elapsed - 2000) % (SWEEP.len() as u64 * 4000);
    if step % 4000 < 2000 {
        SWEEP[(step / 4000) as usize]
    } else {
        0
    }
}

/// `RIPTIDE_VINPUT_WALK_FROM=<frame>`: from that presented frame on, a 3 s
/// cycle of D-pad down, down, then A (0.5 s each, released between), to walk
/// list menus such as LEGAL NOTICES down to their last row ("Next").
fn menu_walk_buttons(elapsed: u64) -> u32 {
    match elapsed % 3000 {
        0..500 | 1000..1500 => GAMEPAD_DPAD_DOWN,
        2000..2500 => GAMEPAD_A,
        _ => 0,
    }
}

/// `RIPTIDE_VINPUT_WALK_SEQ=D,A,W,...`: a one-shot press list run from
/// `RIPTIDE_VINPUT_WALK_FROM` instead of the repeating walk. Tokens: U D L R
/// (D-pad), A B X Y, M (Menu), V (View), W (wait one step). `None` for an
/// unknown token.
fn parse_walk_sequence(text: &str) -> Option<Vec<u32>> {
    text.split(',')
        .map(|token| {
            Some(match token.trim().to_ascii_uppercase().as_str() {
                "U" => GAMEPAD_DPAD_UP,
                "D" => GAMEPAD_DPAD_DOWN,
                "L" => GAMEPAD_DPAD_LEFT,
                "R" => GAMEPAD_DPAD_RIGHT,
                "A" => GAMEPAD_A,
                "B" => GAMEPAD_B,
                "X" => GAMEPAD_X,
                "Y" => GAMEPAD_Y,
                "M" => GAMEPAD_MENU,
                "V" => GAMEPAD_VIEW,
                "W" => 0,
                _ => return None,
            })
        })
        .collect()
}

/// One step per second: the step's buttons for 500 ms, then released. Nothing
/// is held after the last step.
fn walk_sequence_buttons(steps: &[u32], elapsed: u64) -> u32 {
    match steps.get((elapsed / 1000) as usize) {
        Some(&buttons) if elapsed % 1000 < 500 => buttons,
        _ => 0,
    }
}

/// The same cycle with the Start press made explicit, so the schedule can be
/// tested without changing the process environment. `menu` adds `MENU` in the
/// gap between `Y` and `A` (4-6 s), which is how a console skips the intro.
fn scripted_buttons_with(elapsed: u64, menu: bool) -> u32 {
    if elapsed < 2000 {
        return 0;
    }
    // The cycle starts at the first press, not at zero: at 2 s the phase is 0.
    let phase = (elapsed - 2000) % 8000;
    if phase < 2000 {
        GAMEPAD_Y
    } else if (2000..4000).contains(&phase) {
        if menu { GAMEPAD_MENU } else { 0 }
    } else if (4000..6000).contains(&phase) {
        GAMEPAD_A
    } else {
        0
    }
}

const KEYBOARD_KIND: u32 = 0x0000_0010;

/// USB HID keyboard usages (GameInput key states use HID usages, not PS/2
/// set-1). Enter/Space are the scripted confirm keys; W/A are kept for the
/// keyboard pad's movement later.
#[allow(dead_code)] // kept available for the keyboard pad's movement
const HID_KEY_A: u32 = 0x04;
#[allow(dead_code)] // kept available for the keyboard pad's movement
const HID_KEY_W: u32 = 0x1A;
const HID_KEY_S: u32 = 0x16;
const HID_KEY_D: u32 = 0x07;
const HID_KEY_ENTER: u32 = 0x28;
const HID_KEY_SPACE: u32 = 0x2C;
const HID_KEY_ESCAPE: u32 = 0x29;
const HID_KEY_TAB: u32 = 0x2B;
const HID_KEY_F1: u32 = 0x3A;
const HID_KEY_UP: u32 = 0x52;
const HID_KEY_DOWN: u32 = 0x51;
const HID_KEY_LEFT: u32 = 0x50;
const HID_KEY_RIGHT: u32 = 0x4F;

/// Windows virtual-key codes for the same keys.
const VK_RETURN: u8 = 0x0D;
const VK_SPACE: u8 = 0x20;
const VK_ESCAPE: u8 = 0x1B;
const VK_TAB: u8 = 0x09;
const VK_F1: u8 = 0x70;
const VK_LEFT: u8 = 0x25;
const VK_UP: u8 = 0x26;
const VK_RIGHT: u8 = 0x27;
const VK_DOWN: u8 = 0x28;
const VK_W: u8 = b'W';
const VK_A: u8 = b'A';
const VK_S: u8 = b'S';
const VK_D: u8 = b'D';

const KEY_FIRST_MS: u64 = 2000;
/// The title's active input poll loop starts about 20 s in and its tint/menu
/// loop starts about 94 s in (frame 493 in Run 561), so the sweep starts at
/// 130 s; the 13 keys still finish at 182 s, well inside the 300 s wall.
const SWEEP_FIRST_MS: u64 = 130_000;
/// Down at 2 s, up at 4 s, down at 6 s, ... A new reading on every edge so a
/// slow poller can observe both a down and an up transition.
const KEY_HALF_PERIOD_MS: u64 = 2000;

fn scripted_event(index: usize) -> (u64, u32) {
    (
        KEY_FIRST_MS.saturating_add((index as u64).saturating_mul(KEY_HALF_PERIOD_MS)),
        if index.is_multiple_of(2) { 2 } else { 0 },
    )
}

/// `RIPTIDE_VINPUT_KEYS=sweep` selects the keyboard sweep; any other value
/// keeps the default Enter+Space sequence.
fn sweep_enabled_for(setting: Option<&str>) -> bool {
    setting.is_some_and(|value| value.eq_ignore_ascii_case("sweep"))
}

fn sweep_enabled() -> bool {
    let setting = std::env::var("RIPTIDE_VINPUT_KEYS").ok();
    sweep_enabled_for(setting.as_deref())
}

/// Sweep event `index`: even indices are a key down, odd indices the matching
/// up, one key every `KEY_HALF_PERIOD_MS` starting at `KEY_FIRST_MS`. The
/// sequence ends after the last up.
fn sweep_event(index: usize) -> Option<(u64, Option<KeyState>)> {
    let key = *SWEEP_PRESSES.get(index / 2)?;
    let at = SWEEP_FIRST_MS.saturating_add((index as u64).saturating_mul(KEY_HALF_PERIOD_MS));
    Some((at, index.is_multiple_of(2).then_some(key)))
}

/// `GameInputKeyState` (v0 and v1, 12 bytes): `scanCode`, `codePoint`, a
/// one-byte `virtualKey`, a one-byte `isDeadKey`, then two bytes of tail
/// padding. The reader sizes the array with this struct, so the stride is 12,
/// not 8: with an 8-byte stride `virtualKey` read the next key's `scanCode`
/// and the second key was corrupt.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct KeyState {
    scan_code: u32,
    code_point: u32,
    virtual_key: u8,
    is_dead_key: u8,
}

impl KeyState {
    const ZERO: KeyState = KeyState {
        scan_code: 0,
        code_point: 0,
        virtual_key: 0,
        is_dead_key: 0,
    };
}

const SCRIPTED_PRESS: [KeyState; 2] = [
    KeyState {
        scan_code: HID_KEY_ENTER,
        code_point: 0x0D,
        virtual_key: VK_RETURN,
        is_dead_key: 0,
    },
    KeyState {
        scan_code: HID_KEY_SPACE,
        code_point: 0x20,
        virtual_key: VK_SPACE,
        is_dead_key: 0,
    },
];

/// `RIPTIDE_VINPUT_KEYS=sweep`: one key at a time, down then up, so a menu
/// binding that is not Enter/Space still gets a clean edge. The default
/// `SCRIPTED_PRESS` is untouched.
const SWEEP_PRESSES: [KeyState; 13] = [
    KeyState {
        scan_code: HID_KEY_ESCAPE,
        code_point: 0x1B,
        virtual_key: VK_ESCAPE,
        is_dead_key: 0,
    },
    KeyState {
        scan_code: HID_KEY_ENTER,
        code_point: 0x0D,
        virtual_key: VK_RETURN,
        is_dead_key: 0,
    },
    KeyState {
        scan_code: HID_KEY_SPACE,
        code_point: 0x20,
        virtual_key: VK_SPACE,
        is_dead_key: 0,
    },
    KeyState {
        scan_code: HID_KEY_TAB,
        code_point: 0x09,
        virtual_key: VK_TAB,
        is_dead_key: 0,
    },
    KeyState {
        scan_code: HID_KEY_F1,
        code_point: 0,
        virtual_key: VK_F1,
        is_dead_key: 0,
    },
    KeyState {
        scan_code: HID_KEY_UP,
        code_point: 0,
        virtual_key: VK_UP,
        is_dead_key: 0,
    },
    KeyState {
        scan_code: HID_KEY_DOWN,
        code_point: 0,
        virtual_key: VK_DOWN,
        is_dead_key: 0,
    },
    KeyState {
        scan_code: HID_KEY_LEFT,
        code_point: 0,
        virtual_key: VK_LEFT,
        is_dead_key: 0,
    },
    KeyState {
        scan_code: HID_KEY_RIGHT,
        code_point: 0,
        virtual_key: VK_RIGHT,
        is_dead_key: 0,
    },
    KeyState {
        scan_code: HID_KEY_W,
        code_point: b'W' as u32,
        virtual_key: VK_W,
        is_dead_key: 0,
    },
    KeyState {
        scan_code: HID_KEY_A,
        code_point: b'A' as u32,
        virtual_key: VK_A,
        is_dead_key: 0,
    },
    KeyState {
        scan_code: HID_KEY_S,
        code_point: b'S' as u32,
        virtual_key: VK_S,
        is_dead_key: 0,
    },
    KeyState {
        scan_code: HID_KEY_D,
        code_point: b'D' as u32,
        virtual_key: VK_D,
        is_dead_key: 0,
    },
];

const SWEEP_NAMES: [&str; 13] = [
    "Escape", "Enter", "Space", "Tab", "F1", "Up", "Down", "Left", "Right", "W", "A", "S", "D",
];

#[repr(C)]
struct GamepadState {
    buttons: u32,
    left_trigger: f32,
    right_trigger: f32,
    left_x: f32,
    left_y: f32,
    right_x: f32,
    right_y: f32,
}

#[repr(C)]
struct BatteryState {
    charge_rate: f32,
    max_charge_rate: f32,
    remaining: f32,
    full: f32,
    status: u32,
}

type DeviceCallback = extern "system" fn(u64, *mut c_void, *mut c_void, u64, u32, u32);

// GUID_IGameInputReading in memory order: 2156947A-E1FA-4DE0-A30B-D812931DBD8D.
const IID_READING: [u8; 16] = [
    0x7A, 0x94, 0x56, 0x21, 0xFA, 0xE1, 0xE0, 0x4D, 0xA3, 0x0B, 0xD8, 0x12, 0x93, 0x1D, 0xBD, 0x8D,
];

static DEVICE_VTABLE: OnceLock<[usize; 22]> = OnceLock::new();
static DEVICE_OBJECT: OnceLock<Object> = OnceLock::new();
static READING_VTABLE: OnceLock<[usize; 25]> = OnceLock::new();

/// A full 320-byte `GameInputDeviceInfo` with valid sub-pointers: `gamepadInfo`
/// at 256, `uiNavigationInfo` at 272 and `displayName` at 296 (`GameInputString`:
/// sizeInBytes, codePointCount, data). Leaving these NULL made the title deref
/// them in its device callback.
struct VInputInfo {
    info: Box<[u8; 320]>,
    // Held only so the pointers written into `info` stay valid.
    _gamepad: Box<[u8; 56]>,
    _ui: Box<[u8; 84]>,
    _name: Box<[u8; 16]>,
}

fn build_info(supported_input: u32) -> VInputInfo {
    const NAME: &[u8] = b"Scripted pad\0";
    let mut info = Box::new([0u8; 320]);
    let gamepad = Box::new([0u8; 56]);
    let ui = Box::new([0u8; 84]);
    let mut name = Box::new([0u8; 16]);
    name[0..4].copy_from_slice(&(NAME.len() as u32).to_le_bytes());
    name[4..8].copy_from_slice(&((NAME.len() - 1) as u32).to_le_bytes());
    name[8..16].copy_from_slice(&(NAME.as_ptr() as usize as u64).to_le_bytes());
    info[0..4].copy_from_slice(&320u32.to_le_bytes()); // infoSize
    // The title drops a gamepad whose AppLocalDeviceId is all zero: its arrival
    // callback compares the 32 bytes at DeviceInfo+0x20 against zero and skips
    // the insert. Without an id the pad is never polled, `GetGamepadState` is
    // never called, and no button action is ever published - so no press can
    // reach the front end. Give the scripted pad a stable non-zero id.
    let mut device_id = [0u8; 32];
    device_id[..7].copy_from_slice(b"riptide");
    info[32..64].copy_from_slice(&device_id); // AppLocalDeviceId
    info[104..108].copy_from_slice(&supported_input.to_le_bytes()); // supportedInput
    info[256..264].copy_from_slice(&(gamepad.as_ptr() as usize as u64).to_le_bytes());
    info[272..280].copy_from_slice(&(ui.as_ptr() as usize as u64).to_le_bytes());
    info[296..304].copy_from_slice(&(name.as_ptr() as usize as u64).to_le_bytes());
    VInputInfo {
        info,
        _gamepad: gamepad,
        _ui: ui,
        _name: name,
    }
}

fn vinput_info() -> &'static VInputInfo {
    static INFO: OnceLock<VInputInfo> = OnceLock::new();
    INFO.get_or_init(|| build_info(device_kind()))
}

fn device_object() -> *const Object {
    DEVICE_OBJECT.get_or_init(|| Object {
        vtable: DEVICE_VTABLE
            .get_or_init(|| {
                [
                    reading_query_interface as *const () as usize,      // 0
                    add_ref as *const () as usize,                      // 1
                    release as *const () as usize,                      // 2
                    device_get_info as *const () as usize,              // 3 GetDeviceInfo
                    device_get_status as *const () as usize,            // 4 GetDeviceStatus
                    device_battery as *const () as usize,               // 5 GetBatteryState
                    device_create_force_feedback as *const () as usize, // 6 CreateForceFeedbackEffect
                    device_motor_powered as *const () as usize, // 7 IsForceFeedbackMotorPoweredOn
                    device_set_motor_gain as *const () as usize, // 8 SetForceFeedbackMotorGain
                    device_set_haptic as *const () as usize,    // 9 SetHapticMotorState
                    device_set_rumble as *const () as usize,    // 10 SetRumbleState
                    device_set_sync_state as *const () as usize, // 11 SetInputSynchronizationState
                    device_send_sync_hint as *const () as usize, // 12 SendInputSynchronizationHint
                    device_power_off as *const () as usize,     // 13 PowerOff
                    device_create_raw_report as *const () as usize, // 14 CreateRawDeviceReport
                    device_get_raw_feature as *const () as usize, // 15 GetRawDeviceFeature
                    device_set_raw_feature as *const () as usize, // 16 SetRawDeviceFeature
                    device_send_raw_output as *const () as usize, // 17 SendRawDeviceOutput
                    device_send_raw_output_response as *const () as usize, // 18 SendRawDeviceOutputWithResponse
                    device_raw_io_control as *const () as usize, // 19 ExecuteRawDeviceIoControl
                    device_acquire_exclusive as *const () as usize, // 20 AcquireExclusiveRawDeviceAccess
                    device_release_exclusive as *const () as usize, // 21 ReleaseExclusiveRawDeviceAccess
                ]
            })
            .as_ptr(),
    })
}

/// `FindDeviceFromId`: the title may ask for a persisted 32-byte device id
/// (content or user data) rather than the id we minted. With a virtual pad
/// there is exactly one device, so any non-zero id resolves to it; answering
/// NOT_FOUND leaves that user with no pad at all.
fn find_by_id_pad(id: &[u8; 32], has_pad: bool) -> Option<*const Object> {
    if !has_pad || id.iter().all(|byte| *byte == 0) {
        return None;
    }
    Some(device_object())
}

extern "system" fn find_by_id(
    this: *const Object,
    value: *const u8,
    out: *mut *const Object,
    _c: usize,
    _d: usize,
    _e: usize,
    _f: usize,
) -> u64 {
    if this.is_null() || out.is_null() || value.is_null() {
        return E_INVALIDARG as u32 as u64;
    }
    // SAFETY: the caller passes the documented 32-byte APP_LOCAL_DEVICE_ID.
    let id = unsafe { std::ptr::read_unaligned(value as *const [u8; 32]) };
    match find_by_id_pad(&id, vinput()) {
        Some(device) => {
            note_device_method("FindDeviceFromId");
            // The scripted pad is a live object.
            add_ref(device);
            // SAFETY: checked non-null out pointer.
            unsafe { *out = device };
            S_OK as u32 as u64
        }
        None => {
            note_missing("FindDeviceFromId(miss)");
            // SAFETY: checked non-null out pointer.
            unsafe { *out = std::ptr::null() };
            E_NOTFOUND as u32 as u64
        }
    }
}

fn reading_vtable() -> &'static [usize; 25] {
    READING_VTABLE.get_or_init(|| {
        [
            reading_query_interface as *const () as usize, // 0
            add_ref as *const () as usize,                 // 1
            release as *const () as usize,                 // 2
            reading_input_kind as *const () as usize,      // 3
            reading_sequence as *const () as usize,        // 4
            reading_timestamp as *const () as usize,       // 5
            reading_device as *const () as usize,          // 6
            reading_raw_report as *const () as usize,      // 7
            reading_count0 as *const () as usize,          // 8 axis count
            reading_count0 as *const () as usize,          // 9 axis state
            reading_count0 as *const () as usize,          // 10 button count
            reading_count0 as *const () as usize,          // 11 button state
            reading_count0 as *const () as usize,          // 12 switch count
            reading_count0 as *const () as usize,          // 13 switch state
            reading_key_count as *const () as usize,       // 14 key count
            reading_key_state as *const () as usize,       // 15 key state
            reading_false as *const () as usize,           // 16 mouse
            reading_count0 as *const () as usize,          // 17 touch count
            reading_count0 as *const () as usize,          // 18 touch state
            reading_false as *const () as usize,           // 19 motion
            reading_false as *const () as usize,           // 20 arcade
            reading_false as *const () as usize,           // 21 flight
            reading_gamepad as *const () as usize,         // 22 gamepad state
            reading_false as *const () as usize,           // 23 racing
            reading_ui_nav as *const () as usize,          // 24 ui nav
        ]
    })
}

/// One immutable reading in the stream: a COM object whose first word is the
/// reading vtable, plus the snapshot the title reads back. `seq` advances on
/// every new reading, exactly as the reference does.
#[repr(C)]
struct ReadingObject {
    vtable: *const usize,
    seq: u64,
    timestamp_us: u64,
    kind: u32,
    key_count: u32,
    keys: [KeyState; 2],
    buttons: u32,
    /// `GameInputGamepadState`'s six floats, in their ABI order: left/right
    /// trigger, then the two sticks' X/Y. Zero when live input is off.
    axes: [f32; 6],
}
// SAFETY: boxed readings live for the process (never freed), the vtable is a
// static table, and every field is plain data.
unsafe impl Send for ReadingObject {}
unsafe impl Sync for ReadingObject {}

/// Bounded history, one per device (the reference keeps 64).
const HISTORY_CAP: usize = 64;

/// `RIPTIDE_VINPUT_NOKEYS` keeps the device, the readings and the stream but
/// never presses the scripted keys: it measures whether the press has any
/// observable effect at all.
fn keys_enabled() -> bool {
    std::env::var_os("RIPTIDE_VINPUT_NOKEYS").is_none()
}

#[derive(Default)]
struct Stream {
    history: VecDeque<Box<ReadingObject>>,
    next_seq: u64,
    next_event: usize,
    started: bool,
}

impl Stream {
    fn new() -> Self {
        Self::default()
    }

    /// Append the initial reading and every pulse transition the clock has
    /// passed: down at 2 s, up at 4 s, down at 6 s, ... Each edge is a new
    /// reading, so `GetNextReading` always has a newer entry after a pulse even
    /// when the title polls slowly.
    fn pump(&mut self, now_ms: u64) {
        let keys = keys_enabled();
        if sweep_enabled() {
            self.pump_sweep(now_ms, keys);
        } else {
            self.pump_keyboard(now_ms, keys);
        }
        self.pump_live(now_ms);
    }

    /// Live input has no timeline: a reading is appended whenever the merged
    /// pad snapshot differs from the newest one, so an idle pad adds nothing
    /// and every press or stick move reaches the title on its next poll.
    fn pump_live(&mut self, now_ms: u64) {
        if !gameinput_live::enabled() {
            return;
        }
        let pad = gameinput_live::sample();
        let buttons = effective_buttons(now_ms) | pad.buttons;
        let axes = pad.axes();
        let unchanged = self
            .history
            .back()
            .is_some_and(|reading| reading.buttons == buttons && reading.axes == axes);
        if !unchanged {
            self.push_pad(now_ms, buttons, axes);
        }
    }

    fn pump_keyboard(&mut self, now_ms: u64, keys: bool) {
        if !self.started {
            self.started = true;
            self.push(0, 0);
        }
        if !keys {
            return;
        }
        while scripted_event(self.next_event).0 <= now_ms {
            let (at_ms, key_count) = scripted_event(self.next_event);
            self.push(at_ms, key_count);
            self.next_event += 1;
        }
    }

    /// The sweep: one key down for `KEY_HALF_PERIOD_MS`, then the matching up,
    /// then the next key. The finite sequence ends after the last up.
    fn pump_sweep(&mut self, now_ms: u64, keys: bool) {
        if !self.started {
            self.started = true;
            self.push(0, 0);
        }
        if !keys {
            return;
        }
        while let Some((at_ms, key)) = sweep_event(self.next_event) {
            if at_ms > now_ms {
                break;
            }
            let index = self.next_event / 2;
            match key {
                Some(key) => eprintln!(
                    "VINPUT sweep key={} scan={:#x} vk={:#x} down at_ms={at_ms}",
                    SWEEP_NAMES[index], key.scan_code, key.virtual_key
                ),
                None => eprintln!("VINPUT sweep key={} up at_ms={at_ms}", SWEEP_NAMES[index]),
            }
            self.push_sweep(at_ms, key);
            self.next_event += 1;
        }
    }

    #[cfg(test)]
    fn pump_with(&mut self, now_ms: u64, events: &[(u64, u32)]) {
        if !self.started {
            self.started = true;
            self.push(0, 0);
        }
        while self.next_event < events.len() && events[self.next_event].0 <= now_ms {
            let (at_ms, key_count) = events[self.next_event];
            self.push(at_ms, key_count);
            self.next_event += 1;
        }
    }

    fn push(&mut self, at_ms: u64, key_count: u32) {
        self.push_kind(at_ms, key_count, device_kind());
    }

    fn push_kind(&mut self, at_ms: u64, key_count: u32, kind: u32) {
        let keys = if key_count >= SCRIPTED_PRESS.len() as u32 {
            SCRIPTED_PRESS
        } else {
            [KeyState::ZERO; 2]
        };
        self.push_record(at_ms, kind, key_count, keys);
    }

    fn push_sweep(&mut self, at_ms: u64, key: Option<KeyState>) {
        let mut keys = [KeyState::ZERO; 2];
        let key_count = match key {
            Some(key) => {
                keys[0] = key;
                1
            }
            None => 0,
        };
        self.push_record(at_ms, device_kind(), key_count, keys);
    }

    fn push_record(&mut self, at_ms: u64, kind: u32, key_count: u32, keys: [KeyState; 2]) {
        self.next_seq += 1;
        // A gamepad-only device carries buttons and no keyboard keys; the
        // combined default keeps the keyboard payload, unless gamepad-read
        // deliberately types it as a gamepad.
        let gamepad_read = gamepad_read_mode();
        let (kind, key_count, keys) = if kind & KEYBOARD_KIND == 0 || gamepad_read {
            (GAMEINPUT_KIND_GAMEPAD, 0, [KeyState::ZERO; 2])
        } else {
            (KEYBOARD_KIND, key_count, keys)
        };
        let pad = gameinput_live::sample();
        let object = Box::new(ReadingObject {
            vtable: reading_vtable().as_ptr(),
            seq: self.next_seq,
            timestamp_us: at_ms * 1000,
            kind,
            key_count,
            keys,
            buttons: effective_buttons(at_ms) | pad.buttons,
            axes: pad.axes(),
        });
        self.record(object);
    }

    /// A live snapshot is always a gamepad reading: its payload is buttons and
    /// axes, never keyboard keys.
    fn push_pad(&mut self, at_ms: u64, buttons: u32, axes: [f32; 6]) {
        self.next_seq += 1;
        let object = Box::new(ReadingObject {
            vtable: reading_vtable().as_ptr(),
            seq: self.next_seq,
            timestamp_us: at_ms * 1000,
            kind: GAMEINPUT_KIND_GAMEPAD,
            key_count: 0,
            keys: [KeyState::ZERO; 2],
            buttons,
            axes,
        });
        self.record(object);
    }

    fn record(&mut self, object: Box<ReadingObject>) {
        self.history.push_back(object);
        while self.history.len() > HISTORY_CAP {
            if let Some(old) = self.history.pop_front() {
                // The title may still hold this pointer; the ring is
                // process-lifetime, so leak the slot rather than free it.
                std::mem::forget(old);
            }
        }
    }

    fn current_ptr(&self) -> Option<*const ReadingObject> {
        self.history.back().map(|r| &**r as *const ReadingObject)
    }

    fn current_seq(&self) -> u64 {
        self.history.back().map_or(0, |r| r.seq)
    }

    #[cfg(test)]
    fn current_key_count(&self) -> u32 {
        self.history.back().map_or(0, |r| r.key_count)
    }

    fn position(&self, reference: *const ReadingObject) -> Option<usize> {
        self.history
            .iter()
            .position(|r| std::ptr::eq(&**r as *const ReadingObject, reference))
    }

    fn next_ptr(&self, reference: *const ReadingObject) -> Option<*const ReadingObject> {
        let index = self.position(reference)?;
        self.history
            .get(index + 1)
            .map(|r| &**r as *const ReadingObject)
    }

    fn previous_ptr(&self, reference: *const ReadingObject) -> Option<*const ReadingObject> {
        let index = self.position(reference)?;
        index
            .checked_sub(1)
            .and_then(|i| self.history.get(i))
            .map(|r| &**r as *const ReadingObject)
    }
}

fn stream() -> &'static Mutex<Stream> {
    static STREAM: OnceLock<Mutex<Stream>> = OnceLock::new();
    STREAM.get_or_init(|| Mutex::new(Stream::new()))
}

extern "system" fn reading_query_interface(
    this: *const Object,
    iid: *const [u8; 16],
    out: *mut *const c_void,
) -> i32 {
    if out.is_null() {
        return E_INVALIDARG;
    }
    let bytes = if iid.is_null() {
        [0u8; 16]
    } else {
        unsafe { *iid }
    };
    // SAFETY: caller passes room for a pointer.
    unsafe { *out = std::ptr::null() };
    if bytes == IID_READING || bytes == [0u8; 16] {
        // SAFETY: checked non-null.
        unsafe { *out = this as *const c_void };
        return S_OK;
    }
    E_NOINTERFACE
}
/// SAFETY: every reading pointer the HLE hands out is a live `ReadingObject`
/// (boxed in the stream and never freed).
unsafe fn as_reading(this: *const Object) -> &'static ReadingObject {
    unsafe { &*(this as *const ReadingObject) }
}
extern "system" fn reading_input_kind(this: *const Object) -> u32 {
    unsafe { as_reading(this).kind }
}
extern "system" fn reading_sequence(this: *const Object, _kind: u32) -> u64 {
    unsafe { as_reading(this).seq }
}
extern "system" fn reading_timestamp(this: *const Object) -> u64 {
    unsafe { as_reading(this).timestamp_us }
}
extern "system" fn reading_device(_: *const Object, out: *mut *mut c_void) {
    if !out.is_null() {
        // SAFETY: caller passes room for a pointer.
        unsafe { *out = device_object() as *mut c_void };
    }
}
extern "system" fn reading_raw_report(_: *const Object, _out: *mut *mut c_void) -> u8 {
    0
}
extern "system" fn reading_count0(_: *const Object, _a: u32, _b: *mut c_void) -> u32 {
    0
}
extern "system" fn reading_key_count(this: *const Object) -> u32 {
    // SAFETY: `this` is a live reading.
    let reading = unsafe { as_reading(this) };
    crate::hle::census::note("VINPUT.GetKeyCount");
    crate::hle::census::sample("VINPUT.GetKeyCount", reading.key_count as u64);
    static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    static LAST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX);
    let n = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    let edge =
        LAST.swap(reading.key_count, std::sync::atomic::Ordering::Relaxed) != reading.key_count;
    if n <= 8 || edge || n.is_multiple_of(1000) {
        eprintln!(
            "VINPUT get-key-count n={n} seq={} count={}",
            reading.seq, reading.key_count
        );
    }
    reading.key_count
}
extern "system" fn reading_key_state(this: *const Object, count: u32, out: *mut c_void) -> u32 {
    // SAFETY: `this` is a live reading.
    let reading = unsafe { as_reading(this) };
    static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    static LAST_LEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX);
    let n = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    let edge =
        LAST_LEN.swap(reading.key_count, std::sync::atomic::Ordering::Relaxed) != reading.key_count;
    if n <= 8 || edge || n.is_multiple_of(1000) {
        eprintln!(
            "VINPUT get-key-state n={n} seq={} keys={} count={}",
            reading.seq, reading.key_count, count
        );
        for (index, key) in reading
            .keys
            .iter()
            .take(reading.key_count as usize)
            .enumerate()
        {
            eprintln!(
                "VINPUT key[{index}] scan={:#x} code={:#x} vk={:#x} dead={} size={}",
                key.scan_code,
                key.code_point,
                key.virtual_key,
                key.is_dead_key,
                std::mem::size_of::<KeyState>()
            );
        }
    }
    if out.is_null() || count == 0 {
        return 0;
    }
    let written = (count as usize).min(reading.key_count as usize);
    // SAFETY: the caller passed room for `count` 12-byte GameInputKeyState
    // entries; zero each slot so the tail padding is deterministic.
    unsafe {
        let dst = out.cast::<KeyState>();
        for (index, key) in reading.keys.iter().take(written).enumerate() {
            let at = dst.add(index).cast::<u8>();
            std::ptr::write_bytes(at, 0, std::mem::size_of::<KeyState>());
            dst.add(index).write(*key);
        }
    }
    written as u32
}
extern "system" fn reading_false(_: *const Object, _out: *mut c_void) -> u8 {
    0
}
extern "system" fn reading_gamepad(this: *const Object, out: *mut GamepadState) -> u8 {
    // SAFETY: `this` is a live reading.
    let reading = unsafe { as_reading(this) };
    let buttons = reading.buttons;
    let axes = reading.axes;
    static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    if n == 1 || n.is_multiple_of(50) {
        eprintln!("VINPUT get-gamepad-state n={n} buttons={buttons:#x}");
    }
    // `RIPTIDE_GAMEPAD_CALLER=1`: name the title function that reads the pad.
    // The press reaches this call and then nothing acts on it, so the caller is
    // the next thing to read.
    if (n == 1 || n.is_multiple_of(200)) && std::env::var_os("RIPTIDE_GAMEPAD_CALLER").is_some() {
        let mut frames = [std::ptr::null_mut(); 8];
        // SAFETY: eight frames into our own stack; the array has room.
        let depth = unsafe {
            windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace(
                0,
                frames.len() as u32,
                frames.as_mut_ptr(),
                std::ptr::null_mut(),
            )
        };
        for (frame, address) in frames.iter().take(depth as usize).enumerate() {
            eprintln!(
                "VINPUT gamepad-caller frame {frame} {}",
                crate::boot::describe(*address as usize)
            );
        }
    }
    if !out.is_null() {
        // SAFETY: caller passes room for the state.
        unsafe {
            *out = GamepadState {
                buttons,
                left_trigger: axes[0],
                right_trigger: axes[1],
                left_x: axes[2],
                left_y: axes[3],
                right_x: axes[4],
                right_y: axes[5],
            };
        }
    }
    1
}
extern "system" fn reading_ui_nav(_: *const Object, out: *mut u32) -> u8 {
    let state = uinav_state();
    if !out.is_null() {
        // SAFETY: caller passes room for the state.
        unsafe { *out = state };
    }
    if state != 0 {
        static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            eprintln!("VINPUT ui-nav gamepad state={state:#x}");
        }
    }
    1
}
/// Names each virtual-device method the title calls, with a bounded count, so
/// the run shows whether the callback used the device at all.
fn note_device_method(method: &'static str) {
    static COUNTS: OnceLock<Mutex<HashMap<&'static str, u64>>> = OnceLock::new();
    let mut counts = COUNTS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let count = counts.entry(method).or_insert(0);
    *count += 1;
    let count = *count;
    if count <= 4 || count.is_multiple_of(1000) {
        eprintln!("VINPUT device-method {method} n={count}");
    }
}

macro_rules! device_ignored {
    ($name:ident, $label:literal) => {
        extern "system" fn $name(
            _: *const Object,
            _a: usize,
            _b: usize,
            _c: usize,
            _d: usize,
            _e: usize,
            _f: usize,
        ) {
            note_device_method($label);
        }
    };
}

macro_rules! device_false_named {
    ($name:ident, $label:literal) => {
        extern "system" fn $name(
            _: *const Object,
            _a: usize,
            _b: usize,
            _c: usize,
            _d: usize,
            _e: usize,
            _f: usize,
        ) -> u8 {
            note_device_method($label);
            0
        }
    };
}

macro_rules! device_not_impl {
    ($name:ident, $label:literal) => {
        extern "system" fn $name(
            _: *const Object,
            _a: usize,
            _b: usize,
            _c: usize,
            _d: usize,
            _e: usize,
            _f: usize,
        ) -> i32 {
            note_device_method($label);
            E_NOTIMPL
        }
    };
}

device_not_impl!(device_create_force_feedback, "CreateForceFeedbackEffect");
device_not_impl!(device_set_haptic, "SetHapticMotorState");
device_not_impl!(device_create_raw_report, "CreateRawDeviceReport");
device_not_impl!(device_get_raw_feature, "GetRawDeviceFeature");
device_not_impl!(device_set_raw_feature, "SetRawDeviceFeature");
device_not_impl!(device_send_raw_output, "SendRawDeviceOutput");
device_not_impl!(
    device_send_raw_output_response,
    "SendRawDeviceOutputWithResponse"
);
device_not_impl!(device_raw_io_control, "ExecuteRawDeviceIoControl");

device_ignored!(device_set_motor_gain, "SetForceFeedbackMotorGain");
device_ignored!(device_set_rumble, "SetRumbleState");
device_ignored!(device_set_sync_state, "SetInputSynchronizationState");
device_ignored!(device_send_sync_hint, "SendInputSynchronizationHint");
device_ignored!(device_power_off, "PowerOff");
device_ignored!(device_release_exclusive, "ReleaseExclusiveRawDeviceAccess");

device_false_named!(device_motor_powered, "IsForceFeedbackMotorPoweredOn");
device_false_named!(device_acquire_exclusive, "AcquireExclusiveRawDeviceAccess");

extern "system" fn device_get_info(_: *const Object) -> *const u8 {
    note_device_method("GetDeviceInfo");
    vinput_info().info.as_ptr()
}
extern "system" fn device_get_status(_: *const Object) -> u32 {
    note_device_method("GetDeviceStatus");
    crate::hle::census::note("GameInput.GetDeviceStatus");
    crate::hle::census::sample("GameInput.GetDeviceStatus", DEVICE_CONNECTED as u64);
    DEVICE_CONNECTED
}
extern "system" fn device_battery(_: *const Object, out: *mut BatteryState) {
    note_device_method("GetBatteryState");
    if !out.is_null() {
        // SAFETY: caller passes room for the state.
        unsafe {
            *out = BatteryState {
                charge_rate: 0.0,
                max_charge_rate: 0.0,
                remaining: 100.0,
                full: 100.0,
                status: 3,
            }
        };
    }
}
extern "system" fn virt_current_reading(
    _: *const Object,
    _kind: u32,
    _device: *mut c_void,
    out: *mut *mut c_void,
) -> i32 {
    if !vinput() {
        note_missing("GetCurrentReading");
        return E_NOTIMPL;
    }
    if out.is_null() {
        return E_INVALIDARG;
    }
    let mut state = stream().lock().unwrap_or_else(|error| error.into_inner());
    state.pump(elapsed_ms());
    let current = state.current_ptr();
    crate::hle::census::note("VINPUT.GetCurrentReading");
    crate::hle::census::sample("VINPUT.GetCurrentReading", state.current_seq());
    static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    if n <= 4 || n.is_multiple_of(1000) {
        eprintln!(
            "VINPUT get-current-reading n={n} kind={_kind:#x} seq={}",
            state.current_seq()
        );
    }
    match current {
        Some(reading) => {
            // SAFETY: checked non-null; the reading lives in the stream's ring.
            unsafe { *out = reading as *mut c_void };
            S_OK
        }
        None => GAMEINPUT_E_READING_NOT_FOUND,
    }
}
extern "system" fn virt_next_reading(
    _: *const Object,
    reference: *mut c_void,
    _kind: u32,
    _device: *mut c_void,
    out: *mut *mut c_void,
) -> i32 {
    if !vinput() {
        note_missing("GetNextReading");
        return E_NOTIMPL;
    }
    if out.is_null() {
        return E_INVALIDARG;
    }
    if reference.is_null() {
        return E_INVALIDARG;
    }
    let mut state = stream().lock().unwrap_or_else(|error| error.into_inner());
    state.pump(elapsed_ms());
    let next = state.next_ptr(reference as *const ReadingObject);
    let seq = next.map(|reading| {
        // SAFETY: `next` points into the stream's ring.
        unsafe { (*reading).seq }
    });
    static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    if n <= 16 || n.is_multiple_of(1000) {
        eprintln!("VINPUT get-next-reading n={n} kind={_kind:#x} next={seq:?}");
    }
    match next {
        Some(reading) => {
            // SAFETY: checked non-null.
            unsafe { *out = reading as *mut c_void };
            S_OK
        }
        None => GAMEINPUT_E_READING_NOT_FOUND,
    }
}
extern "system" fn virt_previous_reading(
    _: *const Object,
    reference: *mut c_void,
    _kind: u32,
    _device: *mut c_void,
    out: *mut *mut c_void,
) -> i32 {
    if !vinput() {
        note_missing("GetPreviousReading");
        return E_NOTIMPL;
    }
    if out.is_null() {
        return E_INVALIDARG;
    }
    if reference.is_null() {
        return E_INVALIDARG;
    }
    let mut state = stream().lock().unwrap_or_else(|error| error.into_inner());
    state.pump(elapsed_ms());
    let previous = state.previous_ptr(reference as *const ReadingObject);
    match previous {
        Some(reading) => {
            // SAFETY: checked non-null.
            unsafe { *out = reading as *mut c_void };
            S_OK
        }
        None => GAMEINPUT_E_READING_NOT_FOUND,
    }
}

/// One device-callback registration: the token the title gets back and the
/// callback/context pair to invoke when the device arrives.
#[derive(Clone, Copy)]
struct DeviceRegistration {
    token: u64,
    kind: u32,
    status: u32,
    context: *mut c_void,
    callback: DeviceCallback,
    delivered: bool,
}

// SAFETY: the context pointer is only handed back to the title's own callback,
// on the thread that registered it; the mutex serialises access to the list.
unsafe impl Send for DeviceRegistration {}

#[derive(Default)]
struct Registrations {
    entries: Vec<DeviceRegistration>,
    next_token: u64,
}

fn registrations() -> &'static Mutex<Registrations> {
    static REGISTRATIONS: OnceLock<Mutex<Registrations>> = OnceLock::new();
    REGISTRATIONS.get_or_init(|| Mutex::new(Registrations::default()))
}

/// A blocking enumeration reports the devices already connected, so a
/// registration matches only when it asks for the connected status and for a
/// kind the configured virtual device produces.
fn arrival_matches_with(kind: u32, status: u32, supported: u32) -> bool {
    status & DEVICE_CONNECTED != 0 && kind & supported != 0
}

fn arrival_matches(kind: u32, status: u32) -> bool {
    arrival_matches_with(kind, status, device_kind())
}

/// Stores the callback and hands back a nonzero token, unique per
/// registration. It does not invoke: delivery happens once the token is known.
fn record_device_registration(
    kind: u32,
    status: u32,
    context: *mut c_void,
    callback: DeviceCallback,
) -> u64 {
    let mut state = registrations()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    state.next_token += 1;
    let token = state.next_token;
    state.entries.push(DeviceRegistration {
        token,
        kind,
        status,
        context,
        callback,
        delivered: false,
    });
    token
}

/// Invokes the registration's callback with the connected virtual device. The
/// registry lock is released before the call because the title's callback calls
/// back into GameInput (`GetCurrentReading`, device methods). Returns false for
/// an unknown token, an already delivered one, or a filtered-out registration.
fn deliver_device_arrival(token: u64) -> bool {
    let pending = {
        let mut state = registrations()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let Some(entry) = state.entries.iter_mut().find(|entry| entry.token == token) else {
            return false;
        };
        if entry.delivered || !arrival_matches(entry.kind, entry.status) {
            return false;
        }
        entry.delivered = true;
        (entry.callback, entry.context)
    };
    eprintln!(
        "VINPUT device-arrival token={token} device={:p} status={DEVICE_CONNECTED:#x} previous=0",
        device_object()
    );
    deliver_device(pending.0, pending.1, token);
    true
}

fn deliver_device(callback: DeviceCallback, context: *mut c_void, token: u64) {
    callback(
        token,
        context,
        device_object() as *mut c_void,
        timestamp_now(),
        DEVICE_CONNECTED,
        0,
    );
}

extern "system" fn virt_register_device(
    _: *const Object,
    _device: *mut c_void,
    kind: u32,
    status: u32,
    enumeration: u32,
    context: *mut c_void,
    callback: Option<DeviceCallback>,
    token: *mut u64,
) -> i32 {
    if !vinput() {
        note_missing("RegisterDeviceCallback");
        return E_NOTIMPL;
    }
    let Some(callback) = callback else {
        eprintln!("VINPUT register-device input_kind={kind:#x} callback=None -> E_INVALIDARG");
        return E_INVALIDARG;
    };
    let value = record_device_registration(kind, status, context, callback);
    if !token.is_null() {
        // SAFETY: caller passes room for the token.
        unsafe { *token = value };
    }
    eprintln!(
        "VINPUT register-device token={value} input_kind={kind:#x} status={status:#x} enumeration={enumeration} callback={callback:p} context={context:p} caller={:#x}",
        crate::thunks::caller()
    );
    // Blocking enumeration (the title passes 2) reports connected devices on
    // this thread before RegisterDeviceCallback returns. We hold no registry
    // lock and no stream lock here, so a callback that calls back into
    // GetCurrentReading is safe.
    if deliver_device_arrival(value) {
        eprintln!("VINPUT device-arrival delivered token={value}");
    }
    S_OK
}

fn vtable() -> &'static VTable {
    VTABLE.get_or_init(|| {
        VTable([
            query_interface as *const () as usize,
            add_ref as *const () as usize,
            release as *const () as usize,
            timestamp as *const () as usize,
            virt_current_reading as *const () as usize,
            virt_next_reading as *const () as usize,
            virt_previous_reading as *const () as usize,
            temporal_reading as *const () as usize,
            register_reading as *const () as usize,
            virt_register_device as *const () as usize,
            register_guide as *const () as usize,
            register_keyboard as *const () as usize,
            stop_callback as *const () as usize,
            unregister_callback as *const () as usize,
            create_dispatcher as *const () as usize,
            create_aggregate as *const () as usize,
            find_by_id as *const () as usize,
            find_by_object as *const () as usize,
            find_by_handle as *const () as usize,
            find_by_string as *const () as usize,
            enable_oem as *const () as usize,
            set_focus_policy as *const () as usize,
        ])
    })
}

/// Ordinal 1. Returns the shared input object.
extern "system" fn game_input_create(out: *mut *const Object) -> i32 {
    if out.is_null() {
        return E_INVALIDARG;
    }
    let object = OBJECT.get_or_init(|| Object {
        vtable: vtable().0.as_ptr(),
    });
    // SAFETY: checked non-null; the title passes room for a pointer.
    unsafe { out.write(object) };
    S_OK
}

/// The static object's address, once `GameInputCreate` has initialised it.
pub fn object_address() -> Option<usize> {
    OBJECT.get().map(|object| object as *const Object as usize)
}

/// The 22-slot table's address, for ownership checks in the breakpoint logger.
pub fn vtable_address() -> usize {
    vtable().0.as_ptr() as usize
}

pub fn module() -> HleModule {
    HleModule {
        dlls: &["gameinput.dll"],
        exports: vec![HleExport {
            name: "GameInputCreate",
            address: game_input_create as *const () as usize,
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[test]
    fn a_null_out_pointer_is_invalid() {
        assert_eq!(game_input_create(std::ptr::null_mut()), E_INVALIDARG);
    }

    #[test]
    fn create_returns_an_object_with_the_console_table() {
        let mut object: *const Object = std::ptr::null();
        assert_eq!(game_input_create(&mut object), S_OK);
        assert!(!object.is_null());
        // SAFETY: `create` wrote one of our static objects.
        let table = unsafe { (*object).vtable };
        assert!(!table.is_null());
        // SAFETY: the table has 22 entries; AddRef is slot 1, Release slot 2.
        unsafe {
            assert_eq!(*table.add(1), add_ref as *const () as usize);
            assert_eq!(*table.add(2), release as *const () as usize);
        }
    }

    #[test]
    fn reference_counting_is_static() {
        assert_eq!(add_ref(std::ptr::null()), 1);
        assert_eq!(release(std::ptr::null()), 0);
    }

    #[test]
    fn an_unknown_interface_is_refused_and_cleared() {
        let iid = [0u8; 16];
        let mut out: *const c_void = std::ptr::dangling::<c_void>();
        assert_eq!(
            query_interface(std::ptr::null(), &iid, &mut out),
            E_NOINTERFACE
        );
        assert!(out.is_null());
    }

    #[test]
    fn the_export_has_a_claim() {
        let module = module();
        assert_eq!(module.exports.len(), 1);
        assert!(
            crate::bind::claim(module.exports[0].name).is_some(),
            "{} has no claim",
            module.exports[0].name
        );
    }

    #[test]
    fn a_walk_sequence_presses_each_step_once_then_stops() {
        let steps = parse_walk_sequence("D,A,W,U").expect("valid sequence");
        assert_eq!(
            steps,
            vec![GAMEPAD_DPAD_DOWN, GAMEPAD_A, 0, GAMEPAD_DPAD_UP]
        );
        // Each step: pressed for 500 ms, released for 500 ms.
        assert_eq!(walk_sequence_buttons(&steps, 0), GAMEPAD_DPAD_DOWN);
        assert_eq!(walk_sequence_buttons(&steps, 499), GAMEPAD_DPAD_DOWN);
        assert_eq!(walk_sequence_buttons(&steps, 500), 0);
        assert_eq!(walk_sequence_buttons(&steps, 1000), GAMEPAD_A);
        assert_eq!(walk_sequence_buttons(&steps, 2000), 0);
        assert_eq!(walk_sequence_buttons(&steps, 3000), GAMEPAD_DPAD_UP);
        // After the last step, nothing is held.
        assert_eq!(walk_sequence_buttons(&steps, 4000), 0);
        assert_eq!(walk_sequence_buttons(&steps, 60_000), 0);
        assert!(parse_walk_sequence("D,Q").is_none());
    }

    #[test]
    fn the_dpad_bits_match_gameinput_h() {
        // GameInputGamepadButtons (GameInput.h): DPadUp 0x40, DPadDown 0x80,
        // DPadLeft 0x100, DPadRight 0x200; 0x400/0x800 are the shoulders.
        assert_eq!(GAMEPAD_DPAD_UP, 0x0000_0040);
        assert_eq!(GAMEPAD_DPAD_DOWN, 0x0000_0080);
        assert_eq!(GAMEPAD_DPAD_LEFT, 0x0000_0100);
        assert_eq!(GAMEPAD_DPAD_RIGHT, 0x0000_0200);
    }

    #[test]
    fn the_menu_walk_presses_down_twice_then_a_with_releases_between() {
        assert_eq!(menu_walk_buttons(0), GAMEPAD_DPAD_DOWN);
        assert_eq!(menu_walk_buttons(499), GAMEPAD_DPAD_DOWN);
        assert_eq!(menu_walk_buttons(500), 0);
        assert_eq!(menu_walk_buttons(1000), GAMEPAD_DPAD_DOWN);
        assert_eq!(menu_walk_buttons(1500), 0);
        assert_eq!(menu_walk_buttons(2000), GAMEPAD_A);
        assert_eq!(menu_walk_buttons(2499), GAMEPAD_A);
        assert_eq!(menu_walk_buttons(2500), 0);
        // The cycle repeats every 3 s.
        assert_eq!(menu_walk_buttons(3000), GAMEPAD_DPAD_DOWN);
        assert_eq!(menu_walk_buttons(5000), GAMEPAD_A);
    }

    #[test]
    fn the_scripted_pad_cycles_y_then_a_after_two_seconds() {
        assert_eq!(scripted_buttons(0), 0);
        assert_eq!(scripted_buttons(1999), 0);
        // 2 s: Y (the account picker's labelled accept).
        assert_eq!(scripted_buttons(2000), GAMEPAD_Y);
        assert_eq!(scripted_buttons(3999), GAMEPAD_Y);
        // gap, then A (the player row's labelled button) from 6 s.
        assert_eq!(scripted_buttons(4000), 0);
        assert_eq!(scripted_buttons(6000), GAMEPAD_A);
        assert_eq!(scripted_buttons(7999), GAMEPAD_A);
        // gap, then the cycle repeats.
        assert_eq!(scripted_buttons(8000), 0);
        assert_eq!(scripted_buttons(10_000), GAMEPAD_Y);
        assert_eq!(scripted_buttons(600_000), scripted_buttons(600_000));
    }

    #[test]
    fn the_menu_press_fills_the_gap_only_when_asked() {
        // The gap between Y and A is where a console skips the intro.
        assert_eq!(scripted_buttons_with(4000, false), 0);
        assert_eq!(scripted_buttons_with(4000, true), GAMEPAD_MENU);
        assert_eq!(scripted_buttons_with(5999, true), GAMEPAD_MENU);
        // Outside the gap the flag changes nothing.
        assert_eq!(scripted_buttons_with(2000, true), GAMEPAD_Y);
        assert_eq!(scripted_buttons_with(6000, true), GAMEPAD_A);
        assert_eq!(scripted_buttons_with(8000, true), 0);
    }

    #[test]
    fn the_sweep_presses_every_button_in_turn() {
        assert_eq!(sweep_buttons(0), 0);
        // 2 s: MENU down for 2 s, then up for 2 s.
        assert_eq!(sweep_buttons(2000), GAMEPAD_MENU);
        assert_eq!(sweep_buttons(3999), GAMEPAD_MENU);
        assert_eq!(sweep_buttons(4000), 0);
        // 6 s: VIEW, then B at 14 s, and so on through the table.
        assert_eq!(sweep_buttons(6000), GAMEPAD_VIEW);
        assert_eq!(sweep_buttons(14_000), GAMEPAD_B);
        // The pattern repeats after 10 buttons * 4 s.
        assert_eq!(sweep_buttons(2000 + 40_000), GAMEPAD_MENU);
    }

    #[test]
    fn find_device_from_id_binds_any_non_zero_id_to_the_scripted_pad() {
        let pad = [7u8; 32];
        assert_eq!(find_by_id_pad(&pad, true), Some(device_object()));
        assert_eq!(find_by_id_pad(&[0u8; 32], true), None);
        assert_eq!(find_by_id_pad(&pad, false), None);
    }

    #[test]
    fn the_virtual_reading_and_device_are_wired() {
        let mut stream = Stream::new();
        stream.pump(0);
        let reading = stream.current_ptr().expect("reading") as *const Object;
        let mut state = GamepadState {
            buttons: 0,
            left_trigger: 0.0,
            right_trigger: 0.0,
            left_x: 0.0,
            left_y: 0.0,
            right_x: 0.0,
            right_y: 0.0,
        };
        assert_eq!(reading_gamepad(reading, &mut state), 1);
        assert_eq!(reading_input_kind(reading), KEYBOARD_KIND);
        assert_eq!(device_get_status(std::ptr::null()), DEVICE_CONNECTED);
        assert!(!device_get_info(std::ptr::null()).is_null());
    }

    static CB_DEVICE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static CB_TOKEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    static ARRIVALS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    static ARRIVAL_TOKEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    static ARRIVAL_CONTEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static ARRIVAL_DEVICE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static ARRIVAL_STATUS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    static ARRIVAL_PREVIOUS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    /// The arrival tests share the probe counters, so they run one at a time.
    static ARRIVAL_PROBE: Mutex<()> = Mutex::new(());

    fn arrival_probe_guard() -> std::sync::MutexGuard<'static, ()> {
        let guard = ARRIVAL_PROBE
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        ARRIVALS.store(0, Ordering::SeqCst);
        ARRIVAL_TOKEN.store(0, Ordering::SeqCst);
        ARRIVAL_CONTEXT.store(0, Ordering::SeqCst);
        ARRIVAL_DEVICE.store(0, Ordering::SeqCst);
        ARRIVAL_STATUS.store(0, Ordering::SeqCst);
        ARRIVAL_PREVIOUS.store(u32::MAX, Ordering::SeqCst);
        guard
    }

    extern "system" fn arrival_probe(
        token: u64,
        context: *mut c_void,
        device: *mut c_void,
        _timestamp: u64,
        status: u32,
        previous: u32,
    ) {
        ARRIVALS.fetch_add(1, Ordering::SeqCst);
        ARRIVAL_TOKEN.store(token, Ordering::SeqCst);
        ARRIVAL_CONTEXT.store(context as usize, Ordering::SeqCst);
        ARRIVAL_DEVICE.store(device as usize, Ordering::SeqCst);
        ARRIVAL_STATUS.store(status, Ordering::SeqCst);
        ARRIVAL_PREVIOUS.store(previous, Ordering::SeqCst);
    }

    #[test]
    fn registering_a_device_records_then_delivers_the_arrival_exactly_once() {
        let _guard = arrival_probe_guard();
        let context = 0x1234usize as *mut c_void;
        let token = record_device_registration(
            GAMEINPUT_KIND_GAMEPAD,
            DEVICE_CONNECTED,
            context,
            arrival_probe,
        );
        assert_ne!(token, 0, "a zero token is GameInput's invalid value");
        assert_eq!(
            ARRIVALS.load(Ordering::SeqCst),
            0,
            "recording alone must not invoke"
        );
        assert!(deliver_device_arrival(token));
        assert!(
            !deliver_device_arrival(token),
            "the arrival fires exactly once"
        );
        assert_eq!(ARRIVALS.load(Ordering::SeqCst), 1);
        assert_eq!(ARRIVAL_TOKEN.load(Ordering::SeqCst), token);
        assert_eq!(ARRIVAL_CONTEXT.load(Ordering::SeqCst), context as usize);
        assert_eq!(ARRIVAL_STATUS.load(Ordering::SeqCst), DEVICE_CONNECTED);
        assert_eq!(ARRIVAL_PREVIOUS.load(Ordering::SeqCst), 0);
        let device = ARRIVAL_DEVICE.load(Ordering::SeqCst) as *const Object;
        assert!(!device.is_null());
        // SAFETY: the delivered device is our static device object.
        let table = unsafe { (*device).vtable };
        // SAFETY: slot 4 holds the address of the device status method.
        assert_eq!(
            unsafe { *table.add(4) },
            device_get_status as *const () as usize
        );
        assert_eq!(device_get_status(device), DEVICE_CONNECTED);
    }

    #[test]
    fn each_registration_gets_its_own_token() {
        let _guard = arrival_probe_guard();
        let first = record_device_registration(
            GAMEINPUT_KIND_GAMEPAD,
            DEVICE_CONNECTED,
            std::ptr::null_mut(),
            arrival_probe,
        );
        let second = record_device_registration(
            KEYBOARD_KIND,
            DEVICE_CONNECTED,
            std::ptr::null_mut(),
            arrival_probe,
        );
        assert_ne!(first, second);
        assert!(deliver_device_arrival(first));
        assert!(deliver_device_arrival(second));
    }

    #[test]
    fn an_arrival_needs_the_connected_filter_and_a_supported_kind() {
        assert!(arrival_matches(GAMEINPUT_KIND_GAMEPAD, DEVICE_CONNECTED));
        assert!(arrival_matches(KEYBOARD_KIND, DEVICE_CONNECTED));
        assert!(arrival_matches(
            GAMEINPUT_KIND_GAMEPAD | KEYBOARD_KIND,
            DEVICE_CONNECTED
        ));
        assert!(!arrival_matches(GAMEINPUT_KIND_GAMEPAD, 0));
        assert!(!arrival_matches(0x8000_0000, DEVICE_CONNECTED));
    }

    #[test]
    fn a_filtered_out_registration_is_recorded_but_never_delivered() {
        let _guard = arrival_probe_guard();
        let token = record_device_registration(
            GAMEINPUT_KIND_GAMEPAD,
            0,
            std::ptr::null_mut(),
            arrival_probe,
        );
        assert!(!deliver_device_arrival(token));
    }

    extern "system" fn test_callback(
        token: u64,
        _context: *mut c_void,
        device: *mut c_void,
        _timestamp: u64,
        status: u32,
        _previous: u32,
    ) {
        CB_TOKEN.store(token, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(status, DEVICE_CONNECTED);
        assert!(!device.is_null());
        CB_DEVICE.store(device as usize, std::sync::atomic::Ordering::SeqCst);
    }

    #[test]
    fn the_device_info_and_callback_are_abi_safe() {
        assert_eq!(std::mem::size_of::<GamepadState>(), 28);
        deliver_device(test_callback, std::ptr::null_mut(), 7);
        assert_eq!(CB_TOKEN.load(std::sync::atomic::Ordering::SeqCst), 7);
        let device = CB_DEVICE.load(std::sync::atomic::Ordering::SeqCst) as *const Object;
        assert!(!device.is_null());

        let info = device_get_info(std::ptr::null());
        assert!(!info.is_null());
        // SAFETY: device_get_info returns our 320-byte info buffer.
        let bytes = unsafe { std::slice::from_raw_parts(info, 320) };
        assert_eq!(u32::from_le_bytes(bytes[0..4].try_into().unwrap()), 320);
        assert_eq!(
            u32::from_le_bytes(bytes[104..108].try_into().unwrap()),
            GAMEINPUT_KIND_GAMEPAD | KEYBOARD_KIND
        );
        for offset in [256usize, 272, 296] {
            let value = u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap());
            assert_ne!(value, 0, "info pointer at {offset}");
        }
        // displayName is a 16-byte GameInputString whose data pointer is valid.
        let name = u64::from_le_bytes(bytes[296..304].try_into().unwrap()) as *const u8;
        // SAFETY: points to our 16-byte GameInputString.
        let name_bytes = unsafe { std::slice::from_raw_parts(name, 16) };
        assert_ne!(u64::from_le_bytes(name_bytes[8..16].try_into().unwrap()), 0);
    }

    #[test]
    fn a_gamepad_only_device_info_advertises_only_the_gamepad() {
        let info = build_info(device_kind_for(Some("gamepad")));
        // SAFETY: build_info fills all 320 bytes.
        let supported = u32::from_le_bytes(info.info[104..108].try_into().unwrap());
        assert_eq!(supported, GAMEINPUT_KIND_GAMEPAD);
        assert_eq!(
            supported & KEYBOARD_KIND,
            0,
            "the keyboard kind is not advertised"
        );

        let both = build_info(device_kind_for(None));
        let supported = u32::from_le_bytes(both.info[104..108].try_into().unwrap());
        assert_eq!(supported, GAMEINPUT_KIND_GAMEPAD | KEYBOARD_KIND);
        assert_ne!(supported & KEYBOARD_KIND, 0);
    }

    #[test]
    fn a_gamepad_registration_still_matches_when_the_device_is_gamepad_only() {
        let supported = device_kind_for(Some("gamepad"));
        assert!(arrival_matches_with(
            GAMEINPUT_KIND_GAMEPAD,
            DEVICE_CONNECTED,
            supported
        ));
        assert!(!arrival_matches_with(
            KEYBOARD_KIND,
            DEVICE_CONNECTED,
            supported
        ));
        assert!(!arrival_matches_with(KEYBOARD_KIND, 0, supported));
    }

    #[test]
    fn a_gamepad_only_reading_is_typed_as_a_gamepad_with_no_keys() {
        let kind = device_kind_for(Some("gamepad"));
        let mut stream = Stream::new();
        stream.push_kind(0, 2, kind);
        let idle = stream.history.back().expect("idle reading");
        assert_eq!(idle.kind, GAMEINPUT_KIND_GAMEPAD);
        assert_eq!(idle.key_count, 0);
        assert_eq!(idle.buttons, 0);

        stream.push_kind(KEY_FIRST_MS, 2, kind);
        let pressed = stream.history.back().expect("pressed reading");
        assert_eq!(pressed.kind, GAMEINPUT_KIND_GAMEPAD);
        assert_eq!(pressed.key_count, 0);
        assert_eq!(pressed.buttons, GAMEPAD_Y);
    }

    #[test]
    fn the_vtables_have_the_reference_shapes() {
        let _ = device_object();
        let device = DEVICE_VTABLE.get().expect("device vtable");
        assert_eq!(device.len(), 22);
        assert_eq!(device[3], device_get_info as *const () as usize);
        assert_eq!(device[21], device_release_exclusive as *const () as usize);

        let _ = reading_vtable();
        let reading = READING_VTABLE.get().expect("reading vtable");
        assert_eq!(reading.len(), 25);
        assert_eq!(reading[3], reading_input_kind as *const () as usize);
        assert_eq!(reading[14], reading_key_count as *const () as usize);
        assert_eq!(reading[15], reading_key_state as *const () as usize);
        assert_eq!(reading[22], reading_gamepad as *const () as usize);
        assert_eq!(reading[24], reading_ui_nav as *const () as usize);
    }

    #[test]
    fn the_periodic_keyboard_sequence_alternates_edges() {
        let mut stream = Stream::new();
        stream.pump_keyboard(KEY_FIRST_MS - 1, true);
        assert_eq!(stream.current_key_count(), 0);
        stream.pump_keyboard(KEY_FIRST_MS, true);
        assert_eq!(stream.current_key_count(), 2);
        stream.pump_keyboard(KEY_FIRST_MS + KEY_HALF_PERIOD_MS - 1, true);
        assert_eq!(stream.current_key_count(), 2);
        stream.pump_keyboard(KEY_FIRST_MS + KEY_HALF_PERIOD_MS, true);
        assert_eq!(stream.current_key_count(), 0);
        stream.pump_keyboard(KEY_FIRST_MS + 2 * KEY_HALF_PERIOD_MS - 1, true);
        assert_eq!(stream.current_key_count(), 0);
        stream.pump_keyboard(KEY_FIRST_MS + 2 * KEY_HALF_PERIOD_MS, true);
        assert_eq!(stream.current_key_count(), 2);
        let counts: Vec<u32> = stream.history.iter().map(|r| r.key_count).collect();
        assert_eq!(counts, vec![0, 2, 0, 2]);
        let seqs: Vec<u64> = stream.history.iter().map(|r| r.seq).collect();
        assert_eq!(seqs, vec![1, 2, 3, 4]);
        let reading = stream.history.back().expect("press");
        assert_eq!(reading.kind, KEYBOARD_KIND);
        assert_eq!(reading.keys[0], SCRIPTED_PRESS[0]);
        assert_eq!(reading.keys[1], SCRIPTED_PRESS[1]);
        // USB HID usages, not PS/2: Enter 0x28, Space 0x2C; W/A available.
        assert_eq!((HID_KEY_ENTER, HID_KEY_SPACE), (0x28, 0x2C));
        assert_eq!((HID_KEY_W, HID_KEY_A), (0x1A, 0x04));
    }

    #[test]
    fn get_next_reading_returns_the_newer_reading_then_none_at_the_current() {
        let mut stream = Stream::new();
        stream.pump_keyboard(KEY_FIRST_MS, true);
        let first = &**stream.history.front().expect("first") as *const ReadingObject;
        let down = stream.next_ptr(first).expect("down edge");
        // SAFETY: both pointers are live readings in the stream.
        assert_eq!(unsafe { (*down).key_count }, 2);
        assert!(stream.next_ptr(down).is_none());
        stream.pump_keyboard(KEY_FIRST_MS + KEY_HALF_PERIOD_MS, true);
        let up = stream.next_ptr(down).expect("up edge");
        // SAFETY: both pointers are live readings in the stream.
        assert_eq!(unsafe { (*up).key_count }, 0);
        assert!(stream.next_ptr(up).is_none());
        assert!(std::ptr::eq(up, stream.current_ptr().expect("current")));
    }

    #[test]
    fn the_keyboard_sequence_is_empty_when_keys_are_disabled() {
        let mut stream = Stream::new();
        stream.pump_keyboard(KEY_FIRST_MS + 2 * KEY_HALF_PERIOD_MS, false);
        assert_eq!(stream.history.len(), 1);
        assert_eq!(stream.current_key_count(), 0);
        assert_eq!(scripted_event(0), (KEY_FIRST_MS, 2), "down at 2 s");
        assert_eq!(
            scripted_event(1),
            (KEY_FIRST_MS + KEY_HALF_PERIOD_MS, 0),
            "up at 4 s"
        );
        assert_eq!(
            scripted_event(2),
            (KEY_FIRST_MS + 2 * KEY_HALF_PERIOD_MS, 2),
            "down at 6 s"
        );
    }

    #[test]
    fn the_keyboard_sweep_offers_each_key_with_a_clean_edge() {
        // Escape, Enter, Space, Tab, F1, Up, Down, Left, Right, W, A, S, D.
        let scans = [
            0x29u32, 0x28, 0x2C, 0x2B, 0x3A, 0x52, 0x51, 0x50, 0x4F, 0x1A, 0x04, 0x16, 0x07,
        ];
        assert_eq!(SWEEP_PRESSES.len(), scans.len());
        for (key, scan) in SWEEP_PRESSES.iter().zip(scans) {
            assert_eq!(key.scan_code, scan);
        }
        // The title's active poll loop starts about 20 s in and the tint/menu
        // loop starts about 94 s in (frame 493), so the sweep starts at 130 s;
        // every key still finishes before the 300 s wall.
        let first = sweep_event(0).expect("first sweep event").0;
        assert!(first > KEY_FIRST_MS);
        assert!(first >= 130_000);
        let last = sweep_event(2 * SWEEP_PRESSES.len() - 1)
            .expect("last sweep event")
            .0;
        assert!(last < 300_000);
        assert_eq!(sweep_event(0), Some((first, Some(SWEEP_PRESSES[0]))));
        assert_eq!(
            sweep_event(1),
            Some((SWEEP_FIRST_MS + KEY_HALF_PERIOD_MS, None))
        );
        assert_eq!(
            sweep_event(2),
            Some((
                SWEEP_FIRST_MS + 2 * KEY_HALF_PERIOD_MS,
                Some(SWEEP_PRESSES[1])
            ))
        );
        assert_eq!(
            sweep_event(2 * SWEEP_PRESSES.len() - 1),
            Some((
                SWEEP_FIRST_MS + (2 * SWEEP_PRESSES.len() as u64 - 1) * KEY_HALF_PERIOD_MS,
                None
            ))
        );
        assert_eq!(sweep_event(2 * SWEEP_PRESSES.len()), None);
    }

    #[test]
    fn a_sweep_reading_carries_one_key_and_then_an_up_edge() {
        let mut stream = Stream::new();
        stream.pump_sweep(SWEEP_FIRST_MS, true);
        let down = stream.history.back().expect("down");
        assert_eq!(down.kind, KEYBOARD_KIND);
        assert_eq!(down.key_count, 1);
        assert_eq!(down.keys[0], SWEEP_PRESSES[0]);
        assert_eq!(down.keys[1], KeyState::ZERO);

        stream.pump_sweep(SWEEP_FIRST_MS + KEY_HALF_PERIOD_MS, true);
        let up = stream.history.back().expect("up");
        assert_eq!(up.key_count, 0);
        assert_eq!(up.keys, [KeyState::ZERO; 2]);

        stream.pump_sweep(SWEEP_FIRST_MS + 2 * KEY_HALF_PERIOD_MS, true);
        let second = stream.history.back().expect("second down");
        assert_eq!(second.key_count, 1);
        assert_eq!(second.keys[0], SWEEP_PRESSES[1]);
    }

    #[test]
    fn the_gamepad_read_mode_and_ui_nav_knobs_are_opt_in() {
        assert!(gamepad_read_for(Some("gamepad-read")));
        assert!(!gamepad_read_for(Some("gamepad")));
        assert!(!gamepad_read_for(None));
        assert_eq!(
            device_kind_for(Some("gamepad-read")),
            GAMEINPUT_KIND_GAMEPAD | KEYBOARD_KIND
        );
        assert_eq!(device_kind_for(Some("gamepad")), GAMEINPUT_KIND_GAMEPAD);
        assert_eq!(uinav_state_for(Some("gamepad")), 1);
        assert_eq!(uinav_state_for(Some("other")), 0);
        assert_eq!(uinav_state_for(None), 0);
    }

    #[test]
    fn the_sweep_gate_is_opt_in_and_the_default_script_is_unchanged() {
        assert!(!sweep_enabled_for(None));
        assert!(!sweep_enabled_for(Some("enter")));
        assert!(sweep_enabled_for(Some("sweep")));
        assert!(sweep_enabled_for(Some("SWEEP")));
        assert_eq!(SCRIPTED_PRESS[0].scan_code, HID_KEY_ENTER);
        assert_eq!(SCRIPTED_PRESS[1].scan_code, HID_KEY_SPACE);
    }

    #[test]
    fn the_history_is_bounded() {
        let mut stream = Stream::new();
        for at_ms in 0..(HISTORY_CAP as u64 + 20) {
            stream.push(at_ms, 0);
        }
        assert_eq!(stream.history.len(), HISTORY_CAP);
        // The newest survives; the oldest was dropped.
        assert_eq!(stream.current_seq(), HISTORY_CAP as u64 + 20);
    }

    #[test]
    fn a_stream_without_events_never_presses_a_key() {
        let mut stream = Stream::new();
        // RIPTIDE_VINPUT_NOKEYS path: the device and the stream exist, but the
        // scripted timeline is empty, so only the initial 0-key reading exists.
        stream.pump_with(3000, &[]);
        assert_eq!(stream.history.len(), 1);
        assert_eq!(stream.current_seq(), 1);
        assert_eq!(stream.current_key_count(), 0);
    }

    #[test]
    fn a_reading_without_live_input_leaves_the_axes_at_rest() {
        let mut stream = Stream::new();
        stream.push(0, 0);
        let reading = stream.history.back().expect("reading");
        assert_eq!(reading.buttons, 0);
        assert_eq!(reading.axes, [0.0; 6]);
        // The live snapshot keeps GameInputGamepadState's field order.
        let pad = gameinput_live::PadState {
            buttons: 0,
            left_trigger: 0.1,
            right_trigger: 0.2,
            left_x: 0.3,
            left_y: 0.4,
            right_x: 0.5,
            right_y: 0.6,
        };
        assert_eq!(pad.axes(), [0.1, 0.2, 0.3, 0.4, 0.5, 0.6]);
    }

    #[test]
    fn the_key_state_is_the_twelve_byte_reference_layout() {
        // v0/v1 GameInputKeyState: scanCode@0, codePoint@4, virtualKey@8,
        // isDeadKey@9, then two bytes of tail padding.
        assert_eq!(std::mem::size_of::<KeyState>(), 12);
        let key = KeyState {
            scan_code: HID_KEY_ENTER,
            code_point: 0x0D,
            virtual_key: VK_RETURN,
            is_dead_key: 0,
        };
        // SAFETY: the first ten bytes are the initialized fields of a plain
        // repr(C) struct. Bytes 10..12 are padding: reading them is undefined
        // behaviour, which the release build turned into an illegal instruction.
        let bytes =
            unsafe { std::slice::from_raw_parts((&key as *const KeyState).cast::<u8>(), 10) };
        assert_eq!(&bytes[0..4], &HID_KEY_ENTER.to_le_bytes());
        assert_eq!(&bytes[4..8], &0x0Du32.to_le_bytes());
        assert_eq!(bytes[8], VK_RETURN);
        assert_eq!(bytes[9], 0);
    }
}
