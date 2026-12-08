//! `XCRDAPI.dll`: the console DirectStorage factory, queues and status arrays.
//! One worker reads host files and writes CPU memory. Unsupported request kinds
//! fail by name. The factory ABI follows the reference translator's
//! `dstorage.rs:38-64, 261-278`.

use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_void};
use std::fs::File;
use std::io::Read as _;
use std::os::windows::fs::FileExt;
use std::os::windows::io::FromRawHandle;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};

use riptide_bcpack::{TABLES_SIZE, Tables};
use windows_sys::Win32::Foundation::{ERROR_HANDLE_EOF, GENERIC_READ, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, OPEN_EXISTING};
use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;

use super::text::{MAX_TEXT_UNITS, wide_text};
use super::xasync::{E_ABORT, E_PENDING};
use super::{HleExport, HleModule};

pub const S_OK: i32 = 0;
pub const E_INVALIDARG: i32 = 0x8007_0057_u32 as i32;
pub const E_NOINTERFACE: i32 = 0x8000_4002_u32 as i32;
pub const E_NOTIMPL: i32 = 0x8000_4001_u32 as i32;
const E_OUTOFMEMORY: i32 = 0x8007_000e_u32 as i32;
const END_OF_FILE: i32 = 0x8007_0026_u32 as i32;
const INVALID_DATA: i32 = 0x8007_000d_u32 as i32;
const SLOTS: usize = 16;

fn content_trace() -> bool {
    std::env::var_os("RIPTIDE_CONTENT_TRACE").is_some()
}

fn compression_label(compression: &Compression) -> String {
    match compression {
        Compression::None => "none".to_owned(),
        Compression::Zlib => "zlib".to_owned(),
        Compression::BcPack {
            format,
            intermediate_size,
        } => format!("bcpack{format}/intermediate={intermediate_size:?}"),
    }
}

// Uncapped aggregates for the content-chain question (`RIPTIDE_CONTENT_TRACE`).
static ENQ: AtomicU64 = AtomicU64::new(0);
static ENQ_ERR: AtomicU64 = AtomicU64::new(0);
static SRC_BYTES: AtomicU64 = AtomicU64::new(0);
static DST_BYTES: AtomicU64 = AtomicU64::new(0);
static LARGEST: AtomicU64 = AtomicU64::new(0);
static SHADER_COUNT: AtomicU64 = AtomicU64::new(0);
static SMALL_COUNT: AtomicU64 = AtomicU64::new(0);
static MID_COUNT: AtomicU64 = AtomicU64::new(0);
static OTHER_COUNT: AtomicU64 = AtomicU64::new(0);
static SHADER_BYTES: AtomicU64 = AtomicU64::new(0);
static SMALL_BYTES: AtomicU64 = AtomicU64::new(0);
static MID_BYTES: AtomicU64 = AtomicU64::new(0);
static OTHER_BYTES: AtomicU64 = AtomicU64::new(0);
static SUBMITS: AtomicU64 = AtomicU64::new(0);
static MAX_BATCH: AtomicU64 = AtomicU64::new(0);
static COMPLETE_OK: AtomicU64 = AtomicU64::new(0);
static COMPLETE_PENDING: AtomicU64 = AtomicU64::new(0);
static COMPLETE_ERR: AtomicU64 = AtomicU64::new(0);

fn log_content_agg(tag: &str) {
    if !content_trace() {
        return;
    }
    eprintln!(
        "CONTENT-AGG tag={tag} enqueues={} enqueue_err={} source_bytes={} dest_bytes={} largest={} \
off=[shader={}/{}B small={}/{}B mid={}/{}B other={}/{}B] submits={} max_batch={} \
complete=[ok={} pending={} err={}]",
        ENQ.load(Ordering::Relaxed),
        ENQ_ERR.load(Ordering::Relaxed),
        SRC_BYTES.load(Ordering::Relaxed),
        DST_BYTES.load(Ordering::Relaxed),
        LARGEST.load(Ordering::Relaxed),
        SHADER_COUNT.load(Ordering::Relaxed),
        SHADER_BYTES.load(Ordering::Relaxed),
        SMALL_COUNT.load(Ordering::Relaxed),
        SMALL_BYTES.load(Ordering::Relaxed),
        MID_COUNT.load(Ordering::Relaxed),
        MID_BYTES.load(Ordering::Relaxed),
        OTHER_COUNT.load(Ordering::Relaxed),
        OTHER_BYTES.load(Ordering::Relaxed),
        SUBMITS.load(Ordering::Relaxed),
        MAX_BATCH.load(Ordering::Relaxed),
        COMPLETE_OK.load(Ordering::Relaxed),
        COMPLETE_PENDING.load(Ordering::Relaxed),
        COMPLETE_ERR.load(Ordering::Relaxed)
    );
}

fn content_agg_tick() {
    static START: OnceLock<()> = OnceLock::new();
    START.get_or_init(|| {
        if !content_trace() {
            return;
        }
        std::thread::spawn(|| {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
                log_content_agg("tick");
            }
        });
    });
}

/// The factory interface the title asks for.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const FACTORY: Guid = Guid {
    data1: 0x6295_9d11,
    data2: 0xd45f,
    data3: 0x4884,
    data4: [0xa0, 0xa3, 0xf7, 0x86, 0x2e, 0xa2, 0x43, 0xae],
};

impl std::fmt::Display for Guid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let d = self.data4;
        write!(
            f,
            "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            self.data1, self.data2, self.data3, d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]
        )
    }
}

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
type Slot = (&'static str, u8, Option<Guid>);
type Missing = (&'static str, Option<u64>);
static CALLED: Mutex<Option<HashSet<Slot>>> = Mutex::new(None);
static MISSING: Mutex<Option<HashSet<Missing>>> = Mutex::new(None);
static STAGING_SIZE: AtomicU32 = AtomicU32::new(0);

type Out = *mut *mut c_void;

fn caller() -> String {
    // Include enough frames for the request decoder and log helpers in debug builds.
    let mut frames = [std::ptr::null_mut(); 12];
    // SAFETY: this buffer has room for the requested number of stack frames.
    let count = unsafe {
        RtlCaptureStackBackTrace(
            0,
            frames.len() as u32,
            frames.as_mut_ptr(),
            std::ptr::null_mut(),
        )
    };
    for frame in &frames[..count as usize] {
        let from = crate::boot::describe(*frame as usize);
        if !from.starts_with("0x") {
            return from;
        }
    }
    "unknown".into()
}

#[inline]
fn note_slot(interface: &'static str, slot: u8, iid: Option<Guid>) {
    if CALLED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashSet::new)
        .insert((interface, slot, iid))
    {
        let from = caller();
        tracing::info!(interface, slot, ?iid, from = %from, "DSTORAGE");
    }
}

#[inline]
fn note_missing(method: &'static str) {
    note_missing_kind(method, None);
}

#[inline]
fn note_missing_kind(method: &'static str, kind: Option<u64>) {
    if MISSING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashSet::new)
        .insert((method, kind))
    {
        let from = caller();
        if let Some(kind) = kind {
            eprintln!("MISSING-DSTORAGE {method} kind={kind:#x} from {from} -> failure");
        } else {
            eprintln!("MISSING-DSTORAGE {method} from {from} -> failure");
        }
        tracing::error!(method, ?kind, from = %from, "MISSING-DSTORAGE");
    }
    if super::failure::enabled() {
        super::failure::note(method, E_NOTIMPL, crate::thunks::caller());
    }
}

extern "system" fn query_interface(
    _this: *const Object,
    iid: *const Guid,
    out: *mut *mut c_void,
) -> i32 {
    // SAFETY: the title passes a GUID (null tolerated).
    note_slot("Factory", 0, unsafe { iid.as_ref().copied() });
    if !out.is_null() {
        // SAFETY: checked non-null; the title passes room for a pointer.
        unsafe { out.write(std::ptr::null_mut()) };
    }
    if !iid.is_null() {
        // SAFETY: checked non-null; an IID is 16 bytes.
        let iid = unsafe { *iid };
        note_missing("QueryInterface");
        tracing::warn!(iid = %iid, "DStorage QueryInterface");
    }
    E_NOINTERFACE
}

extern "system" fn add_ref(_this: *const Object) -> u32 {
    note_slot("Factory", 1, None);
    1
}

extern "system" fn release(_this: *const Object) -> u32 {
    note_slot("Factory", 2, None);
    0
}

