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

    use std::ffi::c_void;
    use std::fs::File;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use anyhow::{Context, Result, bail};
    use riptide_loader::boot::BootResolver;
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
    const HOOK_RVAS: [usize; 114] = [
        0x5c8f990, 0x56a2a60, 0x31d50, 0x1335a20, 0x550e343, 0x1856d0, 0x185761, 0x185789,
        0x1857c9, 0x1857d5, 0x18587c, 0x1856f4, 0x185712, 0x18573b, 0x186170, 0x184eb0, 0x185738,
        0x515af30, 0x538d410, 0x538d330, 0x182bd9, 0x538d477, 0x23cf0d0, 0x23caa20, 0x661f0,
        0x53ebfe0, 0x1d109c9, 0x23cf241, 0x23cf247, 0x2215bdc, 0x2215c76, 0x22159f0, 0x1c82baf,
        0x2ef0e0, 0x27ee220, 0x27ee380, 0x27edf20, 0x5268650, 0x2574a40, 0x275f863, 0x2746960,
        0x1621ae0, 0x48c90, 0x5b6104d, 0x2224350, 0x1994630, 0x5b1f6a0, 0x24784db, 0x2391b70,
        0x2391c60, 0x1621b1c, 0x11af4f0, 0x30a60a9, 0x2ef1f4, 0x442f760, 0x27ee2b9, 0x27ee2c2,
        0x27ee2d2, 0x27ee303, 0x1b13411, 0x1b1339f, 0x1b13481, 0x3db887, 0x3db7f0, 0x3db115e,
        0x3db1161, 0x3db1191, 0x3db854, 0x3db1040, 0x582c8e0, 0x2207680, 0x2206150, 0x2212218,
        0x2212277, 0x2212930, 0x7cc8e0, 0xe795a8, 0xe79a6e, 0xe7956d, 0x54b210, 0x27ee3dc,
        0x27ee268, 0x2206480, 0x2208bf0, 0x1c99540, 0x2692c0, 0xe78ecb, 0xe78c00, 0xe78e7c,
        0xe78eba, 0xe78d37, 0xe78f11, 0xe78f0c, 0xe78ee7, 0xe7971e, 0xe79900, 0xe799a5, 0x1df3de0,
        0x512a4b2, 0x1df3e50, 0x1df3e3d, 0x1b13422, 0xe795c9, 0xe79750, 0xe79764, 0xe79988,
        0x583e719, 0x583e72d, 0x1b134cd, 0x5bdd5b5, 0x5bdd5b9, 0x5bdd666, 0x27ee380, 0x1E6_C110,
    ];
    const HOOK_NAMES: [&str; 114] = [
        "filter-register",
        "filter",
        "phase-guard",
        "av-object",
        "dest-load",
        "object-init",
        "object-link",
        "object-link-skip",
        "object-vt10-false",
        "object-vt48-false",
        "object-relink",
        "gate-vt10",
        "gate-vt48",
        "gate-vt8",
        "object-vt8",
        "object-create",
        "prelink",
        "insert-guard",
        "header-restore",
        "resource-erase",
        "caller-object",
        "class-point",
        "state-point",
        "quit-point",
        "app-state",
        "phase-dispatch",
        "pump-result",
        "frame-tick",
        "tick-return",
        "stall-entry",
        "stall-retry",
        "beat",
        "main-exit",
        "movie-step",
        "acct-tracker",
        "acct-row",
        "acct-init",
        "ui-update",
        "vfs-mount",
        "vfs-init",
        "vfs-register",
        "vfs-open",
        "vfs-lookup",
        "gameconfig",
        "uiclone",
        "uihost-insert",
        "acct-factory",
        "regclass-check",
        "row-name",
        "row-visible",
        "vfs-result",
        "ui-activate",
        "page-activate",
        "movie-decode",
        "movie-writeback",
        "name-signin",
        "name-user",
        "name-valid",
        "name-service",
        "usersvc",
        "usersvc-result",
        "user-record",
        "refresh-count",
        "refresh-pending",
        "insert",
        "insert-user",
        "insert-alloc",
        "record-cmp",
        "record-remove",
        "accept-user",
        "publish-user",
        "user-event",
        "cb-validate",
        "cb-skip",
        "cb-update",
        "user-compare",
        "compare-result",
        "word-copyback",
        "compare-gate",
        "state-pred",
        "row-name-ptr",
        "acct-store",
        "std-invoker",
        "node-register",
        "node-link",
        "list-dispatch",
        "dispatch-call",
        "frontend-tick",
        "gate-1",
        "gate-2",
        "exit-1",
        "exit-2",
        "exit-3",
        "exit-4",
        "branch-1",
        "copyback-path",
        "copyback-base",
        "user-update",
        "user-ready-test",
        "update-body",
        "update-earlyout",
        "signed-query-jmp",
        "signed-query-ret",
        "sync-divert",
        "sync-r12",
        "record-fill",
        "fill-id",
        "fill-name",
        "name-getter",
        "tag-call",
        "tag-ret",
        "tag-table",
        "row-updater",
        "pager-init",
    ];
    static HOOK_ADDRESS: [AtomicUsize; 114] = [
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
    ];
    static HOOK_ORIGINAL: [AtomicUsize; 114] = [
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
    ];
    // The site whose original byte is running under the trap flag. This must be
    // per thread: two threads that take a hook at the same time would otherwise
    // overwrite one another's site, and the loser's single-step trap would be
    // left unhandled (a second-chance 0x80000004 inside the title, which is the
    // frame-105..1560 dump).
    thread_local! {
        static PENDING_HOOK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    fn set_pending_hook(address: usize) {
        PENDING_HOOK.with(|slot| slot.set(address));
    }

    fn take_pending_hook() -> usize {
        PENDING_HOOK.with(|slot| slot.replace(0))
    }
    static HOOK_REDIRECT: AtomicUsize = AtomicUsize::new(0);
    static INSERT_SKIPS: AtomicUsize = AtomicUsize::new(0);
    static INSERT_CHECKS: AtomicUsize = AtomicUsize::new(0);
    static PRESERVE_DEST: AtomicUsize = AtomicUsize::new(0);
    static PRESERVE_0: AtomicUsize = AtomicUsize::new(0);
    static PRESERVE_8: AtomicUsize = AtomicUsize::new(0);
    static PRESERVE_10: AtomicUsize = AtomicUsize::new(0);
    static PRESERVE_18: AtomicUsize = AtomicUsize::new(0);
    static RESOURCE_ERASE_CHECKS: AtomicUsize = AtomicUsize::new(0);
    static CLASS_ERASE_DESTROYS: AtomicUsize = AtomicUsize::new(0);
    static CLASS_ERASE_ENABLED: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    static CLASS_ERASE_LAST: AtomicUsize = AtomicUsize::new(0);
    static RESOURCE_ERASE_SKIPS: AtomicUsize = AtomicUsize::new(0);
    static TRAMPOLINE_SKIPS: AtomicUsize = AtomicUsize::new(0);
    static TRAMPOLINE_NORMALS: AtomicUsize = AtomicUsize::new(0);
    static ERASE_GUARD_HITS: AtomicUsize = AtomicUsize::new(0);
    static ERASE_GUARD_NORMALS: AtomicUsize = AtomicUsize::new(0);
    static ERASE_GUARD_ENABLED: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    static ERASE_NOOP_ENABLED: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    static ERASE_NOOP_LIMIT: AtomicUsize = AtomicUsize::new(0);
    static ERASE_NOOP_AFTER: AtomicUsize = AtomicUsize::new(0);
    static ERASE_NOOP_SKIPS: AtomicUsize = AtomicUsize::new(0);
    static ERASE_SKIP_TARGET_ENABLED: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    static ERASE_SKIP_MISMATCH_ENABLED: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    static ERASE_SKIP_SIGNATURE_ENABLED: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    static ERASE_SKIP_STATE: AtomicUsize = AtomicUsize::new(0);
    static ERASE_SKIP_KEY: AtomicUsize = AtomicUsize::new(0);
    static ERASE_SKIP_TARGET_TABLE: AtomicUsize = AtomicUsize::new(0);
    static ERASE_SKIP_TARGET_NODE: AtomicUsize = AtomicUsize::new(0);
    static ERASE_SKIP_TARGET_HITS: AtomicUsize = AtomicUsize::new(0);
    static ERASE_BEGIN_GUARD_ENABLED: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    static ERASE_TRACE_ENABLED: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    static ERASE_BEGIN_HITS: AtomicUsize = AtomicUsize::new(0);
    static ERASE_BEGIN_NORMALS: AtomicUsize = AtomicUsize::new(0);
    static ERASE_TRACE_KEY: AtomicUsize = AtomicUsize::new(0);
    static ERASE_TRACE_BEGIN: AtomicUsize = AtomicUsize::new(0);
    static ERASE_TRACE_END: AtomicUsize = AtomicUsize::new(0);
    static ERASE_TRACE_COUNT: AtomicUsize = AtomicUsize::new(0);
    static ERASE_TRACE_ZERO: AtomicUsize = AtomicUsize::new(0);
    static ERASE_TRACE_SIGNED: AtomicUsize = AtomicUsize::new(0);
    static ERASE_FILL_BEGIN_ENABLED: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    static ERASE_FILL_HITS: AtomicUsize = AtomicUsize::new(0);
    static ERASE_FILL_NONZERO: AtomicUsize = AtomicUsize::new(0);
    static ERASE_FILL_NO_CALLER: AtomicUsize = AtomicUsize::new(0);
    static ERASE_LAST_NODE: AtomicUsize = AtomicUsize::new(0);
    static ERASE_LAST_BEGIN: AtomicUsize = AtomicUsize::new(0);
    static ERASE_LAST_OUT: AtomicUsize = AtomicUsize::new(0);
    static ERASE_LAST_KEY: AtomicUsize = AtomicUsize::new(0);
    static ERASE_LAST_N0: AtomicUsize = AtomicUsize::new(0);
    static ERASE_LAST_N8: AtomicUsize = AtomicUsize::new(0);
    static ERASE_DELTA_GUARD_ENABLED: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    static ERASE_DELTA_HITS: AtomicUsize = AtomicUsize::new(0);
    static ERASE_DELTA_NORMALS: AtomicUsize = AtomicUsize::new(0);
    static ERASE_DELTA_FIX_HITS: AtomicUsize = AtomicUsize::new(0);
    static ERASE_DELTA_FIX_ENABLED: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    static ORIGINAL_SET_EVENT: AtomicUsize = AtomicUsize::new(0);
    static ORIGINAL_WAIT_SINGLE: AtomicUsize = AtomicUsize::new(0);
    static ORIGINAL_RELEASE_SEM: AtomicUsize = AtomicUsize::new(0);
    static EXIT_EVENT_HANDLE: AtomicUsize = AtomicUsize::new(0);
    static EVENT_TRACE_HITS: AtomicUsize = AtomicUsize::new(0);
    static EVENT_WAIT_HITS: AtomicUsize = AtomicUsize::new(0);
    static PUMP_WAIT_HITS: AtomicUsize = AtomicUsize::new(0);
    /// The title-hook single-step resumes. Logging every one cost more than
    /// the hook itself in the scene (74k lines in 84 s); the count is logged
    /// at the end, the first 32 lines name the hot address.
    static HOOK_RESUME_COUNT: AtomicUsize = AtomicUsize::new(0);
    static NT_QUERY_OBJECT: AtomicUsize = AtomicUsize::new(0);
    static ORIGINAL_CREATE_SEM_EX: AtomicUsize = AtomicUsize::new(0);
    static ORIGINAL_CREATE_SEM: AtomicUsize = AtomicUsize::new(0);
    static SEM_CREATE_HITS: AtomicUsize = AtomicUsize::new(0);
    static ORIGINAL_CREATE_THREAD: AtomicUsize = AtomicUsize::new(0);
    static CREATE_THREAD_HITS: AtomicUsize = AtomicUsize::new(0);
    static RELEASE_870: AtomicUsize = AtomicUsize::new(0);
    static RELEASE_874: AtomicUsize = AtomicUsize::new(0);
    static RELEASE_878: AtomicUsize = AtomicUsize::new(0);
    static RELEASE_87C: AtomicUsize = AtomicUsize::new(0);
    static HOOK_HITS: AtomicUsize = AtomicUsize::new(0);
    static LAST_BEAT_TID: AtomicUsize = AtomicUsize::new(0);
    static WAIT_STUCK_ACTIVE: AtomicUsize = AtomicUsize::new(0);
    static WAIT_STUCK_HANDLE: AtomicUsize = AtomicUsize::new(0);
    static WAIT_STUCK_START: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    static WAIT_STUCK_FRAMES: [AtomicUsize; 12] = [const { AtomicUsize::new(0) }; 12];
    static LAST_BEAT_CALLER: AtomicUsize = AtomicUsize::new(0);
    static BEAT_TOTAL: AtomicUsize = AtomicUsize::new(0);
    static MAIN_EXITS: AtomicUsize = AtomicUsize::new(0);
    static PHASE_GUARD_HITS: AtomicUsize = AtomicUsize::new(0);
    static PHASE_GUARD_MENU: AtomicUsize = AtomicUsize::new(0);
    static AV_ENTRY_HITS: AtomicUsize = AtomicUsize::new(0);
    static AV_ENTRY_WRITES: AtomicUsize = AtomicUsize::new(0);
    static AV_DEST_WRITES: AtomicUsize = AtomicUsize::new(0);
    static AV_DEST_LOAD_HITS: AtomicUsize = AtomicUsize::new(0);

    fn set_byte(address: usize, byte: u8) {
        let mut old = 0u32;
        // The hook byte is written from several threads: `restore_hook` before a
        // single-step and `reinsert_hook` after it, plus the installer. Toggling
        // the protection per write lets one thread's restore-to-read-only land
        // between another thread's make-writable and its store, which faults on
        // the hook byte itself (a write violation inside `.text`, at frame 13-121
        // in most runs). The page is therefore made writable once and left so:
        // `VirtualProtect` on an already-writable page is a no-op that re-reports
        // the current protection.
        //
        // SAFETY: our own title image; the byte is in a committed page.
        unsafe {
            VirtualProtect(
                address as *const _,
                1,
                windows_sys::Win32::System::Memory::PAGE_EXECUTE_READWRITE,
                &mut old,
            );
            (address as *mut u8).write_volatile(byte);
        }
    }

    /// `RIPTIDE_WATCHDOG_PASS`: the title's frame watchdog at +0x2215b80 fails
    /// an entry when its elapsed time reaches the threshold (the short `jae`
    /// at +0x2215bdc to the `__fastfail` at +0x2215c35). Two NOPs let the loop
    /// continue, so the first colour can be seen behind the assert. Diagnostic
    /// only; the bytes are checked before the patch.
    fn install_watchdog_pass(base: usize) {
        if std::env::var_os("RIPTIDE_WATCHDOG_PASS").is_none() {
            return;
        }
        let site = base + 0x2215bdc;
        // SAFETY: the mapped title image holds the two bytes.
        let current = unsafe { std::slice::from_raw_parts(site as *const u8, 2) };
        if current != [0x73_u8, 0x2e].as_slice() {
            eprintln!(
                "WATCHDOG-PASS refused site={site:#x} found={}",
                current
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            );
            return;
        }
        set_byte(site, 0x90);
        set_byte(site + 1, 0x90);
        eprintln!("WATCHDOG-PASS installed site={site:#x} 732e -> 9090");
    }

    /// `RIPTIDE_FASTFAIL_PROBE`: replace every `int 29h` (Windows x64 `__fastfail`)
    /// in the title's `.text` with an `int3`, so the vectored handler logs the
    /// site instead of the fast fail taking the process down silently.
    fn install_fastfail_probe(base: usize) {
        if std::env::var_os("RIPTIDE_FASTFAIL_PROBE").is_none() {
            return;
        }
        // A linear sweep of .text with capstone finds exactly one real
        // `int 29h` at 0x55e9bf4; the 102 other `cd 29` byte pairs are inside
        // other instructions, and rewriting them broke boot.
        let site = base + 0x55e9bf4;
        // SAFETY: the site is in the mapped title .text.
        let current = unsafe { *(site as *const u16) };
        if current != 0x29cd {
            eprintln!("FASTFAIL-PROBE refused site={site:#x} found={current:#06x}");
            return;
        }
        set_byte(site, 0xcc);
        eprintln!("FASTFAIL-PROBE installed site={site:#x} cd29 -> cc");
    }

    /// Patches `int3` into the title's filter registration/filter body and,
    /// when `RIPTIDE_PHASE_PROBE` is set, the Game Init phase guard. The
    /// vectored handler restores the byte, single-steps it, and patches it back.
    fn install_title_hooks(base: usize) {
        let phase_probe = std::env::var_os("RIPTIDE_PHASE_PROBE").is_some();
        let av_entry = std::env::var_os("RIPTIDE_AV_ENTRY").is_some();
        let link_trace = std::env::var_os("RIPTIDE_LINK_TRACE").is_some();
        let prelink = std::env::var_os("RIPTIDE_PRELINK").is_some();
        // The type-5 table's 0x20-byte sentinel is overwritten by the copy
        // payload; preserving it is the proven narrow fix and is on by default
        // (opt out with RIPTIDE_NO_PRESERVE_HEADER).
        let preserve = std::env::var_os("RIPTIDE_NO_PRESERVE_HEADER").is_none();
        let caller_object = std::env::var_os("RIPTIDE_CALLER_OBJECT").is_some();
        let class_erase = std::env::var_os("RIPTIDE_CLASS_ERASE").is_some();
        CLASS_ERASE_ENABLED.store(class_erase, Ordering::Release);
        let class_point = std::env::var_os("RIPTIDE_CLASS_POINT").is_some();
        let state_point = std::env::var_os("RIPTIDE_STATE_POINT").is_some();
        let quit_point = std::env::var_os("RIPTIDE_QUIT_POINT").is_some();
        let app_state = std::env::var_os("RIPTIDE_APP_STATE").is_some();
        let phase_dispatch = std::env::var_os("RIPTIDE_PHASE_DISPATCH").is_some();
        let pump_result = std::env::var_os("RIPTIDE_PUMP_RESULT").is_some();
        let frame_tick = std::env::var_os("RIPTIDE_FRAME_TICK").is_some();
        let tick_return = std::env::var_os("RIPTIDE_TICK_RETURN").is_some();
        let stall_probe = std::env::var_os("RIPTIDE_STALL_PROBE").is_some();
        // `RIPTIDE_STALL_UNWIND` installs only the one-shot retry hook and the
        // table sampler, so no hot hook races another thread's single-step.
        let stall_unwind = std::env::var_os("RIPTIDE_STALL_UNWIND").is_some();
        let movie_hook = std::env::var_os("RIPTIDE_MOVIE_HOOK").is_some();
        let acct_hook = std::env::var_os("RIPTIDE_ACCT_HOOK").is_some();
        let ui_hook = std::env::var_os("RIPTIDE_UI_HOOK").is_some();
        let skip_resource = std::env::var_os("RIPTIDE_SKIP_RESOURCE_ERASE").is_some();
        for (index, rva) in HOOK_RVAS.iter().enumerate() {
            if index == 2 && !phase_probe {
                continue;
            }
            if index == 3 && !av_entry {
                continue;
            }
            if index == 4 && !av_entry {
                continue;
            }
            if (5..=15).contains(&index) && !link_trace {
                continue;
            }
            if index == 16 && !prelink {
                continue;
            }
            if index == 17 {
                continue;
            }
            if index == 18 && !(preserve || skip_resource) {
                continue;
            }
            if index == 19 && !(skip_resource || class_erase) {
                continue;
            }
            if index == 20 && !caller_object {
                continue;
            }
            if index == 21 && !class_point {
                continue;
            }
            if index == 22 && !state_point {
                continue;
            }
            if index == 23 && !quit_point {
                continue;
            }
            if index == 24 && !app_state {
                continue;
            }
            if index == 25 && !phase_dispatch {
                continue;
            }
            if index == 26 && !pump_result {
                continue;
            }
            if index == 27 && !frame_tick {
                continue;
            }
            if index == 28 && !tick_return {
                continue;
            }
            if index == 30 && !(stall_probe || stall_unwind) {
                continue;
            }
            if (index == 29 || index == 31 || index == 32) && !stall_probe {
                continue;
            }
            if (index == 33 || index == 53 || index == 54) && !movie_hook {
                continue;
            }
            if (index == 34 || index == 35 || index == 36) && !acct_hook {
                continue;
            }
            if (index == 50 || index == 51) && std::env::var_os("RIPTIDE_UI_HOOK").is_none() {
                continue;
            }
            if index == 50 && std::env::var_os("RIPTIDE_UI_HOOK").is_none() {
                continue;
            }
            if index == 52 && std::env::var_os("RIPTIDE_PAGE_PROBE").is_none() {
                continue;
            }
            if ((48..=49).contains(&index) || (55..=112).contains(&index))
                && std::env::var_os("RIPTIDE_ROW_PROBE").is_none()
            {
                continue;
            }
            if index == 47 && std::env::var_os("RIPTIDE_REGCLASS_PROBE").is_none() {
                continue;
            }
            if index == 42 && std::env::var_os("RIPTIDE_VFS_LOOKUP").is_none() {
                // The lookup runs for every asset; single-stepping it on every
                // request is both slow and the raciest place to hook. Off unless
                // asked for.
                continue;
            }
            if (index >= 37 && !(47..=113).contains(&index)) && !ui_hook {
                continue;
            }
            let address = base + rva;
            if index == 19 {
                let expected = riptide_loader::hle::resource_container::ORIGINAL;
                // SAFETY: the address is the mapped title image prologue.
                let bytes =
                    unsafe { std::slice::from_raw_parts(address as *const u8, expected.len()) };
                if bytes != expected {
                    eprintln!(
                        "RESOURCE-ERASE-SKIP refused id={} site={address:#x} found={} want={}",
                        riptide_loader::hle::resource_container::ID,
                        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>(),
                        expected
                            .iter()
                            .map(|b| format!("{b:02x}"))
                            .collect::<String>()
                    );
                    continue;
                }
            }
            // SAFETY: the mapped title image holds the byte.
            let original = unsafe { (address as *const u8).read_volatile() } as usize;
            HOOK_ADDRESS[index].store(address, Ordering::Release);
            HOOK_ORIGINAL[index].store(original, Ordering::Release);
            set_byte(address, 0xCC);
        }
        eprintln!(
            "HOOK installed {} at {:x} / {:x} phase_probe={phase_probe}",
            HOOK_NAMES.join(","),
            base + HOOK_RVAS[0],
            base + HOOK_RVAS[1]
        );
    }

    fn install_resource_erase_trampoline(base: usize) {
        if std::env::var_os("RIPTIDE_RESOURCE_ERASE_TRAMPOLINE").is_none() {
            return;
        }
        let site = base + 0x538d477;
        let original = [0x4c, 0x89, 0x63, 0x30, 0x8b];
        // SAFETY: the site is in the mapped title .text.
        let current = unsafe { std::slice::from_raw_parts(site as *const u8, original.len()) };
        if current != original {
            eprintln!(
                "RESOURCE-ERASE-TRAMPOLINE refused site={site:#x} found={} want=4c8963308b",
                current
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            );
            return;
        }
        let mut page = 0usize;
        for delta in [0x2000_0000usize, 0x3000_0000, 0x4000_0000, 0x1000_0000] {
            let candidate = base.wrapping_add(delta);
            // SAFETY: requests a private RWX page near the title.
            let p = unsafe {
                windows_sys::Win32::System::Memory::VirtualAlloc(
                    candidate as *const _,
                    0x1000,
                    windows_sys::Win32::System::Memory::MEM_COMMIT
                        | windows_sys::Win32::System::Memory::MEM_RESERVE,
                    windows_sys::Win32::System::Memory::PAGE_EXECUTE_READWRITE,
                )
            };
            if !p.is_null() {
                page = p as usize;
                break;
            }
        }
        if page == 0 {
            eprintln!("RESOURCE-ERASE-TRAMPOLINE refused: no page near {base:#x}");
            return;
        }
        let skip_counter = (&TRAMPOLINE_SKIPS as *const AtomicUsize) as usize;
        let normal_counter = (&TRAMPOLINE_NORMALS as *const AtomicUsize) as usize;
        let free_after = std::env::var_os("RIPTIDE_CLASS_ERASE_FREE").is_some();
        let inline_zero = std::env::var_os("RIPTIDE_CLASS_ERASE_INLINE").is_some();
        let epilogue = base + 0x538d529;
        let resume = base + 0x538d47e;
        let mut code: Vec<u8> = Vec::new();
        // mov rax,[rbx+0x18] (begin); mov rcx,[rax] (class)
        code.extend_from_slice(&[0x48, 0x8b, 0x43, 0x18, 0x48, 0x8b, 0x08]);
        let mut je_positions = Vec::new();
        for vtable in [0x66314a8usize, 0x66314b0, 0x6631250] {
            code.extend_from_slice(&[0x48, 0xba]);
            code.extend_from_slice(&(base + vtable).to_le_bytes());
            code.extend_from_slice(&[0x48, 0x39, 0xd1]);
            je_positions.push(code.len());
            code.extend_from_slice(&[0x0f, 0x84, 0, 0, 0, 0]);
        }
        // normal: counter, original mov [rbx+0x30],r12; mov eax,[rsi+8]
        code.extend_from_slice(&[0x48, 0xb8]);
        code.extend_from_slice(&normal_counter.to_le_bytes());
        code.extend_from_slice(&[0x48, 0xff, 0x00]);
        code.extend_from_slice(&[0x4c, 0x89, 0x63, 0x30, 0x8b, 0x46, 0x08]);
        // jmp qword ptr [rip+0] with the absolute resume address; keeps EAX
        // from `mov eax,[rsi+8]` and does not clobber a register.
        code.extend_from_slice(&[0xff, 0x25, 0, 0, 0, 0]);
        code.extend_from_slice(&resume.to_le_bytes());
        let skip = code.len();
        for position in je_positions {
            let relative = skip as i32 - (position as i32 + 6);
            code[position + 2..position + 6].copy_from_slice(&relative.to_le_bytes());
        }
        // class-matched erase: `object = begin` (RAX), `class = [begin]` (RCX),
        // `destructor = [class]` (slot 0). Call `destructor(object, edx)` so the
        // resource's scalar deleting destructor runs instead of the generic
        // tree unlink. Record the object so a later copy fault can compare it.
        let last_addr = (&CLASS_ERASE_LAST as *const AtomicUsize) as usize;
        code.extend_from_slice(&[0x48, 0xa3]); // mov [CLASS_ERASE_LAST], rax
        code.extend_from_slice(&last_addr.to_le_bytes());
        if free_after {
            code.extend_from_slice(&[0x49, 0x89, 0xc0]); // mov r8, rax (object)
            code.extend_from_slice(&[0x48, 0x8b, 0x01]); // mov rax, [rcx] (slot 0)
            code.extend_from_slice(&[0x4c, 0x89, 0xc1]); // mov rcx, r8 (this)
            code.extend_from_slice(&[0xba, 0x01, 0x00, 0x00, 0x00]); // mov edx, 1: free
            code.extend_from_slice(&[0xff, 0xd0]); // call rax
        } else if inline_zero {
            // Inline destructor without the free (the run-284 defer probe).
            code.extend_from_slice(&[0x49, 0x89, 0xc0]); // mov r8, rax (object)
            code.extend_from_slice(&[0x48, 0x8b, 0x01]); // mov rax, [rcx] (slot 0)
            code.extend_from_slice(&[0x4c, 0x89, 0xc1]); // mov rcx, r8 (this)
            code.extend_from_slice(&[0x31, 0xd2]); // xor edx, edx: no free
            code.extend_from_slice(&[0xff, 0xd0]); // call rax
        } else {
            // Defer the whole destructor: queue the owner (RAX) and let the
            // present path run the slot-0 destructor after the copy completes.
            let helper =
                riptide_loader::hle::d3d12_xs::defer_destroy as extern "system" fn(usize) as usize;
            code.extend_from_slice(&[0x50]); // push rax (object)
            code.extend_from_slice(&[0x51]); // push rcx (class)
            code.extend_from_slice(&[0x48, 0x89, 0xc1]); // mov rcx, rax
            code.extend_from_slice(&[0x48, 0xb8]); // mov rax, helper
            code.extend_from_slice(&(helper as u64).to_le_bytes());
            code.extend_from_slice(&[0xff, 0xd0]); // call rax
            code.extend_from_slice(&[0x59]); // pop rcx (class)
            code.extend_from_slice(&[0x58]); // pop rax (object)
        }
        // class-erase counter, RAX=0, jmp qword ptr [rip+0] to the epilogue.
        code.extend_from_slice(&[0x48, 0xb8]);
        code.extend_from_slice(&skip_counter.to_le_bytes());
        code.extend_from_slice(&[0x48, 0xff, 0x00]);
        code.extend_from_slice(&[0x31, 0xc0]);
        code.extend_from_slice(&[0xff, 0x25, 0, 0, 0, 0]);
        code.extend_from_slice(&epilogue.to_le_bytes());
        // SAFETY: the page is RWX and large enough.
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len()) };
        let relative = page as i64 - (site as i64 + 5);
        if relative < i32::MIN as i64 || relative > i32::MAX as i64 {
            eprintln!(
                "RESOURCE-ERASE-TRAMPOLINE refused: trampoline {page:#x} is out of rel32 range"
            );
            return;
        }
        let mut old = 0u32;
        // SAFETY: the site is title .text; make it writable for the 5-byte jmp.
        let changed = unsafe {
            windows_sys::Win32::System::Memory::VirtualProtect(
                site as *const _,
                5,
                windows_sys::Win32::System::Memory::PAGE_EXECUTE_READWRITE,
                &mut old,
            )
        };
        if changed == 0 {
            eprintln!("RESOURCE-ERASE-TRAMPOLINE refused: VirtualProtect at {site:#x}");
            return;
        }
        // SAFETY: the 5 bytes are writable and the trampoline page is mapped.
        unsafe {
            *(site as *mut u8) = 0xe9;
            std::ptr::copy_nonoverlapping(
                (relative as i32).to_le_bytes().as_ptr(),
                (site + 1) as *mut u8,
                4,
            );
            windows_sys::Win32::System::Memory::VirtualProtect(site as *const _, 5, old, &mut old);
        }
        eprintln!(
            "RESOURCE-ERASE-TRAMPOLINE installed site={site:#x} trampoline={page:#x} bytes={} skips={skip_counter:#x} normals={normal_counter:#x}",
            code.len()
        );
    }

    /// Diagnostic metadata guard at the generic hash erase `0x538d410`.
    ///
    /// A found node whose low link nibbles encode a state above 3 is not a
    /// hash node (the observed pointer-map node encodes 0xf7). The trampoline
    /// returns the not-found path without reading the value or touching the
    /// bitmap. Valid hash nodes execute the original two instructions and
    /// continue. Enabled by `RIPTIDE_ERASE_GUARD`; removable with the
    /// `hash-metadata-guard` deviation.
    /// Classify the found node for the sentinel guard: 1 means bucket
    /// head/sentinel (skip the unlink), 0 means a data node (normal erase).
    extern "system" fn erase_guard_classify(
        node: usize,
        table: usize,
        caller: usize,
        out: usize,
    ) -> usize {
        let read = |address: usize| -> usize {
            if address >= 0x1000 && readable_len(address, 8) == 8 {
                // SAFETY: checked readable.
                unsafe { *(address as *const usize) }
            } else {
                0
            }
        };
        ERASE_LAST_NODE.store(node, Ordering::Relaxed);
        ERASE_LAST_BEGIN.store(ERASE_TRACE_BEGIN.load(Ordering::Relaxed), Ordering::Relaxed);
        ERASE_LAST_OUT.store(out, Ordering::Relaxed);
        ERASE_LAST_KEY.store(ERASE_TRACE_KEY.load(Ordering::Relaxed), Ordering::Relaxed);
        // `RIPTIDE_ERASE_SKIP_TABLE`/`_NODE`: skip only the one table/node pair
        // (the erase-fault node at 0x538d68e), not every erase. Returning 1
        // takes the not-found path, as the no-op does, but only for the two
        // addresses the run names.
        if ERASE_SKIP_TARGET_ENABLED.load(Ordering::Acquire)
            && table == ERASE_SKIP_TARGET_TABLE.load(Ordering::Relaxed)
            && node == ERASE_SKIP_TARGET_NODE.load(Ordering::Relaxed)
        {
            let n = ERASE_SKIP_TARGET_HITS.fetch_add(1, Ordering::Relaxed);
            if n < 8 {
                eprintln!(
                    "ERASE-SKIP-TARGET n={n} node={node:#x} table={table:#x} n0={:#x} n8={:#x} out={out:#x} out18={:#x} tid={}",
                    read(node),
                    read(node.wrapping_add(8)),
                    read(out.wrapping_add(0x18)),
                    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                );
            }
            return 1;
        }
        if ERASE_NOOP_ENABLED.load(Ordering::Acquire) {
            let presents = riptide_loader::hle::d3d12_xs::presents() as usize;
            if presents >= ERASE_NOOP_AFTER.load(Ordering::Acquire) {
                let n = ERASE_NOOP_SKIPS.load(Ordering::Relaxed);
                if n < ERASE_NOOP_LIMIT.load(Ordering::Acquire) {
                    ERASE_NOOP_SKIPS.fetch_add(1, Ordering::Relaxed);
                    if n < 8 {
                        eprintln!(
                            "ERASE-NOOP n={n} presents={presents} node={node:#x} n0={:#x} n8={:#x} table={table:#x} out={out:#x} tid={}",
                            read(node),
                            read(node.wrapping_add(8)),
                            unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                        );
                    }
                    return 1;
                }
            }
        }
        if ERASE_FILL_BEGIN_ENABLED.load(Ordering::Acquire) {
            let current = read(out.wrapping_add(0x18));
            let caller_begin = ERASE_TRACE_BEGIN.load(Ordering::Relaxed);
            if current == 0 {
                if caller_begin != 0 {
                    let n = ERASE_FILL_HITS.fetch_add(1, Ordering::Relaxed);
                    if n < 8 {
                        let key = ERASE_TRACE_KEY.load(Ordering::Relaxed);
                        let caller_end = ERASE_TRACE_END.load(Ordering::Relaxed);
                        eprintln!(
                            "ERASE-FILL n={n} node={node:#x} out={out:#x} caller_begin={caller_begin:#x} caller_end={caller_end:#x} key={key:#x} table={table:#x} tid={}",
                            unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                        );
                    }
                    // SAFETY: out is the writable out struct the erase uses;
                    // the write happens before the index computation.
                    unsafe { *((out + 0x18) as *mut usize) = caller_begin };
                } else {
                    ERASE_FILL_NO_CALLER.fetch_add(1, Ordering::Relaxed);
                }
            } else {
                ERASE_FILL_NONZERO.fetch_add(1, Ordering::Relaxed);
            }
        }
        let n0 = read(node);
        let n8 = read(node.wrapping_add(8));
        ERASE_LAST_N0.store(n0, Ordering::Relaxed);
        ERASE_LAST_N8.store(n8, Ordering::Relaxed);
        let state = ((n8 & 0xf) << 4) | (n0 & 0xf);
        // `RIPTIDE_ERASE_SKIP_STATE`/`_KEY`: the scene's fault class (state
        // 0xf7 against key 0xa0) without a node address that moves between
        // runs. Only nodes in `RIPTIDE_ERASE_SKIP_TABLE` with that exact
        // state/key take the not-found path.
        if ERASE_SKIP_SIGNATURE_ENABLED.load(Ordering::Acquire)
            && table == ERASE_SKIP_TARGET_TABLE.load(Ordering::Relaxed)
            && state == ERASE_SKIP_STATE.load(Ordering::Relaxed)
            && ERASE_TRACE_KEY.load(Ordering::Relaxed) == ERASE_SKIP_KEY.load(Ordering::Relaxed)
        {
            let n = ERASE_SKIP_TARGET_HITS.fetch_add(1, Ordering::Relaxed);
            if n < 8 {
                let begin = read(out.wrapping_add(0x18));
                let position = node.wrapping_sub(begin);
                let page = node & !0xfff;
                let block_at = page.wrapping_add(0x430);
                let block = read(block_at);
                let block_size = block >> 32;
                let block_low = block & 0xffffffff;
                let block_begin = block_at.wrapping_add(0x10);
                let block_position = node.wrapping_sub(block_begin);
                eprintln!(
                    "ERASE-SKIP-SIGNATURE n={n} node={node:#x} begin={begin:#x} position={position:#x} bit={:#x} word={:#x} state={state:#x} key={:#x} page={page:#x} block={block:#x} block_size={block_size:#x} block_low={block_low:#x} block_begin={block_begin:#x} block_position={block_position:#x} block_bit={:#x} block_word={:#x} table={table:#x} tid={}",
                    position >> 4,
                    position >> 8,
                    block_position >> 4,
                    block_position >> 8,
                    ERASE_TRACE_KEY.load(Ordering::Relaxed),
                    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                );
            }
            return 1;
        }
        // `RIPTIDE_ERASE_SKIP_MISMATCH`: the fault target by class, not by a
        // node address that moves between runs. A hash node's low nibbles
        // encode its state (`state << 4 == key`); the scene's fault nodes
        // encode 0xf7 against key 0xa0 (delta +0xed0), which the
        // negative-delta guard does not catch. Take the not-found path only
        // for mismatches in `RIPTIDE_ERASE_SKIP_TABLE`.
        if ERASE_SKIP_MISMATCH_ENABLED.load(Ordering::Acquire)
            && table == ERASE_SKIP_TARGET_TABLE.load(Ordering::Relaxed)
            && (state << 4) != ERASE_TRACE_KEY.load(Ordering::Relaxed)
        {
            let n = ERASE_SKIP_TARGET_HITS.fetch_add(1, Ordering::Relaxed);
            if n < 8 {
                let begin = read(out.wrapping_add(0x18));
                let position = node.wrapping_sub(begin);
                eprintln!(
                    "ERASE-SKIP-MISMATCH n={n} node={node:#x} begin={begin:#x} position={position:#x} bit={:#x} word={:#x} state={state:#x} key={:#x} table={table:#x} tid={}",
                    position >> 4,
                    position >> 8,
                    ERASE_TRACE_KEY.load(Ordering::Relaxed),
                    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                );
            }
            return 1;
        }
        if ERASE_DELTA_GUARD_ENABLED.load(Ordering::Acquire) {
            let key = ERASE_TRACE_KEY.load(Ordering::Relaxed);
            let delta = (state << 4) as isize - key as isize;
            if delta < 0 {
                let n = ERASE_DELTA_HITS.fetch_add(1, Ordering::Relaxed);
                if n < 8 {
                    eprintln!(
                        "ERASE-DELTA-GUARD n={n} node={node:#x} n0={n0:#x} n8={n8:#x} state={state:#x} key={key:#x} delta={delta} table={table:#x} tid={}",
                        unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                    );
                }
                return 1;
            }
            ERASE_DELTA_NORMALS.fetch_add(1, Ordering::Relaxed);
        }
        let begin = read(out.wrapping_add(0x18));
        let end = read(out.wrapping_add(0x20));
        if ERASE_TRACE_ENABLED.load(Ordering::Acquire) {
            let n = ERASE_TRACE_COUNT.fetch_add(1, Ordering::Relaxed);
            let log = if begin == 0 {
                ERASE_TRACE_ZERO.fetch_add(1, Ordering::Relaxed) < 32
            } else {
                n < 16 || n.is_multiple_of(1024)
            };
            if log {
                let key = ERASE_TRACE_KEY.load(Ordering::Relaxed);
                let stack_begin = ERASE_TRACE_BEGIN.load(Ordering::Relaxed);
                let stack_end = ERASE_TRACE_END.load(Ordering::Relaxed);
                eprintln!(
                    "ERASE-TRACE n={n} node={node:#x} out10={:#x} out18={begin:#x} out20={end:#x} key={key:#x} stack_begin={stack_begin:#x} stack_end={stack_end:#x} table={table:#x} tid={}",
                    read(out.wrapping_add(0x10)),
                    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                );
            }
            let key = ERASE_TRACE_KEY.load(Ordering::Relaxed);
            let delta = (state << 4) as i64 - key as i64;
            if delta < 0 {
                let z = ERASE_TRACE_SIGNED.fetch_add(1, Ordering::Relaxed);
                if z < 8 {
                    let rbp = delta >> 4;
                    let r13 = ((node as i64 - begin as i64) >> 4) as u64;
                    let r9 = ((rbp + r13 as i64 - 1) as u64) >> 4;
                    let caller_begin = ERASE_TRACE_BEGIN.load(Ordering::Relaxed);
                    let t = |off: usize| read(table.wrapping_add(off));
                    eprintln!(
                        "ERASE-SIGNED n={n} node={node:#x} begin={begin:#x} caller_begin={caller_begin:#x} fill={} key={key:#x} delta={delta} rbp={rbp} r13={r13:#x} r9={r9:#x} expected_bit=0x36 expected_word=0x3 table={table:#x} t0={:#x} t8={:#x} t10={:#x} t18={:#x} t20={:#x} t28={:#x} t30={:#x} t38={:#x} t40={:#x} tid={}",
                        ERASE_FILL_BEGIN_ENABLED.load(Ordering::Relaxed),
                        t(0),
                        t(8),
                        t(0x10),
                        t(0x18),
                        t(0x20),
                        t(0x28),
                        t(0x30),
                        t(0x38),
                        t(0x40),
                        unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                    );
                    if z < 2 {
                        let mut row = String::new();
                        for off in (0..0x100).step_by(8) {
                            row.push_str(&format!("{:x} ", t(off)));
                        }
                        eprintln!("ERASE-TABLE n={n} table={table:#x} q0..100={row}");
                        let page = node & !0xfff;
                        let mut prow = String::new();
                        for off in (0..0x80).step_by(8) {
                            prow.push_str(&format!("{:x} ", read(page.wrapping_add(off))));
                        }
                        eprintln!("ERASE-PAGE n={n} page={page:#x} q0..80={prow}");
                        let mut crow = String::new();
                        for off in (0xc00..0xd00).step_by(8) {
                            crow.push_str(&format!("{:x} ", read(page.wrapping_add(off))));
                        }
                        eprintln!("ERASE-PAGE-C n={n} page+0xc00..d00={crow}");
                        let mut brow = String::new();
                        for off in (0x400..0x500).step_by(8) {
                            brow.push_str(&format!("{:x} ", read(page.wrapping_add(off))));
                        }
                        eprintln!("ERASE-PAGE-4 n={n} page+0x400..500={brow}");
                        let mut nrow = String::new();
                        for off in (0..0x40).step_by(8) {
                            nrow.push_str(&format!(
                                "{:x} ",
                                read(node.wrapping_sub(0x20).wrapping_add(off))
                            ));
                        }
                        eprintln!("ERASE-NODE n={n} node-0x20..+0x20={nrow}");
                    }
                    let page2 = node & !0xfff;
                    let mut blocks = String::new();
                    for a in (page2.wrapping_add(0x10)..page2.wrapping_add(0x1000)).step_by(0x10) {
                        let q = read(a);
                        let size = q >> 32;
                        let low = q & 0xffffffff;
                        if (0x10..=0x100000).contains(&size)
                            && low == (a & 0xffffffff)
                            && a <= node
                            && node < a + size
                        {
                            blocks.push_str(&format!(
                                "addr={a:#x} size={size:#x} begin={:#x} ",
                                a.wrapping_add(0x10)
                            ));
                        }
                    }
                    eprintln!("ERASE-BLOCK n={n} node={node:#x} page={page2:#x} matches={blocks}");
                }
            }
        }
        if ERASE_BEGIN_GUARD_ENABLED.load(Ordering::Acquire) {
            if begin == 0 {
                let n = ERASE_BEGIN_HITS.fetch_add(1, Ordering::Relaxed);
                if n < 8 {
                    let key = ERASE_TRACE_KEY.load(Ordering::Relaxed);
                    let stack_begin = ERASE_TRACE_BEGIN.load(Ordering::Relaxed);
                    let stack_end = ERASE_TRACE_END.load(Ordering::Relaxed);
                    eprintln!(
                        "ERASE-BEGIN-GUARD n={n} node={node:#x} out={out:#x} key={key:#x} stack_begin={stack_begin:#x} stack_end={stack_end:#x} table={table:#x} tid={}",
                        unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                    );
                }
                return 1;
            }
            ERASE_BEGIN_NORMALS.fetch_add(1, Ordering::Relaxed);
        }
        if !ERASE_GUARD_ENABLED.load(Ordering::Acquire) {
            ERASE_GUARD_NORMALS.fetch_add(1, Ordering::Relaxed);
            return 0;
        }
        let n0 = read(node);
        let n8 = read(node.wrapping_add(8));
        let foreign = riptide_loader::hle::resource_container::is_foreign_node(
            node as u64,
            begin as u64,
            end as u64,
        );
        let sentinel = riptide_loader::hle::resource_container::is_sentinel_node(
            node as u64,
            n0 as u64,
            n8 as u64,
        );
        if !foreign && !sentinel {
            ERASE_GUARD_NORMALS.fetch_add(1, Ordering::Relaxed);
            return 0;
        }
        let n = ERASE_GUARD_HITS.fetch_add(1, Ordering::Relaxed);
        if n < 8 {
            let n10 = read(node.wrapping_add(0x10));
            let t0 = read(table);
            let o10 = read(out.wrapping_add(0x10));
            let o18 = read(out.wrapping_add(0x18));
            let o20 = read(out.wrapping_add(0x20));
            let o28 = read(out.wrapping_add(0x28));
            eprintln!(
                "ERASE-GUARD n={n} id={} node={node:#x} n0={n0:#x} n8={n8:#x} n10={n10:#x} begin={begin:#x} end={end:#x} foreign={foreign} sentinel={sentinel} table={table:#x} t0={} out={out:#x} o10={o10:#x} o18={o18:#x} o20={o20:#x} o28={o28:#x} caller={} normals={} tid={}",
                riptide_loader::hle::resource_container::SENTINEL_GUARD_ID,
                riptide_loader::boot::describe(t0),
                riptide_loader::boot::describe(caller),
                ERASE_GUARD_NORMALS.load(Ordering::Relaxed),
                unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
            );
        }
        1
    }

    /// `RIPTIDE_UI_MASK=1`: force the third `gameconfig` platform mask to the
    /// retail value `0x0B`, without changing the console device type.
    ///
    /// The mask ctor computes `edx = (mask & ~0x40) | ((registry==2)?0x40:0)` at
    /// `0x5c8ffea` and stores it to `0x7445f20` at `0x5c8ffef`. Replacing those
    /// five bytes with `mov edx,0x0B` makes the store write the retail mask; the
    /// other two masks and every device-type branch are untouched. The ctor runs
    /// at `0x2240eb0`, before the filter init at `0x2240ed9`.
    fn install_ui_mask(base: usize) {
        if std::env::var_os("RIPTIDE_UI_MASK").is_none() {
            return;
        }
        let site = base + 0x5c8ffea;
        let original = [0x83u8, 0xe2, 0xbf, 0x09, 0xca];
        let patch = [0xbau8, 0x0b, 0x00, 0x00, 0x00]; // mov edx,0x0B
        // SAFETY: the site is the mapped title .text.
        let current = unsafe { std::slice::from_raw_parts(site as *const u8, original.len()) };
        if current != original {
            eprintln!(
                "UI-MASK refused site={site:#x} found={}",
                current
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            );
            return;
        }
        let mut old = 0u32;
        // SAFETY: the site is title .text; make five bytes writable.
        let changed = unsafe {
            windows_sys::Win32::System::Memory::VirtualProtect(
                site as *const _,
                patch.len(),
                windows_sys::Win32::System::Memory::PAGE_EXECUTE_READWRITE,
                &mut old,
            )
        };
        if changed == 0 {
            eprintln!("UI-MASK refused VirtualProtect at {site:#x}");
            return;
        }
        // SAFETY: the five bytes are writable.
        unsafe {
            std::ptr::copy_nonoverlapping(patch.as_ptr(), site as *mut u8, patch.len());
            windows_sys::Win32::System::Memory::VirtualProtect(
                site as *const _,
                patch.len(),
                old,
                &mut old,
            );
        }
        eprintln!("UI-MASK patched site={site:#x} -> 0x0B");
    }

    /// `RIPTIDE_UI_ALLOW=1`: make the `gameconfig` platform filter accept every
    /// entry, so we learn whether the empty scene host is the filter or the load.
    ///
    /// The predicate `0x2224530` returns 1 for a surviving entry; patching its
    /// entry with `mov eax,1; ret` removes the platform-mask decision without
    /// touching the console device type (which crashed the title when the
    /// registry returned `0x60`).
    fn install_ui_allow(base: usize) {
        if std::env::var_os("RIPTIDE_UI_ALLOW").is_none() {
            return;
        }
        let site = base + 0x2224530;
        // SAFETY: the site is the mapped title .text.
        let before = unsafe { std::slice::from_raw_parts(site as *const u8, 6) }.to_vec();
        let patch = [0xb8u8, 0x01, 0x00, 0x00, 0x00, 0xc3]; // mov eax,1; ret
        let mut old = 0u32;
        // SAFETY: the site is title .text; make six bytes writable.
        let changed = unsafe {
            windows_sys::Win32::System::Memory::VirtualProtect(
                site as *const _,
                patch.len(),
                windows_sys::Win32::System::Memory::PAGE_EXECUTE_READWRITE,
                &mut old,
            )
        };
        if changed == 0 {
            eprintln!("UI-ALLOW refused VirtualProtect at {site:#x}");
            return;
        }
        // SAFETY: the six bytes are writable.
        unsafe {
            std::ptr::copy_nonoverlapping(patch.as_ptr(), site as *mut u8, patch.len());
            windows_sys::Win32::System::Memory::VirtualProtect(
                site as *const _,
                patch.len(),
                old,
                &mut old,
            );
        }
        eprintln!(
            "UI-ALLOW patched site={site:#x} before={:02x?} after={:02x?}",
            before, patch
        );
    }

    fn install_erase_metadata_guard(base: usize) {
        let guard = std::env::var_os("RIPTIDE_ERASE_GUARD").is_some();
        let noop = std::env::var_os("RIPTIDE_ERASE_NOOP").is_some();
        let begin_guard = std::env::var_os("RIPTIDE_ERASE_BEGIN_GUARD").is_some();
        let trace = std::env::var_os("RIPTIDE_ERASE_TRACE").is_some();
        let fill_begin = std::env::var_os("RIPTIDE_ERASE_FILL_BEGIN").is_some();
        let delta_guard = std::env::var_os("RIPTIDE_ERASE_DELTA_GUARD").is_some();
        let parse = |name: &str| -> Option<usize> {
            let value = std::env::var(name).ok()?;
            let value = value.trim();
            let value = value
                .strip_prefix("0x")
                .or_else(|| value.strip_prefix("0X"))
                .unwrap_or(value);
            usize::from_str_radix(value, 16).ok()
        };
        let skip_table = parse("RIPTIDE_ERASE_SKIP_TABLE");
        let skip_node = parse("RIPTIDE_ERASE_SKIP_NODE");
        let skip_mismatch = std::env::var_os("RIPTIDE_ERASE_SKIP_MISMATCH").is_some();
        let skip_state = parse("RIPTIDE_ERASE_SKIP_STATE");
        let skip_key = parse("RIPTIDE_ERASE_SKIP_KEY");
        let skip_signature = skip_state.is_some() && skip_key.is_some();
        let skip_target =
            skip_table.is_some() && (skip_node.is_some() || skip_mismatch || skip_signature);
        if !guard && !noop && !begin_guard && !trace && !fill_begin && !delta_guard && !skip_target
        {
            return;
        }
        ERASE_GUARD_ENABLED.store(guard, Ordering::Release);
        ERASE_BEGIN_GUARD_ENABLED.store(begin_guard, Ordering::Release);
        ERASE_TRACE_ENABLED.store(trace, Ordering::Release);
        ERASE_FILL_BEGIN_ENABLED.store(fill_begin, Ordering::Release);
        ERASE_DELTA_GUARD_ENABLED.store(delta_guard, Ordering::Release);
        if let Some(table) = skip_table {
            ERASE_SKIP_TARGET_TABLE.store(table, Ordering::Release);
            if let Some(node) = skip_node {
                ERASE_SKIP_TARGET_NODE.store(node, Ordering::Release);
            }
            ERASE_SKIP_MISMATCH_ENABLED.store(skip_mismatch, Ordering::Release);
            if let (Some(state), Some(key)) = (skip_state, skip_key) {
                ERASE_SKIP_STATE.store(state, Ordering::Release);
                ERASE_SKIP_KEY.store(key, Ordering::Release);
                ERASE_SKIP_SIGNATURE_ENABLED.store(true, Ordering::Release);
            }
            ERASE_SKIP_TARGET_ENABLED.store(true, Ordering::Release);
            eprintln!(
                "ERASE-SKIP-TARGET enabled table={table:#x} node={:#x} mismatch={skip_mismatch} signature={skip_signature}",
                skip_node.unwrap_or(0)
            );
        }
        eprintln!("ERASE-BEGIN-GUARD enabled={begin_guard} trace={trace} id=erase-begin-guard");
        if noop {
            let limit = std::env::var("RIPTIDE_ERASE_NOOP_LIMIT")
                .ok()
                .and_then(|value| value.parse::<usize>().ok())
                .unwrap_or(4096);
            let after = std::env::var("RIPTIDE_ERASE_NOOP_AFTER")
                .ok()
                .and_then(|value| value.parse::<usize>().ok())
                .unwrap_or(100);
            ERASE_NOOP_ENABLED.store(true, Ordering::Release);
            ERASE_NOOP_LIMIT.store(limit, Ordering::Release);
            ERASE_NOOP_AFTER.store(after, Ordering::Release);
            eprintln!("ERASE-NOOP enabled id=erase-noop after={after} limit={limit}");
        }
        // `mov ecx,[rsi+8]; mov eax,[rsi]` at the found-node path.
        let site = base + 0x538d444;
        let original = [0x8b, 0x4e, 0x08, 0x8b, 0x06];
        // SAFETY: the site is in the mapped title .text.
        let current = unsafe { std::slice::from_raw_parts(site as *const u8, original.len()) };
        if current != original {
            eprintln!(
                "ERASE-GUARD refused id={} site={site:#x} found={} want=8b4e088b06",
                riptide_loader::hle::resource_container::SENTINEL_GUARD_ID,
                current
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            );
            return;
        }
        let mut page = 0usize;
        for delta in [0x2000_0000usize, 0x3000_0000, 0x4000_0000, 0x1000_0000] {
            let candidate = base.wrapping_add(delta);
            // SAFETY: requests a private RWX page near the title.
            let p = unsafe {
                windows_sys::Win32::System::Memory::VirtualAlloc(
                    candidate as *const _,
                    0x1000,
                    windows_sys::Win32::System::Memory::MEM_COMMIT
                        | windows_sys::Win32::System::Memory::MEM_RESERVE,
                    windows_sys::Win32::System::Memory::PAGE_EXECUTE_READWRITE,
                )
            };
            if !p.is_null() {
                page = p as usize;
                break;
            }
        }
        if page == 0 {
            eprintln!(
                "ERASE-GUARD refused id={} no page near {base:#x}",
                riptide_loader::hle::resource_container::SENTINEL_GUARD_ID
            );
            return;
        }
        let helper = erase_guard_classify as *const () as usize;
        let resume = base + 0x538d449;
        let notfound = base + 0x538d526;
        let key_global = (&ERASE_TRACE_KEY as *const AtomicUsize) as usize;
        let begin_global = (&ERASE_TRACE_BEGIN as *const AtomicUsize) as usize;
        let end_global = (&ERASE_TRACE_END as *const AtomicUsize) as usize;
        let mut code: Vec<u8> = Vec::new();
        // Record r15 (key) and the caller frame's pool begin/end.
        code.extend_from_slice(&[0x48, 0xb8]);
        code.extend_from_slice(&key_global.to_le_bytes());
        code.extend_from_slice(&[0x4c, 0x89, 0x38]); // mov [rax],r15
        code.extend_from_slice(&[0x48, 0x8b, 0x84, 0x24, 0xb8, 0, 0, 0]); // mov rax,[rsp+0xb8]
        code.extend_from_slice(&[0x48, 0xa3]);
        code.extend_from_slice(&begin_global.to_le_bytes());
        code.extend_from_slice(&[0x48, 0x8b, 0x84, 0x24, 0xc0, 0, 0, 0]); // mov rax,[rsp+0xc0]
        code.extend_from_slice(&[0x48, 0xa3]);
        code.extend_from_slice(&end_global.to_le_bytes());
        // classify(node, table, caller, out); al=1 means skip.
        code.extend_from_slice(&[0x48, 0x89, 0xf1]); // mov rcx,rsi
        code.extend_from_slice(&[0x4c, 0x89, 0xf2]); // mov rdx,r14
        code.extend_from_slice(&[0x4c, 0x8b, 0x04, 0x24]); // mov r8,[rsp]
        code.extend_from_slice(&[0x49, 0x89, 0xd9]); // mov r9,rbx
        code.extend_from_slice(&[0x48, 0xb8]);
        code.extend_from_slice(&helper.to_le_bytes());
        code.extend_from_slice(&[0xff, 0xd0]); // call rax
        code.extend_from_slice(&[0x84, 0xc0]); // test al,al
        let jne = code.len();
        code.extend_from_slice(&[0x0f, 0x85, 0, 0, 0, 0]); // jne sentinel
        // Data node: the original two instructions, then resume.
        code.extend_from_slice(&[0x8b, 0x4e, 0x08]); // mov ecx,[rsi+8]
        code.extend_from_slice(&[0x8b, 0x06]); // mov eax,[rsi]
        code.extend_from_slice(&[0xff, 0x25, 0, 0, 0, 0]); // jmp [rip+0]
        code.extend_from_slice(&resume.to_le_bytes());
        // Sentinel/head: return the not-found path without unlinking.
        let sentinel = code.len();
        code.extend_from_slice(&[0x31, 0xc0]); // xor eax,eax
        code.extend_from_slice(&[0x31, 0xf6]); // xor esi,esi
        code.extend_from_slice(&[0xff, 0x25, 0, 0, 0, 0]); // jmp [rip+0]
        code.extend_from_slice(&notfound.to_le_bytes());
        let relative = sentinel as i32 - (jne as i32 + 6);
        code[jne + 2..jne + 6].copy_from_slice(&relative.to_le_bytes());
        // SAFETY: the page is RWX and large enough.
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len()) };
        let relative = page as i64 - (site as i64 + 5);
        if relative < i32::MIN as i64 || relative > i32::MAX as i64 {
            eprintln!(
                "ERASE-GUARD refused id={} trampoline {page:#x} out of rel32 range",
                riptide_loader::hle::resource_container::SENTINEL_GUARD_ID
            );
            return;
        }
        let mut old = 0u32;
        // SAFETY: the site is title .text; make it writable for the 5-byte jmp.
        let changed = unsafe {
            windows_sys::Win32::System::Memory::VirtualProtect(
                site as *const _,
                5,
                windows_sys::Win32::System::Memory::PAGE_EXECUTE_READWRITE,
                &mut old,
            )
        };
        if changed == 0 {
            eprintln!(
                "ERASE-GUARD refused id={} VirtualProtect at {site:#x}",
                riptide_loader::hle::resource_container::SENTINEL_GUARD_ID
            );
            return;
        }
        // SAFETY: the 5 bytes are writable and the trampoline page is mapped.
        unsafe {
            *(site as *mut u8) = 0xe9;
            std::ptr::copy_nonoverlapping(
                (relative as i32).to_le_bytes().as_ptr(),
                (site + 1) as *mut u8,
                4,
            );
            windows_sys::Win32::System::Memory::VirtualProtect(site as *const _, 5, old, &mut old);
        }
        eprintln!(
            "ERASE-GUARD installed id={} site={site:#x} trampoline={page:#x} bytes={} resume={resume:#x} notfound={notfound:#x}",
            riptide_loader::hle::resource_container::SENTINEL_GUARD_ID,
            code.len()
        );
    }

    /// `RIPTIDE_ERASE_ARENA=1`: refuse a bucket head that does not belong to the
    /// allocator, at the pop itself.
    ///
    /// `0x538d710` (`mov rax,[rcx+r8*8+8]`) loads the bucket head and
    /// `0x538d715` stores the first unlink, so this is the only point before the
    /// list is touched. Eight real nodes read from a live run give the rule:
    /// `span = [node+0x10]`, `page = [span+0x18]`, and `[page] & ~0xf` equals
    /// `node & ~0xf` (the observed word is `node | 5`). The #1415 `-1` markers
    /// and the 4 KiB page base do **not** describe this allocator: the real
    /// spans carry heap pointers at `[span]`/`[span+8]` and an unaligned page.
    /// A title-image node cannot satisfy the rule, and a null return is the
    /// caller's own not-found path (`0x538d444`).
    extern "system" fn arena_guard_classify(node: usize) -> usize {
        static N: AtomicUsize = AtomicUsize::new(0);
        let read = |address: usize| -> usize {
            if address >= 0x10000 && readable_len(address, 8) == 8 {
                // SAFETY: checked readable.
                unsafe { *(address as *const usize) }
            } else {
                0
            }
        };
        let span = read(node.wrapping_add(0x10));
        let page = if span != 0 {
            read(span.wrapping_add(0x18))
        } else {
            0
        };
        let word = if page != 0 { read(page) } else { 0 };
        // Two nodes can share one span and page, so the page word names only the
        // first block of the span. The invariant every real sample obeys is that
        // the page sits at or just below the node, within a megabyte.
        let in_pool = node >= 0x10000
            && page >= 0x10000
            && node >= page
            && node.wrapping_sub(page) < 0x10_0000;
        let exact = word != 0 && (word & !0xf) == (node & !0xf);
        let valid = span >= 0x10000 && (exact || in_pool);
        let n = N.fetch_add(1, Ordering::Relaxed);
        if n < 8 {
            eprintln!(
                "ERASE-ARENA n={n} node={node:#x} span={span:#x} page={page:#x} word={word:#x} valid={valid} tid={}",
                unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
            );
        }
        usize::from(!valid)
    }

    fn install_arena_guard(base: usize) {
        if std::env::var_os("RIPTIDE_ERASE_ARENA").is_none() {
            return;
        }
        let site = base + 0x538d710;
        let original = [0x4a, 0x8b, 0x44, 0xc1, 0x08];
        let resume = base + 0x538d715;
        // SAFETY: the site is in the mapped title .text.
        let current = unsafe { std::slice::from_raw_parts(site as *const u8, original.len()) };
        if current != original {
            eprintln!(
                "ERASE-ARENA refused site={site:#x} found={}",
                current
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            );
            return;
        }
        let mut page = 0usize;
        for delta in [0x2000_0000usize, 0x3000_0000, 0x4000_0000, 0x1000_0000] {
            let candidate = base.wrapping_add(delta);
            // SAFETY: requests a private RWX page near the title.
            let p = unsafe {
                windows_sys::Win32::System::Memory::VirtualAlloc(
                    candidate as *const _,
                    0x1000,
                    windows_sys::Win32::System::Memory::MEM_COMMIT
                        | windows_sys::Win32::System::Memory::MEM_RESERVE,
                    windows_sys::Win32::System::Memory::PAGE_EXECUTE_READWRITE,
                )
            };
            if !p.is_null() {
                page = p as usize;
                break;
            }
        }
        if page == 0 {
            eprintln!("ERASE-ARENA refused no page near {base:#x}");
            return;
        }
        let helper = arena_guard_classify as *const () as usize;
        let mut code: Vec<u8> = Vec::new();
        code.extend_from_slice(&[0x4a, 0x8b, 0x44, 0xc1, 0x08]); // mov rax,[rcx+r8*8+8]
        // `rcx` (table) and `r8` (bucket index) are still used after the resume
        // point (`mov [rcx+r8*8+8],r9`), so they must survive the classify call.
        code.push(0x51); // push rcx
        code.extend_from_slice(&[0x41, 0x50]); // push r8
        code.push(0x50); // push rax: the node
        code.extend_from_slice(&[0x48, 0x89, 0xc1]); // mov rcx,rax
        code.extend_from_slice(&[0x48, 0xb8]); // mov rax,imm64
        code.extend_from_slice(&helper.to_le_bytes());
        code.extend_from_slice(&[0xff, 0xd0]); // call rax
        code.push(0x5a); // pop rdx: the node back
        code.extend_from_slice(&[0x41, 0x58]); // pop r8
        code.push(0x59); // pop rcx
        code.extend_from_slice(&[0x84, 0xc0]); // test al,al
        let je = code.len();
        code.extend_from_slice(&[0x74, 0]); // je ok
        code.extend_from_slice(&[0x31, 0xc0, 0xc3]); // xor eax,eax; ret
        let ok = code.len();
        code.extend_from_slice(&[0x48, 0x89, 0xd0]); // mov rax,rdx
        code.extend_from_slice(&[0xff, 0x25, 0, 0, 0, 0]); // jmp [rip+0]
        code.extend_from_slice(&resume.to_le_bytes());
        code[je + 1] = (ok as i32 - (je as i32 + 2)) as u8;
        // SAFETY: the page is RWX and large enough.
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len()) };
        let relative = page as i64 - (site as i64 + 5);
        if relative < i32::MIN as i64 || relative > i32::MAX as i64 {
            eprintln!("ERASE-ARENA refused trampoline out of rel32 range");
            return;
        }
        let mut old = 0u32;
        let changed = unsafe {
            windows_sys::Win32::System::Memory::VirtualProtect(
                site as *const _,
                5,
                windows_sys::Win32::System::Memory::PAGE_EXECUTE_READWRITE,
                &mut old,
            )
        };
        if changed == 0 {
            eprintln!("ERASE-ARENA refused VirtualProtect at {site:#x}");
            return;
        }
        // SAFETY: the 5 bytes are writable and the trampoline page is mapped.
        unsafe {
            *(site as *mut u8) = 0xe9;
            std::ptr::copy_nonoverlapping(
                (relative as i32).to_le_bytes().as_ptr(),
                (site + 1) as *mut u8,
                4,
            );
            windows_sys::Win32::System::Memory::VirtualProtect(site as *const _, 5, old, &mut old);
        }
        eprintln!(
            "ERASE-ARENA installed site={site:#x} trampoline={page:#x} bytes={} resume={resume:#x}",
            code.len()
        );
    }

    /// Fix the negative `(state << 4) - key` delta at its source.
    ///
    /// The `sub rax,r15` at `0x538d48e` sets the borrow when `state << 4 < key`.
    /// The original `jne` at `0x538d491` only tests zero, so the negative
    /// difference later reaches `shr rbp,4`/`shr rax,8` and puts 2^56 into the
    /// bitmap word index. The trampoline keeps the exact-key (ZF=1) and
    /// positive-delta (ZF=0, no borrow) paths, and returns the not-found path
    /// when the borrow is set. Enabled by `RIPTIDE_ERASE_DELTA_FIX`.
    fn install_erase_delta_fix(base: usize) {
        if std::env::var_os("RIPTIDE_ERASE_DELTA_FIX").is_none() {
            return;
        }
        let site = base + 0x538d491;
        let original = [0x0f, 0x85, 0x4b, 0x01, 0x00, 0x00];
        // SAFETY: the site is in the mapped title .text.
        let current = unsafe { std::slice::from_raw_parts(site as *const u8, original.len()) };
        if current != original {
            eprintln!(
                "ERASE-DELTA-FIX refused site={site:#x} found={}",
                current
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            );
            return;
        }
        let mut page = 0usize;
        for delta in [0x2000_0000usize, 0x3000_0000, 0x4000_0000, 0x1000_0000] {
            let candidate = base.wrapping_add(delta);
            // SAFETY: requests a private RWX page near the title.
            let p = unsafe {
                windows_sys::Win32::System::Memory::VirtualAlloc(
                    candidate as *const _,
                    0x1000,
                    windows_sys::Win32::System::Memory::MEM_COMMIT
                        | windows_sys::Win32::System::Memory::MEM_RESERVE,
                    windows_sys::Win32::System::Memory::PAGE_EXECUTE_READWRITE,
                )
            };
            if !p.is_null() {
                page = p as usize;
                break;
            }
        }
        if page == 0 {
            eprintln!("ERASE-DELTA-FIX refused: no page near {base:#x}");
            return;
        }
        let hits_global = (&ERASE_DELTA_FIX_HITS as *const AtomicUsize) as usize;
        let exact = base + 0x538d497;
        let mismatch = base + 0x538d5e2;
        let notfound = base + 0x538d526;
        let mut code: Vec<u8> = Vec::new();
        // flags from `sub rax,r15`: CF=1 is the borrow (state<<4 < key).
        code.extend_from_slice(&[0x72, 0x0c]); // jb notfound (offset 14)
        code.extend_from_slice(&[0x75, 0x05]); // jne mismatch (offset 9)
        let exact_pos = code.len();
        code.extend_from_slice(&[0xe9, 0, 0, 0, 0]); // jmp exact
        let mismatch_pos = code.len();
        code.extend_from_slice(&[0xe9, 0, 0, 0, 0]); // jmp mismatch
        // notfound: count, return not-found.
        code.extend_from_slice(&[0x48, 0xb8]);
        code.extend_from_slice(&hits_global.to_le_bytes());
        code.extend_from_slice(&[0xf0, 0x48, 0xff, 0x00]); // lock inc [rax]
        code.extend_from_slice(&[0x31, 0xc0]); // xor eax,eax
        code.extend_from_slice(&[0x31, 0xf6]); // xor esi,esi
        code.extend_from_slice(&[0xff, 0x25, 0, 0, 0, 0]);
        code.extend_from_slice(&notfound.to_le_bytes());
        let exact_rel = exact as i64 - (page as i64 + exact_pos as i64 + 5);
        let mismatch_rel = mismatch as i64 - (page as i64 + mismatch_pos as i64 + 5);
        code[exact_pos + 1..exact_pos + 5].copy_from_slice(&(exact_rel as i32).to_le_bytes());
        code[mismatch_pos + 1..mismatch_pos + 5]
            .copy_from_slice(&(mismatch_rel as i32).to_le_bytes());
        // SAFETY: the page is RWX and large enough.
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len()) };
        let relative = page as i64 - (site as i64 + 5);
        if relative < i32::MIN as i64 || relative > i32::MAX as i64 {
            eprintln!("ERASE-DELTA-FIX refused: trampoline out of rel32 range");
            return;
        }
        let mut old = 0u32;
        // SAFETY: the site is title .text; make it writable for the jump.
        let changed = unsafe {
            windows_sys::Win32::System::Memory::VirtualProtect(
                site as *const _,
                6,
                windows_sys::Win32::System::Memory::PAGE_EXECUTE_READWRITE,
                &mut old,
            )
        };
        if changed == 0 {
            eprintln!("ERASE-DELTA-FIX refused: VirtualProtect at {site:#x}");
            return;
        }
        // SAFETY: the 6 bytes are writable and the trampoline page is mapped.
        unsafe {
            *(site as *mut u8) = 0xe9;
            std::ptr::copy_nonoverlapping(
                (relative as i32).to_le_bytes().as_ptr(),
                (site + 1) as *mut u8,
                4,
            );
            *((site + 5) as *mut u8) = 0x90;
            windows_sys::Win32::System::Memory::VirtualProtect(site as *const _, 6, old, &mut old);
        }
        ERASE_DELTA_FIX_ENABLED.store(true, Ordering::Release);
        eprintln!(
            "ERASE-DELTA-FIX installed site={site:#x} trampoline={page:#x} bytes={} hits={hits_global:#x}",
            code.len()
        );
    }

    /// Sign-extend the negative `(state << 4) - key` delta at its shifts.
    ///
    /// `shr rax,8` at `0x538d5f0` and `shr rbp,4` at `0x538d5f4` treat the
    /// negative delta as unsigned, putting 2^56 into the bitmap word index.
    /// `sar` is identical for the positive delta and sign-extends the negative
    /// one. Enabled by `RIPTIDE_ERASE_DELTA_SIGNED`; off by default.
    fn install_erase_delta_signed(base: usize) {
        if std::env::var_os("RIPTIDE_ERASE_DELTA_SIGNED").is_none() {
            return;
        }
        let sites: [(usize, [u8; 4], [u8; 4]); 2] = [
            (
                base + 0x538d5f0,
                [0x48, 0xc1, 0xe8, 0x08],
                [0x48, 0xc1, 0xf8, 0x08],
            ),
            (
                base + 0x538d5f4,
                [0x48, 0xc1, 0xed, 0x04],
                [0x48, 0xc1, 0xfd, 0x04],
            ),
        ];
        for (site, original, _patched) in sites {
            let current = unsafe { std::slice::from_raw_parts(site as *const u8, 4) };
            if current != original {
                eprintln!(
                    "ERASE-DELTA-SIGNED refused site={site:#x} found={}",
                    current
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect::<String>()
                );
                return;
            }
        }
        for (site, original, patched) in sites {
            let mut old = 0u32;
            // SAFETY: the site is title .text; make it writable for the patch.
            let changed = unsafe {
                windows_sys::Win32::System::Memory::VirtualProtect(
                    site as *const _,
                    4,
                    windows_sys::Win32::System::Memory::PAGE_EXECUTE_READWRITE,
                    &mut old,
                )
            };
            if changed == 0 {
                eprintln!("ERASE-DELTA-SIGNED refused: VirtualProtect at {site:#x}");
                return;
            }
            // SAFETY: the four bytes are writable and hold the original shift.
            unsafe {
                std::ptr::copy_nonoverlapping(patched.as_ptr(), site as *mut u8, original.len());
                windows_sys::Win32::System::Memory::VirtualProtect(
                    site as *const _,
                    4,
                    old,
                    &mut old,
                );
            }
            eprintln!("ERASE-DELTA-SIGNED patched site={site:#x} -> sar");
        }
    }

    /// Temporary event trace: log the caller of `SetEvent` and the handle the
    /// game loop waits on, so the exit trigger can be named without touching
    /// the teardown. Enabled by `RIPTIDE_EVENT_TRACE`.
    extern "system" fn event_set_hook(handle: usize) -> i32 {
        let original = ORIGINAL_SET_EVENT.load(Ordering::Acquire);
        let mut frames = [std::ptr::null_mut(); 16];
        // SAFETY: the array has room; the call only records return addresses.
        let captured = unsafe {
            RtlCaptureStackBackTrace(
                0,
                frames.len() as u32,
                frames.as_mut_ptr(),
                std::ptr::null_mut(),
            )
        } as usize;
        let n = EVENT_TRACE_HITS.fetch_add(1, Ordering::Relaxed);
        let exit = EXIT_EVENT_HANDLE.load(Ordering::Acquire);
        if n < 64 || (exit != 0 && handle == exit) {
            let stack = frames
                .iter()
                .take(captured)
                .map(|frame| riptide_loader::boot::describe(*frame as usize))
                .collect::<Vec<_>>()
                .join(" <- ");
            eprintln!(
                "EVENT-SET handle={handle:#x} exit={exit:#x} match={} stack={stack}",
                handle == exit
            );
        }
        if original != 0 {
            // SAFETY: the saved IAT value is the original SetEvent.
            let call: extern "system" fn(usize) -> i32 = unsafe { std::mem::transmute(original) };
            return call(handle);
        }
        0
    }

    extern "system" fn event_wait_hook(handle: usize, timeout: u32) -> u32 {
        let original = ORIGINAL_WAIT_SINGLE.load(Ordering::Acquire);
        let tid = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() } as usize;
        // Track the frame thread's infinite wait so the probe can report the
        // one that never returns (the title's frame-sync event).
        let tracked =
            timeout == u32::MAX && tid == LAST_BEAT_TID.load(Ordering::Relaxed) && tid != 0;
        if tracked {
            let mut frames = [0usize; 12];
            // SAFETY: the array has room; the call only records return addresses.
            let captured = unsafe {
                RtlCaptureStackBackTrace(
                    0,
                    frames.len() as u32,
                    frames.as_mut_ptr() as *mut *mut c_void,
                    std::ptr::null_mut(),
                )
            } as usize;
            for (index, slot) in WAIT_STUCK_FRAMES.iter().enumerate() {
                slot.store(
                    if index < captured { frames[index] } else { 0 },
                    Ordering::Relaxed,
                );
            }
            WAIT_STUCK_HANDLE.store(handle, Ordering::Relaxed);
            WAIT_STUCK_START.store(qpc_now(), Ordering::Relaxed);
            WAIT_STUCK_ACTIVE.store(1, Ordering::Relaxed);
        }
        {
            // Log the wait before it blocks: a wait that never returns is the
            // frame stall, and the stack names the title caller.
            static WAIT_ENTER: AtomicUsize = AtomicUsize::new(0);
            let n = WAIT_ENTER.fetch_add(1, Ordering::Relaxed);
            if n < 256 {
                let mut frames = [std::ptr::null_mut(); 16];
                // SAFETY: the array has room; the call only records return addresses.
                let captured = unsafe {
                    RtlCaptureStackBackTrace(
                        0,
                        frames.len() as u32,
                        frames.as_mut_ptr(),
                        std::ptr::null_mut(),
                    )
                } as usize;
                eprintln!(
                    "EVENT-WAIT-ENTER n={n} handle={handle:#x} timeout={timeout:#x} tid={} stack={}",
                    tid,
                    frames
                        .iter()
                        .take(captured)
                        .map(|frame| riptide_loader::boot::describe(*frame as usize))
                        .collect::<Vec<_>>()
                        .join(" <- ")
                );
            }
        }
        let result = if original != 0 {
            // SAFETY: the saved IAT value is the original WaitForSingleObject.
            let call: extern "system" fn(usize, u32) -> u32 =
                unsafe { std::mem::transmute(original) };
            call(handle, timeout)
        } else {
            0x102
        };
        if tracked {
            WAIT_STUCK_ACTIVE.store(0, Ordering::Relaxed);
        }
        {
            // Trace the game loop's per-frame wait: the handle can change after
            // the loop entry (the state-point dump only sees the first value).
            let base = riptide_loader::boot::main_base().unwrap_or(0);
            let pump = base + 0x23cf0f8;
            let mut frames = [std::ptr::null_mut(); 16];
            // SAFETY: the array has room; the call only records return addresses.
            let captured = unsafe {
                RtlCaptureStackBackTrace(
                    0,
                    frames.len() as u32,
                    frames.as_mut_ptr(),
                    std::ptr::null_mut(),
                )
            } as usize;
            if base != 0
                && frames.iter().take(captured).any(|f| *f as usize == pump)
                && PUMP_WAIT_HITS.fetch_add(1, Ordering::Relaxed) < 16
            {
                eprintln!(
                    "EVENT-WAIT-PUMP handle={handle:#x} timeout={timeout:#x} result={result:#x} tid={} stack={}",
                    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                    frames
                        .iter()
                        .take(captured)
                        .map(|frame| riptide_loader::boot::describe(*frame as usize))
                        .collect::<Vec<_>>()
                        .join(" <- ")
                );
            }
        }
        {
            // Thread-handle waits: name the object type and whether it is the
            // title's stored game-loop thread handle (0xa210d08).
            static THREAD_WAIT_HITS: AtomicUsize = AtomicUsize::new(0);
            if THREAD_WAIT_HITS.fetch_add(1, Ordering::Relaxed) < 32 {
                let base = riptide_loader::boot::main_base().unwrap_or(0);
                let query = NT_QUERY_OBJECT.load(Ordering::Acquire);
                if query != 0 {
                    let mut buf = [0u8; 512];
                    let mut ret = 0u32;
                    // SAFETY: NtQueryObject(ObjectTypeInformation) writes the type
                    // name into the local buffer.
                    let call: unsafe extern "system" fn(usize, u32, *mut u8, u32, *mut u32) -> i32 =
                        unsafe { std::mem::transmute(query) };
                    let status =
                        unsafe { call(handle, 2, buf.as_mut_ptr(), buf.len() as u32, &mut ret) };
                    if status == 0 {
                        let len = u16::from_le_bytes([buf[0], buf[1]]) as usize;
                        let ptr =
                            u64::from_le_bytes(buf[8..16].try_into().unwrap_or_default()) as usize;
                        if len > 0 && len <= 200 && ptr != 0 && readable_len(ptr, len) == len {
                            // SAFETY: readable_len checked the UTF-16 bytes.
                            let name = String::from_utf16_lossy(unsafe {
                                std::slice::from_raw_parts(ptr as *const u16, len / 2)
                            });
                            if name == "Thread" {
                                let stored = if base != 0 && readable_len(base + 0xa210d08, 8) == 8
                                {
                                    // SAFETY: checked readable.
                                    unsafe { *((base + 0xa210d08) as *const usize) }
                                } else {
                                    0
                                };
                                let mut frames = [std::ptr::null_mut(); 12];
                                // SAFETY: the array has room; the call only records
                                // return addresses.
                                let captured = unsafe {
                                    RtlCaptureStackBackTrace(
                                        0,
                                        frames.len() as u32,
                                        frames.as_mut_ptr(),
                                        std::ptr::null_mut(),
                                    )
                                } as usize;
                                eprintln!(
                                    "EVENT-WAIT-THREAD handle={handle:#x} stored_loop={stored:#x} match={} timeout={timeout:#x} result={result:#x} tid={} stack={}",
                                    handle == stored,
                                    unsafe {
                                        windows_sys::Win32::System::Threading::GetCurrentThreadId()
                                    },
                                    frames
                                        .iter()
                                        .take(captured)
                                        .map(|frame| {
                                            riptide_loader::boot::describe(*frame as usize)
                                        })
                                        .collect::<Vec<_>>()
                                        .join(" <- ")
                                );
                            }
                        }
                    }
                }
            }
        }
        if EXIT_EVENT_HANDLE.load(Ordering::Acquire) == 0
            && EVENT_WAIT_HITS.fetch_add(1, Ordering::Relaxed) < 1_000_000
        {
            let base = riptide_loader::boot::main_base().unwrap_or(0);
            let mut frames = [std::ptr::null_mut(); 16];
            // SAFETY: the array has room; the call only records return addresses.
            let captured = unsafe {
                RtlCaptureStackBackTrace(
                    0,
                    frames.len() as u32,
                    frames.as_mut_ptr(),
                    std::ptr::null_mut(),
                )
            } as usize;
            // The game loop's return after `call 0x5441be0` is 0x23cf0f8;
            // the wrapper's internal return 0x5441bec matches every caller.
            let pump = base + 0x23cf0f8;
            if base != 0 && frames.iter().take(captured).any(|f| *f as usize == pump) {
                let previous = EXIT_EVENT_HANDLE.swap(handle, Ordering::AcqRel);
                if previous == 0 {
                    eprintln!(
                        "EVENT-WAIT exit-handle={handle:#x} timeout={timeout:#x} caller=+0x5441bec"
                    );
                    let query = NT_QUERY_OBJECT.load(Ordering::Acquire);
                    if query != 0 {
                        let mut buf = [0u8; 512];
                        let mut ret = 0u32;
                        // SAFETY: NtQueryObject(ObjectTypeInformation) writes the
                        // type name into the buffer; the buffer is local and sized.
                        let call: unsafe extern "system" fn(
                            usize,
                            u32,
                            *mut u8,
                            u32,
                            *mut u32,
                        ) -> i32 = unsafe { std::mem::transmute(query) };
                        let status = unsafe {
                            call(handle, 2, buf.as_mut_ptr(), buf.len() as u32, &mut ret)
                        };
                        if status == 0 {
                            let len = u16::from_le_bytes([buf[0], buf[1]]) as usize;
                            let ptr = u64::from_le_bytes(buf[8..16].try_into().unwrap_or_default())
                                as usize;
                            if len > 0 && len <= 200 && ptr != 0 && readable_len(ptr, len) == len {
                                // SAFETY: readable_len checked the UTF-16 bytes.
                                let name = String::from_utf16_lossy(unsafe {
                                    std::slice::from_raw_parts(ptr as *const u16, len / 2)
                                });
                                eprintln!("EVENT-WAIT handle={handle:#x} type={name}");
                            } else {
                                eprintln!(
                                    "EVENT-WAIT handle={handle:#x} type_len={len} type_ptr={ptr:#x}"
                                );
                            }
                        } else {
                            eprintln!("EVENT-WAIT handle={handle:#x} type_status={status:#x}");
                        }
                    }
                }
            }
        }
        result
    }

    extern "system" fn event_release_hook(handle: usize, count: i32, previous: *mut i32) -> i32 {
        let original = ORIGINAL_RELEASE_SEM.load(Ordering::Acquire);
        let exit = EXIT_EVENT_HANDLE.load(Ordering::Acquire);
        // The title init creates 0x870/0x874/0x878/0x87c. Log the first few
        // releases of each so the shutdown release of 0x870 is not crowded
        // out by the game loop's per-frame 0x874 release.
        let group = match handle {
            0x870 => Some(&RELEASE_870),
            0x874 => Some(&RELEASE_874),
            0x878 => Some(&RELEASE_878),
            0x87c => Some(&RELEASE_87C),
            _ => None,
        };
        let group_log = group
            .map(|counter| counter.fetch_add(1, Ordering::Relaxed) < 3)
            .unwrap_or(false);
        if group_log || (exit != 0 && handle == exit) {
            let mut frames = [std::ptr::null_mut(); 16];
            // SAFETY: the array has room; the call only records return addresses.
            let captured = unsafe {
                RtlCaptureStackBackTrace(
                    0,
                    frames.len() as u32,
                    frames.as_mut_ptr(),
                    std::ptr::null_mut(),
                )
            } as usize;
            let stack = frames
                .iter()
                .take(captured)
                .map(|frame| riptide_loader::boot::describe(*frame as usize))
                .collect::<Vec<_>>()
                .join(" <- ");
            eprintln!(
                "EVENT-RELEASE handle={handle:#x} count={count} tid={} stack={stack}",
                unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
            );
        }
        if original != 0 {
            // SAFETY: the saved IAT value is the original ReleaseSemaphore.
            let call: extern "system" fn(usize, i32, *mut i32) -> i32 =
                unsafe { std::mem::transmute(original) };
            return call(handle, count, previous);
        }
        0
    }

    extern "system" fn create_sem_ex_hook(
        attrs: *mut c_void,
        initial: i32,
        maximum: i32,
        name: *const u16,
        flags: u32,
        access: u32,
    ) -> isize {
        let original = ORIGINAL_CREATE_SEM_EX.load(Ordering::Acquire);
        let handle = if original != 0 {
            // SAFETY: the saved IAT value is the original CreateSemaphoreExW.
            let call: extern "system" fn(*mut c_void, i32, i32, *const u16, u32, u32) -> isize =
                unsafe { std::mem::transmute(original) };
            call(attrs, initial, maximum, name, flags, access)
        } else {
            0
        };
        let n = SEM_CREATE_HITS.fetch_add(1, Ordering::Relaxed);
        if n < 32 || handle == 0x870 || handle == 0x874 || handle == 0x878 {
            let mut frames = [std::ptr::null_mut(); 16];
            // SAFETY: the array has room; the call only records return addresses.
            let captured = unsafe {
                RtlCaptureStackBackTrace(
                    0,
                    frames.len() as u32,
                    frames.as_mut_ptr(),
                    std::ptr::null_mut(),
                )
            } as usize;
            let stack = frames
                .iter()
                .take(captured)
                .map(|frame| riptide_loader::boot::describe(*frame as usize))
                .collect::<Vec<_>>()
                .join(" <- ");
            eprintln!(
                "SEM-CREATE ex handle={handle:#x} initial={initial} max={maximum} flags={flags:#x} access={access:#x} stack={stack}"
            );
        }
        handle
    }

    extern "system" fn create_sem_hook(
        attrs: *mut c_void,
        initial: i32,
        maximum: i32,
        name: *const u16,
    ) -> isize {
        let original = ORIGINAL_CREATE_SEM.load(Ordering::Acquire);
        let handle = if original != 0 {
            // SAFETY: the saved IAT value is the original CreateSemaphoreW.
            let call: extern "system" fn(*mut c_void, i32, i32, *const u16) -> isize =
                unsafe { std::mem::transmute(original) };
            call(attrs, initial, maximum, name)
        } else {
            0
        };
        let n = SEM_CREATE_HITS.fetch_add(1, Ordering::Relaxed);
        if n < 32 || handle == 0x870 || handle == 0x874 || handle == 0x878 {
            let mut frames = [std::ptr::null_mut(); 16];
            // SAFETY: the array has room; the call only records return addresses.
            let captured = unsafe {
                RtlCaptureStackBackTrace(
                    0,
                    frames.len() as u32,
                    frames.as_mut_ptr(),
                    std::ptr::null_mut(),
                )
            } as usize;
            let stack = frames
                .iter()
                .take(captured)
                .map(|frame| riptide_loader::boot::describe(*frame as usize))
                .collect::<Vec<_>>()
                .join(" <- ");
            eprintln!(
                "SEM-CREATE w handle={handle:#x} initial={initial} max={maximum} stack={stack}"
            );
        }
        handle
    }

    /// CreateThread from api-ms-win-core-processthreads-l1-1-0. Logs the
    /// requested start RVA and parameter, the returned handle, and the OS
    /// thread id so each title thread's body can be matched to its presents.
    extern "system" fn create_thread_hook(
        attrs: *mut c_void,
        stack_size: usize,
        start: *mut c_void,
        parameter: *mut c_void,
        flags: u32,
        thread_id: *mut u32,
    ) -> isize {
        let original = ORIGINAL_CREATE_THREAD.load(Ordering::Acquire);
        let handle = if original != 0 {
            // SAFETY: the saved IAT value is the original CreateThread.
            let call: extern "system" fn(
                *mut c_void,
                usize,
                *mut c_void,
                *mut c_void,
                u32,
                *mut u32,
            ) -> isize = unsafe { std::mem::transmute(original) };
            call(attrs, stack_size, start, parameter, flags, thread_id)
        } else {
            0
        };
        let n = CREATE_THREAD_HITS.fetch_add(1, Ordering::Relaxed);
        if n < 64 {
            let mut frames = [std::ptr::null_mut(); 16];
            // SAFETY: the array has room; the call only records return addresses.
            let captured = unsafe {
                RtlCaptureStackBackTrace(
                    0,
                    frames.len() as u32,
                    frames.as_mut_ptr(),
                    std::ptr::null_mut(),
                )
            } as usize;
            let stack = frames
                .iter()
                .take(captured)
                .map(|frame| riptide_loader::boot::describe(*frame as usize))
                .collect::<Vec<_>>()
                .join(" <- ");
            // SAFETY: the OS wrote the id when a non-null pointer was passed.
            let tid = match thread_id {
                p if !p.is_null() => unsafe { *p },
                _ => unsafe {
                    windows_sys::Win32::System::Threading::GetThreadId(handle as *mut c_void)
                },
            };
            eprintln!(
                "CREATE-THREAD handle={handle:#x} start={} param={:#x} flags={flags:#x} tid={tid} creator_tid={} stack={stack}",
                riptide_loader::boot::describe(start as usize),
                parameter as usize,
                unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
            );
        }
        handle
    }

    fn install_event_hooks(base: usize) {
        if std::env::var_os("RIPTIDE_EVENT_TRACE").is_none() {
            return;
        }
        // SetEvent, WaitForSingleObject and ReleaseSemaphore IAT slots in the
        // title's bound IAT.
        let release_slot = base + 0x6793b08;
        let set_slot = base + 0x6793b18;
        let wait_slot = base + 0x6793b20;
        let iat_page = base + 0x6793b00;
        let create_ex_slot = base + 0x6793ac8;
        let create_w_slot = base + 0x6793ee8;
        let create_thread_slot = base + 0x67934a0;
        // SAFETY: the slots are the title's bound IAT entries (readable).
        let original_release = unsafe { std::ptr::read_volatile(release_slot as *const usize) };
        let original_set = unsafe { std::ptr::read_volatile(set_slot as *const usize) };
        let original_wait = unsafe { std::ptr::read_volatile(wait_slot as *const usize) };
        ORIGINAL_RELEASE_SEM.store(original_release, Ordering::Release);
        ORIGINAL_SET_EVENT.store(original_set, Ordering::Release);
        ORIGINAL_WAIT_SINGLE.store(original_wait, Ordering::Release);
        let mut old = 0u32;
        // SAFETY: the IAT page is the title's; make the three slots writable.
        let ok = unsafe {
            VirtualProtect(
                iat_page as *const _,
                0x28,
                windows_sys::Win32::System::Memory::PAGE_READWRITE,
                &mut old,
            )
        };
        if ok == 0 {
            eprintln!("EVENT-TRACE refused: VirtualProtect at {iat_page:#x}");
            return;
        }
        // SAFETY: the slots are writable and hold the bound imports.
        unsafe {
            *(release_slot as *mut usize) = event_release_hook as *const () as usize;
            *(set_slot as *mut usize) = event_set_hook as *const () as usize;
            *(wait_slot as *mut usize) = event_wait_hook as *const () as usize;
        }
        let _ = unsafe { VirtualProtect(iat_page as *const _, 0x28, old, &mut old) };
        // CreateSemaphoreExW / CreateSemaphoreW slots (separate pages).
        let original_create_ex = unsafe { std::ptr::read_volatile(create_ex_slot as *const usize) };
        let original_create_w = unsafe { std::ptr::read_volatile(create_w_slot as *const usize) };
        let original_create_thread =
            unsafe { std::ptr::read_volatile(create_thread_slot as *const usize) };
        ORIGINAL_CREATE_SEM_EX.store(original_create_ex, Ordering::Release);
        ORIGINAL_CREATE_SEM.store(original_create_w, Ordering::Release);
        ORIGINAL_CREATE_THREAD.store(original_create_thread, Ordering::Release);
        for (slot, handler) in [
            (create_ex_slot, create_sem_ex_hook as *const () as usize),
            (create_w_slot, create_sem_hook as *const () as usize),
            (create_thread_slot, create_thread_hook as *const () as usize),
        ] {
            let mut old2 = 0u32;
            // SAFETY: the slot is a title IAT entry; make it writable.
            let ok2 = unsafe {
                VirtualProtect(
                    slot as *const _,
                    8,
                    windows_sys::Win32::System::Memory::PAGE_READWRITE,
                    &mut old2,
                )
            };
            if ok2 != 0 {
                // SAFETY: the slot is writable and holds the bound import.
                unsafe {
                    *(slot as *mut usize) = handler;
                    let _ = VirtualProtect(slot as *const _, 8, old2, &mut old2);
                }
            }
        }
        eprintln!(
            "EVENT-TRACE installed release={release_slot:#x} set={set_slot:#x} wait={wait_slot:#x} create_ex={create_ex_slot:#x} create_w={create_w_slot:#x} create_thread={create_thread_slot:#x} original_release={original_release:#x} original_set={original_set:#x} original_wait={original_wait:#x} original_create_ex={original_create_ex:#x} original_create_w={original_create_w:#x} original_create_thread={original_create_thread:#x}"
        );
        // Resolve ntdll!NtQueryObject for the exit handle's type log.
        let ntdll = unsafe {
            windows_sys::Win32::System::LibraryLoader::GetModuleHandleA(
                c"ntdll.dll".as_ptr().cast(),
            )
        };
        if !ntdll.is_null()
            && let Some(proc) = unsafe {
                windows_sys::Win32::System::LibraryLoader::GetProcAddress(
                    ntdll,
                    c"NtQueryObject".as_ptr().cast(),
                )
            }
        {
            NT_QUERY_OBJECT.store(proc as usize, Ordering::Release);
        }
    }

    fn hook_at(rip: usize) -> Option<usize> {
        // A slot that was never installed holds zero; without this guard any
        // address of zero would resolve to it, and an arm that indexes a
        // per-site array could then be reached with a foreign index.
        if rip == 0 {
            return None;
        }
        (0..HOOK_RVAS.len()).find(|&index| HOOK_ADDRESS[index].load(Ordering::Acquire) == rip)
    }

    fn restore_hook(index: usize) -> usize {
        let address = HOOK_ADDRESS[index].load(Ordering::Acquire);
        let original = HOOK_ORIGINAL[index].load(Ordering::Acquire) as u8;
        set_byte(address, original);
        set_pending_hook(address);
        address
    }

    fn reinsert_hook(address: usize) {
        set_byte(address, 0xCC);
        set_pending_hook(0);
    }

    fn module_at(address: usize) -> Option<(usize, String)> {
        use windows_sys::Win32::System::LibraryLoader::{
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            GetModuleFileNameW, GetModuleHandleExW,
        };
        let mut module = std::ptr::null_mut();
        // SAFETY: the address is in our process; the flag asks for the
        // containing module without taking a reference.
        unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                address as *const u16,
                &mut module,
            )
        };
        if module.is_null() {
            return None;
        }
        let base = module as usize;
        let mut buffer = [0u16; 260];
        // SAFETY: the module handle and our buffer.
        let len = unsafe { GetModuleFileNameW(module, buffer.as_mut_ptr(), buffer.len() as u32) };
        Some((base, String::from_utf16_lossy(&buffer[..len as usize])))
    }

    fn region_of(address: usize) -> (usize, usize, u32) {
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<MEMORY_BASIC_INFORMATION>();
        // SAFETY: plain query of our own process address space.
        if unsafe { VirtualQuery(address as *const _, &mut info, size) } == 0 {
            return (0, 0, 0);
        }
        (info.AllocationBase as usize, info.RegionSize, info.Type)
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

    fn qpc_now() -> u64 {
        let mut counter = 0i64;
        // SAFETY: plain QueryPerformanceCounter query.
        unsafe {
            windows_sys::Win32::System::Performance::QueryPerformanceCounter(&mut counter);
        }
        counter as u64
    }

    /// The kernel object type name for `handle` (Event, Semaphore, Thread,
    /// Mutant, ...), or `?`/a status when it cannot be queried. Diagnostic
    /// only; reads this process's handle table.
    fn object_type_name(handle: usize) -> String {
        let query = NT_QUERY_OBJECT.load(Ordering::Acquire);
        if query == 0 || handle == 0 {
            return "?".to_string();
        }
        let mut buffer = [0u8; 512];
        let mut returned = 0u32;
        // SAFETY: NtQueryObject(ObjectTypeInformation) writes the type name
        // into the local buffer and does not take ownership of the handle.
        let call: unsafe extern "system" fn(usize, u32, *mut u8, u32, *mut u32) -> i32 =
            unsafe { std::mem::transmute(query) };
        let status = unsafe {
            call(
                handle,
                2,
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                &mut returned,
            )
        };
        if status != 0 {
            return format!("status={status:#x}");
        }
        let len = u16::from_le_bytes([buffer[0], buffer[1]]) as usize;
        let pointer = u64::from_le_bytes(buffer[8..16].try_into().unwrap_or_default()) as usize;
        if len == 0 || len > 200 || pointer == 0 || readable_len(pointer, len) != len {
            return "?".to_string();
        }
        // SAFETY: readable_len checked the UTF-16 bytes.
        String::from_utf16_lossy(unsafe {
            std::slice::from_raw_parts(pointer as *const u16, len / 2)
        })
    }

    /// Captures every other thread's RIP and unwound frames. Each thread is
    /// suspended only long enough to copy the registers and a fixed window of
    /// its stack; the frame vector is built after it resumes, so a suspended
    /// thread never holds a heap lock this thread needs.
    fn capture_threads() -> Vec<riptide_loader::hle::thread_watch::CapturedThread> {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Diagnostics::Debug::{
            CONTEXT, CONTEXT_FULL_AMD64, GetThreadContext, RtlLookupFunctionEntry,
            RtlVirtualUnwind, UNWIND_HISTORY_TABLE,
        };
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        };
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcessId, GetCurrentThreadId, OpenThread, ResumeThread, SuspendThread,
            THREAD_GET_CONTEXT, THREAD_QUERY_INFORMATION, THREAD_SUSPEND_RESUME,
        };
        #[link(name = "ntdll")]
        unsafe extern "system" {
            fn NtQueryInformationThread(
                thread: *mut c_void,
                class: u32,
                info: *mut c_void,
                len: u32,
                ret: *mut u32,
            ) -> i32;
        }
        // `ThreadQuerySetWin32StartAddress`.
        const THREAD_QUERY_SET_WIN32_START_ADDRESS: u32 = 9;
        let mut threads = Vec::new();
        // SAFETY: plain queries of our own process; each thread is resumed
        // before any allocation.
        unsafe {
            let process = GetCurrentProcessId();
            let current = GetCurrentThreadId();
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if snapshot.is_null() || snapshot as isize == -1 {
                eprintln!("THREAD-STACK snapshot failed");
                return threads;
            }
            let mut entry: THREADENTRY32 = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
            if Thread32First(snapshot, &mut entry) != 0 {
                loop {
                    if entry.th32OwnerProcessID == process && entry.th32ThreadID != current {
                        let handle = OpenThread(
                            THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION | THREAD_SUSPEND_RESUME,
                            0,
                            entry.th32ThreadID,
                        );
                        if !handle.is_null() {
                            let mut start = 0usize;
                            let mut ignored = 0u32;
                            let _ = NtQueryInformationThread(
                                handle,
                                THREAD_QUERY_SET_WIN32_START_ADDRESS,
                                &mut start as *mut usize as *mut c_void,
                                std::mem::size_of::<usize>() as u32,
                                &mut ignored,
                            );
                            let mut rip = 0usize;
                            let mut rsp = 0usize;
                            let mut identity = 0u64;
                            let mut stack = [0usize; 24];
                            let mut depth = 0usize;
                            if SuspendThread(handle) != u32::MAX {
                                let mut context: CONTEXT = std::mem::zeroed();
                                context.ContextFlags = CONTEXT_FULL_AMD64;
                                if GetThreadContext(handle, &mut context) != 0 {
                                    rip = context.Rip as usize;
                                    rsp = context.Rsp as usize;
                                    // Unwind with the module's .pdata instead of
                                    // scanning raw qwords, which mixes old stack
                                    // slots into the chain.
                                    let mut walk = context;
                                    let mut history: UNWIND_HISTORY_TABLE = std::mem::zeroed();
                                    let mut identity_base = 0u64;
                                    let identity_entry = RtlLookupFunctionEntry(
                                        walk.Rip,
                                        &mut identity_base,
                                        &mut history,
                                    );
                                    identity = if identity_entry.is_null() {
                                        walk.Rip & !0xfff
                                    } else {
                                        identity_entry as u64
                                    };
                                    for slot in stack.iter_mut() {
                                        let pc = walk.Rip as usize;
                                        if pc < 0x1000 {
                                            break;
                                        }
                                        *slot = pc;
                                        depth += 1;
                                        let mut image_base = 0u64;
                                        let entry = RtlLookupFunctionEntry(
                                            walk.Rip,
                                            &mut image_base,
                                            &mut history,
                                        );
                                        if entry.is_null() {
                                            if readable_len(walk.Rsp as usize, 8) != 8 {
                                                break;
                                            }
                                            let ret =
                                                std::ptr::read_volatile(walk.Rsp as *const usize);
                                            if ret == 0 {
                                                break;
                                            }
                                            walk.Rip = ret as u64;
                                            walk.Rsp += 8;
                                        } else {
                                            let mut handler: *mut c_void = std::ptr::null_mut();
                                            let mut establisher = 0u64;
                                            RtlVirtualUnwind(
                                                0,
                                                image_base,
                                                walk.Rip,
                                                entry,
                                                &mut walk,
                                                &mut handler,
                                                &mut establisher,
                                                std::ptr::null_mut(),
                                            );
                                        }
                                        if walk.Rip == 0 {
                                            break;
                                        }
                                    }
                                }
                                ResumeThread(handle);
                            }
                            CloseHandle(handle);
                            let mut frames = Vec::with_capacity(depth);
                            for slot in stack.iter().take(depth) {
                                if *slot >= 0x1000 {
                                    frames.push(*slot);
                                }
                            }
                            threads.push(riptide_loader::hle::thread_watch::CapturedThread {
                                tid: entry.th32ThreadID,
                                start,
                                rip,
                                rsp,
                                identity,
                                frames,
                            });
                        }
                    }
                    if Thread32Next(snapshot, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snapshot);
        }
        threads
    }

    /// Diagnostic: dump the RIP and the return addresses on every other
    /// thread's stack. Called just before the title's stall watchdog
    /// `__fastfail`s so the call the main loop is blocked in is named.
    fn log_thread_stacks() {
        for thread in capture_threads() {
            let mut frames = Vec::new();
            for &slot in &thread.frames {
                if let Some((base, name)) = module_at(slot) {
                    frames.push(format!(
                        "{}+{:#x}",
                        name.rsplit('\\').next().unwrap_or(&name),
                        slot - base
                    ));
                    if frames.len() >= 16 {
                        break;
                    }
                }
            }
            let where_rip = module_at(thread.rip)
                .map(|(base, name)| {
                    format!(
                        "{}+{:#x}",
                        name.rsplit('\\').next().unwrap_or(&name),
                        thread.rip - base
                    )
                })
                .unwrap_or_else(|| format!("{:#x}", thread.rip));
            eprintln!(
                "STALL-THREAD {}tid={} rip={:#x} {where_rip} rsp={:#x} stack=[{}]",
                if thread.tid as usize == LAST_BEAT_TID.load(Ordering::Relaxed) {
                    "[BEAT] "
                } else {
                    ""
                },
                thread.tid,
                thread.rip,
                thread.rsp,
                frames.join(", ")
            );
        }
    }

    /// `RIPTIDE_THREAD_WATCH=1`: every five seconds, print the title threads
    /// whose RIP has not left one function for ten seconds, with their stacks.
    fn spawn_thread_watch() {
        riptide_loader::hle::thread_watch::spawn_if_enabled(capture_threads);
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
            riptide_loader::hle::d3d12_xs::note_debug_string(&text);
            if SEEN.fetch_add(1, Ordering::Relaxed) < 256 {
                eprintln!("DEBUG-STRING code={code:#010x} {text:?}");
            }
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
            if !context.is_null() {
                // SAFETY: the context the system passes.
                let dr6 = unsafe { (*context).Dr6 };
                if dr6 & 0x1 != 0 && dr6 & 0x4 == 0 {
                    let rip = unsafe { (*context).Rip as usize };
                    let watched = unsafe { (*context).Dr0 as usize };
                    let value = if readable_len(watched, 8) == 8 {
                        // SAFETY: watched is the live object.
                        unsafe { *(watched as *const u64) }
                    } else {
                        0
                    };
                    let hits = AV_ENTRY_WRITES.fetch_add(1, Ordering::Relaxed) + 1;
                    if hits <= 64 {
                        let mut bytes = [0u8; 16];
                        let start = rip.saturating_sub(16);
                        if readable_len(start, 16) == 16 {
                            // SAFETY: checked above; the window ends at the
                            // instruction after the store.
                            unsafe {
                                std::ptr::copy_nonoverlapping(
                                    start as *const u8,
                                    bytes.as_mut_ptr(),
                                    16,
                                )
                            };
                        }
                        let code: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
                        let module = module_at(rip)
                            .map(|(base, name)| format!("{name}+{:#x}", rip - base))
                            .unwrap_or_else(|| "unknown".to_string());
                        let ctx = unsafe { &*context };
                        let read_q = |address: usize| -> u64 {
                            if address >= 0x1000 && readable_len(address, 8) == 8 {
                                // SAFETY: checked readable.
                                unsafe { *(address as *const u64) }
                            } else {
                                0
                            }
                        };
                        let r14 = read_q(ctx.R14 as usize);
                        let r14_30 = read_q((ctx.R14 as usize).wrapping_add(0x30));
                        let r14_38 = read_q((ctx.R14 as usize).wrapping_add(0x38));
                        let r14_3c = read_q((ctx.R14 as usize).wrapping_add(0x3c));
                        let r14_40 = read_q((ctx.R14 as usize).wrapping_add(0x40));
                        let obj_28 = read_q(watched.wrapping_add(0x28));
                        let arr = read_q((obj_28 as usize).wrapping_add(0x10));
                        let elem0 = read_q(arr as usize);
                        let elem18 = read_q((arr as usize).wrapping_add(0x18));
                        eprintln!(
                            "AV-ENTRY-WRITE #{hits} watched={watched:#x} value_now={value:#x} next_rip={rip:#x} {module} rcx={:#x} rdx={:#x} r8={:#x} r14={r14:#x} rec30={r14_30:#x} rec38={r14_38:#x} rec3c={r14_3c:#x} rec40={r14_40:#x} obj28={obj_28:#x} arr={arr:#x} elem0={elem0:#x} elem18={elem18:#x} code={code}",
                            ctx.Rcx, ctx.Rdx, ctx.R8,
                        );
                    }
                    // SAFETY: the context the system passes back. Keep the
                    // watch until the cap, then clear it.
                    unsafe {
                        (*context).Dr6 = 0;
                        if hits >= 64 {
                            (*context).Dr0 = 0;
                            // Keep L2 (the insert guard) armed.
                            (*context).Dr7 &= !0x5;
                        }
                    }
                    return EXCEPTION_CONTINUE_EXECUTION;
                }
                if dr6 & 0x2 != 0 && dr6 & 0x4 == 0 {
                    let rip = unsafe { (*context).Rip as usize };
                    let watched = unsafe { (*context).Dr1 as usize };
                    let value = if readable_len(watched, 8) == 8 {
                        // SAFETY: watched is the container slot.
                        unsafe { *(watched as *const u64) }
                    } else {
                        0
                    };
                    let hits = AV_DEST_WRITES.fetch_add(1, Ordering::Relaxed) + 1;
                    if hits <= 16 {
                        let module = module_at(rip)
                            .map(|(base, name)| format!("{name}+{:#x}", rip - base))
                            .unwrap_or_else(|| "unknown".to_string());
                        eprintln!(
                            "AV-DEST-WRITE #{hits} watched={watched:#x} value_now={value:#x} next_rip={rip:#x} {module} rcx={:#x} rdx={:#x} tid={}",
                            unsafe { (*context).Rcx },
                            unsafe { (*context).Rdx },
                            // SAFETY: reads the current thread id.
                            unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                        );
                    }
                    // SAFETY: the context the system passes back; keep DR1
                    // armed so later container writes are named too.
                    unsafe { (*context).Dr6 = 0 };
                    return EXCEPTION_CONTINUE_EXECUTION;
                }
                if dr6 & 0x4 != 0 {
                    // DR2 execute breakpoint at 0x515af30, the insert check.
                    let (r14, rsi, rdi) = unsafe {
                        (
                            (*context).R14 as usize,
                            (*context).Rsi as usize,
                            (*context).Rdi as usize,
                        )
                    };
                    let read = |address: usize| -> usize {
                        if address >= 0x1000 && readable_len(address, 8) == 8 {
                            // SAFETY: checked readable.
                            unsafe { *(address as *const usize) }
                        } else {
                            0
                        }
                    };
                    let base = riptide_loader::boot::main_base().unwrap_or(0);
                    let begin = read(r14.wrapping_add(0x18));
                    let end = read(r14.wrapping_add(0x20));
                    let bucket = read(r14.wrapping_add(0x10));
                    let empty = base != 0 && bucket == base + 0x6639ac0;
                    let foreign = begin == 0 || end <= begin || rsi < begin || rsi >= end;
                    let checks = INSERT_CHECKS.fetch_add(1, Ordering::Relaxed) + 1;
                    if foreign || empty || checks <= 4 {
                        eprintln!(
                            "INSERT-GUARD check node={rsi:#x} begin={begin:#x} end={end:#x} bucket={bucket:#x} table={rdi:#x} foreign={foreign} empty_bucket={empty} checks={checks} skips={}",
                            INSERT_SKIPS.load(Ordering::Relaxed)
                        );
                    }
                    if foreign {
                        INSERT_SKIPS.fetch_add(1, Ordering::Relaxed);
                        if readable_len(r14.wrapping_add(0x38), 8) == 8 {
                            // SAFETY: the out record is on the caller stack.
                            unsafe {
                                std::ptr::write_unaligned(r14.wrapping_add(0x30) as *mut usize, 0);
                                std::ptr::write_unaligned(r14.wrapping_add(0x38) as *mut usize, 0);
                            }
                        }
                        if base != 0 {
                            // SAFETY: the context the system passes back; resume
                            // at the insert epilogue without the foreign write.
                            unsafe { (*context).Rip = (base + 0x515b067) as u64 };
                        }
                        eprintln!(
                            "INSERT-GUARD skip node={rsi:#x} begin={begin:#x} end={end:#x} bucket={bucket:#x} table={rdi:#x} skips={}",
                            INSERT_SKIPS.load(Ordering::Relaxed)
                        );
                    }
                    unsafe { (*context).Dr6 = 0 };
                    return EXCEPTION_CONTINUE_EXECUTION;
                }
            }
            let target = take_pending_hook();
            if target != 0 {
                if !context.is_null() {
                    // SAFETY: the context the system passes, to continue from.
                    unsafe { (*context).EFlags &= !0x100 };
                }
                reinsert_hook(target);
                let resumes = HOOK_RESUME_COUNT.fetch_add(1, Ordering::Relaxed) + 1;
                if resumes <= 32 || std::env::var_os("RIPTIDE_HOOK_RESUME_LOG").is_some() {
                    eprintln!("HOOK single-step resume {target:#x}");
                }
                return EXCEPTION_CONTINUE_EXECUTION;
            }
            return EXCEPTION_CONTINUE_SEARCH;
        }
        if code == STATUS_BREAKPOINT && !context.is_null() {
            // SAFETY: the context the system passes.
            let rip = unsafe { (*context).Rip as usize };
            if hook_at(rip).is_none() {
                // `RIPTIDE_FASTFAIL_PROBE` turns the title's `int 29h` into an
                // int3: a fast fail never reaches a vectored handler, so this is
                // the only way to learn which site ended the run.
                static UNKNOWN: AtomicUsize = AtomicUsize::new(0);
                let n = UNKNOWN.fetch_add(1, Ordering::Relaxed);
                if n < 12 {
                    eprintln!(
                        "INT3-UNKNOWN n={n} rip={rip:#x} {}",
                        riptide_loader::boot::describe(rip)
                    );
                    let mut frames = [std::ptr::null_mut(); 6];
                    // SAFETY: six frames into our own stack; the array has room.
                    let captured = unsafe {
                        RtlCaptureStackBackTrace(
                            0,
                            frames.len() as u32,
                            frames.as_mut_ptr(),
                            std::ptr::null_mut(),
                        )
                    };
                    for (frame, address) in frames.iter().take(captured as usize).enumerate() {
                        eprintln!(
                            "INT3-UNKNOWN frame {frame} {}",
                            riptide_loader::boot::describe(*address as usize)
                        );
                    }
                }
            }
            if let Some(index) = hook_at(rip) {
                let hits = HOOK_HITS.fetch_add(1, Ordering::Relaxed);
                // Ordering probe: which account hooks run, on which thread, and
                // from which title caller. The WARP crash inserts into a
                // zero-header container; the init hook that must precede it is
                // identified by diffing this log between the two runs.
                let account_site = matches!(index, 34..=36 | 45..=49 | 55..=70);
                if std::env::var_os("RIPTIDE_HOOK_ORDER").is_some() && (hits < 400 || account_site)
                {
                    let tid =
                        unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
                    let caller = unsafe { *((*context).Rsp as *const usize) };
                    let name = HOOK_NAMES.get(index).copied().unwrap_or("?");
                    eprintln!(
                        "HOOK-ORDER n={hits} index={index} name={name} tid={tid} caller={}",
                        riptide_loader::boot::describe(caller)
                    );
                }
                if index == 113 {
                    let base = riptide_loader::boot::main_base().unwrap_or(0);
                    // The pool and category budgets are set just before the
                    // pager init call; lower them before the first hand-out.
                    let (physical, process) = riptide_loader::hle::d3d12_xs::stream_memory();
                    riptide_loader::hle::stream_budget::apply(base, physical, process);
                }
                if index == 3 {
                    // The faulting function's object is rcx at entry (rsi=rcx).
                    // Point data breakpoint 0 at it (8-byte write watch), so
                    // the store that overwrites [rcx] traps with its RIP.
                    // SAFETY: the context the system passes.
                    let rcx = unsafe { (*context).Rcx as usize };
                    let slot = AV_ENTRY_HITS.fetch_add(1, Ordering::Relaxed);
                    if slot < 6 {
                        // SAFETY: rcx is the caller's object; read its first word.
                        let value = if readable_len(rcx, 8) == 8 {
                            unsafe { *(rcx as *const u64) }
                        } else {
                            0
                        };
                        // SAFETY: the context the system passes back; the debug
                        // registers are restored from it on continue.
                        let guard = std::env::var_os("RIPTIDE_INSERT_GUARD").is_some();
                        let guard_address = if guard {
                            riptide_loader::boot::main_base().map_or(0, |base| base + 0x515af30)
                        } else {
                            0
                        };
                        unsafe {
                            (*context).Dr0 = rcx as u64;
                            (*context).Dr1 = rcx.wrapping_add(0x50) as u64;
                            (*context).Dr2 = guard_address as u64;
                            (*context).Dr3 = 0;
                            (*context).Dr6 = 0;
                            // DR0: L0=1, R/W0=01 (write), LEN0=11 (8 bytes);
                            // DR1: L1=1 at [rcx+0x50], same size; DR2 is an
                            // execute breakpoint at the insert check when the
                            // insert guard is enabled.
                            (*context).Dr7 = if guard_address != 0 {
                                0x01D0_0015
                            } else {
                                0x01D0_0005
                            };
                        }
                        let read_entry = |address: usize| -> u64 {
                            if address >= 0x1000 && readable_len(address, 8) == 8 {
                                // SAFETY: checked readable.
                                unsafe { *(address as *const u64) }
                            } else {
                                0
                            }
                        };
                        let obj28 = read_entry(rcx.wrapping_add(0x28));
                        let obj30 = read_entry(rcx.wrapping_add(0x30));
                        let arr = read_entry((obj28 as usize).wrapping_add(0x10));
                        let elem0 = read_entry(arr as usize);
                        let elem8 = read_entry((arr as usize).wrapping_add(8));
                        let elem18 = read_entry((arr as usize).wrapping_add(0x18));
                        let elem18_1 = read_entry((arr as usize).wrapping_add(0x38));
                        let obj30_vt = read_entry(obj30 as usize);
                        let obj30_10 = read_entry((obj30 as usize).wrapping_add(0x10));
                        let obj30_18 = read_entry((obj30 as usize).wrapping_add(0x18));
                        let obj30_28 = read_entry((obj30 as usize).wrapping_add(0x28));
                        let obj30_30 = read_entry((obj30 as usize).wrapping_add(0x30));
                        let obj50 = read_entry(rcx.wrapping_add(0x50));
                        let obj58 = read_entry(rcx.wrapping_add(0x58));
                        let obj48 = read_entry(rcx.wrapping_add(0x48));
                        let obj40 = read_entry(rcx.wrapping_add(0x40));
                        let cont_arr = read_entry((obj50 as usize).wrapping_add(0x10));
                        let cont_e0 = read_entry(cont_arr as usize);
                        let cont_e8 = read_entry((cont_arr as usize).wrapping_add(8));
                        let cont_e18 = read_entry((cont_arr as usize).wrapping_add(0x18));
                        let obj_res = riptide_loader::hle::d3d12_xs::resource_at_title(rcx as u64);
                        let obj30_res = riptide_loader::hle::d3d12_xs::resource_at_title(obj30);
                        let obj58_res = riptide_loader::hle::d3d12_xs::resource_at_title(obj58);
                        let (alloc, region, kind) = region_of(rcx);
                        eprintln!(
                            "AV-ENTRY #{slot} rcx={rcx:#x} value={value:#x} desc={} alloc={alloc:#x}+{region:#x} kind={kind:#x} obj_res={obj_res:?} obj30={obj30:#x} obj30_res={obj30_res:?} obj58_res={obj58_res:?} obj30_vt={obj30_vt:#x} obj30_10={obj30_10:#x} obj30_18={obj30_18:#x} obj30_28={obj30_28:#x} obj30_30={obj30_30:#x} obj28={obj28:#x} arr={arr:#x} elem0={elem0:#x} elem8={elem8:#x} elem18={elem18:#x} elem18_1={elem18_1:#x} obj50={obj50:#x} obj58={obj58:#x} obj48={obj48:#x} obj40={obj40:#x} cont_arr={cont_arr:#x} cont_e0={cont_e0:#x} cont_e8={cont_e8:#x} cont_e18={cont_e18:#x} dr0=armed tid={}",
                            riptide_loader::boot::describe(value as usize),
                            // SAFETY: reads the current thread id.
                            unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                        );
                    }
                }
                if index == 4 {
                    // The destination load `mov rbx,[rbx+0x18]` in the copy
                    // routine. Log the out element and the copy object's
                    // resource so the patch can use the resource buffer.
                    // SAFETY: the context the system passes.
                    let r14 = unsafe { (*context).R14 as usize };
                    let rbx = unsafe { (*context).Rbx as usize };
                    let read_q = |address: usize| -> usize {
                        if address >= 0x1000 && readable_len(address, 8) == 8 {
                            // SAFETY: checked readable.
                            unsafe { *(address as *const usize) }
                        } else {
                            0
                        }
                    };
                    let res30 = read_q(r14.wrapping_add(0x30));
                    let res28 = read_q(r14.wrapping_add(0x28));
                    let out0 = read_q(rbx);
                    let out8 = read_q(rbx.wrapping_add(8));
                    let out10 = read_q(rbx.wrapping_add(0x10));
                    let dest = read_q(rbx.wrapping_add(0x18));
                    let pre0 = read_q(dest);
                    let pre8 = read_q(dest.wrapping_add(8));
                    let pre10 = read_q(dest.wrapping_add(0x10));
                    let pre18 = read_q(dest.wrapping_add(0x18));
                    if std::env::var_os("RIPTIDE_NO_PRESERVE_HEADER").is_none() {
                        PRESERVE_DEST.store(dest, Ordering::Release);
                        PRESERVE_0.store(pre0, Ordering::Release);
                        PRESERVE_8.store(pre8, Ordering::Release);
                        PRESERVE_10.store(pre10, Ordering::Release);
                        PRESERVE_18.store(pre18, Ordering::Release);
                    }
                    let obj = dest.wrapping_add(0x8e0);
                    let dest_m10 = read_q(dest.wrapping_sub(0x10));
                    let dest_m8 = read_q(dest.wrapping_sub(8));
                    let obj_m10 = read_q(obj.wrapping_sub(0x10));
                    let obj_m8 = read_q(obj.wrapping_sub(8));
                    let obj0 = read_q(obj);
                    let hits = AV_DEST_LOAD_HITS.fetch_add(1, Ordering::Relaxed) + 1;
                    if hits <= 8 || (dest >= 0xdf00_0000 && hits <= 256) {
                        eprintln!(
                            "AV-DEST-LOAD #{hits} r14={r14:#x} res30={res30:#x} res28={res28:#x} out={rbx:#x} out0={out0:#x} out8={out8:#x} out10={out10:#x} dest={dest:#x} pre0={pre0:#x} pre8={pre8:#x} pre10={pre10:#x} dest-10={dest_m10:#x} dest-8={dest_m8:#x} obj={obj:#x} obj-10={obj_m10:#x} obj-8={obj_m8:#x} obj0={obj0:#x} tid={}",
                            // SAFETY: reads the current thread id.
                            unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                        );
                    }
                    if std::env::var_os("RIPTIDE_HASH_DUMP").is_some() {
                        for (name, base) in [("res30", res30), ("res28", res28)] {
                            for off in (0..0x80).step_by(8) {
                                let at = base.wrapping_add(off);
                                if readable_len(at, 8) != 8 {
                                    break;
                                }
                                let value = read_q(at);
                                eprintln!(
                                    "AV-{name} +{off:#x} {value:#x} owner={}",
                                    rsi_owner(value)
                                );
                            }
                        }
                        if hits <= 2 {
                            for (label, base) in [
                                ("AV-DEST-BEFORE", dest.wrapping_sub(0x80)),
                                ("AV-DEST-OBJ", dest),
                            ] {
                                let start = if label == "AV-DEST-OBJ" { 0xc00 } else { 0 };
                                let end = if label == "AV-DEST-OBJ" { 0x1000 } else { 0x80 };
                                for off in (start..end).step_by(8) {
                                    let at = base.wrapping_add(off);
                                    if readable_len(at, 8) != 8 {
                                        break;
                                    }
                                    let value = read_q(at);
                                    eprintln!(
                                        "{label} +{off:#x} {value:#x} owner={}",
                                        rsi_owner(value)
                                    );
                                }
                            }
                            for (name, addr) in [
                                ("dest", dest),
                                ("next", dest.wrapping_add(0x1000)),
                                ("obj", dest.wrapping_add(0xd20)),
                            ] {
                                let page = addr & !0xfff;
                                eprintln!(
                                    "AV-PAGE {name} addr={addr:#x} page={page:#x} h0={:#x} h4={:#x} hff0={:#x}",
                                    read_q(page),
                                    read_q(page.wrapping_add(4)),
                                    read_q(page.wrapping_add(0xff0))
                                );
                            }
                        }
                    }
                    if std::env::var_os(riptide_loader::hle::copy_size::ENV).is_some()
                        && readable_len(r14.wrapping_add(0x38), 8) == 8
                    {
                        // SAFETY: dest and r14 are the mapped title addresses
                        // the hook received; readable_len checked the field.
                        let _ = unsafe { riptide_loader::hle::copy_size::apply(dest, r14) };
                    }
                    if std::env::var_os("RIPTIDE_COPY_SHIFT_HEADER").is_some()
                        && readable_len(rbx.wrapping_add(0x18), 8) == 8
                        && readable_len(r14.wrapping_add(0x38), 8) == 8
                    {
                        // The table sentinel occupies dest..dest+0x10; the
                        // payload belongs at dest+0x20 and ends at the bucket
                        // array (dest+0x890), i.e. 0x87 float4s.
                        let shifted = dest.wrapping_add(0x20);
                        // SAFETY: the element and copy object are writable
                        // title memory and the hook runs before the load.
                        unsafe {
                            *((rbx + 0x18) as *mut usize) = shifted;
                            std::ptr::write_unaligned(r14.wrapping_add(0x38) as *mut u32, 0x87);
                            std::ptr::write_unaligned(r14.wrapping_add(0x3c) as *mut u32, 1);
                        }
                        eprintln!("COPY-SHIFT dest={dest:#x} shifted={shifted:#x} size=0x87");
                    }
                    if std::env::var_os("RIPTIDE_INSERT_GUARD").is_some()
                        && let Some(base) = riptide_loader::boot::main_base()
                    {
                        // Arm DR2 on the insert check; the hardware breakpoint
                        // survives the hot function without int3 reinsertion.
                        // SAFETY: the context the system passes back.
                        unsafe {
                            (*context).Dr2 = (base + 0x515af30) as u64;
                            (*context).Dr7 |= 0x10;
                        }
                    }
                }
                if (5..=10).contains(&index) {
                    // SAFETY: the context the system passes.
                    let (rcx, rdx, r8, r14, rsi, rbx, rsp) = unsafe {
                        (
                            (*context).Rcx as usize,
                            (*context).Rdx as usize,
                            (*context).R8 as usize,
                            (*context).R14 as usize,
                            (*context).Rsi as usize,
                            (*context).Rbx as usize,
                            (*context).Rsp as usize,
                        )
                    };
                    let (container, object, flags) = if index == 5 {
                        (rcx, rdx, r8)
                    } else {
                        (r14, rsi, rbx)
                    };
                    let read = |address: usize| -> u64 {
                        if address >= 0x1000 && readable_len(address, 8) == 8 {
                            // SAFETY: checked readable.
                            unsafe { *(address as *const u64) }
                        } else {
                            0
                        }
                    };
                    let caller = if readable_len(rsp, 8) == 8 {
                        // SAFETY: checked readable; the return address is at rsp.
                        unsafe { *(rsp as *const usize) }
                    } else {
                        0
                    };
                    eprintln!(
                        "LINK-{} container={container:#x} object={object:#x} flags={flags:#x} obj_vt={:#x} obj10={:#x} obj18={:#x} objA0={:#x} contA0={:#x} contB0={:#x} contC0={:#x} caller={caller:#x} caller_desc={} tid={}",
                        HOOK_NAMES[index],
                        read(object),
                        read(object.wrapping_add(0x10)),
                        read(object.wrapping_add(0x18)),
                        read(object.wrapping_add(0xa0)),
                        read(container.wrapping_add(0xa0)),
                        read(container.wrapping_add(0xb0)),
                        read(container.wrapping_add(0xc0)),
                        riptide_loader::boot::describe(caller),
                        // SAFETY: reads the current thread id.
                        unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                    );
                }
                if (11..=14).contains(&index) {
                    // SAFETY: the context the system passes.
                    let (rcx, r14, rsi, rax) = unsafe {
                        (
                            (*context).Rcx as usize,
                            (*context).R14 as usize,
                            (*context).Rsi as usize,
                            (*context).Rax as usize,
                        )
                    };
                    let read = |address: usize| -> u64 {
                        if address >= 0x1000 && readable_len(address, 8) == 8 {
                            // SAFETY: checked readable.
                            unsafe { *(address as *const u64) }
                        } else {
                            0
                        }
                    };
                    let (container, object) = if index == 14 { (rcx, rcx) } else { (r14, rsi) };
                    eprintln!(
                        "LINK-GATE {} container={container:#x} object={object:#x} ret={rax:#x} obj10={:#x} obj18={:#x} obj60={:#x} contB0={:#x} tid={}",
                        HOOK_NAMES[index],
                        read(object.wrapping_add(0x10)),
                        read(object.wrapping_add(0x18)),
                        read(object.wrapping_add(0x60)),
                        read(container.wrapping_add(0xb0)),
                        // SAFETY: reads the current thread id.
                        unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                    );
                }
                if index == 15 {
                    // SAFETY: the context the system passes.
                    let (rcx, rdx, r8, r9, rsp) = unsafe {
                        (
                            (*context).Rcx as usize,
                            (*context).Rdx as usize,
                            (*context).R8 as usize,
                            (*context).R9 as usize,
                            (*context).Rsp as usize,
                        )
                    };
                    let read = |address: usize| -> u64 {
                        if address >= 0x1000 && readable_len(address, 8) == 8 {
                            // SAFETY: checked readable.
                            unsafe { *(address as *const u64) }
                        } else {
                            0
                        }
                    };
                    let caller = read(rsp);
                    let flags = read(rsp.wrapping_add(0x28)) as u32;
                    if flags & 1 != 0 || flags == 0x500 {
                        eprintln!(
                            "LINK-CREATE rcx={rcx:#x} rdx={rdx:#x} r8={r8:#x} r9={r9:#x} caller={caller:#x} caller_desc={} flags={flags:#x} stack20={:#x} stack28={:#x} tid={}",
                            riptide_loader::boot::describe(caller as usize),
                            read(rsp.wrapping_add(0x20)),
                            read(rsp.wrapping_add(0x28)),
                            // SAFETY: reads the current thread id.
                            unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                        );
                    }
                }
                if index == 16 {
                    // SAFETY: the context the system passes; the hook runs
                    // before the object vt8 call at 0x185738.
                    let (container, object) =
                        unsafe { ((*context).R14 as usize, (*context).Rsi as usize) };
                    let read = |address: usize| -> usize {
                        if address >= 0x1000 && readable_len(address, 8) == 8 {
                            // SAFETY: checked readable.
                            unsafe { *(address as *const usize) }
                        } else {
                            0
                        }
                    };
                    let head = read(container.wrapping_add(0xb0));
                    let sentinel = container.wrapping_add(0xa0);
                    if readable_len(container.wrapping_add(0xb0), 8) == 8
                        && readable_len(object.wrapping_add(0x18), 8) == 8
                    {
                        // SAFETY: the title object and container are writable;
                        // this is the 0x185761 link block executed before vt8.
                        unsafe {
                            std::ptr::write_unaligned(
                                object.wrapping_add(0x10) as *mut usize,
                                head,
                            );
                            std::ptr::write_unaligned(
                                object.wrapping_add(0x18) as *mut usize,
                                sentinel,
                            );
                            if head != 0 && readable_len(head.wrapping_add(0x18), 8) == 8 {
                                std::ptr::write_unaligned(
                                    head.wrapping_add(0x18) as *mut usize,
                                    object,
                                );
                            }
                            std::ptr::write_unaligned(
                                container.wrapping_add(0xb0) as *mut usize,
                                object,
                            );
                        }
                        let obj10 = read(object.wrapping_add(0x10));
                        let obj18 = read(object.wrapping_add(0x18));
                        eprintln!(
                            "PRELINK container={container:#x} object={object:#x} head={head:#x} sentinel={sentinel:#x} obj10={obj10:#x} obj18={obj18:#x}"
                        );
                    }
                }
                if index == 17 {
                    // SAFETY: the context the system passes; the hook runs at
                    // 0x515af30 after the table metadata is filled.
                    let (r14, rsi, rdi) = unsafe {
                        (
                            (*context).R14 as usize,
                            (*context).Rsi as usize,
                            (*context).Rdi as usize,
                        )
                    };
                    let read = |address: usize| -> usize {
                        if address >= 0x1000 && readable_len(address, 8) == 8 {
                            // SAFETY: checked readable.
                            unsafe { *(address as *const usize) }
                        } else {
                            0
                        }
                    };
                    let begin = read(r14.wrapping_add(0x18));
                    let end = read(r14.wrapping_add(0x20));
                    let bucket = read(r14.wrapping_add(0x10));
                    let title_base = riptide_loader::boot::main_base();
                    let sentinel = title_base.map_or(0, |base| base + 0x6639ac0);
                    let empty_bucket = sentinel != 0 && bucket == sentinel;
                    let foreign = begin == 0 || end <= begin || rsi < begin || rsi >= end;
                    let checks = INSERT_CHECKS.fetch_add(1, Ordering::Relaxed) + 1;
                    if foreign || empty_bucket || checks <= 4 {
                        eprintln!(
                            "INSERT-GUARD check node={rsi:#x} begin={begin:#x} end={end:#x} bucket={bucket:#x} table={rdi:#x} foreign={foreign} empty_bucket={empty_bucket} checks={checks} skips={}",
                            INSERT_SKIPS.load(Ordering::Relaxed)
                        );
                    }
                    if foreign {
                        INSERT_SKIPS.fetch_add(1, Ordering::Relaxed);
                        if let Some(base) = title_base {
                            if readable_len(r14.wrapping_add(0x38), 8) == 8 {
                                // SAFETY: the out record is on the caller stack.
                                unsafe {
                                    std::ptr::write_unaligned(
                                        r14.wrapping_add(0x30) as *mut usize,
                                        0,
                                    );
                                    std::ptr::write_unaligned(
                                        r14.wrapping_add(0x38) as *mut usize,
                                        0,
                                    );
                                }
                            }
                            HOOK_REDIRECT.store(base + 0x515b067, Ordering::Release);
                        }
                        eprintln!(
                            "INSERT-GUARD skip node={rsi:#x} begin={begin:#x} end={end:#x} bucket={bucket:#x} table={rdi:#x} skips={}",
                            INSERT_SKIPS.load(Ordering::Relaxed)
                        );
                    }
                }
                if index == 18 {
                    let dest = PRESERVE_DEST.swap(0, Ordering::AcqRel);
                    if dest != 0 && readable_len(dest, 0x10) == 0x10 {
                        let read = |address: usize| -> usize {
                            if readable_len(address, 8) == 8 {
                                // SAFETY: checked readable.
                                unsafe { *(address as *const usize) }
                            } else {
                                0
                            }
                        };
                        let old0 = read(dest);
                        let old8 = read(dest.wrapping_add(8));
                        let new0 = PRESERVE_0.load(Ordering::Acquire);
                        let new8 = PRESERVE_8.load(Ordering::Acquire);
                        let new10 = PRESERVE_10.load(Ordering::Acquire);
                        let new18 = PRESERVE_18.load(Ordering::Acquire);
                        // SAFETY: dest is the saved table node and the copy
                        // header was captured before the copy.
                        unsafe {
                            std::ptr::write_unaligned(dest as *mut usize, new0);
                            std::ptr::write_unaligned(dest.wrapping_add(8) as *mut usize, new8);
                            std::ptr::write_unaligned(dest.wrapping_add(0x10) as *mut usize, new10);
                            std::ptr::write_unaligned(dest.wrapping_add(0x18) as *mut usize, new18);
                        }
                        eprintln!(
                            "HEADER-RESTORE dest={dest:#x} old0={old0:#x} old8={old8:#x} new0={new0:#x} new8={new8:#x} new10={new10:#x} new18={new18:#x}"
                        );
                    }
                }
                if index == 19 {
                    // SAFETY: the context the system passes; the wrapper
                    // receives the container in rcx and the caller out in r8.
                    let (container, out) =
                        unsafe { ((*context).Rcx as usize, (*context).R8 as usize) };
                    let read = |address: usize| -> usize {
                        if readable_len(address, 8) == 8 {
                            // SAFETY: checked readable.
                            unsafe { *(address as *const usize) }
                        } else {
                            0
                        }
                    };
                    let container_vtable = read(container);
                    let table = read(container.wrapping_add(0x18));
                    let table_class = read(table);
                    let base = riptide_loader::boot::main_base().unwrap_or(0);
                    let is_resource = base != 0
                        && riptide_loader::hle::resource_container::is_resource_vtable(
                            table_class,
                            base,
                        );
                    let checks = RESOURCE_ERASE_CHECKS.fetch_add(1, Ordering::Relaxed) + 1;
                    if checks <= 8 || is_resource {
                        let vtable_module = module_at(container_vtable)
                            .map(|(base, name)| {
                                format!("{name}+{:#x}", container_vtable.wrapping_sub(base))
                            })
                            .unwrap_or_else(|| "unknown".to_string());
                        let container_module = module_at(container)
                            .map(|(base, name)| {
                                format!("{name}+{:#x}", container.wrapping_sub(base))
                            })
                            .unwrap_or_else(|| "unknown".to_string());
                        let (alloc, region, kind) = region_of(container);
                        let mut slot = 0usize;
                        for entry in 0..0x80usize {
                            if base != 0
                                && read(container_vtable.wrapping_add(entry * 8))
                                    == base + 0x538d330
                            {
                                slot = entry * 8;
                                break;
                            }
                        }
                        eprintln!(
                            "RESOURCE-ERASE-OWNER container={container:#x} container_vtable={container_vtable:#x} vtable_module={vtable_module} container_module={container_module} region={alloc:#x}+{region:#x} kind={kind:#x} table={table:#x} table_class={table_class:#x} class_owner={} slot={slot:#x} checks={checks}",
                            rsi_owner(table_class)
                        );
                    }
                    // Class-matched erase: the wrapper's container carries the
                    // resource/copy node at +0x20; when that node's class is one
                    // of the title resource vtables, call its slot-0 scalar
                    // deleting destructor and take the not-found path instead of
                    // the generic hash unlink.
                    if CLASS_ERASE_ENABLED.load(Ordering::Acquire) && base != 0 {
                        let node = read(container.wrapping_add(0x20));
                        let node_class = if node != 0 {
                            read(node.wrapping_add(0x10))
                        } else {
                            0
                        };
                        let matched = node != 0
                            && [0x6632ee0usize, 0x66314a8, 0x66314b0, 0x6631250]
                                .iter()
                                .any(|rva| node_class == base + rva);
                        if matched {
                            let destructor = read(node_class);
                            if destructor != 0 && readable_len(destructor, 1) == 1 {
                                type Destructor =
                                    unsafe extern "system" fn(
                                        *mut std::ffi::c_void,
                                        u32,
                                    )
                                        -> *mut std::ffi::c_void;
                                // SAFETY: the title's slot-0 scalar deleting
                                // destructor, called on the live resource node.
                                let destroy: Destructor =
                                    unsafe { std::mem::transmute(destructor) };
                                unsafe { destroy(node as *mut std::ffi::c_void, 1) };
                                if readable_len(out, 0x18) == 0x18 {
                                    // SAFETY: the wrapper's out record is on the
                                    // caller stack.
                                    unsafe {
                                        std::ptr::write_unaligned(out as *mut usize, 0);
                                        std::ptr::write_unaligned(
                                            out.wrapping_add(8) as *mut usize,
                                            0,
                                        );
                                        std::ptr::write_unaligned(
                                            out.wrapping_add(0x10) as *mut usize,
                                            0,
                                        );
                                    }
                                }
                                // SAFETY: the wrapper's not-found path returns
                                // zero.
                                unsafe { (*context).Rax = 0 };
                                HOOK_REDIRECT.store(base + 0x538d3bc, Ordering::Release);
                                let destroys =
                                    CLASS_ERASE_DESTROYS.fetch_add(1, Ordering::Relaxed) + 1;
                                eprintln!(
                                    "CLASS-ERASE-DESTROY container={container:#x} node={node:#x} node_class={node_class:#x} destructor={destructor:#x} destroys={destroys}"
                                );
                            }
                        }
                    }
                    let skip_env = std::env::var_os("RIPTIDE_SKIP_RESOURCE_ERASE").is_some();
                    let original_ok = HOOK_ORIGINAL[index].load(Ordering::Acquire) == 0x41;
                    if is_resource && skip_env && original_ok && base != 0 {
                        let skips = RESOURCE_ERASE_SKIPS.fetch_add(1, Ordering::Relaxed) + 1;
                        if readable_len(out, 0x18) == 0x18 {
                            // SAFETY: the wrapper's out record is on the caller stack.
                            unsafe {
                                std::ptr::write_unaligned(out as *mut usize, 0);
                                std::ptr::write_unaligned(out.wrapping_add(8) as *mut usize, 0);
                                std::ptr::write_unaligned(out.wrapping_add(0x10) as *mut usize, 0);
                            }
                        }
                        // SAFETY: the wrapper's not-found path returns zero.
                        unsafe { (*context).Rax = 0 };
                        HOOK_REDIRECT.store(base + 0x538d3bc, Ordering::Release);
                        eprintln!(
                            "RESOURCE-ERASE-SKIP id={} site={:#x} container={container:#x} table_class={table_class:#x} checks={checks} skips={skips} removal={}",
                            riptide_loader::hle::resource_container::ID,
                            riptide_loader::hle::resource_container::SITE,
                            riptide_loader::hle::resource_container::REMOVAL
                        );
                    } else if checks <= 8 {
                        eprintln!(
                            "RESOURCE-ERASE-CHECK container={container:#x} table_class={table_class:#x} resource={is_resource} skip_env={skip_env} original_ok={original_ok} checks={checks}"
                        );
                    }
                }
                if index == 20 {
                    static DUMPED: AtomicUsize = AtomicUsize::new(0);
                    if DUMPED.fetch_add(1, Ordering::Relaxed) < 16 {
                        // SAFETY: the context the system passes.
                        let object = unsafe { (*context).Rcx as usize };
                        let vtable = unsafe { (*context).Rax as usize };
                        let read = |address: usize| -> usize {
                            if address >= 0x1000 && readable_len(address, 8) == 8 {
                                // SAFETY: checked readable.
                                unsafe { *(address as *const usize) }
                            } else {
                                0
                            }
                        };
                        let base = riptide_loader::boot::main_base().unwrap_or(0);
                        let slot70 = read(vtable.wrapping_add(0x70));
                        let describe_at = |address: usize| {
                            module_at(address)
                                .map(|(base, name)| {
                                    format!("{name}+{:#x}", address.wrapping_sub(base))
                                })
                                .unwrap_or_else(|| riptide_loader::boot::describe(address))
                        };
                        let mut bytes = [0u8; 8];
                        if readable_len(slot70, 8) == 8 {
                            // SAFETY: checked readable.
                            unsafe {
                                std::ptr::copy_nonoverlapping(
                                    slot70 as *const u8,
                                    bytes.as_mut_ptr(),
                                    8,
                                )
                            };
                        }
                        let thunk = if slot70 == base + 0x538d330 {
                            "direct 0x538d330".to_string()
                        } else if bytes[0] == 0xe9 {
                            let rel = i32::from_le_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]);
                            let target = (slot70 as i64 + 5 + i64::from(rel)) as usize;
                            format!("jmp {target:#x} {}", describe_at(target))
                        } else if bytes[0] == 0xff && bytes[1] == 0x25 {
                            let rel = i32::from_le_bytes([bytes[2], bytes[3], bytes[4], bytes[5]]);
                            let at = (slot70 as i64 + 6 + i64::from(rel)) as usize;
                            let target = read(at);
                            format!("jmp [{at:#x}]={target:#x} {}", describe_at(target))
                        } else {
                            format!("{bytes:02x?}")
                        };
                        eprintln!(
                            "CALLER-OBJECT object={object:#x} {} vtable={vtable:#x} {} slot70={slot70:#x} {} thunk={thunk} o8={:#x} o10={:#x} o18={:#x} o20={:#x}",
                            describe_at(object),
                            describe_at(vtable),
                            describe_at(slot70),
                            read(object.wrapping_add(8)),
                            read(object.wrapping_add(0x10)),
                            read(object.wrapping_add(0x18)),
                            read(object.wrapping_add(0x20)),
                        );
                    }
                }
                if index == 21 {
                    static DUMPED: AtomicUsize = AtomicUsize::new(0);
                    // SAFETY: the context the system passes.
                    let rbx = unsafe { (*context).Rbx as usize };
                    let read = |address: usize| -> usize {
                        if address >= 0x1000 && readable_len(address, 8) == 8 {
                            // SAFETY: checked readable.
                            unsafe { *(address as *const usize) }
                        } else {
                            0
                        }
                    };
                    let out = |off: usize| read(rbx.wrapping_add(off));
                    let begin = out(0x18);
                    let end = out(0x20);
                    let bucket = out(0x10);
                    let class = if begin != 0 { read(begin) } else { 0 };
                    let base = riptide_loader::boot::main_base().unwrap_or(0);
                    let interesting =
                        base != 0 && class >= base && class < base.wrapping_add(0x0b10_0000);
                    let n = DUMPED.fetch_add(1, Ordering::Relaxed);
                    if interesting && n < 32 {
                        let rsi = unsafe { (*context).Rsi as usize };
                        let rdx = unsafe { (*context).Rdx as usize };
                        let node = if begin != 0 && rsi >= begin && rsi < end {
                            rsi
                        } else {
                            out(0x28)
                        };
                        let node10 = if node != 0 {
                            read(node.wrapping_add(0x10))
                        } else {
                            0
                        };
                        let node_800 = node.wrapping_sub(0x800);
                        let node_360 = node.wrapping_sub(0x360);
                        let class0 = read(class);
                        let class8 = read(class.wrapping_add(8));
                        eprintln!(
                            "CLASS-POINT begin={begin:#x} end={end:#x} bucket={bucket:#x} class={class:#x} class0={class0:#x} {} class8={class8:#x} node={node:#x} node10={node10:#x} node-800={node_800:#x} at-800={:#x} node-360={node_360:#x} at-360={:#x} node+800={:#x} at+800={:#x} key_rdx={rdx:#x} out={:02x?}",
                            module_at(class0)
                                .map(|(b, name)| format!("{name}+{:#x}", class0.wrapping_sub(b)))
                                .unwrap_or_else(|| riptide_loader::boot::describe(class0)),
                            read(node_800),
                            read(node_360),
                            node.wrapping_add(0x800),
                            read(node.wrapping_add(0x800)),
                            (0..8).map(|i| out(i * 8)).collect::<Vec<_>>(),
                        );
                    }
                }
                if index == 22 {
                    // SAFETY: the context the system passes.
                    let rsi = unsafe { (*context).Rsi as usize };
                    let bl = unsafe { (*context).Rbx as u8 };
                    let base = riptide_loader::boot::main_base().unwrap_or(0);
                    // `cmp byte [rip+0x520fb73], 2` at 0x23cf247.
                    let global_address = base + 0x23cf24e + 0x520fb73;
                    let global = if global_address >= 0x1000 && readable_len(global_address, 1) == 1
                    {
                        // SAFETY: readable_len checked the byte.
                        unsafe { *(global_address as *const u8) }
                    } else {
                        0xff
                    };
                    let read = |address: usize| -> usize {
                        if address >= 0x1000 && readable_len(address, 8) == 8 {
                            // SAFETY: checked readable.
                            unsafe { *(address as *const usize) }
                        } else {
                            0
                        }
                    };
                    eprintln!(
                        "STATE-POINT rsi={rsi:#x} bl={bl:#x} global={global:#x} cd={:#x} b8={:#x} a8={:#x} c0={:#x} h28={:#x} h30={:#x} h38={:#x}",
                        read(rsi.wrapping_add(0xcd)) & 0xff,
                        read(rsi.wrapping_add(0xb8)),
                        read(rsi.wrapping_add(0xa8)),
                        read(rsi.wrapping_add(0xc0)),
                        read(rsi.wrapping_add(0x28)),
                        read(rsi.wrapping_add(0x30)),
                        read(rsi.wrapping_add(0x38)),
                    );
                }
                if index == 23 {
                    static QUIT_HITS: AtomicUsize = AtomicUsize::new(0);
                    let n = QUIT_HITS.fetch_add(1, Ordering::Relaxed);
                    if n < 8 {
                        let base = riptide_loader::boot::main_base().unwrap_or(0);
                        // `mov byte [rip+0x515da5d], 1` at 0x23caa20.
                        let quit_address = base + 0x23caa27 + 0x515da5d;
                        let before = if quit_address >= 0x1000 && readable_len(quit_address, 1) == 1
                        {
                            // SAFETY: readable_len checked the byte.
                            unsafe { *(quit_address as *const u8) }
                        } else {
                            0xff
                        };
                        let mut frames = [std::ptr::null_mut(); 20];
                        // SAFETY: the array has room; the call only records addresses.
                        let captured = unsafe {
                            RtlCaptureStackBackTrace(
                                0,
                                frames.len() as u32,
                                frames.as_mut_ptr(),
                                std::ptr::null_mut(),
                            )
                        } as usize;
                        eprintln!(
                            "QUIT-POINT n={n} before={before} quit={quit_address:#x} tid={} stack={}",
                            unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                            frames
                                .iter()
                                .take(captured)
                                .map(|frame| riptide_loader::boot::describe(*frame as usize))
                                .collect::<Vec<_>>()
                                .join(" <- ")
                        );
                    }
                }
                if index == 24 {
                    static APP_HITS: AtomicUsize = AtomicUsize::new(0);
                    let n = APP_HITS.fetch_add(1, Ordering::Relaxed);
                    if n < 32 {
                        let base = riptide_loader::boot::main_base().unwrap_or(0);
                        // SAFETY: the context the system passes; 0x661f0 compares eax.
                        let state = unsafe { (*context).Rax as u32 };
                        let read = |address: usize| -> usize {
                            if address >= 0x1000 && readable_len(address, 8) == 8 {
                                // SAFETY: checked readable.
                                unsafe { *(address as *const usize) }
                            } else {
                                0
                            }
                        };
                        // `mov rax, [rip+0x1999199]` at 0x4eacc80.
                        let dispatcher_global = base + 0x4eacc87 + 0x1999199;
                        let dispatcher = read(dispatcher_global);
                        // The object `lea rcx,[rip+0x70c11b5]` passes at 0x661e4.
                        let object = base + 0x661eb + 0x70c11b5;
                        let vtable = read(object);
                        let handler = read(vtable.wrapping_add(8));
                        let words = read(object.wrapping_add(0x10));
                        eprintln!(
                            "APP-STATE n={n} state={state:#x} dispatcher={} obj={object:#x} vt={} h={} t={:#x} cur={} want={} sp={} fl={:#x} tid={}",
                            riptide_loader::boot::describe(dispatcher),
                            riptide_loader::boot::describe(vtable),
                            riptide_loader::boot::describe(handler),
                            read(object.wrapping_add(8)),
                            words & 0xffff,
                            (words >> 16) & 0xffff,
                            (words >> 32) & 0xffff,
                            (words >> 48) & 0xffff,
                            unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                        );
                    }
                }
                if index == 25 {
                    static PHASE_HITS: AtomicUsize = AtomicUsize::new(0);
                    let n = PHASE_HITS.fetch_add(1, Ordering::Relaxed);
                    if n < 64 {
                        // SAFETY: the context the system passes.
                        let (object, state, mode) = unsafe {
                            (
                                (*context).Rcx as usize,
                                (*context).Rdx as u32,
                                (*context).R9 as u32,
                            )
                        };
                        let read = |address: usize| -> usize {
                            if address >= 0x1000 && readable_len(address, 8) == 8 {
                                // SAFETY: checked readable.
                                unsafe { *(address as *const usize) }
                            } else {
                                0
                            }
                        };
                        let words = read(object.wrapping_add(0x10));
                        eprintln!(
                            "PHASE-DISPATCH n={n} state={state} mode={mode} obj={object:#x} cur={} want={} sp={} fl={:#x} tid={}",
                            words & 0xffff,
                            (words >> 16) & 0xffff,
                            (words >> 32) & 0xffff,
                            (words >> 48) & 0xffff,
                            unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                        );
                    }
                }
                if index == 26 {
                    static PUMP_HITS: AtomicUsize = AtomicUsize::new(0);
                    let n = PUMP_HITS.fetch_add(1, Ordering::Relaxed);
                    if n < 64 {
                        // SAFETY: the context the system passes; 0x1d109c9 tests al.
                        let result = unsafe { (*context).Rax as u32 };
                        let mut frames = [std::ptr::null_mut(); 12];
                        // SAFETY: the array has room; the call only records addresses.
                        let captured = unsafe {
                            RtlCaptureStackBackTrace(
                                0,
                                frames.len() as u32,
                                frames.as_mut_ptr(),
                                std::ptr::null_mut(),
                            )
                        } as usize;
                        eprintln!(
                            "PUMP-RESULT n={n} al={:#x} tid={} stack={}",
                            result & 0xff,
                            unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                            frames
                                .iter()
                                .take(captured)
                                .map(|frame| riptide_loader::boot::describe(*frame as usize))
                                .collect::<Vec<_>>()
                                .join(" <- ")
                        );
                    }
                }
                if index == 27 {
                    static TICK_HITS: AtomicUsize = AtomicUsize::new(0);
                    let n = TICK_HITS.fetch_add(1, Ordering::Relaxed);
                    if n < 32 {
                        // SAFETY: the context the system passes; rsi is the game
                        // object for `call [rsi+0xc0]` at 0x23cf241.
                        let rsi = unsafe { (*context).Rsi as usize };
                        let read = |address: usize| -> usize {
                            if address >= 0x1000 && readable_len(address, 8) == 8 {
                                // SAFETY: checked readable.
                                unsafe { *(address as *const usize) }
                            } else {
                                0
                            }
                        };
                        let b8 = read(rsi.wrapping_add(0xb8));
                        let a8 = read(rsi.wrapping_add(0xa8));
                        let c0 = read(rsi.wrapping_add(0xc0));
                        eprintln!(
                            "FRAME-TICK n={n} rsi={rsi:#x} b8={b8:#x} a8={a8:#x} c0={} tid={}",
                            riptide_loader::boot::describe(c0),
                            unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                        );
                    }
                }
                if index == 28 {
                    static RETURN_HITS: AtomicUsize = AtomicUsize::new(0);
                    let n = RETURN_HITS.fetch_add(1, Ordering::Relaxed);
                    if n < 64 {
                        // SAFETY: the context the system passes; the call at
                        // 0x23cf241 returned and rsi is the game object.
                        let rsi = unsafe { (*context).Rsi as usize };
                        let read = |address: usize| -> usize {
                            if address >= 0x1000 && readable_len(address, 8) == 8 {
                                // SAFETY: checked readable.
                                unsafe { *(address as *const usize) }
                            } else {
                                0
                            }
                        };
                        eprintln!(
                            "TICK-RETURN n={n} rsi={rsi:#x} b8={:#x} a8={:#x} c0={:#x} tid={}",
                            read(rsi.wrapping_add(0xb8)),
                            read(rsi.wrapping_add(0xa8)),
                            read(rsi.wrapping_add(0xc0)),
                            unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                        );
                    }
                }
                if index == 29 {
                    // The per-entry stall branch at +0x2215bdc is about to
                    // fire; name the record, entry, timestamp and age.
                    static STALL_ENTRY_HITS: AtomicUsize = AtomicUsize::new(0);
                    let hit = STALL_ENTRY_HITS.fetch_add(1, Ordering::Relaxed) + 1;
                    if hit <= 8 {
                        let (outer, entry, count, stamp_base, now) = unsafe {
                            (
                                (*context).Rbx as usize,
                                (*context).Rdi as usize,
                                (*context).R14 as usize,
                                (*context).R13 as usize,
                                (*context).R12 as usize,
                            )
                        };
                        let stamp = if readable_len(stamp_base.wrapping_add(entry * 8), 8) == 8 {
                            // SAFETY: checked readable.
                            unsafe { *((stamp_base + entry * 8) as *const u64) }
                        } else {
                            0
                        };
                        eprintln!(
                            "STALL-ENTRY hit={hit} record={outer} entry={entry}/{count} stamp={stamp:#x} now={now:#x} age_ticks={} tid={}",
                            (now as u64).saturating_sub(stamp),
                            unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                        );
                        if hit == 1 {
                            log_thread_stacks();
                        }
                    }
                }
                if index == 30 {
                    // The retry-exhaustion branch at +0x2215c76: the global
                    // tick at 0x71b6338 did not move for 30 polls.
                    static STALL_RETRY_HITS: AtomicUsize = AtomicUsize::new(0);
                    let hit = STALL_RETRY_HITS.fetch_add(1, Ordering::Relaxed) + 1;
                    if hit <= 8 {
                        let base = riptide_loader::boot::main_base().unwrap_or(0);
                        let (last, counter) =
                            unsafe { ((*context).R15 as usize, (*context).Rbp as u32) };
                        let tick = if base != 0 && readable_len(base + 0x71b6338, 8) == 8 {
                            // SAFETY: the title's .data stays mapped.
                            unsafe { *((base + 0x71b6338) as *const u64) }
                        } else {
                            0
                        };
                        eprintln!(
                            "STALL-RETRY hit={hit} last={last:#x} tick={tick:#x} counter={counter} tid={}",
                            unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                        );
                        let wait_handle = WAIT_STUCK_HANDLE.load(Ordering::Relaxed);
                        let wait_start = WAIT_STUCK_START.load(Ordering::Relaxed);
                        eprintln!(
                            "STALL-WAIT handle={wait_handle:#x} kind={} active={} age_ticks={}",
                            object_type_name(wait_handle),
                            WAIT_STUCK_ACTIVE.load(Ordering::Relaxed),
                            qpc_now().saturating_sub(wait_start),
                        );
                        if hit == 1 {
                            log_thread_stacks();
                        }
                    }
                }
                if index == 31 {
                    // The title's beat at +0x22159f0: the return address on
                    // the stack names the loop that keeps the heartbeat alive.
                    let caller = if readable_len(unsafe { (*context).Rsp as usize }, 8) == 8 {
                        // SAFETY: the stack slot holds the return address.
                        unsafe { *((*context).Rsp as *const usize) }
                    } else {
                        0
                    };
                    let tid = unsafe {
                        windows_sys::Win32::System::Threading::GetCurrentThreadId() as usize
                    };
                    BEAT_TOTAL.fetch_add(1, Ordering::Relaxed);
                    LAST_BEAT_TID.store(tid, Ordering::Relaxed);
                    LAST_BEAT_CALLER.store(caller, Ordering::Relaxed);
                    static BEAT_LOGS: AtomicUsize = AtomicUsize::new(0);
                    let n = BEAT_LOGS.fetch_add(1, Ordering::Relaxed);
                    if n < 8 {
                        eprintln!(
                            "BEAT n={n} caller={caller:#x} {} tid={tid}",
                            riptide_loader::boot::describe(caller)
                        );
                    }
                }
                if index == 32 {
                    // The game loop at +0x1c82baf leaves the beat loop.
                    let n = MAIN_EXITS.fetch_add(1, Ordering::Relaxed) + 1;
                    if n <= 4 {
                        eprintln!("MAIN-EXIT n={n} rip={rip:#x} tid={}", unsafe {
                            windows_sys::Win32::System::Threading::GetCurrentThreadId()
                        },);
                    }
                }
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
                if index == 53 || index == 54 {
                    // 0x2ef1f4 is the per-decoded-frame Bink call (rcx handle,
                    // rdx = &player+8, r8d pitch); 0x442f760 is the writeback
                    // the movie step runs when [player+0x1b8] == 1. If only the
                    // first fires, the registration gate is what keeps the
                    // movie plane black.
                    static MV: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
                    let n = MV[index - 53].fetch_add(1, Ordering::Relaxed);
                    if n < 6 {
                        let rcx = unsafe { (*context).Rcx as usize };
                        let rdx = unsafe { (*context).Rdx as usize };
                        let r8 = unsafe { (*context).R8 as usize };
                        let player = if index == 53 {
                            rdx.wrapping_sub(8)
                        } else {
                            rcx
                        };
                        let read = |address: usize| -> usize {
                            if readable_len(address, 8) == 8 {
                                // SAFETY: checked readable.
                                unsafe { *(address as *const usize) }
                            } else {
                                0
                            }
                        };
                        eprintln!(
                            "MOVIE {} n={n} player={player:#x} planes={:#x} registered={:#x} first_desc={:#x} pitch={r8:#x}",
                            HOOK_NAMES[index],
                            read(player.wrapping_add(0x58)),
                            read(player.wrapping_add(0x1b8)),
                            read(player.wrapping_add(0x78)),
                        );
                    }
                }
                if index == 52 {
                    // 0x30a60a9 calls a page's activation right after the page
                    // object is chosen: rcx is the page. Whatever fires here is
                    // the page that actually becomes active.
                    static PA: AtomicUsize = AtomicUsize::new(0);
                    let n = PA.fetch_add(1, Ordering::Relaxed);
                    if n < 16 {
                        eprintln!("PAGE-ACTIVATE n={n} page={:#x}", unsafe {
                            (*context).Rcx as usize
                        },);
                    }
                }
                if index == 51 {
                    // 0x11af4f0 is the UI activation path that sets the
                    // translator's gate byte; zero hits means no screen is ever
                    // activated, which is why pad presses cannot reach one.
                    static UA: AtomicUsize = AtomicUsize::new(0);
                    let n = UA.fetch_add(1, Ordering::Relaxed);
                    if n < 12 {
                        eprintln!(
                            "UI-ACTIVATE n={n} rcx={:#x} rdx={:#x}",
                            unsafe { (*context).Rcx as usize },
                            unsafe { (*context).Rdx as usize },
                        );
                    }
                }
                if index == 50 {
                    // 0x1621b1c is the `test rax,rax` right after the VFS
                    // lookup inside 0x1621ae0: rax is the opened handle and r15
                    // the requested path. A null result names a content file
                    // the title asked for and did not get.
                    static VR: AtomicUsize = AtomicUsize::new(0);
                    let n = VR.fetch_add(1, Ordering::Relaxed);
                    let path = unsafe { (*context).R15 as usize };
                    let result = unsafe { (*context).Rax as usize };
                    // Failures are the interesting ones and there are few; log
                    // every one of them, and only a handful of successes.
                    if result == 0 || n < 8 {
                        let mut text = String::new();
                        for offset in 0..120 {
                            if readable_len(path + offset, 1) != 1 {
                                break;
                            }
                            // SAFETY: readable_len checked the byte.
                            let byte = unsafe { *((path + offset) as *const u8) };
                            if byte == 0 {
                                break;
                            }
                            let printable = byte.is_ascii_graphic() || byte == b' ' || byte == b'/';
                            text.push(if printable { byte as char } else { '?' });
                        }
                        eprintln!("VFS-RESULT n={n} result={result:#x} path={text:?}");
                    }
                }
                if (62..=112).contains(&index) {
                    // 0x3db887 is right after the manager's user-count call, so
                    // eax is how many users the manager holds. 0x3db7f0 is the
                    // `test eax,eax` after the service's pending counter is
                    // xchg'd away, so eax is that counter. 0x3db1140 is the
                    // record insert (rcx service, edx index, r8 user).
                    static RF: [AtomicUsize; 51] = [const { AtomicUsize::new(0) }; 51];
                    let n = RF[index - 62].fetch_add(1, Ordering::Relaxed);
                    if n < 400 {
                        let (rax, rcx, rdx, r8) = unsafe {
                            (
                                (*context).Rax as usize,
                                (*context).Rcx as usize,
                                (*context).Rdx as usize,
                                (*context).R8 as usize,
                            )
                        };
                        // At 0x3db115e the record's vtable is in rax; at
                        // 0x3db1161 rax holds the check's result (al).
                        let slot18 = if index == 65 && rax != 0 && readable_len(rax + 0x18, 8) == 8
                        {
                            // SAFETY: checked readable.
                            unsafe { *((rax + 0x18) as *const usize) }
                        } else {
                            0
                        };
                        // 0x3db854 compares the record's stored handle (r15 at
                        // that point) with the manager user's vtable+0x10
                        // result (rax): a mismatch removes the record.
                        let cmp_values = if index == 67 {
                            let left = if readable_len(rcx, 8) == 8 {
                                // SAFETY: checked readable.
                                unsafe { *(rcx as *const usize) }
                            } else {
                                0
                            };
                            (left, rax)
                        } else {
                            (0, 0)
                        };
                        // 0x582c8e0 receives the user the sign-in path tests;
                        // probe its own fields rather than one we assume.
                        let accept = if (index == 69 || index == 70 || index == 71) && rcx != 0 {
                            let read_q = |address: usize| -> usize {
                                if readable_len(address, 8) == 8 {
                                    // SAFETY: checked readable.
                                    unsafe { *(address as *const usize) }
                                } else {
                                    0
                                }
                            };
                            let a0 = if readable_len(rcx + 0xa0, 4) == 4 {
                                // SAFETY: checked readable.
                                unsafe { (*((rcx + 0xa0) as *const u32)) as usize }
                            } else {
                                usize::MAX
                            };
                            let b9 = if readable_len(rcx + 0xb9, 1) == 1 {
                                // SAFETY: checked readable.
                                unsafe { (*((rcx + 0xb9) as *const u8)) as usize }
                            } else {
                                0xff
                            };
                            let (target, f100, f105, fb0) = if index == 71 {
                                let r14 = read_q(rcx + 8);
                                let f100 = if readable_len(r14 + 0x100, 4) == 4 {
                                    // SAFETY: checked readable.
                                    unsafe { (*((r14 + 0x100) as *const u32)) as usize }
                                } else {
                                    usize::MAX
                                };
                                let f105 = if readable_len(r14 + 0x105, 1) == 1 {
                                    // SAFETY: checked readable.
                                    unsafe { (*((r14 + 0x105) as *const u8)) as usize }
                                } else {
                                    0xff
                                };
                                let fb0 = if readable_len(r14 + 0xb0, 4) == 4 {
                                    // SAFETY: checked readable.
                                    unsafe { (*((r14 + 0xb0) as *const u32)) as usize }
                                } else {
                                    usize::MAX
                                };
                                (r14, f100, f105, fb0)
                            } else {
                                (0, 0, 0, 0)
                            };
                            eprintln!(
                                "USER-EVENT n={n} object={rcx:#x} r14={target:#x} f100={f100:#x} f105={f105:#x} fb0={fb0:#x}"
                            );
                            (rcx, read_q(rcx + 0x88), a0, b9)
                        } else {
                            (0, 0, 0, 0)
                        };
                        // 0xe79a6e is the copy-back into [rdi+0x144]; the temp
                        // flags are in dl. 0xe7956d is the compare gate, with
                        // the per-user block in rcx.
                        let extra_probe = if index == 111 {
                            // 0x5bdd666 `test rax,rax`: rax = [this+0x2e0+idx*8]
                            // (name pointer), rbx = provider this, edi = idx.
                            let (rax, rbx, rdi) = unsafe {
                                (
                                    (*context).Rax as usize,
                                    (*context).Rbx as usize,
                                    (*context).Rdi as usize,
                                )
                            };
                            let count = if readable_len(rbx + 0x300, 4) == 4 {
                                // SAFETY: checked readable.
                                unsafe { *((rbx + 0x300) as *const i32) }
                            } else {
                                -999
                            };
                            let slots: Vec<String> = (0..4)
                                .map(|i| {
                                    let at = rbx + 0x2e0 + i * 8;
                                    if readable_len(at, 8) == 8 {
                                        // SAFETY: checked readable.
                                        format!("{:#x}", unsafe { *(at as *const usize) })
                                    } else {
                                        "?".into()
                                    }
                                })
                                .collect();
                            let text = if rax != 0 && readable_len(rax, 24) == 24 {
                                // SAFETY: checked readable.
                                let raw =
                                    unsafe { std::slice::from_raw_parts(rax as *const u8, 24) };
                                raw.iter().map(|b| format!("{b:02x}")).collect::<String>()
                            } else {
                                "-".into()
                            };
                            format!(
                                " this={rbx:#x} idx={} count={count} slots=[{}] name={text}",
                                rdi & 0xffff_ffff,
                                slots.join(",")
                            )
                        } else if index == 109 || index == 110 {
                            // 0x5bdd5b5 `call [r9+0x40]` (provider gamertag
                            // method, rdx = {u16 len; chars}); 0x5bdd5b9 is its
                            // return with rbx = that buffer.
                            let (r9, rbx) =
                                unsafe { ((*context).R9 as usize, (*context).Rbx as usize) };
                            let base = riptide_loader::boot::main_base().unwrap_or(0);
                            let method = if readable_len(r9 + 0x40, 8) == 8 {
                                // SAFETY: checked readable.
                                unsafe { *((r9 + 0x40) as *const usize) }
                            } else {
                                0
                            };
                            let method = if base != 0 && method >= base && method < base + 0xB06D000
                            {
                                format!("title+{:#x}", method - base)
                            } else {
                                format!("{method:#x}")
                            };
                            let bytes = if readable_len(rbx, 24) == 24 {
                                // SAFETY: checked readable.
                                let raw =
                                    unsafe { std::slice::from_raw_parts(rbx as *const u8, 24) };
                                raw.iter().map(|b| format!("{b:02x}")).collect::<String>()
                            } else {
                                "?".to_string()
                            };
                            format!(" method={method} buf={bytes}")
                        } else if (103..=108).contains(&index) {
                            // 0xe79750 `test al,al` after 0x50903f0 (divert to
                            // 0xe79a79); 0xe79764 `test r12b,1` (copy-back path);
                            // 0xe79988 `test al,al` after 0x583e6e0 (record fill).
                            let (rax, r12, rbx, r13, rsi) = unsafe {
                                (
                                    (*context).Rax as usize,
                                    (*context).R12 as usize,
                                    (*context).Rbx as usize,
                                    (*context).R13 as usize,
                                    (*context).Rsi as usize,
                                )
                            };
                            format!(
                                " al={:#x} r12b={:#x} bl={:#x} r13b={:#x} sil={:#x}",
                                rax & 0xff,
                                r12 & 0xff,
                                rbx & 0xff,
                                r13 & 0xff,
                                rsi & 0xff
                            )
                        } else if index == 101 || index == 102 {
                            // 0x1b13422 is `jmp r8` into the provider's
                            // signed-in method (edx = idx); 0xe795c9 is its return
                            // in the sync, eax = the answer that feeds word bit 1.
                            let (r8, rdx, rax, r13) = unsafe {
                                (
                                    (*context).R8 as usize,
                                    (*context).Rdx as usize,
                                    (*context).Rax as usize,
                                    (*context).R13 as usize,
                                )
                            };
                            let base = riptide_loader::boot::main_base().unwrap_or(0);
                            let target = if base != 0 && r8 >= base && r8 < base + 0xB06D000 {
                                format!("title+{:#x}", r8 - base)
                            } else {
                                format!("{r8:#x}")
                            };
                            format!(
                                " target={target} idx={} answer={:#x} r13b={:#x}",
                                rdx & 0xffff_ffff,
                                rax & 0xff,
                                r13 & 0xff
                            )
                        } else if index == 100 {
                            // 0x1df3e3d is `jne return` after 0x5efd990 compared
                            // table[idx] before (rsi) and after (rdi) the refresh
                            // 0x1e33d00; ebp is idx. The refresh is gated by
                            // [0x6C31B9A]==1 and [0x98489C0], then word bit 2.
                            let (rsi, rdi, rbp) = unsafe {
                                (
                                    (*context).Rsi as usize,
                                    (*context).Rdi as usize,
                                    (*context).Rbp as usize,
                                )
                            };
                            let byte = |rva: usize| match riptide_loader::boot::main_base() {
                                Some(base) if readable_len(base + rva, 1) == 1 => {
                                    // SAFETY: checked readable.
                                    unsafe { *((base + rva) as *const u8) as usize }
                                }
                                _ => 0xfff,
                            };
                            let idx = rbp & 3;
                            let slot = match riptide_loader::boot::main_base() {
                                Some(base) if readable_len(base + 0x9848BE0 + idx * 8, 8) == 8 => {
                                    // SAFETY: checked readable.
                                    unsafe { *((base + 0x9848BE0 + idx * 8) as *const usize) }
                                }
                                _ => usize::MAX,
                            };
                            format!(
                                " idx={} old={rsi:#x} new={rdi:#x} slot={slot:#x} g9a={:#x} g9c0={:#x} word={:#x}",
                                rbp & 0xffff_ffff,
                                byte(0x6C31B9A),
                                byte(0x98489C0),
                                byte(0x98482b8 + idx * 0x150 + 0x144)
                            )
                        } else if index == 99 {
                            // 0x512a4b2 is `test dword [rcx+0x12d8], eax`: rcx is
                            // the TLS block and eax the mask from the table.
                            let rcx = unsafe { (*context).Rcx as usize };
                            let rax = unsafe { (*context).Rax as usize };
                            let flags = if readable_len(rcx + 0x12d8, 4) == 4 {
                                // SAFETY: checked readable.
                                unsafe { *((rcx + 0x12d8) as *const u32) }
                            } else {
                                u32::MAX
                            };
                            format!(" tls={rcx:#x} mask={rax:#x} flags={flags:#x}")
                        } else if index == 98 {
                            // 0x1df3de0 is the user-update body; it branches on
                            // [0x9848830] == 2 to 0x1df401e.
                            let state = match riptide_loader::boot::main_base() {
                                Some(base) if readable_len(base + 0x9848830, 1) == 1 => {
                                    // SAFETY: checked readable.
                                    unsafe { *((base + 0x9848830) as *const u8) }
                                }
                                _ => 0xff,
                            };
                            // The same arm covers the TLS gate hook: rcx is then
                            // the TLS block and rax the mask from the table.
                            let (rcx, rax) =
                                unsafe { ((*context).Rcx as usize, (*context).Rax as usize) };
                            let flags = if readable_len(rcx + 0x12d8, 4) == 4 {
                                // SAFETY: checked readable.
                                unsafe { *((rcx + 0x12d8) as *const u32) }
                            } else {
                                u32::MAX
                            };
                            // DIAGNOSTIC: RIPTIDE_TLS_READY=1 sets the bits the
                            // two dispatch gates test (0x400 and 0x2001) in this
                            // thread's TLS flags, to prove that those bits are
                            // what blocks the account dispatch. Not a fix.
                            if std::env::var_os("RIPTIDE_TLS_READY").is_some()
                                && flags != u32::MAX
                                && rcx != 0
                            {
                                // SAFETY: the TLS block is readable; we own the
                                // diagnostic.
                                unsafe {
                                    *((rcx + 0x12d8) as *mut u32) = flags | 0x400 | 0x2001;
                                }
                            }
                            format!(
                                " user_state={state:#x} index_arg={rcx:#x} tls_flags={flags:#x} mask={rax:#x}"
                            )
                        } else if index == 95 {
                            // 0xe7971e is `test r13b,1; jne 0xe79900`; r13b is
                            // the flag that selects the copy-back path.
                            let r13 = unsafe { (*context).R13 as usize };
                            format!(" r13b={:#x}", (r13 & 0xff) as u8)
                        } else if index == 89 {
                            // 0xe78e7c is `jne` after `and cl, dil`; cl is the
                            // AND result. 0xe78eba is the same after `and al, bl`.
                            let (rcx, rdi) =
                                unsafe { ((*context).Rcx as usize, (*context).Rdi as usize) };
                            format!(
                                " cl={:#x} dil={:#x}",
                                (rcx & 0xff) as u8,
                                (rdi & 0xff) as u8
                            )
                        } else if index == 90 {
                            let (rax, rbx) =
                                unsafe { ((*context).Rax as usize, (*context).Rbx as usize) };
                            format!(" al={:#x} bl={:#x}", (rax & 0xff) as u8, (rbx & 0xff) as u8)
                        } else if index == 87 || index == 88 {
                            // 0xe78e61 and 0xe78ea9 both read [0x9848868]; the two
                            // dispatches run only when that is non-zero and the
                            // paired boolean is 1. 0x9848858 is the list head.
                            let read = |offset: usize| -> usize {
                                match riptide_loader::boot::main_base() {
                                    Some(base) if readable_len(base + offset, 8) == 8 => {
                                        // SAFETY: checked readable.
                                        unsafe { *((base + offset) as *const usize) }
                                    }
                                    _ => 0,
                                }
                            };
                            let state8830 = match riptide_loader::boot::main_base() {
                                Some(base) if readable_len(base + 0x9848830, 1) == 1 => {
                                    // SAFETY: checked readable.
                                    unsafe { *((base + 0x9848830) as *const u8) }
                                }
                                _ => 0xff,
                            };
                            format!(
                                " list_head={:#x} gate8868={:#x} state8830={state8830:#x}",
                                read(0x9848858),
                                read(0x9848868)
                            )
                        } else if index == 82 {
                            // The tracker's store path: rsp+0x30 is the polled
                            // name buffer; the name slot is at rsp+0x28.
                            let mut text = [0u8; 16];
                            let at = unsafe { (*context).Rsp as usize } + 0x30;
                            if readable_len(at, 16) == 16 {
                                // SAFETY: checked readable.
                                unsafe {
                                    std::ptr::copy_nonoverlapping(
                                        at as *const u8,
                                        text.as_mut_ptr(),
                                        16,
                                    )
                                };
                            }
                            let end = text.iter().position(|&b| b == 0).unwrap_or(16);
                            format!(
                                " name={:?} slot={:#x}",
                                String::from_utf8_lossy(&text[..end]).into_owned(),
                                if readable_len(unsafe { (*context).Rsp as usize } + 0x28, 8) == 8 {
                                    // SAFETY: checked readable.
                                    unsafe { *(((*context).Rsp as usize + 0x28) as *const usize) }
                                } else {
                                    0
                                }
                            )
                        } else if index == 81 {
                            // The row updater's static path: 0x78ACE50 selects
                            // it, 0x78ACEA0 gates it, 0x78ACE58 is the name the
                            // setter receives (0x78ACE98 the name pointer).
                            let read_q = |address: usize| -> usize {
                                if readable_len(address, 8) == 8 {
                                    // SAFETY: checked readable.
                                    unsafe { *(address as *const usize) }
                                } else {
                                    0
                                }
                            };
                            let g50 = if readable_len(0x78ace50, 4) == 4 {
                                // SAFETY: checked readable.
                                unsafe { *((0x78ace50) as *const u32) }
                            } else {
                                u32::MAX
                            };
                            let ga0 = if readable_len(0x78acea0, 1) == 1 {
                                // SAFETY: checked readable.
                                unsafe { *((0x78acea0) as *const u8) }
                            } else {
                                0xff
                            };
                            format!(
                                " g50={g50} ga0={ga0:#x} name_ptr={:#x} name_q={:#x}",
                                read_q(0x78ace98),
                                read_q(0x78ace58)
                            )
                        } else if index == 80 {
                            // 0x27ee3dc reads the poll's out pointer (rdi) and
                            // compares it with the row's cached name ([rsi+0x78]).
                            let read = |address: usize| -> usize {
                                if readable_len(address, 8) == 8 {
                                    // SAFETY: checked readable.
                                    unsafe { *(address as *const usize) }
                                } else {
                                    0
                                }
                            };
                            // 0x27ee3dc is `mov rax,[rdi]` with the row in rsi.
                            let out_ptr = read(unsafe { (*context).Rdi as usize });
                            let cached = read(unsafe { (*context).Rsi as usize } + 0x78);
                            format!(
                                " polled={out_ptr:#x} cached={cached:#x} same={}",
                                out_ptr == cached
                            )
                        } else if index == 77 {
                            let block = unsafe { (*context).Rdi as usize };
                            let word = if readable_len(block + 0x144, 4) == 4 {
                                // SAFETY: checked readable.
                                unsafe { *((block + 0x144) as *const u32) }
                            } else {
                                u32::MAX
                            };
                            format!(
                                " block={block:#x} word_before={word:#x} dl={:#x}",
                                rdx & 0xff
                            )
                        } else if index == 78 {
                            // 0xe7956d is `mov rcx, rdi` before the compare gate,
                            // so the per-user block is in rdi, not rcx.
                            let block = unsafe { (*context).Rdi as usize };
                            let f = |off: usize| -> usize {
                                if readable_len(block + off, 8) == 8 {
                                    // SAFETY: checked readable.
                                    unsafe { *((block + off) as *const usize) }
                                } else {
                                    0
                                }
                            };
                            format!(
                                " block={block:#x} u90={:#x} u88={:#x} u98={:#x} a0={:#x}",
                                f(0x90),
                                f(0x88),
                                f(0x98),
                                f(0xa0)
                            )
                        } else {
                            String::new()
                        };
                        eprintln!(
                            "REFRESH {} n={n} rax={rax:#x} al={} slot18={slot18:#x} rcx={rcx:#x} rdx={rdx} r8={r8:#x} cmp_l={:#x} cmp_r={:#x} user={:#x} u88={:#x} ua0={:#x} ub9={:#x}{extra_probe}",
                            HOOK_NAMES[index],
                            (rax & 0xff) as u8,
                            cmp_values.0,
                            cmp_values.1,
                            accept.0,
                            accept.1,
                            accept.2,
                            accept.3
                        );
                    }
                }
                if index == 61 {
                    // 0x1b13481 is the `test rax,rax` after the player-record
                    // lookup: 0 means no record for that index, otherwise the
                    // answer is bit 0 of [record+0x80].
                    static UR: AtomicUsize = AtomicUsize::new(0);
                    let n = UR.fetch_add(1, Ordering::Relaxed);
                    if n < 300 {
                        let rax = unsafe { (*context).Rax as usize };
                        let svc = unsafe { (*context).Rdi as usize };
                        let index = unsafe { (*context).Rsi as usize } & 0xffff_ffff;
                        let state = if rax != 0 && readable_len(rax + 0x80, 1) == 1 {
                            // SAFETY: checked readable.
                            unsafe { *((rax + 0x80) as *const u8) }
                        } else {
                            0xff
                        };
                        // The service keeps its record list at +0x2e0 with the
                        // count at +0x300: a null record means either an empty
                        // list or a null entry, and those need different fixes.
                        let count = if svc != 0 && readable_len(svc + 0x300, 4) == 4 {
                            // SAFETY: checked readable.
                            unsafe { *((svc + 0x300) as *const u32) }
                        } else {
                            u32::MAX
                        };
                        let array = if svc != 0 && readable_len(svc + 0x2e0, 8) == 8 {
                            // SAFETY: checked readable.
                            unsafe { *((svc + 0x2e0) as *const usize) }
                        } else {
                            0
                        };
                        // The insert refresh reads its own user manager, not the
                        // platform player manager: count at +0x40, users by
                        // GetUser at +0x20. If that count is 0 the refresh never
                        // inserts, which is a different fault from handle churn.
                        let (manager, users, platform) = match riptide_loader::boot::main_base() {
                            Some(base) => {
                                let read_ptr = |address: usize| -> usize {
                                    if readable_len(address, 8) == 8 {
                                        // SAFETY: checked readable.
                                        unsafe { *(address as *const usize) }
                                    } else {
                                        0
                                    }
                                };
                                // 0xA48B020 has no references; the refresh
                                // uses the platform player manager at 0x9ab3020.
                                let manager = read_ptr(base + 0x9ab3020);
                                let users = if manager != 0 && readable_len(manager + 0x40, 4) == 4
                                {
                                    // SAFETY: checked readable.
                                    unsafe { *((manager + 0x40) as *const u32) }
                                } else {
                                    u32::MAX
                                };
                                (manager, users, read_ptr(base + 0x9ab3020))
                            }
                            None => (0, u32::MAX, 0),
                        };
                        // The refresh exits unless this byte is set, and unless
                        // the service's "users changed" counter at +0x28 is
                        // non-zero (it is cleared by an xchg when consumed).
                        let (refresh_flag, pending) = match riptide_loader::boot::main_base() {
                            Some(base) => {
                                let flag = if readable_len(base + 0x98c0e98, 1) == 1 {
                                    // SAFETY: checked readable.
                                    unsafe { *((base + 0x98c0e98) as *const u8) }
                                } else {
                                    0xff
                                };
                                let pending = if svc != 0 && readable_len(svc + 0x28, 4) == 4 {
                                    // SAFETY: checked readable.
                                    unsafe { *((svc + 0x28) as *const u32) }
                                } else {
                                    u32::MAX
                                };
                                (flag, pending)
                            }
                            None => (0xff, u32::MAX),
                        };
                        // The sign-in predicate reads mode = [0x6C31B50] & 3 and
                        // bails when its low byte has bits above 0x03. The mode
                        // is -1 unless 0x582c8e0 accepts the user, which compares
                        // [user+0x88] with two cached ids.
                        let (mode, id30, id68, rec88, user_a0, user_b9) =
                            match riptide_loader::boot::main_base() {
                                Some(base) => {
                                    let read_q = |address: usize| -> usize {
                                        if readable_len(address, 8) == 8 {
                                            // SAFETY: checked readable.
                                            unsafe { *(address as *const usize) }
                                        } else {
                                            0
                                        }
                                    };
                                    let mode = if readable_len(base + 0x6c31b50, 4) == 4 {
                                        // SAFETY: checked readable.
                                        unsafe { *((base + 0x6c31b50) as *const u32) }
                                    } else {
                                        u32::MAX
                                    };
                                    // 0x22076xx receives the manager's local-user
                                    // element at [mgr+0x2a8] (0xa0 = index, 0xb9 =
                                    // flags, 0x88 = id), not the service record.
                                    let user = read_q(base + 0x9ab3020) + 0x2a8;
                                    let rec88 = read_q(user + 0x88);
                                    let user_a0 = if readable_len(user + 0xa0, 4) == 4 {
                                        // SAFETY: checked readable.
                                        unsafe { *((user + 0xa0) as *const u32) }
                                    } else {
                                        u32::MAX
                                    };
                                    let user_b9 = if readable_len(user + 0xb9, 1) == 1 {
                                        // SAFETY: checked readable.
                                        unsafe { *((user + 0xb9) as *const u8) }
                                    } else {
                                        0xff
                                    };
                                    (
                                        mode,
                                        read_q(base + 0x6c31b30),
                                        read_q(base + 0x6cb4868),
                                        rec88,
                                        user_a0,
                                        user_b9,
                                    )
                                }
                                None => (u32::MAX, 0, 0, 0, u32::MAX, 0xff),
                            };
                        eprintln!(
                            "USER-RECORD n={n} index={index} svc={svc:#x} count={count} array={array:#x} record={rax:#x} state80={state:#x} signed_in={} mgr={manager:#x} mgr_users={users} platform={platform:#x} refresh={refresh_flag:#x} pending={pending} mode={mode:#x} id30={id30:#x} id68={id68:#x} rec88={rec88:#x} user_a0={user_a0} user_b9={user_b9:#x}",
                            state & 1
                        );
                    }
                }
                if (59..=60).contains(&index) {
                    // 0x1b13411 follows the user-service getter, so rax is the
                    // service and [[rax]+0x28] is the virtual slot that decides
                    // "signed in"; 0x1b1339f is the `test al,al` on its result.
                    static US: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
                    let n = US[index - 59].fetch_add(1, Ordering::Relaxed);
                    if n < 6 {
                        let rax = unsafe { (*context).Rax as usize };
                        let read = |address: usize| -> usize {
                            if readable_len(address, 8) == 8 {
                                // SAFETY: checked readable.
                                unsafe { *(address as *const usize) }
                            } else {
                                0
                            }
                        };
                        let vtable = if rax != 0 { read(rax) } else { 0 };
                        let slot = if vtable != 0 { read(vtable + 0x28) } else { 0 };
                        eprintln!(
                            "USERSVC {} n={n} rax={rax:#x} al={} vtable={vtable:#x} slot28={slot:#x}",
                            HOOK_NAMES[index],
                            (rax & 0xff) as u8
                        );
                    }
                }
                if (55..=58).contains(&index) {
                    // The four branch points inside the account-name poll
                    // 0x27ee2a0: sign-in predicate, user object, name validity
                    // and the string service. Each hook sits on the `test`
                    // right after its call, so the register it tests is live.
                    static NP: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
                    let n = NP[index - 55].fetch_add(1, Ordering::Relaxed);
                    if n < 64 {
                        let rax = unsafe { (*context).Rax as usize };
                        let mut extra = String::new();
                        if index == 55
                            && let Some(base) = riptide_loader::boot::main_base()
                        {
                            // The predicate the title answers with: the gate at
                            // 0x98489c0 and the per-mode word at
                            // 0x98482b8 + (mode&3)*0x150 + 0x144.
                            let read = |address: usize| -> usize {
                                if readable_len(address, 8) == 8 {
                                    // SAFETY: checked readable.
                                    unsafe { *(address as *const usize) }
                                } else {
                                    0
                                }
                            };
                            let gate = read(base + 0x98489c0) & 0xff;
                            let mode = read(base + 0x98482b8) & 0xff;
                            let word = read(base + 0x98482b8 + (mode & 3) * 0x150 + 0x144);
                            extra = format!(
                                " gate={gate:#x} mode={mode} signin_word={word:#x} bit2={}",
                                (word as u8) & 0x02
                            );
                        }
                        if index == 58
                            && let Some(base) = riptide_loader::boot::main_base()
                        {
                            // `[rip+0x72c4d34]` at 0x27ee2e5 resolves to
                            // 0x9ab3020: the player manager, so read that
                            // address rather than the raw displacement.
                            let read = |address: usize| -> usize {
                                if readable_len(address, 8) == 8 {
                                    // SAFETY: checked readable.
                                    unsafe { *(address as *const usize) }
                                } else {
                                    0
                                }
                            };
                            let manager = read(base + 0x9ab3020);
                            let vtable = if manager != 0 { read(manager) } else { 0 };
                            extra = format!(" manager={manager:#x} vtable={vtable:#x}");
                        }
                        eprintln!(
                            "NAME {} n={n} rax={rax:#x} al={}{extra}",
                            HOOK_NAMES[index],
                            (rax & 0xff) as u8
                        );
                    }
                }
                if (48..=49).contains(&index) {
                    // The account row's container setters: 0x2391b70 sets the
                    // name, 0x2391c60 the visible/focus flag, with the page's
                    // widget container in rcx and the value in edx. Comparing
                    // rcx with the active page proves whether the row is owned
                    // by the visible page or by another one.
                    static ROW: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
                    let n = ROW[index - 48].fetch_add(1, Ordering::Relaxed);
                    if n < 8 {
                        let container = unsafe { (*context).Rcx as usize };
                        let value = unsafe { (*context).Rdx as u32 };
                        let read_q = |address: usize| -> usize {
                            if readable_len(address, 8) == 8 {
                                // SAFETY: checked readable.
                                unsafe { *(address as *const usize) }
                            } else {
                                0
                            }
                        };
                        let page = riptide_loader::boot::main_base().map_or(0, |base| {
                            let manager = read_q(base + 0xabbeef0);
                            if manager != 0 {
                                read_q(manager + 0x20)
                            } else {
                                0
                            }
                        });
                        eprintln!(
                            "ROW {} n={n} container={container:#x} edx={value:#x} active_page={page:#x}",
                            HOOK_NAMES[index]
                        );
                    }
                }
                if index == 47 {
                    // 0x24784db is the `test ax,ax` right after the title's
                    // RegisterClassExA; ax is the returned atom (0 = failure).
                    let result = unsafe { (*context).Rax as u16 };
                    // SAFETY: plain error read, before the log changes it.
                    let error = unsafe { windows_sys::Win32::Foundation::GetLastError() };
                    static RC: AtomicUsize = AtomicUsize::new(0);
                    let n = RC.fetch_add(1, Ordering::Relaxed);
                    if n < 8 {
                        eprintln!("REGCLASS-CHECK n={n} atom={result} last_error={error}");
                    }
                }
                if (44..=46).contains(&index) {
                    // 0x2224350 is the gameconfig -> host clone, 0x1994630 the
                    // host insert it calls at 0x2224401, and 0x5b1f6a0 the
                    // account row factory. If the insert never fires the
                    // container produced no survivors; if the factory never
                    // fires the router never selected the account page.
                    static UIW: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
                    let n = UIW[index - 44].fetch_add(1, Ordering::Relaxed);
                    if n < 8 {
                        eprintln!(
                            "UI-WIRE n={n} site={} rcx={:#x} rdx={:#x} r8={:#x} r9={:#x}",
                            HOOK_NAMES[index],
                            unsafe { (*context).Rcx as usize },
                            unsafe { (*context).Rdx as usize },
                            unsafe { (*context).R8 as usize },
                            unsafe { (*context).R9 as usize },
                        );
                    }
                }
                if index == 43 {
                    // 0x5b6104d is the `mov rax,[rsi]` right after the gameconfig
                    // open, and rsi still holds the out struct.
                    static GC: AtomicUsize = AtomicUsize::new(0);
                    let n = GC.fetch_add(1, Ordering::Relaxed);
                    if n < 4 {
                        let out = unsafe { (*context).Rsi as usize };
                        let handle = if readable_len(out, 8) == 8 {
                            // SAFETY: checked readable.
                            unsafe { *(out as *const usize) }
                        } else {
                            0
                        };
                        let count = if readable_len(out + 8, 4) == 4 {
                            // SAFETY: checked readable.
                            unsafe { *((out + 8) as *const u32) }
                        } else {
                            u32::MAX
                        };
                        let status = if readable_len(out + 0x78, 1) == 1 {
                            // SAFETY: checked readable.
                            unsafe { *((out + 0x78) as *const u8) }
                        } else {
                            0xff
                        };
                        eprintln!(
                            "GAMECONFIG n={n} out={out:#x} handle={handle:#x} count={count} status={status}"
                        );
                    }
                }
                if index == 41 || index == 42 {
                    // 0x1621ae0(a, b, path, ?) forwards its third argument to the
                    // lookup 0x48c90 as the second (`mov r15,r8` ... `mov rdx,r15`),
                    // so the requested path is r8 there and rdx at the lookup.
                    static VO: AtomicUsize = AtomicUsize::new(0);
                    let n = VO.fetch_add(1, Ordering::Relaxed);
                    if n < 400 {
                        let first = unsafe { (*context).Rcx as usize };
                        let path = if index == 41 {
                            unsafe { (*context).R8 as usize }
                        } else {
                            unsafe { (*context).Rdx as usize }
                        };
                        let mut text = String::new();
                        for offset in 0..120 {
                            if readable_len(path + offset, 1) != 1 {
                                break;
                            }
                            // SAFETY: readable_len checked the byte.
                            let byte = unsafe { *((path + offset) as *const u8) };
                            if byte == 0 {
                                break;
                            }
                            let printable = byte.is_ascii_graphic()
                                || byte == b' '
                                || byte == b'/'
                                || byte == b':';
                            text.push(if printable { byte as char } else { '?' });
                        }
                        let mut hex = String::new();
                        for offset in 0..16 {
                            if readable_len(path + offset, 1) != 1 {
                                break;
                            }
                            // SAFETY: readable_len checked the byte.
                            let byte = unsafe { *((path + offset) as *const u8) };
                            hex.push_str(&format!("{byte:02x}"));
                        }
                        eprintln!(
                            "VFS-OPEN n={n} site={index} first={first:#x} hex={hex} path={text:?}"
                        );
                    }
                }
                if index == 40 {
                    // 0x2746960 appends a provider descriptor to the registry;
                    // zero hits means nothing ever registers.
                    static VR: AtomicUsize = AtomicUsize::new(0);
                    let n = VR.fetch_add(1, Ordering::Relaxed);
                    if n < 8 {
                        eprintln!(
                            "VFS-REGISTER n={n} rcx={:#x} rdx={:#x} r8={:#x}",
                            unsafe { (*context).Rcx as usize },
                            unsafe { (*context).Rdx as usize },
                            unsafe { (*context).R8 as usize },
                        );
                    }
                }
                if index == 39 {
                    // The mount init is pointer-dispatched; zero hits means it
                    // is never dispatched, not that its gate is closed.
                    static VI: AtomicUsize = AtomicUsize::new(0);
                    let n = VI.fetch_add(1, Ordering::Relaxed);
                    if n < 4 {
                        eprintln!(
                            "VFS-INIT n={n} rcx={:#x} rdx={:#x}",
                            unsafe { (*context).Rcx as usize },
                            unsafe { (*context).Rdx as usize },
                        );
                    }
                }
                if index == 38 {
                    // 0x2574a40 is the mount/open API the boot platform init
                    // calls with "platform:"; zero hits means no mount exists.
                    static VM: AtomicUsize = AtomicUsize::new(0);
                    let n = VM.fetch_add(1, Ordering::Relaxed);
                    if n < 8 {
                        eprintln!(
                            "VFS-MOUNT n={n} rcx={:#x} rdx={:#x}",
                            unsafe { (*context).Rcx as usize },
                            unsafe { (*context).Rdx as usize },
                        );
                    }
                }
                if index == 37 {
                    // 0x5268650 receives the per-screen object in rcx; the
                    // translator's gate is `cmp byte [rcx+0x42c],1`.
                    static UIH: AtomicUsize = AtomicUsize::new(0);
                    let n = UIH.fetch_add(1, Ordering::Relaxed);
                    if n < 12 {
                        let ctx = unsafe { (*context).Rcx as usize };
                        let byte = |address: usize| -> u8 {
                            if readable_len(address, 1) == 1 {
                                // SAFETY: checked readable.
                                unsafe { *(address as *const u8) }
                            } else {
                                0xff
                            }
                        };
                        let device = if readable_len(ctx + 0x10, 8) == 8 {
                            // SAFETY: checked readable.
                            unsafe { *(ctx as *const usize).add(2) }
                        } else {
                            0
                        };
                        eprintln!(
                            "UI-HIT n={n} ctx={ctx:#x} act={} v434={} v438={} dev={device:#x} dev63={:#x}",
                            byte(ctx + 0x42c),
                            byte(ctx + 0x434),
                            byte(ctx + 0x438),
                            byte(device + 0x63),
                        );
                    }
                }
                if index == 34 || index == 35 || index == 36 {
                    // 0x27ee220 polls the account token and name; 0x27ee380
                    // updates the row when the token differs.
                    static ACCT: AtomicUsize = AtomicUsize::new(0);
                    let n = ACCT.fetch_add(1, Ordering::Relaxed);
                    // A growth curve, not a capped prefix: the first few calls in
                    // full, then every fiftieth, so the total is visible without
                    // reading a cap as a count.
                    if n < 4 || n.is_multiple_of(50) {
                        // The row updater's static account state: 0x78ACE50
                        // selects that path, 0x78ACEA0 gates it, 0x78ACE58 is
                        // the name buffer the setter receives and 0x78ACE98 its
                        // pointer.
                        let mut state = String::new();
                        if HOOK_NAMES[index] == "acct-row"
                            && let Some(base) = riptide_loader::boot::main_base()
                        {
                            let q = |offset: usize| -> usize {
                                let address = base + offset;
                                if readable_len(address, 8) == 8 {
                                    // SAFETY: checked readable.
                                    unsafe { *(address as *const usize) }
                                } else {
                                    0
                                }
                            };
                            let g50 = if readable_len(base + 0x78ace50, 4) == 4 {
                                // SAFETY: checked readable.
                                unsafe { *((base + 0x78ace50) as *const u32) }
                            } else {
                                u32::MAX
                            };
                            let ga0 = if readable_len(base + 0x78acea0, 1) == 1 {
                                // SAFETY: checked readable.
                                unsafe { *((base + 0x78acea0) as *const u8) }
                            } else {
                                0xff
                            };
                            state = format!(
                                " g50={g50} ga0={ga0:#x} name_ptr={:#x} name_q={:#x}",
                                q(0x78ace98),
                                q(0x78ace58)
                            );
                        }
                        eprintln!(
                            "ACCT-HIT n={n} site={} rip={rip:#x} rcx={:#x} rdx={:#x}{state}",
                            HOOK_NAMES[index],
                            unsafe { (*context).Rcx as usize },
                            unsafe { (*context).Rdx as usize },
                        );
                    }
                }
                if index == 33 {
                    // The movie player step `0x2ef0e0` takes the player in rcx.
                    // Clear the loop flag the descriptor wrote (+0x1c9) and the
                    // cached copy (+0x1e5) so the movie ends instead of seeking.
                    static MOVIE_STEP: AtomicUsize = AtomicUsize::new(0);
                    let n = MOVIE_STEP.fetch_add(1, Ordering::Relaxed);
                    let player = unsafe { (*context).Rcx as usize };
                    let valid = player >= 0x1000 && readable_len(player, 0x210) == 0x210;
                    let frames = if valid {
                        unsafe { *((player + 0x208) as *const u32) }
                    } else {
                        0
                    };
                    let state = if valid {
                        unsafe { *((player + 0x1c4) as *const u32) }
                    } else {
                        0xffff_ffff
                    };
                    let sane = valid && (1..100_000).contains(&frames) && state <= 0x10;
                    if n < 8 {
                        eprintln!(
                            "MOVIE-STEP n={n} player={player:#x} valid={valid} frames={frames} state={state} sane={sane} tid={}",
                            unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                        );
                    }
                    if sane && std::env::var_os("RIPTIDE_MOVIE_NOLOOP").is_some() {
                        // SAFETY: validated range inside the player object.
                        unsafe {
                            *((player + 0x1c9) as *mut u8) = 0;
                            *((player + 0x1e5) as *mut u8) = 0;
                        }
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
                    if rdx == title_base + 0x56a2a60 {
                        riptide_loader::hle::xmem::map_pool_range(rdx, r8, rcx);
                    }
                }
                let address = restore_hook(index);
                let redirect = HOOK_REDIRECT.swap(0, Ordering::AcqRel);
                if redirect != 0 {
                    reinsert_hook(address);
                    // SAFETY: the context the system passes; the hook chose a
                    // fixed title resume address.
                    unsafe { (*context).Rip = redirect as u64 };
                    return EXCEPTION_CONTINUE_EXECUTION;
                }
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
                // The first-chance record names the faulting instruction; the
                // stack above this handler still holds the frames that led
                // there, so capture them once (the boot crash, #1277).
                let mut frames = [std::ptr::null_mut(); 16];
                // SAFETY: a 16-entry array and a null hash pointer.
                let depth = unsafe {
                    RtlCaptureStackBackTrace(
                        1,
                        frames.len() as u32,
                        frames.as_mut_ptr(),
                        std::ptr::null_mut(),
                    )
                };
                let described: Vec<String> = frames[..depth as usize]
                    .iter()
                    .map(|frame| riptide_loader::boot::describe(*frame as usize))
                    .collect();
                eprintln!("EXCEPTION stack depth={depth} frames={described:?}");
                eprintln!(
                    "RESOURCE-ERASE-TRAMPOLINE counters skips={} normals={}",
                    TRAMPOLINE_SKIPS.load(Ordering::Relaxed),
                    TRAMPOLINE_NORMALS.load(Ordering::Relaxed)
                );
                eprintln!(
                    "ERASE-GUARD counters id={} hits={} normals={}",
                    riptide_loader::hle::resource_container::SENTINEL_GUARD_ID,
                    ERASE_GUARD_HITS.load(Ordering::Relaxed),
                    ERASE_GUARD_NORMALS.load(Ordering::Relaxed)
                );
                eprintln!(
                    "ERASE-NOOP counters enabled={} after={} limit={} skips={} presents={}",
                    ERASE_NOOP_ENABLED.load(Ordering::Relaxed),
                    ERASE_NOOP_AFTER.load(Ordering::Relaxed),
                    ERASE_NOOP_LIMIT.load(Ordering::Relaxed),
                    ERASE_NOOP_SKIPS.load(Ordering::Relaxed),
                    riptide_loader::hle::d3d12_xs::presents()
                );
                eprintln!(
                    "ERASE-SKIP-TARGET counters enabled={} mismatch={} signature={} table={:#x} node={:#x} state={:#x} key={:#x} hits={}",
                    ERASE_SKIP_TARGET_ENABLED.load(Ordering::Relaxed),
                    ERASE_SKIP_MISMATCH_ENABLED.load(Ordering::Relaxed),
                    ERASE_SKIP_SIGNATURE_ENABLED.load(Ordering::Relaxed),
                    ERASE_SKIP_TARGET_TABLE.load(Ordering::Relaxed),
                    ERASE_SKIP_TARGET_NODE.load(Ordering::Relaxed),
                    ERASE_SKIP_STATE.load(Ordering::Relaxed),
                    ERASE_SKIP_KEY.load(Ordering::Relaxed),
                    ERASE_SKIP_TARGET_HITS.load(Ordering::Relaxed)
                );
                eprintln!(
                    "HOOK-RESUME counters total={}",
                    HOOK_RESUME_COUNT.load(Ordering::Relaxed)
                );
                eprintln!(
                    "ERASE-BEGIN-GUARD counters enabled={} hits={} normals={}",
                    ERASE_BEGIN_GUARD_ENABLED.load(Ordering::Relaxed),
                    ERASE_BEGIN_HITS.load(Ordering::Relaxed),
                    ERASE_BEGIN_NORMALS.load(Ordering::Relaxed)
                );
                eprintln!(
                    "ERASE-FILL counters enabled={} fills={} nonzero={} no_caller={}",
                    ERASE_FILL_BEGIN_ENABLED.load(Ordering::Relaxed),
                    ERASE_FILL_HITS.load(Ordering::Relaxed),
                    ERASE_FILL_NONZERO.load(Ordering::Relaxed),
                    ERASE_FILL_NO_CALLER.load(Ordering::Relaxed)
                );
                eprintln!(
                    "ERASE-DELTA-GUARD counters enabled={} hits={} normals={}",
                    ERASE_DELTA_GUARD_ENABLED.load(Ordering::Relaxed),
                    ERASE_DELTA_HITS.load(Ordering::Relaxed),
                    ERASE_DELTA_NORMALS.load(Ordering::Relaxed)
                );
                eprintln!(
                    "ERASE-DELTA-FIX counters enabled={} hits={}",
                    ERASE_DELTA_FIX_ENABLED.load(Ordering::Relaxed),
                    ERASE_DELTA_FIX_HITS.load(Ordering::Relaxed)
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
                        let (node, out, table) = (
                            (*context).Rsi as usize,
                            (*context).Rbx as usize,
                            (*context).R14 as usize,
                        );
                        let read = |address: usize| -> usize {
                            if address >= 0x1000 && readable_len(address, 8) == 8 {
                                // SAFETY: checked readable; the enclosing block
                                // is the exception handler's unsafe block.
                                *(address as *const usize)
                            } else {
                                0
                            }
                        };
                        let image_base = riptide_loader::boot::main_base().unwrap_or(0);
                        if image_base != 0 && at == image_base + 0x13360a3 {
                            let rsi = (*context).Rsi as usize;
                            let rax = (*context).Rax as usize;
                            let rdi = (*context).Rdi as usize;
                            let r14 = (*context).R14 as usize;
                            let last = CLASS_ERASE_LAST.load(Ordering::Acquire);
                            let inside = last != 0 && rsi >= last && rsi < last + 0x1000;
                            eprintln!(
                                "COPY-FAULT rsi={rsi:#x} at_rsi={:#x} rsi8={:#x} rax={rax:#x} rdi={rdi:#x} at_rdi={:#x} r14={r14:#x} at_r14={:#x} class_last={last:#x} rsi_in_freed={inside}",
                                read(rsi),
                                read(rsi.wrapping_add(8)),
                                read(rdi),
                                read(r14),
                            );
                        }
                        let begin = read(out.wrapping_add(0x18));
                        let end = read(out.wrapping_add(0x20));
                        let bucket = read(out.wrapping_add(0x10));
                        let foreign = begin == 0 || end <= begin || node < begin || node >= end;
                        let rsp = (*context).Rsp as usize;
                        let at = |offset: usize| -> usize { read(rsp.wrapping_add(offset)) };
                        // The fault is a write into the region `r10` points at;
                        // its size tells whether the insert ran past its own
                        // allocation (a latent title bug the environment layout
                        // can expose).
                        let target = (*context).R10 as usize;
                        let mut mbi = std::mem::zeroed::<
                            windows_sys::Win32::System::Memory::MEMORY_BASIC_INFORMATION,
                        >();
                        let region = if target != 0
                            && VirtualQuery(
                                target as *const _,
                                &mut mbi,
                                std::mem::size_of_val(&mbi),
                            ) != 0
                        {
                            mbi.RegionSize
                        } else {
                            0
                        };
                        eprintln!(
                            "INSERT-FAULT node={node:#x} node0={:#x} node8={:#x} node10={:#x} begin={begin:#x} end={end:#x} bucket={bucket:#x} table={table:#x} foreign={foreign} target={target:#x} region={region:#x} stack_b8={:#x} c0={:#x} c8={:#x} d0={:#x} d8={:#x} e0={:#x}",
                            read(node),
                            read(node.wrapping_add(8)),
                            read(node.wrapping_add(0x10)),
                            at(0xb8),
                            at(0xc0),
                            at(0xc8),
                            at(0xd0),
                            at(0xd8),
                            at(0xe0)
                        );
                        let erase_out = (*context).Rbx as usize;
                        let erase_node = (*context).Rsi as usize;
                        let erase_begin = read(erase_out.wrapping_add(0x18));
                        let erase_class = read(erase_begin);
                        let erase_n800 = erase_node.wrapping_sub(0x800);
                        let erase_n360 = erase_node.wrapping_sub(0x360);
                        eprintln!(
                            "ERASE-FAULT node={erase_node:#x} node0={:#x} node8={:#x} node10={:#x} begin={:#x} end={:#x} bucket={:#x} class={erase_class:#x} class0={:#x} begin0={:#x} begin8={:#x} begin10={:#x} begin18={:#x} guard_node={:#x} guard_begin={:#x} guard_out={:#x} guard_key={:#x} guard_n0={:#x} guard_n8={:#x} node-800={erase_n800:#x} at-800={:#x} node-360={erase_n360:#x} at-360={:#x} node+800={:#x} at+800={:#x} rax={:#x} rbp={:#x} r9={:#x}",
                            read(erase_node),
                            read(erase_node.wrapping_add(8)),
                            read(erase_node.wrapping_add(0x10)),
                            erase_begin,
                            read(erase_out.wrapping_add(0x20)),
                            read(erase_out.wrapping_add(0x10)),
                            read(erase_class),
                            read(erase_begin),
                            read(erase_begin.wrapping_add(8)),
                            read(erase_begin.wrapping_add(0x10)),
                            read(erase_begin.wrapping_add(0x18)),
                            ERASE_LAST_NODE.load(Ordering::Relaxed),
                            ERASE_LAST_BEGIN.load(Ordering::Relaxed),
                            ERASE_LAST_OUT.load(Ordering::Relaxed),
                            ERASE_LAST_KEY.load(Ordering::Relaxed),
                            ERASE_LAST_N0.load(Ordering::Relaxed),
                            ERASE_LAST_N8.load(Ordering::Relaxed),
                            read(erase_n800),
                            read(erase_n360),
                            erase_node.wrapping_add(0x800),
                            read(erase_node.wrapping_add(0x800)),
                            (*context).Rax,
                            (*context).Rbp,
                            (*context).R9
                        );
                        // The wrapper at 0x538d330 holds the container in rcx;
                        // at the fault r14 = rcx + 0x18. Name the container, its
                        // vtable and the vtable slot that reaches the wrapper.
                        let wrapper_table = (*context).R14 as usize;
                        let container = wrapper_table.wrapping_sub(0x18);
                        if container >= 0x1000 && readable_len(container, 0x20) == 0x20 {
                            let vtable = read(container);
                            let mut wrapper_slot = usize::MAX;
                            if let Some(base) = riptide_loader::boot::main_base() {
                                let want = base + 0x538d330;
                                for entry in 0..0x100usize {
                                    let candidate = vtable.wrapping_add(entry * 8);
                                    if readable_len(candidate, 8) == 8
                                        && *(candidate as *const usize) == want
                                    {
                                        wrapper_slot = entry * 8;
                                        break;
                                    }
                                }
                            }
                            eprintln!(
                                "AV-CONTAINER container={container:#x} vtable={vtable:#x} {} vtable_m1={:#x} c8={:#x} c10={:#x} c18={:#x} c20={:#x} wrapper_slot={wrapper_slot:#x}",
                                riptide_loader::boot::describe(vtable),
                                read(vtable.wrapping_sub(8)),
                                read(container.wrapping_add(8)),
                                read(container.wrapping_add(0x10)),
                                read(container.wrapping_add(0x18)),
                                read(container.wrapping_add(0x20)),
                            );
                        }
                        eprintln!(
                            "EXCEPTION fault r10={:#x} r10_owner={} info1={info1:#x} info1_owner={}",
                            (*context).R10,
                            rsi_owner((*context).R10 as usize),
                            rsi_owner(info1)
                        );
                        if std::env::var_os("RIPTIDE_AV_DUMP").is_some() && info1 == usize::MAX {
                            let dump = (*context).Rsi as usize;
                            eprintln!(
                                "AV-DUMP rsi={dump:#x} page={:?} resource={:?}",
                                riptide_loader::hle::xmem::query_page(dump as u64),
                                riptide_loader::hle::d3d12_xs::resource_at_title(dump as u64)
                            );
                            for off in (0..0x100).step_by(8) {
                                let at = dump.wrapping_add(off);
                                if readable_len(at, 8) != 8 {
                                    break;
                                }
                                // SAFETY: readable_len checked eight bytes.
                                let value = *(at as *const u64);
                                eprintln!(
                                    "AV-DUMP rsi+{off:#x} {value:#x} owner={}",
                                    rsi_owner(value as usize)
                                );
                            }
                        }
                        if std::env::var_os("RIPTIDE_HASH_DUMP").is_some() {
                            let rsi = (*context).Rsi as usize;
                            let r10 = (*context).R10 as usize;
                            let r14 = (*context).R14 as usize;
                            eprintln!(
                                "HASH-DUMP rsi={rsi:#x} r10={r10:#x} delta={:#x} r14={r14:#x}",
                                r10.wrapping_sub(rsi)
                            );
                            for (name, base) in [("rsi", rsi), ("r14", r14)] {
                                for off in (0..0x80).step_by(8) {
                                    let at = base.wrapping_add(off);
                                    if readable_len(at, 8) != 8 {
                                        break;
                                    }
                                    // SAFETY: readable_len checked eight bytes.
                                    let value = *(at as *const u64);
                                    eprintln!(
                                        "HASH-DUMP {name}+{off:#x} {value:#x} owner={}",
                                        rsi_owner(value as usize)
                                    );
                                }
                            }
                            let rsp = (*context).Rsp as usize;
                            for off in (0x60..0xa0).step_by(8) {
                                let at = rsp.wrapping_add(off);
                                if readable_len(at, 8) != 8 {
                                    break;
                                }
                                // SAFETY: readable_len checked eight bytes.
                                let value = *(at as *const u64);
                                eprintln!(
                                    "HASH-STACK rsp+{off:#x} {value:#x} owner={}",
                                    rsi_owner(value as usize)
                                );
                            }
                        }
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
                let mut frames = [std::ptr::null_mut(); 64];
                // SAFETY: sixty-four frames into our own stack; the array has room.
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
        if let Some(base) = riptide_loader::boot::main_base()
            && rip == base + 0x1884a
            && !context.is_null()
        {
            let read = |address: usize| -> usize {
                if address >= 0x1000 && readable_len(address, 8) == 8 {
                    // SAFETY: checked readable.
                    unsafe { *(address as *const usize) }
                } else {
                    0
                }
            };
            let rax = unsafe { (*context).Rax as usize };
            let rbx = unsafe { (*context).Rbx as usize };
            let rdi = unsafe { (*context).Rdi as usize };
            let r14 = unsafe { (*context).R14 as usize };
            let rsi = unsafe { (*context).Rsi as usize };
            eprintln!(
                "ALLOC-ASSERT rax={rax:#x} expected={:#x} block0={:#x} rbx={rbx:#x} r14={r14:#x} block_m10={:#x} block_m8={:#x} block_m4={:#x} rdi={rdi:#x} c1238={:#x} c1240={:#x} rsi={rsi:#x} rsi0={:#x}",
                rax & 0xffff_ffff,
                read(rax),
                read(r14.wrapping_sub(0x10)),
                read(r14.wrapping_sub(8)),
                read(r14.wrapping_sub(4)),
                read(rdi.wrapping_add(0x1238)),
                read(rdi.wrapping_add(0x1240)),
                read(rsi),
            );
        }
        if let Some(base) = riptide_loader::boot::main_base()
            && rip == base + 0x2219650
            && !context.is_null()
            && std::env::var_os("RIPTIDE_BREAKPOINT_HEAP").is_some()
        {
            let object = unsafe { (*context).Rbx as usize };
            eprintln!("BREAKPOINT heap object={object:#x}");
            if readable_len(object, 0x1280) == 0x1280 {
                // SAFETY: readable_len checked the heap object's fields.
                unsafe {
                    for offset in [
                        0x0usize, 0x8, 0x10, 0x14, 0x18, 0x20, 0x28, 0x30, 0x38, 0x40, 0x44, 0x48,
                        0x4c, 0x50, 0x58, 0x60, 0x68, 0x70, 0x78, 0x80, 0x88, 0x1230, 0x1240,
                        0x1248, 0x1258,
                    ] {
                        let value = std::ptr::read_unaligned((object + offset) as *const u64);
                        eprintln!("BREAKPOINT heap +{offset:#x} {value:#x}");
                    }
                }
            }
            // The 0x24746d0 frame saved the resource context in its pushed rsi.
            // Dump the raw stack; the 0x193e248 return address locates the frame.
            unsafe {
                let rsp = (*context).Rsp as usize;
                for offset in (0..0x300).step_by(8) {
                    let at = rsp + offset;
                    if readable_len(at, 8) != 8 {
                        break;
                    }
                    let value = std::ptr::read_unaligned(at as *const u64);
                    eprintln!("BREAKPOINT stack +{offset:#x} {value:#x}");
                }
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
        // Fingerprint the environment block: its size and layout shift with any
        // added variable, and a latent title-side OOB write can depend on it
        // (RIPTIDE_D3D12_WARP=1 crashed 4/4 with no WARP code run).
        {
            let mut hash = 0xcbf2_9ce4_8422_2325u64;
            let mut count = 0u64;
            for (name, value) in std::env::vars_os() {
                for unit in name.to_string_lossy().bytes().chain([0u8]) {
                    hash ^= u64::from(unit);
                    hash = hash.wrapping_mul(0x1000_0000_01b3);
                }
                for unit in value.to_string_lossy().bytes().chain([0u8]) {
                    hash ^= u64::from(unit);
                    hash = hash.wrapping_mul(0x1000_0000_01b3);
                }
                count += 1;
            }
            eprintln!("ENV-FINGERPRINT vars={count} hash={hash:016x}");
        }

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
        // `warp.flag`: the WARP request travels as a file, not an environment
        // variable, so the title's environment block is byte-identical to a
        // default run (an extra variable alone shifts its boot).
        if cache.join("warp.flag").is_file() {
            eprintln!("WARP-FLAG path={}", cache.join("warp.flag").display());
            riptide_loader::hle::d3d12_xs::set_warp_forced(true);
        }
        run(&exe, &cache, no_entry, runner_hash)
    }

    /// `RIPTIDE_STACK_SAMPLE_MS=<ms>`: dump every thread's stack at that period
    /// (diagnostic; the `[BEAT]` thread is the frame loop). Used to find where
    /// a frame's CPU time goes when the GPU wait is small.
    fn spawn_stack_sampler() {
        let Some(period) = std::env::var("RIPTIDE_STACK_SAMPLE_MS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|ms| *ms != 0)
        else {
            return;
        };
        let _ = std::thread::Builder::new()
            .name("riptide-stack-sampler".into())
            .spawn(move || {
                // Let the boot reach the front end before sampling.
                std::thread::sleep(std::time::Duration::from_secs(100));
                loop {
                    eprintln!("STACK-SAMPLE begin");
                    log_thread_stacks();
                    std::thread::sleep(std::time::Duration::from_millis(period));
                }
            });
    }

    /// `RIPTIDE_WATCHDOG=<seconds>`: exit the process when the present count stops
    /// advancing for that long.
    ///
    /// A title that wedges the GPU leaves a black window that only a reboot clears
    /// (#1388: no bugcheck, no TDR event, the log just stops). A runner that is left
    /// unattended must not do that to the machine, so this thread takes the process
    /// down while the desktop is still usable.
    fn spawn_watchdog() {
        // Default on: a wedged title must not outlive the desktop. Boot reaches
        // its first present inside ~20 s, so 60 s leaves room for a slow start
        // while still catching a real wedge. `RIPTIDE_WATCHDOG=0` turns it off.
        let seconds = std::env::var("RIPTIDE_WATCHDOG")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(60);
        if seconds == 0 {
            return;
        }
        if std::thread::Builder::new()
            .name("riptide-watchdog".into())
            .spawn(move || {
                let limit = std::time::Duration::from_secs(seconds);
                let mut count = riptide_loader::hle::d3d12_xs::presents();
                let mut changed = std::time::Instant::now();
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    let now = riptide_loader::hle::d3d12_xs::presents();
                    if now != count {
                        count = now;
                        changed = std::time::Instant::now();
                        continue;
                    }
                    if changed.elapsed() >= limit {
                        eprintln!(
                            "WATCHDOG no present for {}s at presents={count}, exiting",
                            limit.as_secs()
                        );
                        std::process::exit(70);
                    }
                }
            })
            .is_err()
        {
            eprintln!("WATCHDOG thread refused");
        }
    }

    fn run(exe: &Path, cache: &Path, no_entry: bool, runner_hash: Option<String>) -> Result<()> {
        riptide_loader::boot::offload_stderr();
        spawn_watchdog();
        riptide_loader::boot::spawn_memory_guard();
        riptide_loader::boot::raise_timer_resolution();
        spawn_stack_sampler();
        spawn_thread_watch();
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
        install_title_hooks(main.base());
        install_watchdog_pass(main.base());
        install_fastfail_probe(main.base());
        install_resource_erase_trampoline(main.base());
        install_erase_metadata_guard(main.base());
        install_erase_delta_fix(main.base());
        install_arena_guard(main.base());
        install_ui_allow(main.base());
        install_ui_mask(main.base());
        install_erase_delta_signed(main.base());
        // SAFETY: the title image is mapped; each deviation checks its own
        // original bytes and is enabled only by its environment variable.
        let deviations = unsafe { riptide_loader::hle::image_patch::apply(main.base()) };
        if deviations > 0 {
            eprintln!("IMAGE-PATCH deviations applied={deviations}");
        }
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
        // Diagnostic: sample the title's per-thread stall table while it runs.
        // The watchdog at +0x2215b80 walks up to 64 records (RVA 0x6844a20,
        // stride 0x48: u32 id, u32 count, u64 timestamps[8]) and `__fastfail`s
        // when an active thread's timestamp is older than its threshold, or
        // when the global tick at RVA 0x71b6338 has not moved for 30 polls.
        // `RIPTIDE_STALL_PROBE` names the stale record/entry and whether the
        // scan (mode != 0) or the retry path (mode == 0) is the one firing.
        // Read-only; no title bytes change.
        if std::env::var_os("RIPTIDE_STALL_PROBE").is_some()
            || std::env::var_os("RIPTIDE_STALL_UNWIND").is_some()
        {
            let base = main.base();
            std::thread::spawn(move || {
                let mut frequency = 0i64;
                // SAFETY: plain QueryPerformanceFrequency query.
                unsafe {
                    windows_sys::Win32::System::Performance::QueryPerformanceFrequency(
                        &mut frequency,
                    )
                };
                let scale = if frequency > 0 {
                    1.0 / frequency as f64
                } else {
                    1.0
                };
                let table = base + 0x6844a20;
                let heartbeat = base + 0x71b6338;
                let mode_address = base + 0x71b6334;
                let clock_slot = base + 0x6793150;
                let tick_slot = base + 0x6793550;
                let read_u32 =
                    |address: usize| unsafe { std::ptr::read_volatile(address as *const u32) };
                let read_u64 =
                    |address: usize| unsafe { std::ptr::read_volatile(address as *const u64) };
                for (label, slot) in [("heartbeat", clock_slot), ("watchdog", tick_slot)] {
                    let target = read_u64(slot) as usize;
                    eprintln!(
                        "STALL-PROBE {label}-clock slot={slot:#x} target={target:#x} {}",
                        riptide_loader::boot::describe(target)
                    );
                }
                let mut last_oldest = u64::MAX;
                let mut samples = 0u64;
                loop {
                    samples = samples.wrapping_add(1);
                    let mut counter = 0i64;
                    // SAFETY: plain QueryPerformanceCounter query.
                    unsafe {
                        windows_sys::Win32::System::Performance::QueryPerformanceCounter(
                            &mut counter,
                        )
                    };
                    let now = counter as u64;
                    if WAIT_STUCK_ACTIVE.load(Ordering::Relaxed) != 0 {
                        let start = WAIT_STUCK_START.load(Ordering::Relaxed);
                        let age = now.saturating_sub(start);
                        if age > (frequency as u64).saturating_mul(2) {
                            let handle = WAIT_STUCK_HANDLE.load(Ordering::Relaxed);
                            let frames: Vec<usize> = WAIT_STUCK_FRAMES
                                .iter()
                                .map(|slot| slot.load(Ordering::Relaxed))
                                .filter(|frame| *frame != 0)
                                .collect();
                            eprintln!(
                                "WAIT-STUCK handle={handle:#x} age_s={:.1} frames=[{}]",
                                age as f64 * scale,
                                frames
                                    .iter()
                                    .map(|frame| riptide_loader::boot::describe(*frame))
                                    .collect::<Vec<_>>()
                                    .join(" <- ")
                            );
                            WAIT_STUCK_ACTIVE.store(0, Ordering::Relaxed);
                        }
                    }
                    let mode = read_u32(mode_address);
                    let tick = read_u64(heartbeat);
                    let mut oldest = (0u64, 0u32, 0usize, 0u32);
                    let mut active = 0usize;
                    for record in 0..64usize {
                        let rec = table + record * 0x48;
                        let id = read_u32(rec);
                        let count = read_u32(rec + 4).min(8);
                        if count == 0 {
                            continue;
                        }
                        active += 1;
                        for entry in 0..count as usize {
                            let stamp = read_u64(rec + 8 + entry * 8);
                            if stamp == 0 {
                                continue;
                            }
                            let age = now.saturating_sub(stamp);
                            if age > oldest.0 {
                                oldest = (age, id, entry, count);
                            }
                        }
                    }
                    let tick_age = if tick != 0 {
                        now.saturating_sub(tick)
                    } else {
                        0
                    };
                    if oldest.0.abs_diff(last_oldest) >= (frequency as u64 / 4).max(1)
                        || samples.is_multiple_of(4)
                    {
                        let (age, id, entry, count) = oldest;
                        eprintln!(
                            "STALL-PROBE mode={mode} tick_age_s={:.2} oldest_s={:.2} rec={id} entry={entry}/{count} active={active} tick={tick:#x} beats={} beat_caller={:#x} beat_tid={} exits={}",
                            tick_age as f64 * scale,
                            age as f64 * scale,
                            BEAT_TOTAL.load(Ordering::Relaxed),
                            LAST_BEAT_CALLER.load(Ordering::Relaxed),
                            LAST_BEAT_TID.load(Ordering::Relaxed),
                            MAIN_EXITS.load(Ordering::Relaxed),
                        );
                        last_oldest = age;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(250));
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
        // An absolute title heap VA (not an image RVA): the AV object at
        // `0xdfa139440` is private title memory, so the page is armed directly
        // and retried until the page is committed.
        if let Some(value) = std::env::var_os("RIPTIDE_WATCH_VA") {
            let text = value.to_string_lossy();
            match u64::from_str_radix(text.trim_start_matches("0x"), 16) {
                Ok(address) => {
                    let armed = riptide_loader::hle::resource_watch::watch_slot(address);
                    eprintln!("SLOT-WATCH-VA va={address:#x} armed={armed}");
                    if !armed {
                        std::thread::spawn(move || {
                            for _ in 0..1200 {
                                std::thread::sleep(std::time::Duration::from_millis(20));
                                if riptide_loader::hle::resource_watch::watch_slot(address) {
                                    eprintln!("SLOT-WATCH-VA va={address:#x} armed=late");
                                    return;
                                }
                            }
                            eprintln!("SLOT-WATCH-VA va={address:#x} never armed");
                        });
                    }
                }
                Err(_) => eprintln!("SLOT-WATCH-VA invalid RIPTIDE_WATCH_VA={text}"),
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

        // The IAT slots are bound now; the event trace must be installed after
        // `bind_imports` or the binding would overwrite it.
        install_event_hooks(main.base());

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
        // Persistent local storage (`RIPTIDE_STORAGE`): S:, outside the cache
        // the runner clears, so the title's settings survive between boots.
        let _storage = if std::env::var_os("RIPTIDE_STORAGE").is_some() {
            let local = std::env::var_os("LOCALAPPDATA")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(std::env::temp_dir);
            let root = riptide_loader::mounts::storage_root(
                std::env::var_os("RIPTIDE_STORAGE_DIR"),
                &local,
            );
            eprintln!("STORAGE mount S: -> {}", root.display());
            Some(
                riptide_loader::mounts::mount_storage(&root)
                    .context("mounting S: (persistent local storage)")?,
            )
        } else {
            None
        };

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
        #[test]
        fn the_hook_tables_agree() {
            use super::{HOOK_ADDRESS, HOOK_NAMES, HOOK_ORIGINAL, HOOK_RVAS, hook_at};
            assert_eq!(HOOK_RVAS.len(), HOOK_NAMES.len());
            assert_eq!(HOOK_RVAS.len(), HOOK_ADDRESS.len());
            assert_eq!(HOOK_RVAS.len(), HOOK_ORIGINAL.len());
            // An index beyond the tables must not resolve to a hook: an arm
            // that indexes a per-site array with it would panic inside the
            // handler, which cannot unwind.
            assert!(hook_at(0).is_none());
        }

        #[test]
        fn the_pending_hook_site_is_per_thread() {
            use super::{set_pending_hook, take_pending_hook};
            set_pending_hook(0x1234);
            let other = std::thread::Builder::new()
                .stack_size(4 << 20)
                .spawn(|| {
                    let initial = take_pending_hook();
                    set_pending_hook(0x5678);
                    (initial, take_pending_hook())
                })
                .expect("spawn")
                .join()
                .unwrap();
            assert_eq!(other.0, 0, "a new thread must not inherit the site");
            assert_eq!(other.1, 0x5678, "the other thread keeps its own site");
            assert_eq!(take_pending_hook(), 0x1234, "this thread keeps its site");
        }

        use super::readable_len;
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE,
            VirtualAlloc, VirtualFree,
        };
        use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};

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
