//! Live host input for the virtual pad (`RIPTIDE_VINPUT_LIVE`).
//!
//! The scripted pad in `gameinput` fabricates its presses on a timeline. This
//! module is the opt-in alternative: every reading merges three real sources
//! into one `GameInputGamepadState`-shaped snapshot.
//!
//! * XInput pads 0-3 (`xinput1_4.dll`, then `xinput9_1_0.dll`), which covers
//!   Xbox controllers and a DualShock 4 under DS4Windows or Steam.
//! * A DualShock 4 opened as a raw HID device (Sony vendor id, USB, Bluetooth
//!   and the 0x0BA0 dongle), read on its own thread.
//! * The keyboard, but only while the foreground window belongs to this
//!   process: the user plays other games while a background capture runs, so a
//!   key held in another window must never leak into the title.
//!
//! `sample` is called once per reading. Buttons are ORed; axes and triggers
//! keep the value of larger magnitude, so a stick pushed on one source is not
//! cancelled by a centred stick on another.

use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, SP_DEVICE_INTERFACE_DATA,
    SP_DEVICE_INTERFACE_DETAIL_DATA_W, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces,
    SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
};
use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HID_USAGE_GENERIC_GAMEPAD, HID_USAGE_PAGE_GENERIC, HIDD_ATTRIBUTES, HIDP_CAPS,
    HIDP_STATUS_SUCCESS, HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetHidGuid,
    HidD_GetPreparsedData, HidP_GetCaps,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_SUCCESS, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadFile,
};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LBUTTON, VK_LMENU, VK_RBUTTON, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use windows_sys::core::GUID;

use super::gameinput::{
    GAMEPAD_A, GAMEPAD_B, GAMEPAD_DPAD_DOWN, GAMEPAD_DPAD_LEFT, GAMEPAD_DPAD_RIGHT,
    GAMEPAD_DPAD_UP, GAMEPAD_LEFT_SHOULDER, GAMEPAD_LEFT_THUMBSTICK, GAMEPAD_MENU,
    GAMEPAD_RIGHT_SHOULDER, GAMEPAD_RIGHT_THUMBSTICK, GAMEPAD_VIEW, GAMEPAD_X, GAMEPAD_Y,
};

/// One pad snapshot in GameInput order. `left_y` and `right_y` are up-positive,
/// unlike the raw DS4 report's down-positive axis.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PadState {
    pub(crate) buttons: u32,
    pub(crate) left_trigger: f32,
    pub(crate) right_trigger: f32,
    pub(crate) left_x: f32,
    pub(crate) left_y: f32,
    pub(crate) right_x: f32,
    pub(crate) right_y: f32,
}

impl PadState {
    pub(crate) const ZERO: PadState = PadState {
        buttons: 0,
        left_trigger: 0.0,
        right_trigger: 0.0,
        left_x: 0.0,
        left_y: 0.0,
        right_x: 0.0,
        right_y: 0.0,
    };

    /// The six floats in the `GameInputGamepadState` field order.
    pub(crate) fn axes(&self) -> [f32; 6] {
        [
            self.left_trigger,
            self.right_trigger,
            self.left_x,
            self.left_y,
            self.right_x,
            self.right_y,
        ]
    }
}

/// Buttons add; axes and triggers keep the larger magnitude.
pub(crate) fn merge(a: PadState, b: PadState) -> PadState {
    PadState {
        buttons: a.buttons | b.buttons,
        left_trigger: a.left_trigger.max(b.left_trigger),
        right_trigger: a.right_trigger.max(b.right_trigger),
        left_x: max_magnitude(a.left_x, b.left_x),
        left_y: max_magnitude(a.left_y, b.left_y),
        right_x: max_magnitude(a.right_x, b.right_x),
        right_y: max_magnitude(a.right_y, b.right_y),
    }
}

fn max_magnitude(a: f32, b: f32) -> f32 {
    if a.abs() >= b.abs() { a } else { b }
}

// ---- Gates ------------------------------------------------------------------

/// `RIPTIDE_VINPUT_LIVE=1` enables live sources; absent or `0` keeps the
/// scripted-only behaviour byte for byte.
pub(crate) fn enabled() -> bool {
    enabled_for(std::env::var("RIPTIDE_VINPUT_LIVE").ok().as_deref())
}

fn enabled_for(value: Option<&str>) -> bool {
    value.is_some_and(|value| {
        let value = value.trim();
        value == "1" || value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("yes")
    })
}