/// Records the title's staging-buffer size; it does not perform I/O.
extern "system" fn set_staging_buffer_size(_this: *const Object, size: u32) -> i32 {
    note_slot("Factory", 8, None);
    STAGING_SIZE.store(size, Ordering::Relaxed);
    tracing::info!(size, "DStorage SetStagingBufferSize");
    S_OK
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

missing_method!(
    create_queue_2020,
    "CreateQueue (legacy slot 3)",
    MISSING_HRESULT
);
missing_method!(
    set_cpu_affinity,
    "Factory.SetCpuAffinity (slot 6)",
    MISSING_HRESULT
);
missing_method!(
    set_debug_flags,
    "Factory.SetDebugFlags (slot 7)",
    MISSING_HRESULT
);
missing_method!(missing_nine, "Factory.Slot9", MISSING_HRESULT);
missing_method!(missing_eleven, "Factory.Slot11", MISSING_HRESULT);
missing_method!(missing_twelve, "Factory.Slot12", MISSING_HRESULT);
missing_method!(missing_thirteen, "Factory.Slot13", MISSING_HRESULT);
missing_method!(missing_fourteen, "Factory.Slot14", MISSING_HRESULT);
missing_method!(missing_fifteen, "Factory.Slot15", MISSING_HRESULT);

/// The opened file's object starts with the ABI table (`dstorage.rs:487-496`).
/// Accepted requests retain the host file so Release can free the COM object.
#[repr(C)]
struct FileObject {
    vtable: *const usize,
    file: Arc<File>,
    refs: AtomicU32,
}

struct FileVTable([usize; 8]);
static FILE_VTABLE: OnceLock<FileVTable> = OnceLock::new();

extern "system" fn file_query(
    _this: *const FileObject,
    iid: *const Guid,
    out: *mut *mut c_void,
) -> i32 {
    // SAFETY: the title passes a GUID (null tolerated).
    note_slot("File", 0, unsafe { iid.as_ref().copied() });
    if !out.is_null() {
        // SAFETY: checked non-null.
        unsafe { out.write(std::ptr::null_mut()) };
    }
    if !iid.is_null() {
        // SAFETY: checked non-null.
        let iid = unsafe { *iid };
        note_missing("File.QueryInterface");
        tracing::warn!(iid = %iid, "DStorage file QueryInterface");
    }
    E_NOINTERFACE
}

extern "system" fn file_add_ref(this: *const FileObject) -> u32 {
    note_slot("File", 1, None);
    // SAFETY: one of our file objects.
    unsafe { &*this }.refs.fetch_add(1, Ordering::AcqRel) + 1
}

extern "system" fn file_release(this: *const FileObject) -> u32 {
    note_slot("File", 2, None);
    // SAFETY: one of our file objects.
    let object = unsafe { &*this };
    let remaining = object.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if remaining == 0 {
        // SAFETY: the final reference to a box created by OpenFile.
        drop(unsafe { Box::from_raw(this.cast_mut()) });
    }
    remaining
}

macro_rules! missing_file {
    ($name:ident, $label:literal) => {
        extern "system" fn $name(
            _this: *const FileObject,
            _a: usize,
            _b: usize,
            _c: usize,
            _d: usize,
            _e: usize,
            _f: usize,
        ) -> u64 {
            note_missing($label);
            MISSING_HRESULT
        }
    };
}

missing_file!(file_missing_3, "File.GetFileInfo (slot 3)");
missing_file!(file_missing_4, "File.Read (slot 4)");
missing_file!(file_missing_5, "File.Close (slot 5)");
missing_file!(file_missing_6, "File.Slot6");
missing_file!(file_missing_7, "File.Slot7");

fn file_vtable() -> &'static FileVTable {
    FILE_VTABLE.get_or_init(|| {
        FileVTable([
            file_query as *const () as usize,
            file_add_ref as *const () as usize,
            file_release as *const () as usize,
            file_missing_3 as *const () as usize,
            file_missing_4 as *const () as usize,
            file_missing_5 as *const () as usize,
            file_missing_6 as *const () as usize,
            file_missing_7 as *const () as usize,
        ])
    })
}

fn from_win32(error: &std::io::Error) -> i32 {
    error.raw_os_error().map_or(E_INVALIDARG, |e| {
        0x8007_0000u32.wrapping_add(e as u32 & 0xffff) as i32
    })
}

/// Factory slot 4: opens a real host file and returns a file object.
extern "system" fn open_file(
    _factory: *const Object,
    path: *const u16,
    iid: *const Guid,
    out: *mut *mut c_void,
) -> i32 {
    // SAFETY: the title passes a GUID (null tolerated).
    let iid = unsafe { iid.as_ref().copied() };
    note_slot("Factory.OpenFile", 4, iid);
    if out.is_null() || path.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; the caller owns the out slot.
    unsafe { out.write(std::ptr::null_mut()) };
    // SAFETY: checked non-null; the helper caps the NUL walk.
    let Some(name) = (unsafe { wide_text(path, MAX_TEXT_UNITS) }) else {
        note_missing("OpenFile");
        return E_INVALIDARG;
    };
    // SAFETY: the title's NUL-terminated path and standard open flags.
    let handle = unsafe {
        CreateFileW(
            path,
            GENERIC_READ,
            FILE_SHARE_READ,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        let error = std::io::Error::last_os_error();
        note_missing("OpenFile");
        tracing::warn!(
            path = %name,
            access = GENERIC_READ,
            share = FILE_SHARE_READ,
            disposition = OPEN_EXISTING,
            %error,
            "DStorage OpenFile failed"
        );
        return from_win32(&error);
    }
    // SAFETY: the valid handle is uniquely owned after CreateFileW.
    let file = unsafe { File::from_raw_handle(handle) };
    let object = Box::into_raw(Box::new(FileObject {
        vtable: file_vtable().0.as_ptr(),
        file: Arc::new(file),
        refs: AtomicU32::new(1),
    }));
    tracing::info!(
        path = %name,
        access = GENERIC_READ,
        share = FILE_SHARE_READ,
        disposition = OPEN_EXISTING,
        flags = 0u32,
        "DStorage file opened"
    );
    // SAFETY: checked non-null; transfers the first object reference.
    unsafe { out.write(object.cast()) };
    S_OK
}

/// Common COM header for the new objects (`dstorage.rs:69-102`).
#[repr(C)]
struct Instance<T> {
    base: Object,
    refs: AtomicU32,
    state: T,
}

impl<T> Instance<T> {
    fn create(table: &'static [usize], state: T) -> *mut c_void {
        Box::into_raw(Box::new(Self {
            base: Object {
                vtable: table.as_ptr(),
            },
            refs: AtomicU32::new(1),
            state,
        }))
        .cast()
    }
}

trait ComState {
    const INTERFACE: &'static str;
    const QUERY: &'static str;
}

extern "system" fn instance_query<T: ComState>(
    _this: *mut Instance<T>,
    iid: *const Guid,
    out: Out,
) -> i32 {
    // SAFETY: a GUID and writable out slot from the ABI (both nullable).
    note_slot(T::INTERFACE, 0, unsafe { iid.as_ref().copied() });
    if !out.is_null() {
        unsafe { out.write(std::ptr::null_mut()) };
    }
    note_missing(T::QUERY);
    E_NOINTERFACE
}

extern "system" fn instance_add_ref<T: ComState>(this: *mut Instance<T>) -> u32 {
    note_slot(T::INTERFACE, 1, None);
    // SAFETY: the caller holds a live reference.
    unsafe { &*this }.refs.fetch_add(1, Ordering::Relaxed) + 1
}

extern "system" fn instance_release<T: ComState>(this: *mut Instance<T>) -> u32 {
    note_slot(T::INTERFACE, 2, None);
    // SAFETY: the caller holds a live reference.
    let remaining = unsafe { &*this }.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if remaining == 0 {
        // SAFETY: the last reference to an Instance::create allocation.
        drop(unsafe { Box::from_raw(this) });
    }
    remaining
}

struct StatusArray(Arc<[AtomicI32]>);

impl ComState for StatusArray {
    const INTERFACE: &'static str = "StatusArray";
    const QUERY: &'static str = "StatusArray.QueryInterface (slot 0)";
}

type StatusRef = *mut Instance<StatusArray>;

/// Factory slot 5 (`dstorage.rs:164-185, 261-278`).
extern "system" fn create_status_array(
    _factory: *const Object,
    capacity: u32,
    _name: *const c_char,
    iid: *const Guid,
    out: Out,
) -> i32 {
    // SAFETY: the title passes a GUID (null tolerated); the reference accepts any IID.
    note_slot("Factory.CreateStatusArray", 5, unsafe {
        iid.as_ref().copied()
    });
    if out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: the caller supplies a writable out slot.
    unsafe { out.write(std::ptr::null_mut()) };
    let mut entries = Vec::new();
    if entries.try_reserve_exact(capacity as usize).is_err() {
        return E_OUTOFMEMORY;
    }
    entries.resize_with(capacity as usize, || AtomicI32::new(S_OK));
    let object = Instance::create(status_vtable(), StatusArray(entries.into()));
    // SAFETY: checked non-null above.
    unsafe { out.write(object) };
    S_OK
}

fn status_entry(this: StatusRef, index: u32) -> i32 {
    // SAFETY: the caller holds a live status array reference.
    unsafe { &*this }
        .state
        .0
        .get(index as usize)
        .map_or(E_INVALIDARG, |entry| entry.load(Ordering::Acquire))
}

/// One status marker's enqueue: the last read before it in the batch, and how
/// many reads the marker covers.
#[derive(Clone, Default)]
struct EnqueueInfo {
    offset: u64,
    source_size: u32,
    destination_size: u32,
    batch_reads: u32,
    frame: u64,
}

#[derive(Clone)]
struct PendingInfo {
    index: u32,
    offset: u64,
    source_size: u32,
    destination_size: u32,
    batch_reads: u32,
    enqueue_frame: u64,
    first_pending_frame: u64,
    last_pending_frame: u64,
    array: Arc<[AtomicI32]>,
}

/// Bounded bookkeeping for `CONTENT-PENDING`: the first 32 distinct status
/// indices that return `E_PENDING`, plus the set still pending at 270 s.
#[derive(Default)]
struct PendingBook {
    entries: HashMap<(usize, u32), PendingInfo>,
    suppressed: u64,
}

impl PendingBook {
    fn record(
        &mut self,
        key: (usize, u32),
        index: u32,
        array: Arc<[AtomicI32]>,
        enqueue: EnqueueInfo,
        frame: u64,
    ) -> bool {
        if let Some(info) = self.entries.get_mut(&key) {
            info.last_pending_frame = frame;
            return false;
        }
        if self.entries.len() >= 32 {
            self.suppressed += 1;
            return false;
        }
        self.entries.insert(
            key,
            PendingInfo {
                index,
                offset: enqueue.offset,
                source_size: enqueue.source_size,
                destination_size: enqueue.destination_size,
                batch_reads: enqueue.batch_reads,
                enqueue_frame: enqueue.frame,
                first_pending_frame: frame,
                last_pending_frame: frame,
                array,
            },
        );
        true
    }

    fn still_pending(&self) -> Vec<PendingInfo> {
        let mut pending: Vec<PendingInfo> = self
            .entries
            .values()
            .filter(|info| {
                info.array
                    .get(info.index as usize)
                    .is_some_and(|entry| entry.load(Ordering::Acquire) == E_PENDING)
            })
            .cloned()
            .collect();
        pending.sort_by_key(|info| info.index);
        pending
    }
}

fn pending_book() -> &'static Mutex<PendingBook> {
    static BOOK: OnceLock<Mutex<PendingBook>> = OnceLock::new();
    BOOK.get_or_init(|| Mutex::new(PendingBook::default()))
}

