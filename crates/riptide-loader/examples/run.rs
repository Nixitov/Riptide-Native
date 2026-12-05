//! Maps, binds and starts the title. This is the live runner: it launches the
//! user's own executable in this process and writes a loader report.
//!
//! ```text
//! cargo run -p riptide-loader --example run -- --exe <exe> --cache <dir>
//! ```
//!
//! The cache directory must be outside the repository; it receives the patched
//! copy and the report. The title's own folder is read for its DLLs. Nothing
//! is copied into the repository.

#[cfg(windows)]
mod windows_impl {

    use std::fs::File;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use anyhow::{Context, Result, bail};
    use riptide_loader::boot::BootResolver;
    use riptide_loader::trace::TraceRegistration;
    use riptide_loader::{UnimplementedPolicy, prepare, win};

    /// Agility SDK opt-in. The D3D12 loader reads these two exports at process
    /// start; `build.rs` only exports them when `RIPTIDE_AGILITY_SDK` is set.
    /// `D3D12SDKPath` is relative to this executable and points at the locally
    /// deployed `D3D12\D3D12Core.dll`.
    #[unsafe(no_mangle)]
    pub static D3D12SDKVersion: u32 = 611;
    static SDK_PATH: [u8; 9] = *b".\\D3D12\\\0";
    #[unsafe(no_mangle)]
    pub static D3D12SDKPath: &u8 = &SDK_PATH[0];
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH,
        EXCEPTION_POINTERS, EXCEPTION_RECORD, RtlCaptureStackBackTrace,
        SetUnhandledExceptionFilter,
    };
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_IMAGE, MEM_MAPPED, MEM_PRIVATE, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE,
        PAGE_GUARD, PAGE_NOACCESS, VirtualProtect, VirtualQuery,
    };

    const STATUS_BREAKPOINT: i32 = 0x8000_0003_u32 as i32;
    const STATUS_GUARD_PAGE_VIOLATION: i32 = 0x8000_0001_u32 as i32;
    const STATUS_SINGLE_STEP: i32 = 0x8000_0004_u32 as i32;
    const STATUS_ACCESS_VIOLATION: i32 = 0xC000_0005_u32 as i32;
    const STATUS_ILLEGAL_INSTRUCTION: i32 = 0xC000_001D_u32 as i32;
    const STATUS_STACK_OVERFLOW: i32 = 0xC000_00FD_u32 as i32;
    const STATUS_INT_DIVIDE_BY_ZERO: i32 = 0xC000_0094_u32 as i32;
    const STATUS_PRIVILEGED_INSTRUCTION: i32 = 0xC000_0096_u32 as i32;
    const FIRST_CHANCE_LIMIT: usize = 64;
    const BREAKPOINT_DUMP: usize = 0x40;
    static FIRST_CHANCE: AtomicUsize = AtomicUsize::new(0);
    static GUARD_TRACE: AtomicUsize = AtomicUsize::new(0);
    static EXCEPTION_TRACE: AtomicUsize = AtomicUsize::new(0);

    /// The title's deferred-filter registration and filter body, plus the
    /// Game Init phase guard at 0x31d50 (`[rbx+0x30]==2`, caller `sil==3`).
    /// A software breakpoint names the thread and the arguments that register
    /// or run the trace guard handler; the registration hook is the loader's
    /// XMem bridge.
    const HOOK_RVAS: [usize; 3] = [0x5c8f990, 0x56a2a60, 0x31d50];
    const HOOK_NAMES: [&str; 3] = ["filter-register", "filter", "phase-guard"];
    static HOOK_ADDRESS: [AtomicUsize; 3] = [
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
    ];
    static HOOK_ORIGINAL: [AtomicUsize; 3] = [
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
    ];
    static HOOK_REINSERT: AtomicUsize = AtomicUsize::new(0);
    static HOOK_HITS: AtomicUsize = AtomicUsize::new(0);
    static PHASE_GUARD_HITS: AtomicUsize = AtomicUsize::new(0);
    static PHASE_GUARD_MENU: AtomicUsize = AtomicUsize::new(0);

    fn set_byte(address: usize, byte: u8) {
        let mut old = 0u32;
        // SAFETY: our own title image; the one byte is made writable for the write.
        unsafe {
            VirtualProtect(
                address as *const _,
                1,
                windows_sys::Win32::System::Memory::PAGE_EXECUTE_READWRITE,
                &mut old,
            );
            (address as *mut u8).write_volatile(byte);
            VirtualProtect(address as *const _, 1, old, &mut old);
        }
    }

    /// Whether the hook at `index` is installed for this registration path and
    /// probe setting. The registration bridge is the only hook the gate
    /// controls; the filter body stays observable and the phase guard stays
    /// behind `RIPTIDE_PHASE_PROBE`.
    fn installs_hook(index: usize, registration: TraceRegistration, phase_probe: bool) -> bool {
        match index {
            0 => riptide_loader::trace::installs_bridge(registration),
            2 => phase_probe,
            _ => true,
        }
    }

    /// Patches `int3` into the title's filter registration/filter body and,
    /// when `RIPTIDE_PHASE_PROBE` is set, the Game Init phase guard. The
    /// vectored handler restores the byte, single-steps it, and patches it back.
    /// The registration hook is installed only when the ADR 0023 bridge is
    /// selected; by default the title executes its own registration.
    fn install_title_hooks(base: usize, registration: TraceRegistration) {
        let phase_probe = std::env::var_os("RIPTIDE_PHASE_PROBE").is_some();
        for (index, rva) in HOOK_RVAS.iter().enumerate() {
            if !installs_hook(index, registration, phase_probe) {
                continue;
            }
            let address = base + rva;
            // SAFETY: the mapped title image holds the byte.
            let original = unsafe { (address as *const u8).read_volatile() } as usize;
            HOOK_ADDRESS[index].store(address, Ordering::Release);
            HOOK_ORIGINAL[index].store(original, Ordering::Release);
            set_byte(address, 0xCC);
        }
        if !riptide_loader::trace::installs_bridge(registration) {
            eprintln!(
                "HOOK trace-registration native: no int3 at {:x}; the title registers and dispatches its callback",
                base + riptide_loader::trace::TRACE_REGISTER_RVA
            );
        }
        let installed: Vec<&str> = HOOK_NAMES
            .iter()
            .enumerate()
            .filter(|(index, _)| installs_hook(*index, registration, phase_probe))
            .map(|(_, name)| *name)
            .collect();
        eprintln!(
            "HOOK installed {} rvas={:x}/{:x} phase_probe={phase_probe} registration={registration:?}",
            installed.join(","),
            base + HOOK_RVAS[0],
            base + HOOK_RVAS[1]
        );
    }

    fn hook_at(rip: usize) -> Option<usize> {
        (0..HOOK_RVAS.len()).find(|&index| HOOK_ADDRESS[index].load(Ordering::Acquire) == rip)
    }

    fn restore_hook(index: usize) -> usize {
        let address = HOOK_ADDRESS[index].load(Ordering::Acquire);
        let original = HOOK_ORIGINAL[index].load(Ordering::Acquire) as u8;
        set_byte(address, original);
        HOOK_REINSERT.store(address, Ordering::Release);
        address
    }

    fn reinsert_hook(address: usize) {
        set_byte(address, 0xCC);
        HOOK_REINSERT.store(0, Ordering::Release);
    }

    fn memory_kind(address: usize) -> String {
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<MEMORY_BASIC_INFORMATION>();
        // SAFETY: plain query of our own process address space.
        if unsafe { VirtualQuery(address as *const _, &mut info, size) } == 0 {
            return "unmapped".to_string();
        }
        match info.Type {
            MEM_IMAGE => format!("title image {}", riptide_loader::boot::describe(address)),
            MEM_MAPPED => "mapped view".to_string(),
            MEM_PRIVATE => "private/heap".to_string(),
            other => format!("memory type {other:#x}"),
        }
    }

    fn readable_len(address: usize, len: usize) -> usize {
        let end = address.saturating_add(len);
        let mut cursor = address;
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<MEMORY_BASIC_INFORMATION>();
        while cursor < end {
            // SAFETY: plain query of our own process address space.
            if unsafe { VirtualQuery(cursor as *const _, &mut info, size) } == 0
                || info.State != MEM_COMMIT
                || info.Protect & (PAGE_NOACCESS | PAGE_GUARD | PAGE_EXECUTE) != 0
            {
                break;
            }
            let region_end = (info.BaseAddress as usize).saturating_add(info.RegionSize);
            if region_end <= cursor {
                break;
            }
            cursor = region_end.min(end);
        }
        cursor - address
    }

    fn runner_range() -> (usize, usize) {
        static RANGE: std::sync::OnceLock<(usize, usize)> = std::sync::OnceLock::new();
        *RANGE.get_or_init(|| {
            let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
            let size = std::mem::size_of::<MEMORY_BASIC_INFORMATION>();
            // SAFETY: our own function is a valid address in this process.
            unsafe { VirtualQuery(breakpoint_context as *const _, &mut info, size) };
            (info.AllocationBase as usize, info.RegionSize)
        })
    }

    fn rsi_owner(rsi: usize) -> String {
        if let Some(owner) = riptide_loader::hle::owner(rsi) {
            return owner.to_string();
        }
        let (start, len) = runner_range();
        if rsi >= start && rsi < start.saturating_add(len) {
            return "runner".to_string();
        }
        memory_kind(rsi)
    }

    fn dump_rsi(rsi: usize) {
        if readable_len(rsi, BREAKPOINT_DUMP) != BREAKPOINT_DUMP {
            eprintln!("BREAKPOINT rsi={rsi:#x} unreadable");
            return;
        }
        // SAFETY: readable_len checked all pages covered by the slice.
        let bytes = unsafe { std::slice::from_raw_parts(rsi as *const u8, BREAKPOINT_DUMP) };
        for row in 0..BREAKPOINT_DUMP / 16 {
            let at = row * 16;
            let hex: String = bytes[at..at + 16]
                .iter()
                .map(|byte| format!("{byte:02x} "))
                .collect();
            eprintln!("BREAKPOINT rsi+{at:#04x}: {hex}");
        }
        let field = u32::from_le_bytes(bytes[0xc..0x10].try_into().expect("four bytes"));
        eprintln!(
            "BREAKPOINT rsi+0xc={field:#x} {}",
            if field == 0 { "ZERO" } else { "nonzero" }
        );
        let vtable = u64::from_le_bytes(bytes[0..8].try_into().expect("eight bytes")) as usize;
        eprintln!(
            "BREAKPOINT [rsi]={vtable:#x} {} vtable_owner={:?}",
            riptide_loader::boot::describe(vtable),
            riptide_loader::hle::vtable_owner(vtable)
        );
    }

    /// Scans bytes for UTF-16 or ASCII path-like strings. The title builds paths in
    /// caller locals, heap buffers and static key buffers; the assert context is where
    /// each can still be recovered.
    fn scan_paths(bytes: &[u8], label: &str, seen: &mut std::collections::HashSet<String>) {
        let note = |text: &str, seen: &mut std::collections::HashSet<String>| {
            let path_like = text.contains(":\\")
                || text.contains(":/")
                || text.contains("LocalDumps")
                || text.contains(".rpf")
                || text.contains(".pak");
            if text.len() >= 4 && path_like && seen.insert(text.to_string()) {
                eprintln!("BREAKPOINT path {label}: {text}");
            }
        };
        for offset in 0..bytes.len().saturating_sub(2) {
            let mut text = String::new();
            let mut at = offset;
            while at + 1 < bytes.len() {
                let unit = u16::from_le_bytes([bytes[at], bytes[at + 1]]);
                if unit == 0 || !(32..=126).contains(&unit) || text.len() >= 200 {
                    break;
                }
                text.push(unit as u8 as char);
                at += 2;
            }
            note(&text, seen);
        }
        for offset in 0..bytes.len() {
            let mut text = String::new();
            for &byte in &bytes[offset..] {
                if byte == 0 || !(32..=126).contains(&byte) || text.len() >= 200 {
                    break;
                }
                text.push(byte as char);
            }
            note(&text, seen);
        }
    }

    fn dump_paths_at(
        address: usize,
        len: usize,
        label: &str,
        seen: &mut std::collections::HashSet<String>,
    ) {
        let len = readable_len(address, len);
        if len == 0 {
            return;
        }
        // SAFETY: the slice covers only the readable prefix.
        let bytes = unsafe { std::slice::from_raw_parts(address as *const u8, len) };
        scan_paths(bytes, label, seen);
    }

    fn dump_context_paths(context: &windows_sys::Win32::System::Diagnostics::Debug::CONTEXT) {
        let mut seen = std::collections::HashSet::new();
        dump_paths_at(context.Rsp as usize, 0x4000, "stack", &mut seen);
        for (name, value) in [
            ("rax", context.Rax),
            ("rbx", context.Rbx),
            ("rcx", context.Rcx),
            ("rdx", context.Rdx),
            ("rsi", context.Rsi),
            ("rdi", context.Rdi),
            ("r8", context.R8),
            ("r9", context.R9),
            ("r10", context.R10),
            ("r11", context.R11),
            ("r12", context.R12),
            ("r13", context.R13),
            ("r14", context.R14),
            ("r15", context.R15),
        ] {
            dump_paths_at(value as usize, 0x200, name, &mut seen);
        }
        if let Some(base) = riptide_loader::boot::main_base() {
            for (rva, label) in [(0x74539f6usize, "key buffer"), (0x678d1bb, "key literal")] {
                dump_paths_at(base + rva, 0x200, label, &mut seen);
            }
        }
    }

    /// A title's `OutputDebugString` arrives as a debug-print exception. Its text is
    /// the cheapest clue for why the next call failed, so print it before the C++
    /// throw that follows.
    unsafe fn log_debug_string(code: i32, record: *const EXCEPTION_RECORD) {
        static SEEN: AtomicUsize = AtomicUsize::new(0);
        if SEEN.fetch_add(1, Ordering::Relaxed) >= 256 {
            return;
        }
        let count = unsafe { (*record).NumberParameters } as usize;
        if count < 2 {
            return;
        }
        let length = unsafe { (*record).ExceptionInformation[0] };
        let address = unsafe { (*record).ExceptionInformation[1] };
        if address == 0 {
            return;
        }
        let text = if code as u32 == 0x4001_000a {
            riptide_loader::eh::read_wide(address, length.min(1024))
        } else {
            riptide_loader::eh::read_ansi(address, length.min(1024))
        };
        if let Some(text) = text {
            eprintln!("DEBUG-STRING code={code:#010x} {text:?}");
        }
    }

    /// A C++ throw names its type through the `_ThrowInfo`; the object itself often
    /// carries an HRESULT or the `system_error` text. Print both plus the stack, and
    /// leave the exception untouched so the title still handles it.
    unsafe fn log_cpp_throw(record: *const EXCEPTION_RECORD) {
        static SEEN: AtomicUsize = AtomicUsize::new(0);
        let index = SEEN.fetch_add(1, Ordering::Relaxed);
        if index >= 8 {
            return;
        }
        let count = unsafe { (*record).NumberParameters } as usize;
        let at = unsafe { (*record).ExceptionAddress as usize };
        let argument = |slot: usize| -> usize {
            if slot < count && slot < 15 {
                unsafe { (*record).ExceptionInformation[slot] }
            } else {
                0
            }
        };
        let magic = argument(0);
        let object = argument(1);
        let throw_info = argument(2);
        let at_text = riptide_loader::eh::module_of(at)
            .map(|module| module.describe())
            .unwrap_or_else(|| format!("{at:#x}"));
        eprintln!(
            "CPP-THROW #{index} at={at_text} magic={magic:#x} object={object:#x} throw_info={throw_info:#x}"
        );
        let Some(decoded) = riptide_loader::eh::decode(object, throw_info) else {
            return;
        };
        eprintln!(
            "CPP-THROW type={:?} pretty={:?} image={:?}",
            decoded.type_name, decoded.pretty_type, decoded.image
        );
        let words: Vec<String> = decoded
            .words
            .iter()
            .map(|word| format!("{word:#x}"))
            .collect();
        eprintln!(
            "CPP-THROW words=[{}] first_module={:?}",
            words.join(", "),
            decoded.first_word_module
        );
        match &decoded.payload {
            riptide_loader::eh::Payload::ComError { hresult } => {
                eprintln!("CPP-THROW com_error hr={hresult:#010x}");
            }
            riptide_loader::eh::Payload::SystemError {
                message,
                code,
                category,
            } => {
                eprintln!(
                    "CPP-THROW system_error message={message:?} code={code:?} category={category:?}"
                );
            }
            riptide_loader::eh::Payload::Scalar(value) => {
                eprintln!("CPP-THROW scalar={value:#x}");
            }
            riptide_loader::eh::Payload::None => {}
        }
        let mut frames = [std::ptr::null_mut(); 16];
        // SAFETY: sixteen frames into our own stack; the array has room.
        let captured = unsafe {
            RtlCaptureStackBackTrace(
                0,
                frames.len() as u32,
                frames.as_mut_ptr(),
                std::ptr::null_mut(),
            )
        };
        for (frame, address) in frames.iter().take(captured as usize).enumerate() {
            let address = *address as usize;
            let text = riptide_loader::eh::module_of(address)
                .map(|module| module.describe())
                .unwrap_or_else(|| format!("{address:#x}"));
            eprintln!("CPP-THROW frame {frame} {text}");
        }
    }

    /// Logs the first frames and registers at a title breakpoint. The title installs its
    /// own handler, so the unhandled-exception filter never sees these; a vectored handler
    /// runs first, records the context, and passes the exception on unchanged.
    unsafe extern "system" fn breakpoint_context(info: *mut EXCEPTION_POINTERS) -> i32 {
        if info.is_null() {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let record = unsafe { (*info).ExceptionRecord };
        if record.is_null() {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let code = unsafe { (*record).ExceptionCode };
        let context = unsafe { (*info).ContextRecord };
        if code == STATUS_SINGLE_STEP {
            let target = HOOK_REINSERT.swap(0, Ordering::AcqRel);
            if target != 0 {
                if !context.is_null() {
                    // SAFETY: the context the system passes, to continue from.
                    unsafe { (*context).EFlags &= !0x100 };
                }
                reinsert_hook(target);
                eprintln!("HOOK single-step resume {target:#x}");
                return EXCEPTION_CONTINUE_EXECUTION;
            }
            return EXCEPTION_CONTINUE_SEARCH;
        }
        if code == STATUS_BREAKPOINT && !context.is_null() {
            // SAFETY: the context the system passes.
            let rip = unsafe { (*context).Rip as usize };
            if let Some(index) = hook_at(rip) {
                let hits = HOOK_HITS.fetch_add(1, Ordering::Relaxed);
                if index == 2 {
                    // SAFETY: the context the system passes.
                    let (rcx, rdx) = unsafe { ((*context).Rcx as usize, (*context).Rdx as usize) };
                    let mode = if readable_len(rcx + 0x30, 1) == 1 {
                        // SAFETY: readable_len checked the byte.
                        unsafe { *((rcx + 0x30) as *const u8) }
                    } else {
                        0xff
                    };
                    let sil = (rdx & 0xff) as u8;
                    let phase = PHASE_GUARD_HITS.fetch_add(1, Ordering::Relaxed) + 1;
                    if mode == 2 && sil == 3 {
                        let menu = PHASE_GUARD_MENU.fetch_add(1, Ordering::Relaxed) + 1;
                        eprintln!(
                            "PHASE-GUARD menu hits={phase} menu_hits={menu} mode={mode} sil={sil} rcx={rcx:#x} rdx={rdx:#x} tid={}",
                            unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                        );
                    } else if phase <= 32 {
                        eprintln!(
                            "PHASE-GUARD hits={phase} mode={mode} sil={sil} rcx={rcx:#x} rdx={rdx:#x} tid={}",
                            unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                        );
                    }
                }
                if index != 2 && hits < 16 {
                    // SAFETY: the context and the title's registers are readable.
                    unsafe {
                        eprintln!(
                            "HOOK {} rip={rip:#x} {} tid={} rcx={:#x} rdx={:#x} r8={:#x} r9={:#x} rsp={:#x}",
                            HOOK_NAMES[index],
                            riptide_loader::boot::describe(rip),
                            windows_sys::Win32::System::Threading::GetCurrentThreadId(),
                            (*context).Rcx,
                            (*context).Rdx,
                            (*context).R8,
                            (*context).R9,
                            (*context).Rsp,
                        );
                    }
                }
                if index == 0
                    && let Some(title_base) = riptide_loader::boot::main_base()
                {
                    // SAFETY: the context the system passes; the hook is the trace
                    // registration, so rdx is the title callback address and r8 the
                    // live range struct.
                    let (rcx, rdx, r8) = unsafe {
                        (
                            (*context).Rcx as usize,
                            (*context).Rdx as usize,
                            (*context).R8 as usize,
                        )
                    };
                    if riptide_loader::trace::is_title_trace_callback(rdx, title_base) {
                        riptide_loader::hle::xmem::map_pool_range(rdx, r8, rcx);
                    }
                }
                let address = restore_hook(index);
                // SAFETY: the context the system passes, to run the original byte.
                unsafe {
                    (*context).Rip = address as u64;
                    (*context).EFlags |= 0x100;
                }
                return EXCEPTION_CONTINUE_EXECUTION;
            }
        }
        if code == STATUS_GUARD_PAGE_VIOLATION {
            let seen = GUARD_TRACE.fetch_add(1, Ordering::Relaxed);
            if seen < 32 {
                // SAFETY: the record is valid for this dispatch.
                unsafe {
                    eprintln!(
                        "GUARD first code={code:#010x} rip={:#x} {} at={:#x} access={} tid={}",
                        (*record).ExceptionAddress as usize,
                        riptide_loader::boot::describe((*record).ExceptionAddress as usize),
                        (*record).ExceptionInformation[1],
                        (*record).ExceptionInformation[0],
                        windows_sys::Win32::System::Threading::GetCurrentThreadId(),
                    );
                }
            }
            return EXCEPTION_CONTINUE_SEARCH;
        }
        if code == 0x4001_0006 || code == 0x4001_000a {
            // SAFETY: the record is valid for this dispatch; the readers validate
            // every address before touching it.
            unsafe { log_debug_string(code, record) };
        }
        if code as u32 == riptide_loader::eh::CPP_EXCEPTION {
            // SAFETY: as above; this only reads the thrown object and stack.
            unsafe { log_cpp_throw(record) };
        }
        if code != STATUS_BREAKPOINT
            && code != STATUS_ACCESS_VIOLATION
            && code != STATUS_ILLEGAL_INSTRUCTION
            && code != STATUS_STACK_OVERFLOW
            && code != STATUS_INT_DIVIDE_BY_ZERO
            && code != STATUS_PRIVILEGED_INSTRUCTION
        {
            let seen = EXCEPTION_TRACE.fetch_add(1, Ordering::Relaxed);
            if seen < 32 {
                // SAFETY: as above.
                unsafe {
                    eprintln!(
                        "EXCEPTION-OTHER code={code:#010x} rip={:#x} {} info0={:#x} info1={:#x} tid={}",
                        (*record).ExceptionAddress as usize,
                        riptide_loader::boot::describe((*record).ExceptionAddress as usize),
                        (*record).ExceptionInformation[0],
                        (*record).ExceptionInformation[1],
                        windows_sys::Win32::System::Threading::GetCurrentThreadId(),
                    );
                }
            }
        }
        if matches!(
            code,
            STATUS_ACCESS_VIOLATION
                | STATUS_ILLEGAL_INSTRUCTION
                | STATUS_STACK_OVERFLOW
                | STATUS_INT_DIVIDE_BY_ZERO
                | STATUS_PRIVILEGED_INSTRUCTION
        ) {
            // The title's own crash handler catches the fault later; log the
            // first-chance record here, before it is transformed into a dump. The
            // resource watch's guard/AV handler is registered in front of this one,
            // so its handled faults never reach this line.
            let seen = FIRST_CHANCE.fetch_add(1, Ordering::Relaxed);
            if seen < FIRST_CHANCE_LIMIT {
                let at = unsafe { (*record).ExceptionAddress as usize };
                let info0 = unsafe { (*record).ExceptionInformation[0] };
                let info1 = unsafe { (*record).ExceptionInformation[1] };
                eprintln!(
                    "EXCEPTION first code={code:#010x} rip={at:#x} {} info0={info0:#x} info1={info1:#x}",
                    riptide_loader::boot::describe(at)
                );
                riptide_loader::hle::d3d12_xs::dump_behavior();
                let context = unsafe { (*info).ContextRecord };
                if !context.is_null() {
                    unsafe {
                        eprintln!(
                            "EXCEPTION regs rax={:#x} rbx={:#x} rcx={:#x} rdx={:#x} rsi={:#x} rdi={:#x} rbp={:#x} rsp={:#x} r8={:#x} r9={:#x} r10={:#x} r11={:#x} r12={:#x} r13={:#x} r14={:#x} r15={:#x}",
                            (*context).Rax,
                            (*context).Rbx,
                            (*context).Rcx,
                            (*context).Rdx,
                            (*context).Rsi,
                            (*context).Rdi,
                            (*context).Rbp,
                            (*context).Rsp,
                            (*context).R8,
                            (*context).R9,
                            (*context).R10,
                            (*context).R11,
                            (*context).R12,
                            (*context).R13,
                            (*context).R14,
                            (*context).R15,
                        );
                        if std::env::var_os("RIPTIDE_BREAKPOINT_TABLE").is_some() {
                            let r14 = (*context).R14 as usize;
                            eprintln!("EXCEPTION table r14={r14:#x}");
                            for base in [0x270usize, 0x290] {
                                for index in 0..16usize {
                                    let at = r14.wrapping_add(base).wrapping_add(index * 8);
                                    if readable_len(at, 8) != 8 {
                                        break;
                                    }
                                    // SAFETY: readable_len checked eight bytes.
                                    let value = *(at as *const u64);
                                    eprintln!(
                                        "EXCEPTION table +{base:#x}[{index}] at={at:#x} value={value:#x} owner={}",
                                        if value == 0 {
                                            "null".to_string()
                                        } else {
                                            rsi_owner(value as usize)
                                        }
                                    );
                                    if value != 0 && readable_len(value as usize, 8) == 8 {
                                        let vtable = *(value as *const u64);
                                        let field8 = if readable_len(value as usize + 8, 4) == 4 {
                                            *(value as *const u32).add(2)
                                        } else {
                                            0
                                        };
                                        let field48 = if readable_len(value as usize + 0x48, 8) == 8
                                        {
                                            *((value as usize + 0x48) as *const u64)
                                        } else {
                                            0
                                        };
                                        eprintln!(
                                            "EXCEPTION table +{base:#x}[{index}] vtable={vtable:#x} {} field8={field8:#x} field48={field48:#x} owner48={}",
                                            riptide_loader::boot::describe(vtable as usize),
                                            rsi_owner(field48 as usize)
                                        );
                                    }
                                }
                            }
                            let image_base = r14.wrapping_sub(0xa9437a8);
                            for (name, offset) in [
                                ("size_bank0", 0xa943930usize),
                                ("size_bank1", 0xa943934),
                                ("free_mask", 0x6891a08),
                                ("slot_table", 0x75d5a60),
                            ] {
                                let at = image_base.wrapping_add(offset);
                                if readable_len(at, 4) == 4 {
                                    // SAFETY: readable_len checked four bytes.
                                    let value = *(at as *const u32);
                                    eprintln!(
                                        "EXCEPTION global {name} at={at:#x} value={value:#x} ({value})"
                                    );
                                }
                            }
                            let device_slot = image_base.wrapping_add(0x8759d00);
                            if readable_len(device_slot, 8) == 8 {
                                // SAFETY: readable_len checked eight bytes.
                                let device = *(device_slot as *const u64) as usize;
                                let vtable = if device != 0 && readable_len(device, 8) == 8 {
                                    // SAFETY: readable_len checked eight bytes.
                                    *(device as *const u64) as usize
                                } else {
                                    0
                                };
                                let slot = if vtable != 0 && readable_len(vtable + 0x138, 8) == 8 {
                                    // SAFETY: readable_len checked eight bytes.
                                    *((vtable + 0x138) as *const u64) as usize
                                } else {
                                    0
                                };
                                eprintln!(
                                    "EXCEPTION device ptr={device:#x} {} vtable={vtable:#x} {} slot138={slot:#x} {} owner={:?}",
                                    riptide_loader::boot::describe(device),
                                    riptide_loader::boot::describe(vtable),
                                    riptide_loader::boot::describe(slot),
                                    riptide_loader::hle::owner(device),
                                );
                            }
                            for index in 0..8usize {
                                let at = r14.wrapping_add(0x270).wrapping_add(index * 8);
                                if readable_len(at, 8) != 8 {
                                    break;
                                }
                                // SAFETY: readable_len checked eight bytes.
                                let entry = *(at as *const u64) as usize;
                                if entry == 0 || readable_len(entry, 0x58) != 0x58 {
                                    continue;
                                }
                                // SAFETY: readable_len checked the object.
                                let field40 = *((entry + 0x40) as *const u64);
                                let inner_kind =
                                    if field40 != 0 && readable_len(field40 as usize, 8) == 8 {
                                        let vtable = *(field40 as *const u64);
                                        format!(
                                            "{vtable:#x} {}",
                                            riptide_loader::boot::describe(vtable as usize)
                                        )
                                    } else {
                                        "null".to_string()
                                    };
                                eprintln!(
                                    "EXCEPTION object[{index}] entry={entry:#x} field40={field40:#x} inner={inner_kind}"
                                );
                            }
                        }
                    }
                }
                let mut frames = [std::ptr::null_mut(); 8];
                // SAFETY: eight frames into our own stack; the array has room.
                let captured = unsafe {
                    RtlCaptureStackBackTrace(
                        0,
                        frames.len() as u32,
                        frames.as_mut_ptr(),
                        std::ptr::null_mut(),
                    )
                };
                for (index, frame) in frames.iter().take(captured as usize).enumerate() {
                    let address = *frame as usize;
                    eprintln!(
                        "EXCEPTION frame {index} {address:#x} {}",
                        riptide_loader::boot::describe(address)
                    );
                }
            }
        }
        if code != STATUS_BREAKPOINT {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let context = unsafe { (*info).ContextRecord };
        let rip = if context.is_null() {
            unsafe { (*record).ExceptionAddress as usize }
        } else {
            unsafe { (*context).Rip as usize }
        };
        eprintln!(
            "BREAKPOINT rip={rip:#x} {}",
            riptide_loader::boot::describe(rip)
        );
        if let Some(base) = riptide_loader::boot::main_base()
            && rip == base + 0x247af2d
            && !context.is_null()
        {
            // SAFETY: the fault-time stack frame and the title's .data are
            // readable; the values are the ones the assert used.
            unsafe {
                let rsp = (*context).Rsp as usize;
                let low = std::ptr::read_unaligned((rsp + 0x70) as *const u64);
                let high = std::ptr::read_unaligned((rsp + 0x78) as *const u64);
                let global = std::ptr::read_unaligned((base + 0x75e6ff0) as *const u64);
                let global_next = std::ptr::read_unaligned((base + 0x75e6ff0 + 8) as *const u64);
                let span = high.wrapping_sub(low);
                eprintln!(
                    "BREAKPOINT span low={low:#x} high={high:#x} span={span:#x} global={global:#x} global_next={global_next:#x} span_plus_global={:#x} limit={:#x}",
                    span.wrapping_add(global),
                    0x1fffff
                );
            }
        }
        riptide_loader::hle::d3d12_xs::dump_behavior();
        if !context.is_null() {
            let rsi = unsafe { (*context).Rsi as usize };
            eprintln!("BREAKPOINT rsi={rsi:#x} owner={}", rsi_owner(rsi));
            dump_rsi(rsi);
            if std::env::var_os("RIPTIDE_BREAKPOINT_TABLE").is_some() {
                let r14 = unsafe { (*context).R14 as usize };
                eprintln!("BREAKPOINT table r14={r14:#x}");
                for base in [0x270usize, 0x290] {
                    for index in 0..16usize {
                        let at = r14.wrapping_add(base).wrapping_add(index * 8);
                        if readable_len(at, 8) != 8 {
                            break;
                        }
                        // SAFETY: readable_len checked eight bytes.
                        let value = unsafe { *(at as *const u64) };
                        eprintln!(
                            "BREAKPOINT table +{base:#x}[{index}] at={at:#x} value={value:#x} owner={}",
                            if value == 0 {
                                "null".to_string()
                            } else {
                                rsi_owner(value as usize)
                            }
                        );
                    }
                }
            }
            dump_context_paths(unsafe { &*context });
        }
        let mut frames = [std::ptr::null_mut(); 12];
        // SAFETY: twelve frames into our own stack; the array has room.
        let captured = unsafe {
            RtlCaptureStackBackTrace(
                0,
                frames.len() as u32,
                frames.as_mut_ptr(),
                std::ptr::null_mut(),
            )
        };
        for (index, frame) in frames.iter().take(captured as usize).enumerate() {
            let address = *frame as usize;
            eprintln!(
                "BREAKPOINT frame {index} {address:#x} {}",
                riptide_loader::boot::describe(address)
            );
        }
        EXCEPTION_CONTINUE_SEARCH
    }

    unsafe extern "system" fn entry_fault(info: *const EXCEPTION_POINTERS) -> i32 {
        if !info.is_null() {
            let record = unsafe { (*info).ExceptionRecord };
            if !record.is_null() {
                let rip = unsafe { (*record).ExceptionAddress as usize };
                eprintln!(
                    "ENTRY FAULT rip={rip:#x} {}",
                    riptide_loader::boot::describe(rip)
                );
                let code = unsafe { (*record).ExceptionCode };
                eprintln!("ENTRY FAULT code={code:#010x}");
                for import in riptide_loader::win::last_bound(5) {
                    eprintln!("ENTRY FAULT last import {import}");
                }
            }
        }
        EXCEPTION_CONTINUE_SEARCH
    }

    pub fn main() -> Result<()> {
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::INFO)
            .with_writer(std::io::stderr)
            .init();

        let mut exe = None;
        let mut cache = None;
        let mut no_entry = false;
        let mut runner_hash = None;
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--exe" => exe = args.next().map(PathBuf::from),
                "--cache" => cache = args.next().map(PathBuf::from),
                "--no-entry" => no_entry = true,
                "--runner-hash" => runner_hash = args.next(),
                other => bail!(
                    "unknown argument {other}; usage: --exe <path> --cache <dir> [--no-entry] [--runner-hash <sha256>]"
                ),
            }
        }
        let exe = exe.ok_or_else(|| anyhow::anyhow!("missing --exe"))?;
        let cache = cache.ok_or_else(|| anyhow::anyhow!("missing --cache"))?;
        run(&exe, &cache, no_entry, runner_hash)
    }

    fn run(exe: &Path, cache: &Path, no_entry: bool, runner_hash: Option<String>) -> Result<()> {
        std::fs::create_dir_all(cache).with_context(|| format!("creating {}", cache.display()))?;
        let bytes = std::fs::read(exe).with_context(|| format!("reading {}", exe.display()))?;
        let prepared = prepare(&bytes)?;
        let main = win::load(&prepared, cache)?;
        riptide_loader::hle::set_main_base(main.base());
        let title_dir = exe
            .parent()
            .ok_or_else(|| anyhow::anyhow!("the executable has no parent folder"))?;
        riptide_loader::hle::xgameruntime::set_title_dir(title_dir);

        let wanted = |name: &str| {
            matches!(
                name,
                "bink2scarlett.dll"
                    | "xboxbvhbuilder.dll"
                    | "amd_fidelityfx_loader_xbox.dll"
                    | "libhttpclient.gdk.dll"
                    | "xcurl.dll"
            )
        };
        let dlls = win::load_title_dlls(main.info(), title_dir, cache, &wanted)?;
        let mut modules = vec![(
            "game_scarlett_master.exe".to_string(),
            main.base(),
            main.info().size_of_image as usize,
        )];
        for (name, dll) in &dlls {
            modules.push((name.clone(), dll.base(), dll.info().size_of_image as usize));
        }
        riptide_loader::boot::set_modules(modules);
        install_title_hooks(main.base(), riptide_loader::trace::selected_registration());
        if std::env::var_os("RIPTIDE_TRACE_WATCH").is_some_and(|value| value == "1") {
            let base = main.base();
            std::thread::spawn(move || {
                let mut last = (u64::MAX, u32::MAX, u64::MAX, u64::MAX);
                loop {
                    // SAFETY: the title image stays mapped; the RVAs are in its
                    // .data and are read-only for this watch.
                    let global =
                        unsafe { std::ptr::read_volatile((base + 0x75e6ff0) as *const u64) };
                    let count =
                        unsafe { std::ptr::read_volatile((base + 0xa94390c) as *const u32) };
                    let array0 =
                        unsafe { std::ptr::read_volatile((base + 0xa9439a8) as *const u64) };
                    let array1 =
                        unsafe { std::ptr::read_volatile((base + 0xa9439b0) as *const u64) };
                    let now = (global, count, array0, array1);
                    if now != last {
                        eprintln!(
                            "TRACE-WATCH title+0x75e6ff0={global:#x} count={count} array0={array0:#x} array1={array1:#x}"
                        );
                        last = now;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            });
        }
        // SAFETY: installs process-wide filters; they only read and log. The vectored
        // handler runs before the title's own and does not change the exception.
        unsafe {
            // First-chance instrumentation: the experiment with this handler last
            // (run 72) still stopped at the same int3, so the order is not the
            // cause; keep the first-chance view for other faults.
            AddVectoredExceptionHandler(1, Some(breakpoint_context));
            SetUnhandledExceptionFilter(Some(entry_fault));
        }
        // Debug-only: watch one 8-byte title slot and log the first instruction
        // that writes it. `RIPTIDE_WATCH_SLOT` is a title RVA (hex). The guard
        // handler is registered after the breakpoint handler, so it runs first.
        if let Some(value) = std::env::var_os("RIPTIDE_WATCH_SLOT") {
            let text = value.to_string_lossy();
            match usize::from_str_radix(text.trim_start_matches("0x"), 16) {
                Ok(rva) => {
                    let address = main.base() + rva;
                    // SAFETY: the title image is mapped; read the slot once.
                    let current = unsafe { std::ptr::read_volatile(address as *const u64) };
                    let armed = riptide_loader::hle::resource_watch::watch_slot(address as u64);
                    eprintln!(
                        "SLOT-WATCH rva={rva:#x} va={address:#x} value={current:#x} armed={armed}"
                    );
                    // Independent of the page watch: poll the slot so a write
                    // that bypasses the page protection (another alias or a
                    // kernel write) is still timestamped.
                    std::thread::spawn(move || {
                        let start = std::time::Instant::now();
                        // SAFETY: the title image stays mapped.
                        let mut last = unsafe { std::ptr::read_volatile(address as *const u64) };
                        loop {
                            std::thread::sleep(std::time::Duration::from_millis(1));
                            // SAFETY: the title image stays mapped.
                            let now = unsafe { std::ptr::read_volatile(address as *const u64) };
                            if now != last {
                                eprintln!(
                                    "SLOT-POLL t={:?} value={now:#x} (was {last:#x})",
                                    start.elapsed()
                                );
                                last = now;
                            }
                        }
                    });
                }
                Err(_) => eprintln!("SLOT-WATCH invalid RIPTIDE_WATCH_SLOT={text}"),
            }
        }
        let resolver = BootResolver::new(dlls.clone());

        let main_report = main.bind_imports(&resolver, UnimplementedPolicy::Report)?;
        let mut title_reports = Vec::new();
        for (name, dll) in &dlls {
            let report = dll
                .bind_imports(&resolver, UnimplementedPolicy::Report)
                .with_context(|| format!("binding {name}"))?;
            title_reports.push((name.clone(), report));
        }

        let report_path = cache.join("loader-report.txt");
        let mut report = File::create(&report_path)?;
        if let Some(hash) = &runner_hash {
            writeln!(report, "runner sha256={hash}")?;
        }
        writeln!(
            report,
            "mode: {}",
            if no_entry { "bind-only" } else { "entry" }
        )?;
        if no_entry && let Some(missing) = main_report.missing.first() {
            writeln!(report, "first missing: {}!{}", missing.dll, missing.symbol)?;
        }
        writeln!(
            report,
            "parsed: base={:#x} entry={:#x} imports={} sections={} tls={}",
            main.base(),
            main.info().entry_rva,
            main.info().import_count(),
            main.info().sections.len(),
            main.info()
                .tls
                .as_ref()
                .map_or(0, |tls| tls.callback_rvas.len())
        )?;
        writeln!(
            report,
            "bound: hle={} host={} title={} missing={}",
            main_report.hle,
            main_report.host,
            main_report.title,
            main_report.missing.len()
        )?;
        writeln!(report, "traps bound: {}", main_report.missing.len())?;
        for (name, title_report) in &title_reports {
            writeln!(
                report,
                "title {name}: hle={} host={} title={} missing={}",
                title_report.hle,
                title_report.host,
                title_report.title,
                title_report.missing.len()
            )?;
            for missing in &title_report.missing {
                writeln!(
                    report,
                    "missing: {name} wants {}!{}",
                    missing.dll, missing.symbol
                )?;
            }
        }
        for missing in &main_report.missing {
            writeln!(report, "missing: {}!{}", missing.dll, missing.symbol)?;
        }
        report.flush()?;
        println!("report: {}", report_path.display());
        println!(
            "bound: hle={} host={} title={} missing={}",
            main_report.hle,
            main_report.host,
            main_report.title,
            main_report.missing.len()
        );
        if let Some(missing) = main_report.missing.first() {
            println!("first missing: {}!{}", missing.dll, missing.symbol);
        }
        if no_entry {
            println!("bind-only: entry not started");
            return Ok(());
        }

        // The console's fixed roots: G: is the package folder, T: is temporary storage.
        // This is a per-process DOS-device mapping, so the title's own path resolver
        // sees real drives and a host drive of the same letter is shadowed.
        let temp_root = cache.join("temp");
        let _mounts = riptide_loader::mounts::mount_fixed(title_dir, &temp_root)
            .context("mounting G: (package) and T: (temp) for the title")?;

        let main = Arc::new(main);
        // SAFETY: imports are bound, the image is mapped, and this is the one
        // title process. Entry runs until it returns or the process ends.
        let handle = unsafe { main.spawn_main(dlls) }?;
        let code = handle
            .join()
            .map_err(|_| anyhow::anyhow!("title-main thread panicked"))??;
        println!("entry returned {code}");
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::{installs_hook, readable_len};
        use riptide_loader::trace::TraceRegistration;
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE,
            VirtualAlloc, VirtualFree,
        };
        use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};

        #[test]
        fn the_gate_controls_only_the_registration_hook() {
            assert!(!installs_hook(0, TraceRegistration::Native, false));
            assert!(installs_hook(0, TraceRegistration::Bridge, false));
            assert!(installs_hook(1, TraceRegistration::Native, false));
            assert!(installs_hook(1, TraceRegistration::Native, true));
            assert!(!installs_hook(2, TraceRegistration::Native, false));
            assert!(installs_hook(2, TraceRegistration::Native, true));
        }

        #[test]
        fn readable_len_stops_at_an_uncommitted_page() {
            // SAFETY: GetSystemInfo writes to a valid output structure.
            let page = unsafe {
                let mut info: SYSTEM_INFO = std::mem::zeroed();
                GetSystemInfo(&mut info);
                info.dwPageSize as usize
            };
            // SAFETY: reserve three pages and commit only the first and last pages.
            let base = unsafe {
                let base = VirtualAlloc(std::ptr::null(), 3 * page, MEM_RESERVE, PAGE_NOACCESS);
                assert!(!base.is_null());
                for offset in [0, 2 * page] {
                    let address = base.cast::<u8>().wrapping_add(offset).cast();
                    assert_eq!(
                        VirtualAlloc(address, page, MEM_COMMIT, PAGE_READWRITE),
                        address
                    );
                }
                base
            };

            let prefix = readable_len(base as usize, 3 * page);
            let middle = base.cast::<u8>().wrapping_add(page).cast();
            // SAFETY: the middle page is still reserved within this allocation.
            assert_eq!(
                unsafe { VirtualAlloc(middle, page, MEM_COMMIT, PAGE_READONLY) },
                middle
            );
            let across_readable_regions = readable_len(base as usize, 3 * page);
            // SAFETY: release the full reservation using its base and a size of zero.
            assert_ne!(unsafe { VirtualFree(base, 0, MEM_RELEASE) }, 0);
            assert_eq!(readable_len(base as usize, page), 0);
            assert_eq!(prefix, page);
            assert_eq!(across_readable_regions, 3 * page);
        }
    }
}

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    windows_impl::main()
}

#[cfg(not(windows))]
fn main() -> anyhow::Result<()> {
    println!("Windows only");
    Ok(())
}
