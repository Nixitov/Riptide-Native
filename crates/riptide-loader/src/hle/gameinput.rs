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

use std::collections::{HashSet, VecDeque};
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::System::SystemInformation::GetTickCount64;

use super::{HleExport, HleModule};

pub const S_OK: i32 = 0;
pub const E_INVALIDARG: i32 = 0x8007_0057_u32 as i32;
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
missing_method!(find_by_id, "FindDeviceFromId", MISSING_HRESULT);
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
const GAMEPAD_MENU: u32 = 0x0000_0001; // Start
const GAMEPAD_A: u32 = 0x0000_0004;
const DEVICE_CONNECTED: u32 = 0x0000_0001;

fn vinput() -> bool {
    std::env::var_os("RIPTIDE_VINPUT").is_some()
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
/// Start+A held from 2 s on, so a slow poller (a few frames/s) still sees it.
fn scripted_buttons(elapsed: u64) -> u32 {
    if elapsed >= 2000 {
        GAMEPAD_MENU | GAMEPAD_A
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
const HID_KEY_ENTER: u32 = 0x28;
const HID_KEY_SPACE: u32 = 0x2C;

/// Windows virtual-key codes for the same keys.
const VK_RETURN: u8 = 0x0D;
const VK_SPACE: u8 = 0x20;

const KEY_DOWN_MS: u64 = 2000;
const KEY_UP_MS: u64 = 2050;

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

fn vinput_info() -> &'static VInputInfo {
    static INFO: OnceLock<VInputInfo> = OnceLock::new();
    INFO.get_or_init(|| {
        const NAME: &[u8] = b"Scripted pad\0";
        let mut info = Box::new([0u8; 320]);
        let gamepad = Box::new([0u8; 56]);
        let ui = Box::new([0u8; 84]);
        let mut name = Box::new([0u8; 16]);
        name[0..4].copy_from_slice(&(NAME.len() as u32).to_le_bytes());
        name[4..8].copy_from_slice(&((NAME.len() - 1) as u32).to_le_bytes());
        name[8..16].copy_from_slice(&(NAME.as_ptr() as usize as u64).to_le_bytes());
        info[0..4].copy_from_slice(&320u32.to_le_bytes()); // infoSize
        info[104..108].copy_from_slice(&(GAMEINPUT_KIND_GAMEPAD | KEYBOARD_KIND).to_le_bytes()); // supportedInput
        info[256..264].copy_from_slice(&(gamepad.as_ptr() as usize as u64).to_le_bytes());
        info[272..280].copy_from_slice(&(ui.as_ptr() as usize as u64).to_le_bytes());
        info[296..304].copy_from_slice(&(name.as_ptr() as usize as u64).to_le_bytes());
        VInputInfo {
            info,
            _gamepad: gamepad,
            _ui: ui,
            _name: name,
        }
    })
}

fn device_object() -> *const Object {
    DEVICE_OBJECT.get_or_init(|| Object {
        vtable: DEVICE_VTABLE
            .get_or_init(|| {
                [
                    reading_query_interface as *const () as usize, // 0
                    add_ref as *const () as usize,                 // 1
                    release as *const () as usize,                 // 2
                    device_get_info as *const () as usize,         // 3 GetDeviceInfo
                    device_get_status as *const () as usize,       // 4 GetDeviceStatus
                    device_battery as *const () as usize,          // 5 GetBatteryState
                    device_noop_hresult as *const () as usize,     // 6 CreateForceFeedbackEffect
                    device_false as *const () as usize, // 7 IsForceFeedbackMotorPoweredOn
                    device_noop as *const () as usize,  // 8 SetForceFeedbackMotorGain
                    device_noop_hresult as *const () as usize, // 9 SetHapticMotorState
                    device_noop as *const () as usize,  // 10 SetRumbleState
                    device_noop as *const () as usize,  // 11 SetInputSynchronizationState
                    device_noop as *const () as usize,  // 12 SendInputSynchronizationHint
                    device_noop as *const () as usize,  // 13 PowerOff
                    device_noop_hresult as *const () as usize, // 14 CreateRawDeviceReport
                    device_noop_hresult as *const () as usize, // 15 GetRawDeviceFeature
                    device_noop_hresult as *const () as usize, // 16 SetRawDeviceFeature
                    device_noop_hresult as *const () as usize, // 17 SendRawDeviceOutput
                    device_noop_hresult as *const () as usize, // 18 SendRawDeviceOutputWithResponse
                    device_noop_hresult as *const () as usize, // 19 ExecuteRawDeviceIoControl
                    device_false as *const () as usize, // 20 AcquireExclusiveRawDeviceAccess
                    device_noop as *const () as usize,  // 21 ReleaseExclusiveRawDeviceAccess
                ]
            })
            .as_ptr(),
    })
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
}
// SAFETY: boxed readings live for the process (never freed), the vtable is a
// static table, and every field is plain data.
unsafe impl Send for ReadingObject {}
unsafe impl Sync for ReadingObject {}

/// Bounded history, one per device (the reference keeps 64).
const HISTORY_CAP: usize = 64;
/// The scripted transitions in order: down at 2.00 s (two keys), release at
/// 2.05 s. `pump` appends each one once the clock passes it, so a reader that
/// polls late still finds the whole press in the history.
const SCRIPT_EVENTS: [(u64, u32); 2] = [(KEY_DOWN_MS, 2), (KEY_UP_MS, 0)];

/// `RIPTIDE_VINPUT_NOKEYS` keeps the device, the readings and the stream but
/// never presses the scripted keys: it measures whether the press has any
/// observable effect at all.
fn keys_enabled() -> bool {
    std::env::var_os("RIPTIDE_VINPUT_NOKEYS").is_none()
}

fn script_events() -> &'static [(u64, u32)] {
    if keys_enabled() { &SCRIPT_EVENTS } else { &[] }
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

    /// Append the initial reading and every scripted transition the clock has
    /// passed. Idempotent: a call between transitions adds nothing.
    fn pump(&mut self, now_ms: u64) {
        self.pump_with(now_ms, script_events());
    }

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
        self.next_seq += 1;
        let keys = if key_count >= SCRIPTED_PRESS.len() as u32 {
            SCRIPTED_PRESS
        } else {
            [KeyState::ZERO; 2]
        };
        let object = Box::new(ReadingObject {
            vtable: reading_vtable().as_ptr(),
            seq: self.next_seq,
            timestamp_us: at_ms * 1000,
            kind: KEYBOARD_KIND,
            key_count,
            keys,
            buttons: scripted_buttons(at_ms),
        });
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
    let buttons = unsafe { as_reading(this).buttons };
    static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    if n == 1 || n.is_multiple_of(50) {
        eprintln!("VINPUT get-gamepad-state n={n} buttons={buttons:#x}");
    }
    if !out.is_null() {
        // SAFETY: caller passes room for the state.
        unsafe {
            *out = GamepadState {
                buttons,
                left_trigger: 0.0,
                right_trigger: 0.0,
                left_x: 0.0,
                left_y: 0.0,
                right_x: 0.0,
                right_y: 0.0,
            };
        }
    }
    1
}
extern "system" fn reading_ui_nav(_: *const Object, out: *mut u32) -> u8 {
    if !out.is_null() {
        // SAFETY: caller passes room for the state.
        unsafe { *out = 0 };
    }
    1
}
extern "system" fn device_get_info(_: *const Object) -> *const u8 {
    vinput_info().info.as_ptr()
}
extern "system" fn device_noop(_: *const Object) {}
extern "system" fn device_noop_hresult(_: *const Object) -> i32 {
    E_NOTIMPL
}
extern "system" fn device_false(_: *const Object, _a: usize, _b: usize, _c: usize) -> u8 {
    0
}
extern "system" fn device_get_status(_: *const Object) -> u32 {
    DEVICE_CONNECTED
}
extern "system" fn device_battery(_: *const Object, out: *mut BatteryState) {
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
    _kind: u32,
    _status: u32,
    _enumeration: u32,
    context: *mut c_void,
    callback: Option<DeviceCallback>,
    token: *mut u64,
) -> i32 {
    if !vinput() {
        note_missing("RegisterDeviceCallback");
        return E_NOTIMPL;
    }
    let value = 1u64;
    if !token.is_null() {
        // SAFETY: caller passes room for the token.
        unsafe { *token = value };
    }
    eprintln!(
        "VINPUT register-device -> connected pad (Start+A from 2 s) input_kind={_kind:#x} status={_status:#x} enumeration={_enumeration}"
    );
    if let Some(callback) = callback {
        deliver_device(callback, context, value);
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
    fn the_scripted_pad_presses_start_and_a_after_two_seconds() {
        assert_eq!(scripted_buttons(0), 0);
        assert_eq!(scripted_buttons(1999), 0);
        assert_eq!(scripted_buttons(2000), GAMEPAD_MENU | GAMEPAD_A);
        assert_eq!(scripted_buttons(600_000), GAMEPAD_MENU | GAMEPAD_A);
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
    fn the_vtables_have_the_reference_shapes() {
        let _ = device_object();
        let device = DEVICE_VTABLE.get().expect("device vtable");
        assert_eq!(device.len(), 22);
        assert_eq!(device[3], device_get_info as *const () as usize);
        assert_eq!(device[21], device_noop as *const () as usize);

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
    fn the_stream_advances_through_the_press_and_release() {
        let mut stream = Stream::new();
        stream.pump(0);
        assert_eq!((stream.current_seq(), stream.current_key_count()), (1, 0));
        stream.pump(1200);
        assert_eq!((stream.current_seq(), stream.current_key_count()), (1, 0));
        stream.pump(2000);
        assert_eq!((stream.current_seq(), stream.current_key_count()), (2, 2));
        stream.pump(2050);
        assert_eq!((stream.current_seq(), stream.current_key_count()), (3, 0));
        // Sequence numbers strictly advance across the 50 ms press.
        let seqs: Vec<u64> = stream.history.iter().map(|r| r.seq).collect();
        assert_eq!(seqs, vec![1, 2, 3]);
        // USB HID usages, not PS/2: Enter 0x28, Space 0x2C; W/A available.
        assert_eq!((HID_KEY_ENTER, HID_KEY_SPACE), (0x28, 0x2C));
        assert_eq!((HID_KEY_W, HID_KEY_A), (0x1A, 0x04));
    }

    #[test]
    fn a_late_reader_still_finds_the_down_and_up_in_history() {
        let mut stream = Stream::new();
        // First read after both transitions: the pump adds the initial reading
        // and both scripted states, so the whole 50 ms press is still reachable.
        stream.pump(3000);
        let counts: Vec<u32> = stream.history.iter().map(|r| r.key_count).collect();
        assert_eq!(counts, vec![0, 2, 0]);
        assert_eq!(stream.history.len(), 3);
        let seqs: Vec<u64> = stream.history.iter().map(|r| r.seq).collect();
        assert_eq!(seqs, vec![1, 2, 3]);
    }

    #[test]
    fn walking_forward_reaches_the_newest_then_stops() {
        let mut stream = Stream::new();
        stream.pump(2050);
        let first = &**stream.history.front().expect("first") as *const ReadingObject;
        let second = stream.next_ptr(first).expect("down");
        let third = stream.next_ptr(second).expect("up");
        // SAFETY: both pointers are live readings in the stream.
        assert_eq!(unsafe { (*second).key_count }, 2);
        assert_eq!(unsafe { (*third).key_count }, 0);
        assert!(stream.next_ptr(third).is_none());
        assert!(std::ptr::eq(third, stream.current_ptr().expect("current")));
        assert!(stream.previous_ptr(first).is_none());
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
        // SAFETY: reading the initialized fields of a plain repr(C) struct.
        let bytes =
            unsafe { std::slice::from_raw_parts((&key as *const KeyState).cast::<u8>(), 12) };
        assert_eq!(&bytes[0..4], &HID_KEY_ENTER.to_le_bytes());
        assert_eq!(&bytes[4..8], &0x0Du32.to_le_bytes());
        assert_eq!(bytes[8], VK_RETURN);
        assert_eq!(bytes[9], 0);
        assert_eq!(&bytes[10..12], &[0, 0]);
    }
}