fn enqueue_map() -> &'static Mutex<HashMap<(usize, u32), EnqueueInfo>> {
    static MAP: OnceLock<Mutex<HashMap<(usize, u32), EnqueueInfo>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn remember_enqueue(key: (usize, u32), enqueue: EnqueueInfo) {
    enqueue_map()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(key, enqueue);
}

fn note_pending(this: StatusRef, index: u32) {
    // SAFETY: the caller holds a live status array reference.
    let array = unsafe { &*this }.state.0.clone();
    let key = (array.as_ptr() as usize, index);
    let enqueue = enqueue_map()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(&key)
        .cloned();
    let mapped = enqueue
        .as_ref()
        .is_some_and(|enqueue| enqueue.batch_reads > 0);
    let enqueue = enqueue.unwrap_or_default();
    let frame = crate::hle::d3d12_xs::frame_count();
    let logged = pending_book()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .record(key, index, array, enqueue.clone(), frame);
    if logged {
        eprintln!(
            "CONTENT-PENDING index={index} offset={} source_size={} dest_size={} batch_reads={} enqueue_frame={} first_frame={frame} mapped={mapped}",
            enqueue.offset,
            enqueue.source_size,
            enqueue.destination_size,
            enqueue.batch_reads,
            enqueue.frame
        );
    }
    pending_dump_tick();
}

fn pending_dump_tick() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(270));
            pending_dump();
        });
    });
}

fn pending_dump() {
    let book = pending_book()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let still = book.still_pending();
    eprintln!(
        "CONTENT-PENDING-SET at_s=270 tracked={} suppressed={} still_pending={}",
        book.entries.len(),
        book.suppressed,
        still.len()
    );
    for info in still {
        eprintln!(
            "CONTENT-PENDING-SET index={} offset={} source_size={} dest_size={} batch_reads={} enqueue_frame={} first_frame={} last_frame={}",
            info.index,
            info.offset,
            info.source_size,
            info.destination_size,
            info.batch_reads,
            info.enqueue_frame,
            info.first_pending_frame,
            info.last_pending_frame
        );
    }
}

extern "system" fn is_complete(this: StatusRef, index: u32) -> bool {
    note_slot("StatusArray.IsComplete", 3, None);
    let hr = status_entry(this, index);
    crate::hle::census::note("DStorage.IsComplete");
    crate::hle::census::sample("DStorage.IsComplete", hr as u32 as u64);
    let done = hr != E_PENDING;
    if hr == S_OK {
        COMPLETE_OK.fetch_add(1, Ordering::Relaxed);
    } else if hr == E_PENDING {
        COMPLETE_PENDING.fetch_add(1, Ordering::Relaxed);
        note_pending(this, index);
    } else {
        COMPLETE_ERR.fetch_add(1, Ordering::Relaxed);
    }
    if content_trace() && done {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed) + 1;
        if n <= 256 {
            eprintln!("CONTENT complete n={n} index={index} hr={hr:#010x}");
        }
    }
    done
}

extern "system" fn get_hresult(this: StatusRef, index: u32) -> i32 {
    note_slot("StatusArray.GetHResult", 4, None);
    let hr = status_entry(this, index);
    crate::hle::census::note("DStorage.GetHResult");
    crate::hle::census::sample("DStorage.GetHResult", hr as u32 as u64);
    hr
}

/// The five-slot status interface has no Reset (`dstorage.rs:509-547`).
fn status_vtable() -> &'static [usize; 5] {
    static TABLE: OnceLock<[usize; 5]> = OnceLock::new();
    TABLE.get_or_init(|| {
        [
            instance_query::<StatusArray> as *const () as usize,
            instance_add_ref::<StatusArray> as *const () as usize,
            instance_release::<StatusArray> as *const () as usize,
            is_complete as *const () as usize,
            get_hresult as *const () as usize,
        ]
    })
}

/// The console queue description (`dstorage.rs:187-196`). Capacity and
/// priority are advisory in this slice; there is no implicit submission.
#[repr(C)]
struct QueueDesc {
    source_type: u64,
    capacity: u16,
    priority: i8,
    name: *const c_char,
    unknown: u64,
}

/// Factory slot 10 (`dstorage.rs:198-231, 261-278`).
extern "system" fn create_queue(
    _factory: *const Object,
    desc: *const QueueDesc,
    iid: *const Guid,
    out: Out,
) -> i32 {
    // SAFETY: the title passes a GUID (null tolerated); the reference accepts any IID.
    note_slot("Factory.CreateQueue", 10, unsafe { iid.as_ref().copied() });
    if out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: the caller supplies a writable out slot.
    unsafe { out.write(std::ptr::null_mut()) };
    if desc.is_null() {
        return E_INVALIDARG;
    }
    let sender = match worker() {
        Ok(sender) => sender,
        Err(hr) => return hr,
    };
    let object = Instance::create(
        queue_vtable(),
        Queue {
            sender,
            first_error: Arc::new(AtomicI32::new(S_OK)),
            state: Mutex::new(QueueState::default()),
        },
    );
    // SAFETY: checked non-null above.
    unsafe { out.write(object) };
    S_OK
}

/// The console request has a bit mask, not the PC request's option fields.
/// See the reference translator's `dstorage.rs:1218-1249`.
#[repr(C)]
struct Request {
    options: u64,
    destination: *mut u8,
    page_offset: u64,
    destination_size: u32,
    source: *const c_void,
    offset: u64,
    source_size: u32,
    intermediate_size: u32,
    tag: u64,
    name: *const c_char,
}

const _: () = {
    use std::mem::offset_of;
    assert!(size_of::<QueueDesc>() == 0x20 && offset_of!(QueueDesc, unknown) == 0x18);
    assert!(size_of::<Request>() == 0x48 && offset_of!(Request, options) == 0);
    assert!(offset_of!(Request, destination) == 0x08);
    assert!(offset_of!(Request, page_offset) == 0x10);
    assert!(offset_of!(Request, destination_size) == 0x18);
    assert!(offset_of!(Request, source) == 0x20);
    assert!(offset_of!(Request, offset) == 0x28);
    assert!(offset_of!(Request, source_size) == 0x30);
    assert!(offset_of!(Request, intermediate_size) == 0x34);
    assert!(offset_of!(Request, tag) == 0x38);
    assert!(offset_of!(Request, name) == 0x40);
};