/// Scripted presses stay in charge unless live input is on; with live input on
/// they are suppressed unless a walk script was requested too, so a recording
/// can still drive the menus while the user holds the pad.
pub(crate) fn scripted_allowed() -> bool {
    scripted_allowed_for(
        enabled(),
        std::env::var_os("RIPTIDE_VINPUT_WALK_FROM").is_some()
            || std::env::var_os("RIPTIDE_VINPUT_WALK_SEQ").is_some(),
    )
}

fn scripted_allowed_for(live: bool, walk: bool) -> bool {
    !live || walk
}

/// The snapshot every reading merges. Off unless `RIPTIDE_VINPUT_LIVE` is set,
/// so the scripted path never touches a host device.
pub(crate) fn sample() -> PadState {
    if !enabled() {
        return PadState::ZERO;
    }
    ensure_ds4_reader();
    let state = merge(xinput_sample(), ds4_latest());
    merge(state, keyboard_sample())
}

// ---- DualShock 4 HID report -------------------------------------------------

/// Sony's vendor id and the DualShock 4 product ids: USB, the newer USB/BT
/// revision, and the 0x0BA0 wireless dongle.
const SONY_VENDOR: u16 = 0x054C;
const DS4_PRODUCTS: [u16; 3] = [0x05C4, 0x09CC, 0x0BA0];

fn parse_ds4_report(report: &[u8]) -> Option<PadState> {
    // USB input report 0x01 starts its payload at byte 1; the Bluetooth report
    // 0x11 repeats it two bytes later (report id, 0xC0/0x0A, sequence).
    let base = match report.first()? {
        0x01 => 1usize,
        0x11 => 3usize,
        _ => return None,
    };
    if report.len() < base + 9 {
        return None;
    }
    let face = report[base + 4];
    let system = report[base + 5];
    let mut buttons = hat_buttons(face & 0x0F);
    if face & 0x10 != 0 {
        buttons |= GAMEPAD_X; // Square
    }
    if face & 0x20 != 0 {
        buttons |= GAMEPAD_A; // Cross
    }
    if face & 0x40 != 0 {
        buttons |= GAMEPAD_B; // Circle
    }
    if face & 0x80 != 0 {
        buttons |= GAMEPAD_Y; // Triangle
    }
    if system & 0x01 != 0 {
        buttons |= GAMEPAD_LEFT_SHOULDER; // L1
    }
    if system & 0x02 != 0 {
        buttons |= GAMEPAD_RIGHT_SHOULDER; // R1
    }
    if system & 0x10 != 0 {
        buttons |= GAMEPAD_VIEW; // Share
    }
    if system & 0x20 != 0 {
        buttons |= GAMEPAD_MENU; // Options
    }
    if system & 0x40 != 0 {
        buttons |= GAMEPAD_LEFT_THUMBSTICK; // L3
    }
    if system & 0x80 != 0 {
        buttons |= GAMEPAD_RIGHT_THUMBSTICK; // R3
    }
    Some(PadState {
        buttons,
        left_trigger: unit(report[base + 7]),
        right_trigger: unit(report[base + 8]),
        left_x: centred(report[base]),
        // The DS4 reports Y down-positive; GameInput's stick is up-positive.
        left_y: -centred(report[base + 1]),
        right_x: centred(report[base + 2]),
        right_y: -centred(report[base + 3]),
    })
}

/// The low nibble of the face-button byte is a 0-7 hat (clockwise from up),
/// with 8 meaning centred.
fn hat_buttons(hat: u8) -> u32 {
    match hat {
        0 => GAMEPAD_DPAD_UP,
        1 => GAMEPAD_DPAD_UP | GAMEPAD_DPAD_RIGHT,
        2 => GAMEPAD_DPAD_RIGHT,
        3 => GAMEPAD_DPAD_RIGHT | GAMEPAD_DPAD_DOWN,
        4 => GAMEPAD_DPAD_DOWN,
        5 => GAMEPAD_DPAD_DOWN | GAMEPAD_DPAD_LEFT,
        6 => GAMEPAD_DPAD_LEFT,
        7 => GAMEPAD_DPAD_LEFT | GAMEPAD_DPAD_UP,
        _ => 0,
    }
}

/// 128 is centre over a 0..255 range; endpoints clamp to exactly +-1.
fn centred(value: u8) -> f32 {
    ((f32::from(value) - 128.0) / 127.0).clamp(-1.0, 1.0)
}

fn unit(value: u8) -> f32 {
    f32::from(value) / 255.0
}

static DS4_STATE: Mutex<PadState> = Mutex::new(PadState::ZERO);

fn ds4_latest() -> PadState {
    *DS4_STATE.lock().unwrap_or_else(|error| error.into_inner())
}