const ZLIB: u64 = 1;
const BCPACK: u64 = 0xf << 1;
const PAGE_DESTINATION: u64 = 1 << 21;
const MEMORY_SOURCE: u64 = 1 << 22;

const BCPACK_TABLES_ENV: &str = "RIPTIDE_BCPACK_TABLES";

fn bcpack_tables() -> Result<&'static Tables, i32> {
    static TABLES: OnceLock<Result<Tables, ()>> = OnceLock::new();
    TABLES
        .get_or_init(|| {
            load_bcpack_tables().map_err(|reason| {
                eprintln!("MISSING-DSTORAGE bcpack tables: {reason}");
            })
        })
        .as_ref()
        .map_err(|()| E_NOTIMPL)
}

fn load_bcpack_tables() -> Result<Tables, String> {
    let path = std::env::var_os(BCPACK_TABLES_ENV)
        .ok_or_else(|| format!("{BCPACK_TABLES_ENV} is not set"))?;
    let path = std::path::PathBuf::from(path);
    let mut bytes = Vec::with_capacity(TABLES_SIZE + 1);
    File::open(&path)
        .and_then(|file| file.take(TABLES_SIZE as u64 + 1).read_to_end(&mut bytes))
        .map_err(|err| format!("cannot read {}: {err}", path.display()))?;
    Tables::parse(&bytes).map_err(|err| format!("{}: {err}", path.display()))
}

enum Compression {
    None,
    Zlib,
    BcPack {
        format: u8,
        intermediate_size: Option<usize>,
    },
}

struct Read {
    source: Arc<File>,
    destination: NonNull<u8>,
    offset: u64,
    source_size: usize,
    destination_size: usize,
    compression: Compression,
}

// SAFETY: for accepted requests the title supplies a CPU destination and
// keeps it writable, allocated, and free of concurrent accesses until
// completion. Only the worker uses the pointer after enqueue.
unsafe impl Send for Read {}

impl Read {
    /// Classify unsupported options before interpreting a source or destination.
    #[inline]
    fn decode(request: &Request) -> Result<Self, i32> {
        let options = request.options;
        let unsupported = options & !(ZLIB | BCPACK | PAGE_DESTINATION | MEMORY_SOURCE);
        // Bits 1-4 hold the BC format number, or zero for no BCPack transform.
        let format = ((options & BCPACK) >> 1) as u8;
        match format {
            0 | 1 | 3..=7 => {}
            2 => note_missing_kind("BCPack BC2", Some(2)),
            _ => note_missing_kind("BCPack format", Some(u64::from(format))),
        }
        if options & PAGE_DESTINATION != 0 {
            note_missing_kind("Page/GPU destination", Some(PAGE_DESTINATION));
        }
        if options & MEMORY_SOURCE != 0 {
            note_missing_kind("Memory source", Some(MEMORY_SOURCE));
        }
        if unsupported != 0 {
            note_missing_kind("Unsupported request options", Some(unsupported));
        }
        if options & !(ZLIB | BCPACK) != 0 || format == 2 || format > 7 {
            return Err(E_NOTIMPL);
        }
        let destination = NonNull::new(request.destination).ok_or(E_INVALIDARG)?;
        let zlib = options & ZLIB != 0;
        let compression = match (format, zlib) {
            (0, false) => Compression::None,
            (0, true) => Compression::Zlib,
            (format, zlib) => Compression::BcPack {
                format,
                intermediate_size: zlib.then_some(request.intermediate_size as usize),
            },
        };
        if matches!(compression, Compression::None)
            && request.source_size > request.destination_size
        {
            return Err(E_INVALIDARG);
        }
        // SAFETY: this ABI request uses a live object for its file source.
        let header = unsafe { request.source.cast::<Object>().as_ref() }.ok_or(E_INVALIDARG)?;
        if header.vtable != file_vtable().0.as_ptr() {
            return Err(E_INVALIDARG);
        }
        // SAFETY: the file vtable identifies our FileObject allocation.
        let source = unsafe { &*request.source.cast::<FileObject>() };
        Ok(Self {
            source: Arc::clone(&source.file),
            destination,
            offset: request.offset,
            source_size: request.source_size as usize,
            destination_size: request.destination_size as usize,
            compression,
        })
    }

    /// Read and decode the source before touching the destination. This also
    /// permits a destination whose initial contents are not initialized.
    /// The console applies zlib first, then BCPack (the reference translator's
    /// `dstorage.rs:1640-1675`).
    fn execute(&self) -> Result<(), i32> {
        match self.compression {
            Compression::None => self.write(&self.read_source()?),
            Compression::Zlib => self.write(&inflate(&self.read_source()?, self.destination_size)?),
            Compression::BcPack {
                format,
                intermediate_size,
            } => {
                let tables = bcpack_tables()?;
                let invalid = |reason: &str| {
                    note_missing_kind("BCPack data", Some(u64::from(format)));
                    tracing::warn!(
                        format,
                        reason,
                        offset = self.offset,
                        "DSTORAGE BCPack failed"
                    );
                    INVALID_DATA
                };
                let source = self.read_source()?;
                let packed = if let Some(size) = intermediate_size {
                    let packed = inflate(&source, size).map_err(|hr| {
                        if hr == INVALID_DATA {
                            invalid("invalid zlib stream or BCPack intermediate size")
                        } else {
                            hr
                        }
                    })?;
                    if packed.len() != size {
                        return Err(invalid(
                            "BCPack intermediate size does not match zlib output",
                        ));
                    }
                    packed
                } else {
                    source
                };
                let mut output = buffer(self.destination_size)?;
                riptide_bcpack::decode(format, &packed, &mut output, tables)
                    .map_err(|err| invalid(err.0))?;
                self.write(&output);
            }
        }
        Ok(())
    }

    fn read_source(&self) -> Result<Vec<u8>, i32> {
        let mut source = buffer(self.source_size)?;
        let mut done = 0;
        while done < source.len() {
            let offset = self.offset.checked_add(done as u64).ok_or(E_INVALIDARG)?;
            match self.source.seek_read(&mut source[done..], offset) {
                Ok(0) => return Err(END_OF_FILE),
                Ok(n) => done += n,
                Err(error) if error.raw_os_error() == Some(ERROR_HANDLE_EOF as i32) => {
                    return Err(END_OF_FILE);
                }
                Err(error) => return Err(from_win32(&error)),
            }
        }
        Ok(source)
    }

    fn write(&self, contents: &[u8]) {
        debug_assert!(contents.len() <= self.destination_size);
        // The destination is title memory; a lazily backed page must be
        // committed before the worker's store, since it has no CPU touch.
        super::xmem::host_write_buffer(
            "DStorage.Read",
            self.destination.as_ptr() as u64,
            contents.len() as u64,
        );
        // SAFETY: per the enqueue ABI, this borrowed destination is writable
        // for destination_size bytes, and it cannot alias the worker's buffer.
        unsafe {
            std::ptr::copy_nonoverlapping(
                contents.as_ptr(),
                self.destination.as_ptr(),
                contents.len(),
            )
        };
    }
}

fn buffer(size: usize) -> Result<Vec<u8>, i32> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(size).map_err(|_| E_OUTOFMEMORY)?;
    bytes.resize(size, 0);
    Ok(bytes)
}

fn inflate(source: &[u8], size: usize) -> Result<Vec<u8>, i32> {
    // One scratch byte lets the inflater distinguish a valid empty stream
    // from insufficient space (`dstorage.rs:1682-1727`).
    let mut output = buffer(size.max(1))?;
    let (bytes, result) =
        zlib_rs::decompress_slice(&mut output, source, zlib_rs::InflateConfig::default());
    let written = bytes.len();
    if result != zlib_rs::ReturnCode::Ok || written > size {
        return Err(INVALID_DATA);
    }
    output.truncate(written);
    Ok(output)
}

struct Completion {
    array: Arc<[AtomicI32]>,
    index: usize,
    published: bool,
}

impl Completion {
    fn publish(mut self, result: i32) {
        self.array[self.index].store(result, Ordering::Release);
        self.published = true;
    }
}

impl Drop for Completion {
    fn drop(&mut self) {
        if !self.published {
            self.array[self.index].store(E_ABORT, Ordering::Release);
        }
    }
}

enum Command {
    Read(Result<Read, i32>),
    Status(Completion),
}

struct Batch {
    commands: Vec<Command>,
    first_error: Arc<AtomicI32>,
    finished: Option<mpsc::SyncSender<()>>,
}