fn ds4_store(state: PadState) {
    *DS4_STATE.lock().unwrap_or_else(|error| error.into_inner()) = state;
}

fn ensure_ds4_reader() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let reader = std::thread::Builder::new()
            .name("riptide-ds4".into())
            .spawn(ds4_reader);
        if let Err(error) = reader {
            eprintln!("VINPUT live: DS4 reader thread did not start: {error}");
        }
    });
}

/// Hot-plug: with no open device the scan repeats every 2 s; a read failure
/// drops the handle and the same scan picks the pad up again.
fn ds4_reader() {
    loop {
        if let Some((device, report_len)) = open_ds4() {
            eprintln!("VINPUT live: DS4 HID open, {report_len}-byte reports");
            read_ds4(device, report_len);
            // SAFETY: `device` came from CreateFileW and is closed once here.
            unsafe {
                CloseHandle(device);
            }
        }
        ds4_store(PadState::ZERO);
        std::thread::sleep(Duration::from_secs(2));
    }
}

fn read_ds4(device: HANDLE, report_len: usize) {
    let mut buffer = vec![0u8; report_len];
    loop {
        let mut read = 0u32;
        // SAFETY: the buffer owns `report_len` bytes and the handle is open.
        let ok = unsafe {
            ReadFile(
                device,
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                &mut read,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || read == 0 {
            eprintln!("VINPUT live: DS4 HID read ended");
            return;
        }
        if let Some(state) = parse_ds4_report(&buffer[..read as usize]) {
            ds4_store(state);
        }
    }
}

fn open_ds4() -> Option<(HANDLE, usize)> {
    let mut guid = GUID::from_u128(0);
    // SAFETY: writes the 16-byte HID interface class GUID.
    unsafe {
        HidD_GetHidGuid(&mut guid);
    }
    // SAFETY: the class GUID and flags are valid; a null parent window is allowed.
    let enumeration = unsafe {
        SetupDiGetClassDevsW(
            &guid,
            std::ptr::null(),
            std::ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    };
    // HDEVINFO is an isize; -1 is INVALID_HANDLE_VALUE.
    if enumeration == INVALID_HANDLE_VALUE as isize {
        return None;
    }
    let mut index = 0u32;
    loop {
        let mut interface = SP_DEVICE_INTERFACE_DATA {
            cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
            InterfaceClassGuid: guid,
            Flags: 0,
            Reserved: 0,
        };
        // SAFETY: `enumeration` is live and the interface struct is sized.
        let found = unsafe {
            SetupDiEnumDeviceInterfaces(enumeration, std::ptr::null(), &guid, index, &mut interface)
        };
        if found == 0 {
            break;
        }
        index += 1;
        if let Some(device) = open_interface(enumeration, &interface) {
            // SAFETY: the enumeration set was created above.
            unsafe {
                SetupDiDestroyDeviceInfoList(enumeration);
            }
            return Some(device);
        }
    }
    // SAFETY: the enumeration set was created above.
    unsafe {
        SetupDiDestroyDeviceInfoList(enumeration);
    }
    None
}

fn open_interface(
    enumeration: isize,
    interface: &SP_DEVICE_INTERFACE_DATA,
) -> Option<(HANDLE, usize)> {
    let mut required = 0u32;
    // SAFETY: the first call only asks for the required buffer size.
    unsafe {
        SetupDiGetDeviceInterfaceDetailW(
            enumeration,
            interface,
            std::ptr::null_mut(),
            0,
            &mut required,
            std::ptr::null_mut(),
        );
    }
    if required == 0 {
        return None;
    }
    // Word-aligned so the detail header can be addressed as its struct.
    let mut detail = vec![0u32; required.div_ceil(4) as usize];
    let detail_ptr = detail
        .as_mut_ptr()
        .cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
    // SAFETY: the buffer holds the header plus the variable-length path.
    unsafe {
        (*detail_ptr).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
    }
    // SAFETY: same buffer and interface; the API writes the path.
    let ok = unsafe {
        SetupDiGetDeviceInterfaceDetailW(
            enumeration,
            interface,
            detail_ptr,
            required,
            &mut required,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    // SAFETY: `detail_ptr` starts the buffer and DevicePath is NUL-terminated.
    let path = unsafe { std::ptr::addr_of!((*detail_ptr).DevicePath).cast::<u16>() };
    // SAFETY: `path` is a valid NUL-terminated device interface path.
    let device = unsafe {
        CreateFileW(
            path,
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if device == INVALID_HANDLE_VALUE {
        return None;
    }
    match ds4_report_length(device) {
        Some(report_len) => Some((device, report_len)),
        None => {
            // SAFETY: opened just above and not handed out.
            unsafe {
                CloseHandle(device);
            }
            None
        }
    }
}

/// The report length for a DualShock 4, or `None` for any other HID device.
fn ds4_report_length(device: HANDLE) -> Option<usize> {
    let mut attributes = HIDD_ATTRIBUTES {
        Size: std::mem::size_of::<HIDD_ATTRIBUTES>() as u32,
        VendorID: 0,
        ProductID: 0,
        VersionNumber: 0,
    };
    // SAFETY: the handle is an open HID device and the struct is sized.
    let attributes_ok = unsafe { HidD_GetAttributes(device, &mut attributes) };
    if !attributes_ok
        || attributes.VendorID != SONY_VENDOR
        || !DS4_PRODUCTS.contains(&attributes.ProductID)
    {
        return None;
    }
    let mut preparsed: isize = 0;
    // SAFETY: the handle is open; the call allocates the preparsed data.
    let preparsed_ok = unsafe { HidD_GetPreparsedData(device, &mut preparsed) };
    if !preparsed_ok || preparsed == 0 {
        return None;
    }
    // SAFETY: HIDP_CAPS is plain data and zero is a valid initial value.
    let mut caps: HIDP_CAPS = unsafe { std::mem::zeroed() };
    // SAFETY: `preparsed` was returned by HidD_GetPreparsedData.
    let status = unsafe { HidP_GetCaps(preparsed, &mut caps) };
    // SAFETY: `preparsed` came from HidD_GetPreparsedData.
    unsafe {
        HidD_FreePreparsedData(preparsed);
    }
    if status != HIDP_STATUS_SUCCESS
        || caps.UsagePage != HID_USAGE_PAGE_GENERIC
        || caps.Usage != HID_USAGE_GENERIC_GAMEPAD
    {
        return None;
    }
    // USB reports are 64 bytes, Bluetooth 78; never read less than a USB report.
    Some(usize::from(caps.InputReportByteLength).max(64))
}

// ---- XInput -----------------------------------------------------------------

/// `XINPUT_GAMEPAD` with the packet number left out; the field order matches
/// the Windows structure, so a returned `XINPUT_STATE` can be read through it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct XInputGamepad {
    pub(crate) buttons: u16,
    pub(crate) left_trigger: u8,
    pub(crate) right_trigger: u8,
    pub(crate) thumb_lx: i16,
    pub(crate) thumb_ly: i16,
    pub(crate) thumb_rx: i16,
    pub(crate) thumb_ry: i16,
}

#[repr(C)]
struct XInputState {
    #[allow(dead_code)] // the packet number is part of the ABI, not of the snapshot
    packet_number: u32,
    gamepad: XInputGamepad,
}

type XInputGetState = unsafe extern "system" fn(u32, *mut XInputState) -> u32;

struct XInput {
    get_state: XInputGetState,
}

const XINPUT_LEFT_DEADZONE: i16 = 7849;
const XINPUT_RIGHT_DEADZONE: i16 = 8689;
const XINPUT_TRIGGER_THRESHOLD: u8 = 30;

fn xinput_to_pad(pad: &XInputGamepad) -> PadState {
    const MAP: [(u16, u32); 10] = [
        (0x0001, GAMEPAD_DPAD_UP),
        (0x0002, GAMEPAD_DPAD_DOWN),
        (0x0004, GAMEPAD_DPAD_LEFT),
        (0x0008, GAMEPAD_DPAD_RIGHT),
        (0x0010, GAMEPAD_MENU), // START
        (0x0020, GAMEPAD_VIEW), // BACK
        (0x0040, GAMEPAD_LEFT_THUMBSTICK),
        (0x0080, GAMEPAD_RIGHT_THUMBSTICK),
        (0x0100, GAMEPAD_LEFT_SHOULDER),
        (0x0200, GAMEPAD_RIGHT_SHOULDER),
    ];
    let mut buttons = 0u32;
    for (mask, bit) in MAP {
        if pad.buttons & mask != 0 {
            buttons |= bit;
        }
    }
    if pad.buttons & 0x1000 != 0 {
        buttons |= GAMEPAD_A;
    }
    if pad.buttons & 0x2000 != 0 {
        buttons |= GAMEPAD_B;
    }
    if pad.buttons & 0x4000 != 0 {
        buttons |= GAMEPAD_X;
    }
    if pad.buttons & 0x8000 != 0 {
        buttons |= GAMEPAD_Y;
    }
    PadState {
        buttons,
        left_trigger: xinput_trigger(pad.left_trigger),
        right_trigger: xinput_trigger(pad.right_trigger),
        left_x: xinput_axis(pad.thumb_lx, XINPUT_LEFT_DEADZONE),
        left_y: xinput_axis(pad.thumb_ly, XINPUT_LEFT_DEADZONE),
        right_x: xinput_axis(pad.thumb_rx, XINPUT_RIGHT_DEADZONE),
        right_y: xinput_axis(pad.thumb_ry, XINPUT_RIGHT_DEADZONE),
    }
}

/// Inside the deadzone the axis reads zero; beyond it the remaining travel is
/// rescaled to the full -1..1 range, so a small push is still a small value.
fn xinput_axis(value: i16, deadzone: i16) -> f32 {
    let value = f32::from(value);
    let deadzone = f32::from(deadzone);
    if value.abs() <= deadzone {
        return 0.0;
    }
    ((value.abs() - deadzone) / (32767.0 - deadzone) * value.signum()).clamp(-1.0, 1.0)
}

fn xinput_trigger(value: u8) -> f32 {
    if value <= XINPUT_TRIGGER_THRESHOLD {
        return 0.0;
    }
    (f32::from(value - XINPUT_TRIGGER_THRESHOLD) / f32::from(255 - XINPUT_TRIGGER_THRESHOLD))
        .clamp(0.0, 1.0)
}

fn xinput() -> Option<&'static XInput> {
    static XINPUT: OnceLock<Option<XInput>> = OnceLock::new();
    XINPUT.get_or_init(load_xinput).as_ref()
}

fn load_xinput() -> Option<XInput> {
    for dll in ["xinput1_4.dll", "xinput9_1_0.dll"] {
        let wide: Vec<u16> = dll.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is NUL-terminated and outlives the call.
        let module = unsafe { LoadLibraryW(wide.as_ptr()) };
        if module.is_null() {
            continue;
        }
        // SAFETY: `module` is loaded and the symbol name is NUL-terminated.
        let Some(proc) = (unsafe { GetProcAddress(module, c"XInputGetState".as_ptr().cast()) })
        else {
            continue;
        };
        // SAFETY: the address is XInputGetState from the loaded module's table.
        let get_state: XInputGetState = unsafe { std::mem::transmute(proc) };
        return Some(XInput { get_state });
    }
    None
}

fn xinput_sample() -> PadState {
    let Some(xinput) = xinput() else {
        return PadState::ZERO;
    };
    let mut merged = PadState::ZERO;
    for index in 0..4u32 {
        let mut state = XInputState {
            packet_number: 0,
            gamepad: XInputGamepad::default(),
        };
        // SAFETY: the pointer came from xinput's export table and `state` is
        // a full XINPUT_STATE.
        let result = unsafe { (xinput.get_state)(index, &mut state) };
        if result == ERROR_SUCCESS {
            merged = merge(merged, xinput_to_pad(&state.gamepad));
        }
    }
    merged
}

// ---- Keyboard ---------------------------------------------------------------

/// Windows virtual-key codes for the keys the virtual pad reads.
const LIVE_KEYS: [i32; 28] = [
    VK_LBUTTON as i32,
    VK_RBUTTON as i32,
    0x08, // Backspace
    0x09, // Tab
    0x0D, // Enter
    VK_SHIFT as i32,
    VK_CONTROL as i32,
    VK_LMENU as i32,
    0x1B, // Escape
    0x20, // Space
    0x25, // Left arrow
    0x26, // Up arrow
    0x27, // Right arrow
    0x28, // Down arrow
    b'W' as i32,
    b'A' as i32,
    b'S' as i32,
    b'D' as i32,
    b'I' as i32,
    b'J' as i32,
    b'K' as i32,
    b'L' as i32,
    b'E' as i32,
    b'Q' as i32,
    b'Z' as i32,
    b'C' as i32,
    b'P' as i32,
    b'V' as i32,
];

fn keyboard_sample() -> PadState {
    if !foreground_is_ours() {
        return PadState::ZERO;
    }
    let mut down = [false; 256];
    for key in LIVE_KEYS {
        // SAFETY: GetAsyncKeyState takes a virtual-key code and only reads.
        down[key as usize] = unsafe { GetAsyncKeyState(key) } as u16 & 0x8000 != 0;
    }
    keyboard_to_pad(&down)
}

/// Input is only read while this process owns the foreground window: the user
/// plays other games while a background capture runs.
fn foreground_is_ours() -> bool {
    // SAFETY: both calls take plain handles and only read the window's owner.
    unsafe {
        let window = GetForegroundWindow();
        if window.is_null() {
            return false;
        }
        let mut process = 0u32;
        GetWindowThreadProcessId(window, &mut process);
        process == GetCurrentProcessId()
    }
}

fn keyboard_to_pad(down: &[bool; 256]) -> PadState {
    let mut buttons = 0u32;
    for (key, bit) in [
        (0x26usize, GAMEPAD_DPAD_UP),
        (0x28, GAMEPAD_DPAD_DOWN),
        (0x25, GAMEPAD_DPAD_LEFT),
        (0x27, GAMEPAD_DPAD_RIGHT),
        (0x0D, GAMEPAD_A), // Enter
        (0x20, GAMEPAD_A), // Space
        (0x1B, GAMEPAD_B), // Escape
        (0x08, GAMEPAD_B), // Backspace
        (b'E' as usize, GAMEPAD_X),
        (b'Q' as usize, GAMEPAD_Y),
        (b'Z' as usize, GAMEPAD_LEFT_SHOULDER),
        (b'C' as usize, GAMEPAD_RIGHT_SHOULDER),
        (0x09, GAMEPAD_VIEW), // Tab
        (b'P' as usize, GAMEPAD_MENU),
        (VK_LMENU as usize, GAMEPAD_LEFT_THUMBSTICK),
        (b'V' as usize, GAMEPAD_RIGHT_THUMBSTICK),
    ] {
        if down[key] {
            buttons |= bit;
        }
    }
    PadState {
        buttons,
        left_trigger: held_any(down, VK_SHIFT as usize, VK_RBUTTON as usize),
        right_trigger: held_any(down, VK_CONTROL as usize, VK_LBUTTON as usize),
        left_x: axis_from_keys(down, b'A' as usize, b'D' as usize),
        left_y: axis_from_keys(down, b'S' as usize, b'W' as usize),
        right_x: axis_from_keys(down, b'J' as usize, b'L' as usize),
        right_y: axis_from_keys(down, b'K' as usize, b'I' as usize),
    }
}

fn held_any(down: &[bool; 256], first: usize, second: usize) -> f32 {
    if down[first] || down[second] {
        1.0
    } else {
        0.0
    }
}

fn axis_from_keys(down: &[bool; 256], negative: usize, positive: usize) -> f32 {
    f32::from(u8::from(down[positive])) - f32::from(u8::from(down[negative]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usb_report() -> [u8; 64] {
        let mut report = [0u8; 64];
        report[0] = 0x01;
        // Sticks: left full right/down, right full left/up.
        report[1] = 255;
        report[2] = 255;
        report[3] = 0;
        report[4] = 0;
        // Hat centred, Cross.
        report[5] = 0x08 | 0x20;
        // L1 and R3.
        report[6] = 0x01 | 0x80;
        // L2 full, R2 one fifth.
        report[8] = 255;
        report[9] = 51;
        report
    }

    #[test]
    fn a_usb_report_maps_the_pad_fields() {
        let state = parse_ds4_report(&usb_report()).expect("USB report 0x01");
        assert_eq!(
            state.buttons,
            GAMEPAD_A | GAMEPAD_LEFT_SHOULDER | GAMEPAD_RIGHT_THUMBSTICK
        );
        assert_eq!(state.left_x, 1.0);
        assert_eq!(
            state.left_y, -1.0,
            "raw Y is down-positive, GameInput is up"
        );
        assert_eq!(state.right_x, -1.0);
        assert_eq!(state.right_y, 1.0);
        assert_eq!(state.left_trigger, 1.0);
        assert!((state.right_trigger - 0.2).abs() < 1e-6);
    }

    #[test]
    fn a_bluetooth_report_is_the_usb_layout_shifted_by_two() {
        let mut report = [0u8; 78];
        report[0] = 0x11;
        report[1] = 0xC0;
        report[2] = 0x02;
        report[3..12].copy_from_slice(&usb_report()[1..10]);
        let state = parse_ds4_report(&report).expect("Bluetooth report 0x11");
        assert_eq!(
            state.buttons,
            GAMEPAD_A | GAMEPAD_LEFT_SHOULDER | GAMEPAD_RIGHT_THUMBSTICK
        );
        assert_eq!(state.left_x, 1.0);
        assert_eq!(state.left_y, -1.0);
        assert_eq!(state.left_trigger, 1.0);
        assert!((state.right_trigger - 0.2).abs() < 1e-6);
    }

    #[test]
    fn the_hat_maps_to_dpad_bits_including_diagonals() {
        let expected = [
            GAMEPAD_DPAD_UP,
            GAMEPAD_DPAD_UP | GAMEPAD_DPAD_RIGHT,
            GAMEPAD_DPAD_RIGHT,
            GAMEPAD_DPAD_RIGHT | GAMEPAD_DPAD_DOWN,
            GAMEPAD_DPAD_DOWN,
            GAMEPAD_DPAD_DOWN | GAMEPAD_DPAD_LEFT,
            GAMEPAD_DPAD_LEFT,
            GAMEPAD_DPAD_LEFT | GAMEPAD_DPAD_UP,
            0,
        ];
        for (hat, bits) in expected.iter().enumerate() {
            let mut report = usb_report();
            report[5] = hat as u8;
            let state = parse_ds4_report(&report).expect("hat report");
            assert_eq!(state.buttons & 0x3C0, *bits, "hat {hat}");
        }
    }

    #[test]
    fn face_and_system_buttons_map_to_the_gameinput_bits() {
        let cases: [(u8, u8, u32); 8] = [
            (0x10, 0x00, GAMEPAD_X), // Square
            (0x20, 0x00, GAMEPAD_A), // Cross
            (0x40, 0x00, GAMEPAD_B), // Circle
            (0x80, 0x00, GAMEPAD_Y), // Triangle
            (0x00, 0x02, GAMEPAD_RIGHT_SHOULDER),
            (0x00, 0x10, GAMEPAD_VIEW), // Share
            (0x00, 0x20, GAMEPAD_MENU), // Options
            (0x00, 0x40, GAMEPAD_LEFT_THUMBSTICK),
        ];
        for (face, system, bits) in cases {
            let mut report = usb_report();
            report[5] = 0x08;
            report[6] = 0;
            report[5] |= face;
            report[6] |= system;
            let state = parse_ds4_report(&report).expect("button report");
            assert_eq!(
                state.buttons & bits,
                bits,
                "face {face:#x} system {system:#x}"
            );
        }
    }

    #[test]
    fn a_short_or_unknown_report_is_ignored() {
        assert!(parse_ds4_report(&[]).is_none());
        assert!(parse_ds4_report(&[0x01, 0, 0, 0]).is_none());
        assert!(parse_ds4_report(&[0x02; 64]).is_none());
    }

    #[test]
    fn xinput_buttons_map_to_the_gameinput_bits() {
        let cases: [(u16, u32); 12] = [
            (0x0001, GAMEPAD_DPAD_UP),
            (0x0002, GAMEPAD_DPAD_DOWN),
            (0x0004, GAMEPAD_DPAD_LEFT),
            (0x0008, GAMEPAD_DPAD_RIGHT),
            (0x0010, GAMEPAD_MENU),
            (0x0020, GAMEPAD_VIEW),
            (0x0040, GAMEPAD_LEFT_THUMBSTICK),
            (0x0080, GAMEPAD_RIGHT_THUMBSTICK),
            (0x0100, GAMEPAD_LEFT_SHOULDER),
            (0x0200, GAMEPAD_RIGHT_SHOULDER),
            (0x1000, GAMEPAD_A),
            (0x2000, GAMEPAD_B),
        ];
        for (xinput, bits) in cases {
            let pad = XInputGamepad {
                buttons: xinput,
                ..XInputGamepad::default()
            };
            assert_eq!(xinput_to_pad(&pad).buttons, bits, "xinput {xinput:#x}");
        }
        let face = XInputGamepad {
            buttons: 0x4000 | 0x8000,
            ..XInputGamepad::default()
        };
        assert_eq!(xinput_to_pad(&face).buttons, GAMEPAD_X | GAMEPAD_Y);
    }

    #[test]
    fn xinput_sticks_apply_their_deadzones() {
        let centred = XInputGamepad {
            thumb_lx: 7849,
            thumb_ly: -7849,
            thumb_rx: 8689,
            thumb_ry: -8689,
            ..XInputGamepad::default()
        };
        assert_eq!(xinput_to_pad(&centred), PadState::ZERO, "inside deadzones");

        let right_deadzone = XInputGamepad {
            thumb_rx: 8000,
            ..XInputGamepad::default()
        };
        assert_eq!(xinput_to_pad(&right_deadzone).right_x, 0.0);
        assert!(xinput_to_pad(&right_deadzone).left_x == 0.0);

        let full = XInputGamepad {
            thumb_lx: 32767,
            thumb_ly: -32767,
            ..XInputGamepad::default()
        };
        let state = xinput_to_pad(&full);
        assert_eq!((state.left_x, state.left_y), (1.0, -1.0));

        let half = XInputGamepad {
            thumb_lx: 7849 + (32767 - 7849) / 2,
            ..XInputGamepad::default()
        };
        let x = xinput_to_pad(&half).left_x;
        assert!((x - 0.5).abs() < 1e-3, "rescaled past the deadzone: {x}");
    }

    #[test]
    fn xinput_triggers_apply_the_threshold() {
        for value in [0u8, 1, 30] {
            let pad = XInputGamepad {
                left_trigger: 0,
                right_trigger: value,
                ..XInputGamepad::default()
            };
            assert_eq!(xinput_to_pad(&pad).right_trigger, 0.0, "value {value}");
        }
        let pressed = XInputGamepad {
            right_trigger: 255,
            ..XInputGamepad::default()
        };
        assert_eq!(xinput_to_pad(&pressed).right_trigger, 1.0);
    }

    #[test]
    fn keyboard_keys_map_to_the_pad() {
        let mut down = [false; 256];
        for key in [
            b'W' as usize,
            b'D' as usize,
            VK_UP,
            VK_RIGHT,
            b'I' as usize,
            b'L' as usize,
            VK_RETURN,
            b'Q' as usize,
            b'Z' as usize,
            VK_SHIFT,
            VK_LBUTTON,
            VK_TAB,
            VK_LMENU,
            b'V' as usize,
        ] {
            down[key] = true;
        }
        let state = keyboard_to_pad(&down);
        assert_eq!(state.left_x, 1.0);
        assert_eq!(state.left_y, 1.0);
        assert_eq!(state.right_x, 1.0);
        assert_eq!(state.right_y, 1.0);
        assert_eq!(
            state.buttons,
            GAMEPAD_DPAD_UP
                | GAMEPAD_DPAD_RIGHT
                | GAMEPAD_A
                | GAMEPAD_Y
                | GAMEPAD_LEFT_SHOULDER
                | GAMEPAD_VIEW
                | GAMEPAD_LEFT_THUMBSTICK
                | GAMEPAD_RIGHT_THUMBSTICK
        );
        assert_eq!(state.left_trigger, 1.0);
        assert_eq!(state.right_trigger, 1.0);
    }

    #[test]
    fn keyboard_stick_axes_cancel_opposite_keys() {
        let mut down = [false; 256];
        down[b'A' as usize] = true;
        down[b'D' as usize] = true;
        down[b'W' as usize] = true;
        down[b'S' as usize] = true;
        assert_eq!(keyboard_to_pad(&down), PadState::ZERO);
        let mut down = [false; 256];
        down[b'S' as usize] = true;
        assert_eq!(keyboard_to_pad(&down).left_y, -1.0);
    }

    #[test]
    fn merge_ors_buttons_and_keeps_the_larger_magnitude() {
        let pressed = PadState {
            buttons: GAMEPAD_A | GAMEPAD_DPAD_UP,
            left_trigger: 0.25,
            right_trigger: 0.9,
            left_x: -0.7,
            left_y: -0.9,
            right_x: 0.3,
            right_y: 0.0,
        };
        let held = PadState {
            buttons: GAMEPAD_B | GAMEPAD_DPAD_UP,
            left_trigger: 0.5,
            right_trigger: 0.1,
            left_x: 0.4,
            left_y: 0.2,
            right_x: -0.8,
            right_y: 0.0,
        };
        let merged = merge(pressed, held);
        assert_eq!(merged.buttons, GAMEPAD_A | GAMEPAD_B | GAMEPAD_DPAD_UP);
        assert_eq!(merged.left_trigger, 0.5);
        assert_eq!(merged.right_trigger, 0.9);
        assert_eq!(merged.left_x, -0.7);
        assert_eq!(merged.left_y, -0.9);
        assert_eq!(merged.right_x, -0.8);
        assert_eq!(merged.right_y, 0.0);
    }

    #[test]
    fn the_live_and_scripted_gates_are_opt_in() {
        assert!(!enabled_for(None));
        assert!(!enabled_for(Some("0")));
        assert!(enabled_for(Some("1")));
        assert!(!scripted_allowed_for(true, false));
        assert!(scripted_allowed_for(true, true));
        assert!(scripted_allowed_for(false, false));
    }

    // Windows virtual-key codes, used by the keyboard tests.
    const VK_LBUTTON: usize = 0x01;
    const VK_SHIFT: usize = 0x10;
    const VK_TAB: usize = 0x09;
    const VK_RETURN: usize = 0x0D;
    const VK_LMENU: usize = 0xA4;
    const VK_UP: usize = 0x26;
    const VK_RIGHT: usize = 0x27;
}