fn worker() -> Result<&'static mpsc::Sender<Batch>, i32> {
    static WORKER: OnceLock<Result<mpsc::Sender<Batch>, i32>> = OnceLock::new();
    WORKER
        .get_or_init(|| {
            let (sender, receiver) = mpsc::channel::<Batch>();
            std::thread::Builder::new()
                .name("riptide-dstorage".into())
                .spawn(move || {
                    for batch in receiver {
                        let mut first = batch.first_error.load(Ordering::Relaxed);
                        for command in batch.commands {
                            match command {
                                Command::Read(read) => {
                                    let result = read.and_then(|read| {
                                        read.execute().inspect_err(|hr| {
                                            let reason = match *hr {
                                                END_OF_FILE => "END_OF_FILE",
                                                INVALID_DATA => "INVALID_DATA",
                                                _ => "host read",
                                            };
                                            tracing::warn!(
                                                reason,
                                                offset = read.offset,
                                                hr = format_args!("{:#010x}", *hr as u32),
                                                "DSTORAGE read failed"
                                            );
                                        })
                                    });
                                    if first == S_OK
                                        && let Err(hr) = result
                                    {
                                        first = hr;
                                    }
                                }
                                Command::Status(status) => {
                                    // Publishes all preceding writes before the caller
                                    // can observe completion with an Acquire load.
                                    status.publish(first);
                                    first = S_OK;
                                }
                            }
                        }
                        batch.first_error.store(first, Ordering::Relaxed);
                        if let Some(finished) = batch.finished {
                            let _ = finished.send(());
                        }
                    }
                })
                .map_err(|error| from_win32(&error))?;
            Ok(sender)
        })
        .as_ref()
        .map_err(|&hr| hr)
}

#[derive(Default)]
struct QueueState {
    closed: bool,
    pending: Vec<Command>,
}

struct Queue {
    sender: &'static mpsc::Sender<Batch>,
    first_error: Arc<AtomicI32>,
    state: Mutex<QueueState>,
}

impl ComState for Queue {
    const INTERFACE: &'static str = "Queue";
    const QUERY: &'static str = "Queue.QueryInterface (slot 0)";
}

impl Queue {
    fn send(&self, commands: Vec<Command>, finished: Option<mpsc::SyncSender<()>>) {
        // On disconnection, dropping the returned batch aborts its markers.
        let _ = self.sender.send(Batch {
            commands,
            first_error: Arc::clone(&self.first_error),
            finished,
        });
    }

    fn stop(&self, drain: bool) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.closed {
            return;
        }
        state.closed = true;
        let mut pending = std::mem::take(&mut state.pending);
        if !drain {
            pending.clear();
        }
        let (done, wait) = mpsc::sync_channel(0);
        self.send(pending, Some(done));
        // No worker command acquires the queue lock. Holding it here means
        // that another Close cannot return before this drain finishes.
        let _ = wait.recv();
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        // Release waits for submitted work, but does not start new reads.
        self.stop(false);
    }
}

type QueueRef = *mut Instance<Queue>;

/// Copies the request into the FIFO (`dstorage.rs:1503-1509`).
extern "system" fn enqueue_request(this: QueueRef, request: *const Request) {
    note_slot("Queue.EnqueueRequest", 3, None);
    content_agg_tick();
    crate::hle::census::note_last_read();
    // SAFETY: the caller holds a live queue and optionally passes a request.
    let queue = &unsafe { &*this }.state;
    let mut state = queue.state.lock().unwrap_or_else(|e| e.into_inner());
    if !state.closed {
        let read = unsafe { request.as_ref() }
            .ok_or(E_INVALIDARG)
            .and_then(Read::decode);
        match &read {
            Ok(read) => {
                let source = read.source_size as u64;
                ENQ.fetch_add(1, Ordering::Relaxed);
                SRC_BYTES.fetch_add(source, Ordering::Relaxed);
                DST_BYTES.fetch_add(read.destination_size as u64, Ordering::Relaxed);
                LARGEST.fetch_max(source, Ordering::Relaxed);
                let offset = read.offset;
                if (274_000_000..277_000_000).contains(&offset) {
                    SHADER_COUNT.fetch_add(1, Ordering::Relaxed);
                    SHADER_BYTES.fetch_add(source, Ordering::Relaxed);
                } else if offset < 16 * 1024 * 1024 {
                    SMALL_COUNT.fetch_add(1, Ordering::Relaxed);
                    SMALL_BYTES.fetch_add(source, Ordering::Relaxed);
                } else if offset < 274_000_000 {
                    MID_COUNT.fetch_add(1, Ordering::Relaxed);
                    MID_BYTES.fetch_add(source, Ordering::Relaxed);
                } else {
                    OTHER_COUNT.fetch_add(1, Ordering::Relaxed);
                    OTHER_BYTES.fetch_add(source, Ordering::Relaxed);
                }
            }
            Err(_) => {
                ENQ_ERR.fetch_add(1, Ordering::Relaxed);
            }
        }
        if content_trace() {
            static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed) + 1;
            if n <= 256 {
                match &read {
                    Ok(read) => eprintln!(
                        "CONTENT enqueue n={n} offset={} source_size={} dest_size={} compression={}",
                        read.offset,
                        read.source_size,
                        read.destination_size,
                        compression_label(&read.compression)
                    ),
                    Err(hr) => eprintln!("CONTENT enqueue n={n} error={hr:#010x}"),
                }
            } else if n == 257 {
                eprintln!("CONTENT enqueue cap=256 (further requests not printed)");
            }
        }
        state.pending.push(Command::Read(read));
    }
}

/// Marks the entry pending and puts it after earlier requests
/// (`dstorage.rs:1512-1533`).
extern "system" fn enqueue_status(this: QueueRef, array: StatusRef, index: u32) {
    note_slot("Queue.EnqueueStatus", 4, None);
    // SAFETY: the caller holds a live queue and optionally a live status array.
    let queue = &unsafe { &*this }.state;
    let Some(array) = (unsafe { array.as_ref() }).map(|array| &array.state.0) else {
        return;
    };
    let index = index as usize;
    let mut state = queue.state.lock().unwrap_or_else(|e| e.into_inner());
    let Some(entry) = array.get(index) else {
        tracing::warn!(index, "DSTORAGE status index out of range");
        return;
    };
    // The status marker fences the reads already queued ahead of it. Record the
    // last read and the batch size so a pending index maps back to a request.
    let key = (array.as_ptr() as usize, index as u32);
    let mut batch_reads = 0u32;
    let mut last_read = None;
    for command in state.pending.iter().rev() {
        if let Command::Read(Ok(read)) = command {
            if last_read.is_none() {
                last_read = Some((
                    read.offset,
                    read.source_size as u32,
                    read.destination_size as u32,
                ));
            }
            batch_reads += 1;
        }
    }
    if batch_reads > 0 {
        let (offset, source_size, destination_size) = last_read.unwrap_or((0, 0, 0));
        remember_enqueue(
            key,
            EnqueueInfo {
                offset,
                source_size,
                destination_size,
                batch_reads,
                frame: crate::hle::d3d12_xs::frame_count(),
            },
        );
    } else {
        enqueue_map()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&key);
    }
    if entry
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |hr| {
            (hr != E_PENDING).then_some(if state.closed { E_ABORT } else { E_PENDING })
        })
        .is_err()
    {
        tracing::warn!(index, "DSTORAGE status entry already pending");
    } else if !state.closed {
        state.pending.push(Command::Status(Completion {
            array: Arc::clone(array),
            index,
            published: false,
        }));
    }
}

/// Sends the pending FIFO to the worker without waiting (`dstorage.rs:1594-1609`).
extern "system" fn submit(this: QueueRef) {
    note_slot("Queue.Submit", 6, None);
    // SAFETY: the caller holds a live queue.
    let queue = &unsafe { &*this }.state;
    let mut state = queue.state.lock().unwrap_or_else(|e| e.into_inner());
    if !state.closed && !state.pending.is_empty() {
        let count = state.pending.len();
        SUBMITS.fetch_add(1, Ordering::Relaxed);
        MAX_BATCH.fetch_max(count as u64, Ordering::Relaxed);
        queue.send(std::mem::take(&mut state.pending), None);
        if content_trace() {
            static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed) + 1;
            if n <= 256 {
                eprintln!("CONTENT submit n={n} commands={count}");
            }
        }
    }
}

/// Explicit Close drains pending and submitted work before returning. The
/// reference cancels unstarted work (`dstorage.rs:1611-1617, 1193-1216`).
extern "system" fn close(this: QueueRef) {
    note_slot("Queue.Close", 8, None);
    // SAFETY: the caller holds a live queue.
    unsafe { &*this }.state.stop(true);
}

missing_method!(
    enqueue_signal,
    "Queue.EnqueueSignal (slot 5)",
    MISSING_HRESULT
);
missing_method!(
    cancel_requests,
    "Queue.CancelRequestsWithTag (slot 7)",
    MISSING_HRESULT
);
missing_method!(get_error_event, "Queue.GetErrorEvent (slot 9)", 0);
missing_method!(
    retrieve_error_record,
    "Queue.RetrieveErrorRecord (slot 10)",
    MISSING_HRESULT
);
missing_method!(query_queue, "Queue.Query (slot 11)", MISSING_HRESULT);

/// The exact 12-slot table (`dstorage.rs:2009-2024`).
fn queue_vtable() -> &'static [usize; 12] {
    static TABLE: OnceLock<[usize; 12]> = OnceLock::new();
    TABLE.get_or_init(|| {
        [
            instance_query::<Queue> as *const () as usize,
            instance_add_ref::<Queue> as *const () as usize,
            instance_release::<Queue> as *const () as usize,
            enqueue_request as *const () as usize,
            enqueue_status as *const () as usize,
            enqueue_signal as *const () as usize,
            submit as *const () as usize,
            cancel_requests as *const () as usize,
            close as *const () as usize,
            get_error_event as *const () as usize,
            retrieve_error_record as *const () as usize,
            query_queue as *const () as usize,
        ]
    })
}

fn vtable() -> &'static VTable {
    VTABLE.get_or_init(|| {
        VTable([
            query_interface as *const () as usize,
            add_ref as *const () as usize,
            release as *const () as usize,
            create_queue_2020 as *const () as usize,
            open_file as *const () as usize,
            create_status_array as *const () as usize,
            set_cpu_affinity as *const () as usize,
            set_debug_flags as *const () as usize,
            set_staging_buffer_size as *const () as usize,
            missing_nine as *const () as usize,
            create_queue as *const () as usize,
            missing_eleven as *const () as usize,
            missing_twelve as *const () as usize,
            missing_thirteen as *const () as usize,
            missing_fourteen as *const () as usize,
            missing_fifteen as *const () as usize,
        ])
    })
}

extern "system" fn get_factory(iid: *const Guid, out: *mut *mut c_void) -> i32 {
    // SAFETY: the title passes a GUID (null tolerated).
    let iid = unsafe { iid.as_ref().copied() };
    note_slot("DStorageGetFactory", 0, iid);
    if out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; the caller passes room for a pointer.
    unsafe { out.write(std::ptr::null_mut()) };
    if iid != Some(FACTORY) {
        note_missing("DStorageGetFactory");
        return E_NOINTERFACE;
    }
    let object = OBJECT.get_or_init(|| Object {
        vtable: vtable().0.as_ptr(),
    });
    // SAFETY: checked non-null; writes our static object.
    unsafe { out.write(object as *const Object as *mut c_void) };
    S_OK
}

/// The static factory's address, once `DStorageGetFactory` has initialised it.
pub fn object_address() -> Option<usize> {
    OBJECT.get().map(|object| object as *const Object as usize)
}

/// The 16-slot table's address, for ownership checks in the breakpoint logger.
pub fn vtable_address() -> usize {
    vtable().0.as_ptr() as usize
}

pub fn module() -> HleModule {
    HleModule {
        dlls: &["xcrdapi.dll"],
        exports: vec![HleExport {
            name: "DStorageGetFactory",
            address: get_factory as *const () as usize,
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStrExt;

    #[test]
    fn the_factory_id_has_the_console_layout() {
        assert_eq!(std::mem::size_of::<Guid>(), 0x10);
        assert_eq!(FACTORY.data1, 0x6295_9d11);
    }

    #[test]
    fn a_null_out_pointer_is_invalid() {
        assert_eq!(get_factory(&FACTORY, std::ptr::null_mut()), E_INVALIDARG);
    }

    #[test]
    fn the_factory_iid_returns_an_object() {
        let mut object: *mut c_void = std::ptr::null_mut();
        assert_eq!(get_factory(&FACTORY, &mut object), S_OK);
        assert!(!object.is_null());
        // SAFETY: the object starts with the 16-slot table.
        let table = unsafe { *(object as *const *const usize) };
        // SAFETY: slot 8 is SetStagingBufferSize.
        unsafe {
            assert_eq!(*table.add(8), set_staging_buffer_size as *const () as usize);
        }
        assert_eq!(add_ref(std::ptr::null()), 1);
        assert_eq!(release(std::ptr::null()), 0);
    }

    #[test]
    fn an_unknown_iid_is_refused_and_cleared() {
        let iid = Guid {
            data1: 0,
            data2: 0,
            data3: 0,
            data4: [0; 8],
        };
        let mut object: *mut c_void = std::ptr::dangling_mut();
        assert_eq!(get_factory(&iid, &mut object), E_NOINTERFACE);
        assert!(object.is_null());
    }

    #[test]
    fn the_staging_size_is_real() {
        assert_eq!(set_staging_buffer_size(std::ptr::null(), 0x0200_0000), S_OK);
        assert_eq!(STAGING_SIZE.load(Ordering::Relaxed), 0x0200_0000);
    }

    #[test]
    fn open_file_returns_a_real_file_object() {
        let path = std::env::temp_dir().join(format!("riptide-open-{}.bin", std::process::id()));
        std::fs::write(&path, b"data").unwrap();
        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut object: *mut c_void = std::ptr::null_mut();
        assert_eq!(
            open_file(
                std::ptr::null(),
                wide.as_ptr(),
                std::ptr::null(),
                &mut object
            ),
            S_OK
        );
        assert!(!object.is_null());
        // SAFETY: `open_file` wrote one of our file objects.
        let file = object as *const FileObject;
        // SAFETY: the object is ours and alive until released.
        unsafe {
            assert_eq!((*file).vtable, file_vtable().0.as_ptr());
            assert_eq!(file_add_ref(file), 2);
            assert_eq!(file_release(file), 1);
            assert_eq!(file_release(file), 0);
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_export_and_each_implemented_queue_and_status_slot_have_claims() {
        let module = module();
        assert_eq!(module.exports.len(), 1);
        for name in [
            module.exports[0].name,
            "DStorageFactory.CreateStatusArray",
            "DStorageFactory.CreateQueue",
            "DStorageQueue.AddRef",
            "DStorageQueue.Release",
            "DStorageQueue.EnqueueRequest",
            "DStorageQueue.EnqueueStatus",
            "DStorageQueue.Submit",
            "DStorageQueue.Close",
            "DStorageStatusArray.AddRef",
            "DStorageStatusArray.Release",
            "DStorageStatusArray.IsComplete",
            "DStorageStatusArray.GetHResult",
        ] {
            assert!(crate::bind::claim(name).is_some(), "{name} has no claim");
        }
    }

    // This fixture uses only the ABI at the vtable boundary and the console
    // descriptor bytes. It does not call the queue or status implementations.
    struct Com(*mut c_void);

    impl Com {
        fn slot<F: Copy>(&self, index: usize) -> F {
            assert_eq!(size_of::<F>(), size_of::<usize>());
            // SAFETY: each caller selects the console slot and its ABI type.
            unsafe {
                let table = *self.0.cast::<*const usize>();
                std::mem::transmute_copy(&*table.add(index))
            }
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            let release: extern "system" fn(*mut c_void) -> u32 = self.slot(2);
            release(self.0);
        }
    }

    struct Fixture(std::path::PathBuf);

    impl Fixture {
        fn new(bytes: &[u8]) -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "riptide-dstorage-{}-{}.bin",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::write(&path, bytes).unwrap();
            Self(path)
        }

        fn open(&self, factory: &Com) -> Com {
            let path: Vec<u16> = self.0.as_os_str().encode_wide().chain([0]).collect();
            let call: extern "system" fn(
                *mut c_void,
                *const u16,
                *const Guid,
                *mut *mut c_void,
            ) -> i32 = factory.slot(4);
            let mut out = std::ptr::null_mut();
            assert_eq!(
                call(factory.0, path.as_ptr(), std::ptr::null(), &mut out),
                S_OK
            );
            Com(out)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn factory() -> Com {
        let mut out = std::ptr::null_mut();
        assert_eq!(get_factory(&FACTORY, &mut out), S_OK);
        Com(out)
    }

    fn new_queue(factory: &Com) -> Com {
        new_queue_with_iid(factory, std::ptr::null())
    }

    fn new_queue_with_iid(factory: &Com, iid: *const Guid) -> Com {
        let call: extern "system" fn(
            *mut c_void,
            *const c_void,
            *const Guid,
            *mut *mut c_void,
        ) -> i32 = factory.slot(10);
        // Source=0, capacity=128, priority=0, name=null, unknown=1.
        let desc = [0u64, 128, 0, 1];
        let mut out = std::ptr::null_mut();
        assert_eq!(
            call(factory.0, desc.as_ptr().cast(), iid, &mut out),
            S_OK,
            "CreateQueue at factory slot 10"
        );
        Com(out)
    }

    fn new_status(factory: &Com, count: u32) -> Com {
        new_status_with_iid(factory, count, std::ptr::null())
    }

    fn new_status_with_iid(factory: &Com, count: u32, iid: *const Guid) -> Com {
        let call: extern "system" fn(
            *mut c_void,
            u32,
            *const std::ffi::c_char,
            *const Guid,
            *mut *mut c_void,
        ) -> i32 = factory.slot(5);
        let mut out = std::ptr::null_mut();
        assert_eq!(
            call(factory.0, count, c"test".as_ptr(), iid, &mut out),
            S_OK,
            "CreateStatusArray at factory slot 5"
        );
        Com(out)
    }

    fn enqueue(queue: &Com, file: &Com, dst: &mut [u8], options: u64, offset: u64, size: u32) {
        enqueue_sizes(queue, file, dst, options, offset, (size, 0));
    }

    fn enqueue_sizes(
        queue: &Com,
        file: &Com,
        dst: &mut [u8],
        options: u64,
        offset: u64,
        (size, intermediate): (u32, u32),
    ) {
        let call: extern "system" fn(*mut c_void, *const c_void) = queue.slot(3);
        // The console passes 0x48 bytes; all pointers passed as ABI words retain
        // exposed provenance until the worker publishes completion.
        let request = [
            options,
            dst.as_mut_ptr().expose_provenance() as u64,
            0, // page offset
            dst.len() as u64,
            file.0.expose_provenance() as u64,
            offset,
            u64::from(size) | (u64::from(intermediate) << 32),
            0, // tag
            0, // name
        ];
        call(queue.0, request.as_ptr().cast());
    }

    fn enqueue_status(queue: &Com, status: &Com, index: u32) {
        let call: extern "system" fn(*mut c_void, *mut c_void, u32) = queue.slot(4);
        call(queue.0, status.0, index);
    }

    fn queue_call(queue: &Com, slot: usize) {
        let call: extern "system" fn(*mut c_void) = queue.slot(slot);
        call(queue.0);
    }

    fn complete(status: &Com, index: u32) -> bool {
        let call: extern "system" fn(*mut c_void, u32) -> bool = status.slot(3);
        call(status.0, index)
    }

    fn result(status: &Com, index: u32) -> i32 {
        let call: extern "system" fn(*mut c_void, u32) -> i32 = status.slot(4);
        call(status.0, index)
    }

    fn wait(status: &Com, index: u32) -> i32 {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !complete(status, index) {
            assert!(std::time::Instant::now() < until, "status never completed");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        result(status, index)
    }

    #[test]
    fn queue_and_status_creation_accept_a_nonnull_iid() {
        let iid = Guid {
            data1: 0x12345678,
            data2: 0,
            data3: 0,
            data4: [0; 8],
        };
        let factory = factory();
        let queue = new_queue_with_iid(&factory, &iid);
        let status = new_status_with_iid(&factory, 1, &iid);
        enqueue_status(&queue, &status, 0);
        drop(queue);
        assert_eq!(result(&status, 0), 0x8000_4004_u32 as i32);
    }

    #[test]
    fn the_pending_book_tracks_only_the_first_32_distinct_indices() {
        let mut book = PendingBook::default();
        let array: Arc<[AtomicI32]> = Arc::from(vec![AtomicI32::new(E_PENDING)]);
        let enqueue = EnqueueInfo {
            offset: 0x1000,
            source_size: 0x2000,
            destination_size: 0x2000,
            batch_reads: 1,
            frame: 42,
        };
        for index in 0..40u32 {
            let logged = book.record((7, index), index, Arc::clone(&array), enqueue.clone(), 100);
            assert_eq!(logged, index < 32, "index {index}");
        }
        assert_eq!(book.entries.len(), 32);
        assert_eq!(book.suppressed, 8);
        // A repeated index updates the last-seen frame, but logs only once.
        assert!(!book.record((7, 0), 0, Arc::clone(&array), enqueue, 101));
        assert_eq!(book.entries.len(), 32);
        assert_eq!(book.entries[&(7, 0)].last_pending_frame, 101);
    }

    #[test]
    fn the_pending_snapshot_reports_only_entries_still_pending() {
        let mut book = PendingBook::default();
        let array: Arc<[AtomicI32]> =
            Arc::from(vec![AtomicI32::new(E_PENDING), AtomicI32::new(S_OK)]);
        let enqueue = EnqueueInfo {
            offset: 0x10,
            source_size: 0x20,
            destination_size: 0x20,
            batch_reads: 1,
            frame: 7,
        };
        book.record((9, 0), 0, Arc::clone(&array), enqueue.clone(), 1);
        book.record((9, 1), 1, Arc::clone(&array), enqueue, 2);
        let still = book.still_pending();
        assert_eq!(still.len(), 1);
        assert_eq!(still[0].index, 0);
        assert_eq!(still[0].offset, 0x10);
    }

    #[test]
    fn offset_read_publishes_status_only_after_writing() {
        let mut dst = Box::new([0xa5; 6]);
        let factory = factory();
        let fixture = Fixture::new(b"0123456789");
        let file = fixture.open(&factory);
        let queue = new_queue(&factory);
        let status = new_status(&factory, 1);

        enqueue(&queue, &file, &mut dst[1..5], 0, 3, 4);
        enqueue_status(&queue, &status, 0);
        assert!(!complete(&status, 0));
        assert_eq!(result(&status, 0), 0x8000_000a_u32 as i32);
        assert_eq!(*dst, [0xa5; 6]);

        drop(file); // The enqueued request must retain the host file.
        queue_call(&queue, 6);
        assert_eq!(wait(&status, 0), S_OK);
        assert_eq!(*dst, [0xa5, b'3', b'4', b'5', b'6', 0xa5]);
    }

    fn zlib(bytes: &[u8]) -> Vec<u8> {
        let mut buffer = vec![0; zlib_rs::compress_bound(bytes.len())];
        let (packed, code) =
            zlib_rs::compress_slice(&mut buffer, bytes, zlib_rs::DeflateConfig::new(6));
        assert_eq!(code, zlib_rs::ReturnCode::Ok);
        packed.to_vec()
    }

    fn synthetic_bcpack_tables() -> Vec<u8> {
        const MODEL_BYTES: usize = 128 * 9 * 2;
        const BC4_RANK_OFFSET: usize = MODEL_BYTES + 256 + 64 + 256;
        let mut tables = vec![0; TABLES_SIZE];
        let (models, _) = tables[..MODEL_BYTES].as_chunks_mut::<18>();
        for (m, model) in models.iter_mut().enumerate() {
            let group = m / 16;
            model.as_chunks_mut::<2>().0[..group + 2].fill((1u16 << (15 - group)).to_le_bytes());
        }
        for (i, rank) in tables[BC4_RANK_OFFSET..][..64].iter_mut().enumerate() {
            *rank = (i as u8 & 7) | ((i as u8 >> 3) << 4);
        }
        tables
    }

    #[test]
    fn bcpack_requests_and_table_errors() {
        // Isolate the process-wide cache and pass the environment before launch.
        const CHILD: &str = "RIPTIDE_TEST_BCPACK_CHILD";
        let Ok(case) = std::env::var(CHILD) else {
            for (case, bytes, expected_log) in [
                ("valid", Some(synthetic_bcpack_tables()), "BCPack BC2"),
                ("missing", None, "RIPTIDE_BCPACK_TABLES is not set"),
                ("short", Some(vec![0]), "wrong size"),
                ("invalid", Some(vec![0; TABLES_SIZE]), "empty bucket"),
            ] {
                let tables = bytes.map(|bytes| Fixture::new(&bytes));
                let mut child = std::process::Command::new(std::env::current_exe().unwrap());
                child
                    .args([
                        "--exact",
                        "hle::dstorage::tests::bcpack_requests_and_table_errors",
                        "--nocapture",
                    ])
                    .env(CHILD, case)
                    .env_remove(BCPACK_TABLES_ENV);
                if let Some(tables) = &tables {
                    child.env(BCPACK_TABLES_ENV, &tables.0);
                }
                let output = child.output().unwrap();
                let stdout = String::from_utf8_lossy(&output.stdout);
                let stderr = String::from_utf8_lossy(&output.stderr);
                assert!(output.status.success(), "{case}:\n{stdout}\n{stderr}");
                assert!(stdout.contains("1 passed"), "{case}: {stdout}");
                assert!(stderr.contains(expected_log), "{case}: {stderr}");
                if case == "valid" {
                    assert!(stderr.contains("MISSING-DSTORAGE BCPack data"), "{stderr}");
                } else {
                    assert_eq!(stderr.matches("MISSING-DSTORAGE bcpack tables:").count(), 1);
                }
            }
            return;
        };

        // One synthetic BC4 block: endpoints 138 and 125, and rank symbols
        // 0..7 with the test table's low/high 3-bit index pairs.
        let packed = [
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x04, 0x04, 0x03, 0x03,
            0x03, 0x03, 0x01, 0x01, 0x01, 0x01, 0x40, 0x40, 0x40, 0x40, 0x01, 0x01, 0x00, 0x00,
            0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x14, 0x05, 0x00, 0x04, 0x08, 0x0c, 0x02, 0x02,
            0x00, 0x00, 0x11, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01,
            0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x03, 0x03, 0x03, 0x03, 0x40, 0x40, 0x40, 0x40, 0x00, 0x00, 0x00, 0x00, 0x10, 0x14,
            0x18, 0x1c, 0x00, 0x00, 0x00, 0x00,
        ];
        let expected = [0x8a, 0x7d, 0x80, 0x30, 0x10, 0x85, 0x71, 0x04];
        let inflated = packed.len() as u32;
        let compressed = zlib(&packed);
        let mut destinations = [[0xa5; 10]; 8];
        let factory = factory();
        let fixture = Fixture::new(&[packed.as_slice(), &compressed].concat());
        let file = fixture.open(&factory);
        let queue = new_queue(&factory);
        let status = new_status(&factory, 8);
        let cases = [
            (8, 0, (inflated, 0), 8, S_OK),
            (
                9,
                u64::from(inflated),
                (compressed.len() as u32, inflated),
                8,
                S_OK,
            ),
            (8, 0, (0, 0), 8, INVALID_DATA), // Empty packed stream.
            (8, 0, (inflated / 2, 0), 8, INVALID_DATA), // Truncated stream.
            (8, 0, (inflated, 0), 7, INVALID_DATA), // Partial BC4 block.
            (
                9,
                u64::from(inflated),
                (compressed.len() as u32, inflated + 1),
                8,
                INVALID_DATA,
            ),
            (4, 0, (inflated, 0), 8, E_NOTIMPL), // BC2.
            (8 | PAGE_DESTINATION, 0, (inflated, 0), 8, E_NOTIMPL),
        ];
        let count = if case == "valid" { cases.len() } else { 2 };
        for (i, &(options, offset, sizes, len, _)) in cases[..count].iter().enumerate() {
            enqueue_sizes(
                &queue,
                &file,
                &mut destinations[i][1..=len],
                options,
                offset,
                sizes,
            );
            enqueue_status(&queue, &status, i as u32);
            assert!(!complete(&status, i as u32));
        }
        assert_eq!(destinations, [[0xa5; 10]; 8]);
        queue_call(&queue, 6);
        // Wait for every write before a test failure can drop the destinations.
        let results: Vec<_> = (0..count).map(|i| wait(&status, i as u32)).collect();
        for (i, &hr) in results.iter().enumerate() {
            let want = if case == "valid" {
                cases[i].4
            } else {
                E_NOTIMPL
            };
            assert_eq!(hr, want, "{case}: request {i}");
            if want == S_OK {
                assert_eq!(destinations[i][1..9], expected);
                assert_eq!((destinations[i][0], destinations[i][9]), (0xa5, 0xa5));
            } else {
                assert_eq!(destinations[i], [0xa5; 10]);
            }
        }
    }

    #[test]
    fn zlib_read_inflates_into_cpu_memory() {
        let plain = b"one two three ".repeat(1000);
        let packed = zlib(&plain);
        let mut dst = vec![0xa5; plain.len() + 2];
        let factory = factory();
        let fixture = Fixture::new(&[b"prefix", packed.as_slice()].concat());
        let file = fixture.open(&factory);
        let queue = new_queue(&factory);
        let status = new_status(&factory, 1);

        enqueue(
            &queue,
            &file,
            &mut dst[1..=plain.len()],
            1,
            6,
            packed.len() as u32,
        );
        enqueue_status(&queue, &status, 0);
        queue_call(&queue, 6);

        assert_eq!(wait(&status, 0), S_OK);
        assert_eq!(&dst[1..=plain.len()], plain);
        assert_eq!((dst[0], dst[plain.len() + 1]), (0xa5, 0xa5));
    }

    #[test]
    fn an_invalid_zlib_stream_and_a_short_destination_fail_without_writing() {
        let mut invalid = [0xa5; 12];
        let mut short = [0xa5; 8];
        let mut empty: [u8; 0] = [];
        let packed = zlib(b"this does not fit");
        let empty_stream = zlib(b"");
        let corrupt = b"not zlib";
        let factory = factory();
        let fixture = Fixture::new(&[corrupt, packed.as_slice(), empty_stream.as_slice()].concat());
        let file = fixture.open(&factory);
        let queue = new_queue(&factory);
        let status = new_status(&factory, 4);

        enqueue(&queue, &file, &mut invalid, 1, 0, corrupt.len() as u32);
        enqueue_status(&queue, &status, 0);
        enqueue(
            &queue,
            &file,
            &mut short,
            1,
            corrupt.len() as u64,
            packed.len() as u32,
        );
        enqueue_status(&queue, &status, 1);
        enqueue(
            &queue,
            &file,
            &mut empty,
            1,
            corrupt.len() as u64,
            packed.len() as u32,
        );
        enqueue_status(&queue, &status, 2);
        enqueue(
            &queue,
            &file,
            &mut empty,
            1,
            (corrupt.len() + packed.len()) as u64,
            empty_stream.len() as u32,
        );
        enqueue_status(&queue, &status, 3);
        queue_call(&queue, 6);

        for index in 0..3 {
            assert_eq!(wait(&status, index), 0x8007_000d_u32 as i32);
        }
        assert_eq!(wait(&status, 3), S_OK);
        assert_eq!(invalid, [0xa5; 12]);
        assert_eq!(short, [0xa5; 8]);
    }

    #[test]
    fn the_first_error_survives_submit_until_the_next_status_marker() {
        let mut eof = [0xa5; 4];
        let mut unsupported = [0xa5; 4];
        let mut good = [0xa5; 4];
        let factory = factory();
        let fixture = Fixture::new(b"01234");
        let file = fixture.open(&factory);
        let queue = new_queue(&factory);
        let status = new_status(&factory, 2);

        enqueue(&queue, &file, &mut eof, 0, 3, 4);
        queue_call(&queue, 6);
        enqueue(&queue, &file, &mut unsupported, 4, 0, 4); // BC2
        enqueue_status(&queue, &status, 0);
        enqueue(&queue, &file, &mut good, 0, 1, 4);
        enqueue_status(&queue, &status, 1);
        queue_call(&queue, 6);

        assert_eq!(wait(&status, 0), 0x8007_0026_u32 as i32);
        assert_eq!(wait(&status, 1), S_OK);
        assert_eq!(eof, [0xa5; 4]);
        assert_eq!(unsupported, [0xa5; 4]);
        assert_eq!(&good, b"1234");
    }

    #[test]
    fn unsupported_requests_fail_at_their_status_marker() {
        let mut destinations = [[0xa5; 4]; 5];
        let factory = factory();
        let fixture = Fixture::new(b"data");
        let file = fixture.open(&factory);
        let queue = new_queue(&factory);
        let status = new_status(&factory, 5);

        // Unknown BC format, page/GPU destination, memory source, unknown
        // transform, and a repeated call (one log line for the kind).
        for (index, options) in [30, 1 << 21, 1 << 22, 1 << 5, 30].into_iter().enumerate() {
            enqueue(&queue, &file, &mut destinations[index], options, 0, 4);
            enqueue_status(&queue, &status, index as u32);
        }
        queue_call(&queue, 6);

        for index in 0..5 {
            assert_eq!(wait(&status, index), E_NOTIMPL);
        }
        assert_eq!(destinations, [[0xa5; 4]; 5]);
    }

    #[test]
    fn close_drains_pending_reads_before_returning_and_refuses_late_status() {
        let mut dst = [0xa5; 4];
        let mut bad = [0xa5; 4];
        let factory = factory();
        let fixture = Fixture::new(b"data");
        let file = fixture.open(&factory);
        let queue = new_queue(&factory);
        let status = new_status(&factory, 3);

        enqueue(&queue, &file, &mut dst, 0, 0, 4);
        enqueue_status(&queue, &status, 0);
        enqueue(&queue, &file, &mut bad, 0, 9, 4);
        enqueue_status(&queue, &status, 1);
        assert!(!complete(&status, 0));
        queue_call(&queue, 8);

        assert!(complete(&status, 0));
        assert_eq!(result(&status, 0), S_OK);
        assert_eq!(&dst, b"data");
        assert!(complete(&status, 1));
        assert_eq!(result(&status, 1), 0x8007_0026_u32 as i32);
        assert_eq!(bad, [0xa5; 4]);
        enqueue_status(&queue, &status, 2);
        assert_eq!(result(&status, 2), 0x8000_4004_u32 as i32);
    }
    #[test]
    fn open_file_refuses_an_unterminated_path() {
        let path = vec![u16::from(b'x'); MAX_TEXT_UNITS];
        let mut out: *mut c_void = std::ptr::null_mut();
        let hr = open_file(std::ptr::null(), path.as_ptr(), std::ptr::null(), &mut out);
        assert_eq!(hr, E_INVALIDARG);
        assert!(out.is_null());
    }
}
