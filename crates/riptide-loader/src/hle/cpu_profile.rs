//! `RIPTIDE_CPU_PROFILE=1`: one CPU cost line per 60 presented frames.
//!
//! The menu frame cost (~190 ms with 2-8 ms of GPU wait) needs the CPU
//! attribution on the same run as the symptom. Every counter is a monotonic
//! total sampled at the report; every hook costs one relaxed load when the
//! switch is off.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::Instant;

use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};

const UNINITIALISED: u8 = 0;
const ENABLED: u8 = 1;
const DISABLED: u8 = 2;

static STATE: AtomicU8 = AtomicU8::new(UNINITIALISED);

/// True when `RIPTIDE_CPU_PROFILE=1`. Off costs one relaxed load per hook.
pub(crate) fn enabled() -> bool {
    match STATE.load(Ordering::Relaxed) {
        ENABLED => true,
        DISABLED => false,
        _ => {
            let on = std::env::var_os("RIPTIDE_CPU_PROFILE").is_some_and(|value| value == "1");
            STATE.store(if on { ENABLED } else { DISABLED }, Ordering::Relaxed);
            on
        }
    }
}

/// Monotonic totals sampled at the report.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) vq_calls: u64,
    pub(crate) vq_ns: u64,
    pub(crate) refresh_ns: u64,
    pub(crate) resolve_ns: u64,
    pub(crate) create_cbv_ns: u64,
    pub(crate) execute_ns: u64,
    pub(crate) stderr_bytes: u64,
    pub(crate) stderr_write_ns: u64,
    pub(crate) vq_refresh: u64,
    pub(crate) vq_resolve: u64,
    pub(crate) vq_cbv: u64,
    pub(crate) vq_exec: u64,
    pub(crate) vq_tables: u64,
    pub(crate) vq_other: u64,
    pub(crate) refresh_uploads: u64,
    pub(crate) refresh_regions: u64,
    pub(crate) live_uploads: u64,
    pub(crate) live_bytes: u64,
    pub(crate) live_resources: u64,
    pub(crate) zero_view_null: u64,
    pub(crate) vram_usage: u64,
    pub(crate) vram_budget: u64,
    /// Host resources placed on a custom L0 (system-memory) heap. A total:
    /// the window carries it unchanged, like `vram_usage`.
    pub(crate) l0_resources: u64,
    /// L0 creates attempted, and the ones that fell back to the local heap.
    pub(crate) l0_attempts: u64,
    pub(crate) l0_fallbacks: u64,
    /// Bytes of those placements, the same total.
    pub(crate) l0_bytes: u64,
    pub(crate) desc_translate_hit: u64,
    pub(crate) desc_translate_miss: u64,
    pub(crate) desc_srv_record_hit: u64,
    pub(crate) desc_decode_image: u64,
    pub(crate) desc_decode_buffer: u64,
    pub(crate) desc_decode_no_resource: u64,
    pub(crate) desc_decode_reject: u64,
    pub(crate) desc_cell_refresh: u64,
    pub(crate) retire_cells_nulled: u64,
    /// The highest descriptor-heap cell a bound root table named (a gauge).
    pub(crate) heap_index_max: u64,
    pub(crate) tail_sync_us: u64,
    pub(crate) tail_sync_cells: u64,
    pub(crate) tail_dirty_pages: u64,
    pub(crate) tail_cbv: u64,
    pub(crate) tail_cbv_direct: u64,
    pub(crate) tail_cbv_copied: u64,
    pub(crate) tail_srv: u64,
    pub(crate) tail_null: u64,
    pub(crate) tail_unaligned: u64,
    pub(crate) tail_copy_us: u64,
    pub(crate) tail_cmp_us: u64,
    pub(crate) tail_lock_wait_us: u64,
    pub(crate) tail_create_us: u64,
    pub(crate) tail_decode_us: u64,
    pub(crate) tail_mirror_us: u64,
    pub(crate) tail_probe_us: u64,
    pub(crate) tail_pages_seen: u64,
    pub(crate) tail_pages_skipped: u64,
    pub(crate) tail_cells_changed: u64,
    pub(crate) tail_null_skipped: u64,
    pub(crate) tail_skip_unchanged: u64,
    pub(crate) tail_skip_cell_unchanged: u64,
    pub(crate) tail_skip_cache: u64,
    pub(crate) tail_skip_known: u64,
    pub(crate) tail_skip_unreadable: u64,
    pub(crate) tail_skip_not_in_table: u64,
    pub(crate) tail_skip_no_device: u64,
    pub(crate) tail_plan_copy: u64,
    pub(crate) tail_plan_srv_record: u64,
    pub(crate) tail_plan_image: u64,
    pub(crate) tail_plan_xbox: u64,
    pub(crate) tail_plan_buffer: u64,
    pub(crate) tail_plan_null: u64,
    pub(crate) tail_apply_ok: u64,
    pub(crate) tail_apply_fail: u64,
    pub(crate) desc_gpu_resolved: u64,
    pub(crate) desc_gpu_unresolved: u64,
    pub(crate) tail_plan_host: u64,
    pub(crate) tail_host_copy: u64,
    pub(crate) tail_host_copy_dead: u64,
    pub(crate) tail_fail_null: u64,
    pub(crate) tail_fail_copy: u64,
    pub(crate) tail_fail_host: u64,
    pub(crate) tail_fail_srv_record: u64,
    pub(crate) tail_fail_image: u64,
    pub(crate) tail_fail_buffer: u64,
    pub(crate) tail_fail_no_resource: u64,
    pub(crate) tail_fail_validator: u64,
    pub(crate) tail_fail_desc: u64,
    pub(crate) tail_sync_calls: u64,
    pub(crate) submits: u64,
    pub(crate) shadow_bytes: u64,
    pub(crate) shadow_count: u64,
    pub(crate) parked_uploads: u64,
    pub(crate) parked_bytes: u64,
    pub(crate) xmem_bytes: u64,
    /// The committed and mapped shares of `xmem_bytes`.
    pub(crate) xmem_committed: u64,
    pub(crate) xmem_mapped: u64,
    pub(crate) private_bytes: u64,
    pub(crate) working_set: u64,
}

impl Counts {
    pub(crate) const ZERO: Self = Self {
        vq_calls: 0,
        vq_ns: 0,
        refresh_ns: 0,
        resolve_ns: 0,
        create_cbv_ns: 0,
        execute_ns: 0,
        stderr_bytes: 0,
        stderr_write_ns: 0,
        vq_refresh: 0,
        vq_resolve: 0,
        vq_cbv: 0,
        vq_exec: 0,
        vq_tables: 0,
        vq_other: 0,
        refresh_uploads: 0,
        refresh_regions: 0,
        live_uploads: 0,
        live_bytes: 0,
        live_resources: 0,
        zero_view_null: 0,
        vram_usage: 0,
        vram_budget: 0,
        l0_resources: 0,
        l0_attempts: 0,
        l0_fallbacks: 0,
        l0_bytes: 0,
        desc_translate_hit: 0,
        desc_translate_miss: 0,
        desc_srv_record_hit: 0,
        desc_decode_image: 0,
        desc_decode_buffer: 0,
        desc_decode_no_resource: 0,
        desc_decode_reject: 0,
        desc_cell_refresh: 0,
        retire_cells_nulled: 0,
        heap_index_max: 0,
        tail_sync_us: 0,
        tail_sync_cells: 0,
        tail_dirty_pages: 0,
        tail_cbv: 0,
        tail_cbv_direct: 0,
        tail_cbv_copied: 0,
        tail_srv: 0,
        tail_null: 0,
        tail_unaligned: 0,
        tail_copy_us: 0,
        tail_cmp_us: 0,
        tail_lock_wait_us: 0,
        tail_create_us: 0,
        tail_decode_us: 0,
        tail_mirror_us: 0,
        tail_probe_us: 0,
        tail_pages_seen: 0,
        tail_pages_skipped: 0,
        tail_cells_changed: 0,
        tail_null_skipped: 0,
        tail_skip_unchanged: 0,
        tail_skip_cell_unchanged: 0,
        tail_skip_cache: 0,
        tail_skip_known: 0,
        tail_skip_unreadable: 0,
        tail_skip_not_in_table: 0,
        tail_skip_no_device: 0,
        tail_plan_copy: 0,
        tail_plan_srv_record: 0,
        tail_plan_image: 0,
        tail_plan_xbox: 0,
        tail_plan_buffer: 0,
        tail_plan_null: 0,
        tail_apply_ok: 0,
        tail_apply_fail: 0,
        desc_gpu_resolved: 0,
        desc_gpu_unresolved: 0,
        tail_plan_host: 0,
        tail_host_copy: 0,
        tail_host_copy_dead: 0,
        tail_fail_null: 0,
        tail_fail_copy: 0,
        tail_fail_host: 0,
        tail_fail_srv_record: 0,
        tail_fail_image: 0,
        tail_fail_buffer: 0,
        tail_fail_no_resource: 0,
        tail_fail_validator: 0,
        tail_fail_desc: 0,
        tail_sync_calls: 0,
        submits: 0,
        shadow_bytes: 0,
        shadow_count: 0,
        parked_uploads: 0,
        parked_bytes: 0,
        xmem_bytes: 0,
        xmem_committed: 0,
        xmem_mapped: 0,
        private_bytes: 0,
        working_set: 0,
    };

    /// The difference from an earlier sample: the window between two reports.
    pub(crate) fn window(self, earlier: Self) -> Self {
        Self {
            vq_calls: self.vq_calls.saturating_sub(earlier.vq_calls),
            vq_ns: self.vq_ns.saturating_sub(earlier.vq_ns),
            refresh_ns: self.refresh_ns.saturating_sub(earlier.refresh_ns),
            resolve_ns: self.resolve_ns.saturating_sub(earlier.resolve_ns),
            create_cbv_ns: self.create_cbv_ns.saturating_sub(earlier.create_cbv_ns),
            execute_ns: self.execute_ns.saturating_sub(earlier.execute_ns),
            stderr_bytes: self.stderr_bytes.saturating_sub(earlier.stderr_bytes),
            stderr_write_ns: self.stderr_write_ns.saturating_sub(earlier.stderr_write_ns),
            vq_refresh: self.vq_refresh.saturating_sub(earlier.vq_refresh),
            vq_resolve: self.vq_resolve.saturating_sub(earlier.vq_resolve),
            vq_cbv: self.vq_cbv.saturating_sub(earlier.vq_cbv),
            vq_exec: self.vq_exec.saturating_sub(earlier.vq_exec),
            vq_tables: self.vq_tables.saturating_sub(earlier.vq_tables),
            vq_other: self.vq_other.saturating_sub(earlier.vq_other),
            refresh_uploads: self.refresh_uploads.saturating_sub(earlier.refresh_uploads),
            refresh_regions: self.refresh_regions.saturating_sub(earlier.refresh_regions),
            // A gauge, not a total: the window carries the latest value.
            live_uploads: self.live_uploads,
            live_bytes: self.live_bytes,
            live_resources: self.live_resources,
            zero_view_null: self.zero_view_null.saturating_sub(earlier.zero_view_null),
            vram_usage: self.vram_usage,
            vram_budget: self.vram_budget,
            l0_resources: self.l0_resources,
            l0_attempts: self.l0_attempts,
            l0_fallbacks: self.l0_fallbacks,
            l0_bytes: self.l0_bytes,
            desc_translate_hit: self
                .desc_translate_hit
                .saturating_sub(earlier.desc_translate_hit),
            desc_translate_miss: self
                .desc_translate_miss
                .saturating_sub(earlier.desc_translate_miss),
            desc_srv_record_hit: self
                .desc_srv_record_hit
                .saturating_sub(earlier.desc_srv_record_hit),
            desc_decode_image: self
                .desc_decode_image
                .saturating_sub(earlier.desc_decode_image),
            desc_decode_buffer: self
                .desc_decode_buffer
                .saturating_sub(earlier.desc_decode_buffer),
            desc_decode_no_resource: self
                .desc_decode_no_resource
                .saturating_sub(earlier.desc_decode_no_resource),
            desc_decode_reject: self
                .desc_decode_reject
                .saturating_sub(earlier.desc_decode_reject),
            desc_cell_refresh: self
                .desc_cell_refresh
                .saturating_sub(earlier.desc_cell_refresh),
            retire_cells_nulled: self
                .retire_cells_nulled
                .saturating_sub(earlier.retire_cells_nulled),
            // A gauge, not a total.
            heap_index_max: self.heap_index_max,
            tail_sync_us: self.tail_sync_us.saturating_sub(earlier.tail_sync_us),
            tail_sync_cells: self.tail_sync_cells.saturating_sub(earlier.tail_sync_cells),
            tail_dirty_pages: self
                .tail_dirty_pages
                .saturating_sub(earlier.tail_dirty_pages),
            tail_cbv: self.tail_cbv.saturating_sub(earlier.tail_cbv),
            tail_cbv_direct: self.tail_cbv_direct.saturating_sub(earlier.tail_cbv_direct),
            tail_cbv_copied: self.tail_cbv_copied.saturating_sub(earlier.tail_cbv_copied),
            tail_srv: self.tail_srv.saturating_sub(earlier.tail_srv),
            tail_null: self.tail_null.saturating_sub(earlier.tail_null),
            tail_unaligned: self.tail_unaligned.saturating_sub(earlier.tail_unaligned),
            tail_copy_us: self.tail_copy_us.saturating_sub(earlier.tail_copy_us),
            tail_cmp_us: self.tail_cmp_us.saturating_sub(earlier.tail_cmp_us),
            tail_lock_wait_us: self
                .tail_lock_wait_us
                .saturating_sub(earlier.tail_lock_wait_us),
            tail_create_us: self.tail_create_us.saturating_sub(earlier.tail_create_us),
            tail_decode_us: self.tail_decode_us.saturating_sub(earlier.tail_decode_us),
            tail_mirror_us: self.tail_mirror_us.saturating_sub(earlier.tail_mirror_us),
            tail_probe_us: self.tail_probe_us.saturating_sub(earlier.tail_probe_us),
            tail_pages_seen: self.tail_pages_seen.saturating_sub(earlier.tail_pages_seen),
            tail_pages_skipped: self
                .tail_pages_skipped
                .saturating_sub(earlier.tail_pages_skipped),
            tail_cells_changed: self
                .tail_cells_changed
                .saturating_sub(earlier.tail_cells_changed),
            tail_null_skipped: self
                .tail_null_skipped
                .saturating_sub(earlier.tail_null_skipped),
            tail_skip_unchanged: self
                .tail_skip_unchanged
                .saturating_sub(earlier.tail_skip_unchanged),
            tail_skip_cell_unchanged: self
                .tail_skip_cell_unchanged
                .saturating_sub(earlier.tail_skip_cell_unchanged),
            tail_skip_cache: self.tail_skip_cache.saturating_sub(earlier.tail_skip_cache),
            tail_skip_known: self.tail_skip_known.saturating_sub(earlier.tail_skip_known),
            tail_skip_unreadable: self
                .tail_skip_unreadable
                .saturating_sub(earlier.tail_skip_unreadable),
            tail_skip_not_in_table: self
                .tail_skip_not_in_table
                .saturating_sub(earlier.tail_skip_not_in_table),
            tail_skip_no_device: self
                .tail_skip_no_device
                .saturating_sub(earlier.tail_skip_no_device),
            tail_plan_copy: self.tail_plan_copy.saturating_sub(earlier.tail_plan_copy),
            tail_plan_srv_record: self
                .tail_plan_srv_record
                .saturating_sub(earlier.tail_plan_srv_record),
            tail_plan_image: self.tail_plan_image.saturating_sub(earlier.tail_plan_image),
            tail_plan_xbox: self.tail_plan_xbox.saturating_sub(earlier.tail_plan_xbox),
            tail_plan_buffer: self
                .tail_plan_buffer
                .saturating_sub(earlier.tail_plan_buffer),
            tail_plan_null: self.tail_plan_null.saturating_sub(earlier.tail_plan_null),
            tail_apply_ok: self.tail_apply_ok.saturating_sub(earlier.tail_apply_ok),
            tail_apply_fail: self.tail_apply_fail.saturating_sub(earlier.tail_apply_fail),
            desc_gpu_resolved: self
                .desc_gpu_resolved
                .saturating_sub(earlier.desc_gpu_resolved),
            desc_gpu_unresolved: self
                .desc_gpu_unresolved
                .saturating_sub(earlier.desc_gpu_unresolved),
            tail_plan_host: self.tail_plan_host.saturating_sub(earlier.tail_plan_host),
            tail_host_copy: self.tail_host_copy.saturating_sub(earlier.tail_host_copy),
            tail_host_copy_dead: self
                .tail_host_copy_dead
                .saturating_sub(earlier.tail_host_copy_dead),
            tail_fail_null: self.tail_fail_null.saturating_sub(earlier.tail_fail_null),
            tail_fail_copy: self.tail_fail_copy.saturating_sub(earlier.tail_fail_copy),
            tail_fail_host: self.tail_fail_host.saturating_sub(earlier.tail_fail_host),
            tail_fail_srv_record: self
                .tail_fail_srv_record
                .saturating_sub(earlier.tail_fail_srv_record),
            tail_fail_image: self.tail_fail_image.saturating_sub(earlier.tail_fail_image),
            tail_fail_buffer: self
                .tail_fail_buffer
                .saturating_sub(earlier.tail_fail_buffer),
            tail_fail_no_resource: self
                .tail_fail_no_resource
                .saturating_sub(earlier.tail_fail_no_resource),
            tail_fail_validator: self
                .tail_fail_validator
                .saturating_sub(earlier.tail_fail_validator),
            tail_fail_desc: self.tail_fail_desc.saturating_sub(earlier.tail_fail_desc),
            tail_sync_calls: self.tail_sync_calls.saturating_sub(earlier.tail_sync_calls),
            submits: self.submits.saturating_sub(earlier.submits),
            shadow_bytes: self.shadow_bytes,
            shadow_count: self.shadow_count,
            parked_uploads: self.parked_uploads,
            parked_bytes: self.parked_bytes,
            xmem_bytes: self.xmem_bytes,
            xmem_committed: self.xmem_committed,
            xmem_mapped: self.xmem_mapped,
            private_bytes: self.private_bytes,
            working_set: self.working_set,
        }
    }
}

macro_rules! counter {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        pub(crate) static $name: AtomicU64 = AtomicU64::new(0);
    };
}

counter!(VQ_CALLS, "VirtualQuery calls made from the D3D12 layer.");
counter!(VQ_NS, "Nanoseconds inside those VirtualQuery calls.");
counter!(REFRESH_NS, "Nanoseconds in refresh_constant_uploads.");
counter!(RESOLVE_NS, "Nanoseconds in resolve_ia_buffer_address.");
counter!(CREATE_CBV_NS, "Nanoseconds in create_constant_buffer_view.");
counter!(EXECUTE_NS, "Nanoseconds in execute_lists.");
counter!(
    STDERR_BYTES,
    "Bytes the stderr pump copied to the real stderr."
);
counter!(
    STDERR_WRITE_NS,
    "Nanoseconds the stderr pump spent writing."
);
counter!(REFRESH_UPLOADS, "Constant uploads refreshed.");
counter!(
    REFRESH_REGIONS,
    "VirtualQuery answers taken during constant refreshes."
);
counter!(
    LIVE_UPLOADS,
    "Constant upload buffers named by a descriptor cell."
);
counter!(
    LIVE_HOST_BYTES,
    "Bytes of host resources our resource wrappers still hold."
);
counter!(
    LIVE_HOST_RESOURCES,
    "Host resources our resource wrappers still hold."
);
counter!(
    ZERO_VIEW_NULL,
    "Placed views whose record named no memory and took the null path."
);
counter!(
    VRAM_USAGE,
    "Local video-memory usage reported by IDXGIAdapter3."
);
counter!(
    VRAM_BUDGET,
    "Local video-memory budget reported by IDXGIAdapter3."
);
counter!(
    L0_RESOURCES,
    "Host resources placed on a custom L0 (system-memory) heap."
);
counter!(
    L0_ATTEMPTS,
    "Creates attempted on the custom L0 heap, successful or not."
);
counter!(
    L0_FALLBACKS,
    "L0 creates that failed and were retried on the local heap."
);
counter!(
    L0_BYTES,
    "Bytes of the custom L0 placements that succeeded."
);
counter!(
    DESC_TRANSLATE_HIT,
    "Mirrored table cells replaced by a creation-time host descriptor."
);
counter!(
    DESC_TRANSLATE_MISS,
    "Mirrored table cells kept verbatim because no host descriptor matched."
);
counter!(
    DESC_SRV_RECORD_HIT,
    "Mirrored cells translated from the title's own SRV record after a content-map miss."
);
counter!(
    DESC_DECODE_IMAGE,
    "Title-written table cells decoded as an RDNA2 image descriptor."
);
counter!(
    DESC_DECODE_BUFFER,
    "Title-written table cells decoded as an RDNA2 buffer descriptor."
);
counter!(
    DESC_DECODE_NO_RESOURCE,
    "Decoded descriptors whose base address is not one of our resources."
);
counter!(
    DESC_DECODE_REJECT,
    "Title-written cells that are neither a valid image nor a valid buffer."
);
counter!(
    DESC_CELL_REFRESH,
    "Bound table cells whose title bytes changed since the last bind."
);
counter!(
    RETIRE_CELLS_NULLED,
    "Host descriptor cells nulled before their resource was released."
);
counter!(
    HEAP_INDEX_MAX,
    "Highest descriptor-heap cell a bound root table named."
);
counter!(
    TAIL_SYNC_US,
    "Microseconds spent re-syncing tail table cells before a submit."
);
counter!(
    TAIL_SYNC_CELLS,
    "Tail table cells re-checked before a submit."
);
counter!(
    TAIL_DIRTY_PAGES,
    "Tail pages whose title bytes changed before a submit."
);
counter!(TAIL_CBV, "Tail cells translated to a host CBV.");
counter!(
    TAIL_CBV_DIRECT,
    "CBVs built directly on a mapped-shadow host resource."
);
counter!(
    TAIL_CBV_COPIED,
    "CBVs built through the constant-upload copy."
);
counter!(TAIL_SRV, "Tail cells translated to a host SRV.");
counter!(
    TAIL_NULL,
    "Tail cells that decoded to neither and got a null."
);
counter!(
    TAIL_UNALIGNED,
    "Tail CBVs whose base was not 256-byte aligned (uploaded)."
);
counter!(TAIL_COPY_US, "Microseconds reading tail title pages.");
counter!(
    TAIL_CMP_US,
    "Microseconds comparing a tail page to the shadow."
);
counter!(
    TAIL_LOCK_WAIT_US,
    "Microseconds waiting for the descriptor/tail locks."
);
counter!(
    TAIL_CREATE_US,
    "Microseconds in tail host view creates and descriptor copies."
);
counter!(TAIL_DECODE_US, "Microseconds decoding tail table cells.");
counter!(
    TAIL_MIRROR_US,
    "Microseconds in the bind-time table mirror."
);
counter!(
    TAIL_PROBE_US,
    "Microseconds probing title/host cells in the mirror."
);
counter!(TAIL_PAGES_SEEN, "Tail pages considered before a submit.");
counter!(TAIL_PAGES_SKIPPED, "Tail pages skipped as unchanged.");
counter!(TAIL_CELLS_CHANGED, "Tail cells whose title bytes changed.");
counter!(
    TAIL_NULL_SKIPPED,
    "Tail null writes skipped because the mirror already held null."
);
counter!(TAIL_SYNC_CALLS, "Pre-submit tail re-sync calls.");
counter!(
    TAIL_SKIP_UNCHANGED,
    "Tail pages skipped because the bytes were unchanged."
);
counter!(
    TAIL_SKIP_CELL_UNCHANGED,
    "Tail cells skipped because their 32 bytes were unchanged."
);
counter!(
    TAIL_SKIP_CACHE,
    "Mirror ranges skipped by the title-hash/generation cache."
);
counter!(
    TAIL_SKIP_KNOWN,
    "Mirror cells skipped because the host cell was already a host descriptor."
);
counter!(
    TAIL_SKIP_UNREADABLE,
    "Tail pages skipped because the title page was not readable."
);
counter!(
    TAIL_SKIP_NOT_IN_TABLE,
    "Tail cells with no descriptor outside a recorded table."
);
counter!(
    TAIL_SKIP_NO_DEVICE,
    "Tail writes skipped because no host device was recorded."
);
counter!(
    TAIL_PLAN_COPY,
    "Tail cells whose plan copied the recorded host descriptor."
);
counter!(
    TAIL_PLAN_SRV_RECORD,
    "Tail cells whose plan used the title SRV record."
);
counter!(
    TAIL_PLAN_IMAGE,
    "Tail cells whose plan decoded a GFX10 image."
);
counter!(
    TAIL_PLAN_XBOX,
    "Tail cells whose plan decoded an Xbox image."
);
counter!(
    TAIL_PLAN_BUFFER,
    "Tail cells whose plan decoded a buffer descriptor."
);
counter!(TAIL_PLAN_NULL, "Tail cells whose plan was null.");
counter!(TAIL_APPLY_OK, "Tail plans that wrote a non-null host view.");
counter!(
    TAIL_APPLY_FAIL,
    "Tail plans whose create failed or were null."
);
counter!(
    DESC_GPU_RESOLVED,
    "Decoded descriptor bases that resolved to a current resource."
);
counter!(
    DESC_GPU_UNRESOLVED,
    "Decoded descriptor bases that resolved to no current resource."
);
counter!(
    TAIL_PLAN_HOST,
    "Tail cells whose plan copied recorded host descriptor bytes."
);
counter!(
    TAIL_HOST_COPY,
    "Host descriptor cells copied verbatim into the shader-visible heap."
);
counter!(
    TAIL_HOST_COPY_DEAD,
    "Host descriptor cells refused because their resource was retired."
);
counter!(TAIL_FAIL_NULL, "Tail plans that were null.");
counter!(TAIL_FAIL_COPY, "Tail content-map copies that failed.");
counter!(TAIL_FAIL_HOST, "Tail host-descriptor copies that failed.");
counter!(
    TAIL_FAIL_SRV_RECORD,
    "Tail SRV-record plans whose create failed."
);
counter!(TAIL_FAIL_IMAGE, "Tail image plans whose create failed.");
counter!(TAIL_FAIL_BUFFER, "Tail buffer plans whose create failed.");
counter!(
    TAIL_FAIL_NO_RESOURCE,
    "Failed plans whose GPU base named no live resource."
);
counter!(
    TAIL_FAIL_VALIDATOR,
    "Failed plans the host view validator refused."
);
counter!(
    TAIL_FAIL_DESC,
    "Failed plans with no usable view description."
);
counter!(SHADOW_BYTES, "Bytes of mapped-shadow host buffers alive.");
counter!(SHADOW_COUNT, "Mapped-shadow host buffers alive.");
counter!(
    PARKED_UPLOADS,
    "Constant uploads parked after every descriptor cell stopped naming them."
);
counter!(PARKED_BYTES, "Bytes of those parked constant uploads.");
counter!(
    XMEM_BYTES,
    "Title pages with a backing in the xmem page table."
);
counter!(
    XMEM_COMMITTED,
    "Title pages committed with a backing of their own."
);
counter!(XMEM_MAPPED, "Title pages mapped to physical pages.");
counter!(
    PRIVATE_BYTES,
    "Process private bytes (K32GetProcessMemoryInfo pagefile usage)."
);
counter!(
    WORKING_SET,
    "Process working set (K32GetProcessMemoryInfo)."
);

/// The instrumented entry point a `VirtualQuery` was made under. The profile
/// line reports one count per site so the redundant caller is visible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Site {
    Other,
    Refresh,
    Resolve,
    CreateCbv,
    Execute,
    Tables,
}

impl Site {
    fn index(self) -> usize {
        match self {
            Site::Other => 0,
            Site::Refresh => 1,
            Site::Resolve => 2,
            Site::CreateCbv => 3,
            Site::Execute => 4,
            Site::Tables => 5,
        }
    }
}

static VQ_BY_SITE: [AtomicU64; 6] = [
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
];

thread_local! {
    static CURRENT_SITE: std::cell::Cell<Site> = const { std::cell::Cell::new(Site::Other) };
}

/// Marks the current thread as running inside one instrumented entry point.
/// Off is a no-op guard with no thread-local write.
pub(crate) struct SiteGuard {
    previous: Option<Site>,
}

impl SiteGuard {
    pub(crate) fn enter(site: Site) -> Self {
        if !enabled() {
            return Self { previous: None };
        }
        let previous = CURRENT_SITE.with(|current| current.replace(site));
        Self {
            previous: Some(previous),
        }
    }
}

impl Drop for SiteGuard {
    fn drop(&mut self) {
        if let Some(previous) = self.previous {
            CURRENT_SITE.with(|current| current.set(previous));
        }
    }
}

fn current_site() -> Site {
    CURRENT_SITE.with(std::cell::Cell::get)
}

/// Times one call inside a named counter; nothing is created when off.
pub(crate) struct Timer {
    counter: &'static AtomicU64,
    start: Option<Instant>,
}

impl Timer {
    pub(crate) fn new(counter: &'static AtomicU64) -> Self {
        Self {
            counter,
            start: enabled().then(Instant::now),
        }
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        if let Some(start) = self.start {
            self.counter
                .fetch_add(nanos(start.elapsed()), Ordering::Relaxed);
        }
    }
}

/// `VirtualQuery` with the D3D12 layer's call count and time. Off is a direct
/// call with one relaxed load; on adds two atomics.
///
/// # Safety
/// `address`, `info` and `length` follow `VirtualQuery`'s contract.
pub(crate) unsafe fn timed_virtual_query(
    address: *const c_void,
    info: *mut MEMORY_BASIC_INFORMATION,
    length: usize,
) -> usize {
    if !enabled() {
        // SAFETY: the caller upholds VirtualQuery's contract.
        return unsafe { VirtualQuery(address, info, length) };
    }
    let start = Instant::now();
    // SAFETY: the caller upholds VirtualQuery's contract.
    let read = unsafe { VirtualQuery(address, info, length) };
    VQ_CALLS.fetch_add(1, Ordering::Relaxed);
    VQ_NS.fetch_add(nanos(start.elapsed()), Ordering::Relaxed);
    VQ_BY_SITE[current_site().index()].fetch_add(1, Ordering::Relaxed);
    read
}

/// One upload visited by a constant refresh pass.
pub(crate) fn note_refresh_upload() {
    REFRESH_UPLOADS.fetch_add(1, Ordering::Relaxed);
}

/// One `VirtualQuery` answer taken during a constant refresh pass.
pub(crate) fn note_refresh_region() {
    REFRESH_REGIONS.fetch_add(1, Ordering::Relaxed);
}

/// The gauge: how many upload buffers the descriptor cells name right now.
pub(crate) fn note_live_uploads(live: u64) {
    LIVE_UPLOADS.store(live, Ordering::Relaxed);
}

/// A resource wrapper now holds `bytes` of host resource.
pub(crate) fn note_host_resource_created(bytes: u64) {
    LIVE_HOST_BYTES.fetch_add(bytes, Ordering::Relaxed);
    LIVE_HOST_RESOURCES.fetch_add(1, Ordering::Relaxed);
}

/// The host resource behind a wrapper was released.
pub(crate) fn note_host_resource_released(bytes: u64) {
    LIVE_HOST_BYTES.fetch_sub(bytes, Ordering::Relaxed);
    LIVE_HOST_RESOURCES.fetch_sub(1, Ordering::Relaxed);
}

/// A placed view whose record named no memory took the null descriptor path.
pub(crate) fn note_zero_view_null() {
    ZERO_VIEW_NULL.fetch_add(1, Ordering::Relaxed);
}

/// Local video-memory usage and budget from `IDXGIAdapter3`.
pub(crate) fn note_vram(usage: u64, budget: u64) {
    VRAM_USAGE.store(usage, Ordering::Relaxed);
    VRAM_BUDGET.store(budget, Ordering::Relaxed);
}

/// A host resource went to a custom L0 (system-memory) heap instead of local
/// video memory. Cumulative, like `RESOURCE_BYTES`.
pub(crate) fn note_l0_alloc(bytes: u64) {
    L0_RESOURCES.fetch_add(1, Ordering::Relaxed);
    L0_BYTES.fetch_add(bytes, Ordering::Relaxed);
}

/// A create was attempted on the custom L0 heap (it may still have failed).
pub(crate) fn note_l0_attempt() {
    L0_ATTEMPTS.fetch_add(1, Ordering::Relaxed);
}

/// An L0 create failed and was retried on the guarded local heap.
pub(crate) fn note_l0_fallback() {
    L0_FALLBACKS.fetch_add(1, Ordering::Relaxed);
}

/// One mirrored table cell replaced by the host descriptor that its console
/// bytes produced at view creation.
pub(crate) fn note_desc_translate_hit() {
    DESC_TRANSLATE_HIT.fetch_add(1, Ordering::Relaxed);
}

/// One mirrored table cell kept verbatim because nothing matched its console
/// bytes.
pub(crate) fn note_desc_translate_miss() {
    DESC_TRANSLATE_MISS.fetch_add(1, Ordering::Relaxed);
}

/// A mirrored cell translated from the title's own SRV record after the
/// content map missed it.
pub(crate) fn note_desc_srv_record_hit() {
    DESC_SRV_RECORD_HIT.fetch_add(1, Ordering::Relaxed);
}

/// A title-written table cell decoded as an RDNA2 image descriptor.
pub(crate) fn note_desc_decode_image() {
    DESC_DECODE_IMAGE.fetch_add(1, Ordering::Relaxed);
}

/// A title-written table cell decoded as an RDNA2 buffer descriptor.
pub(crate) fn note_desc_decode_buffer() {
    DESC_DECODE_BUFFER.fetch_add(1, Ordering::Relaxed);
}

/// A decoded descriptor whose base address names no resource of ours.
pub(crate) fn note_desc_decode_no_resource() {
    DESC_DECODE_NO_RESOURCE.fetch_add(1, Ordering::Relaxed);
}

/// A title-written cell that is neither a valid image nor a valid buffer.
pub(crate) fn note_desc_decode_reject() {
    DESC_DECODE_REJECT.fetch_add(1, Ordering::Relaxed);
}

/// A bound table cell whose title bytes changed since the previous bind.
pub(crate) fn note_desc_cell_refresh() {
    DESC_CELL_REFRESH.fetch_add(1, Ordering::Relaxed);
}

/// Host descriptor cells nulled before the resource they named was released.
pub(crate) fn note_retire_cells_nulled(cells: u64) {
    RETIRE_CELLS_NULLED.fetch_add(cells, Ordering::Relaxed);
}

/// The highest descriptor-heap cell a bound root table named (a gauge).
pub(crate) fn note_heap_index_max(index: u64) {
    HEAP_INDEX_MAX.fetch_max(index, Ordering::Relaxed);
}

/// One pre-submit re-sync of the tail table cells: its time and cell count.
pub(crate) fn note_tail_sync(us: u64, cells: u64) {
    TAIL_SYNC_US.fetch_add(us, Ordering::Relaxed);
    TAIL_SYNC_CELLS.fetch_add(cells, Ordering::Relaxed);
}

pub(crate) fn note_tail_dirty_page() {
    TAIL_DIRTY_PAGES.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_cbv() {
    TAIL_CBV.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_cbv_direct() {
    TAIL_CBV_DIRECT.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_cbv_copied() {
    TAIL_CBV_COPIED.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_srv() {
    TAIL_SRV.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_null() {
    TAIL_NULL.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_unaligned() {
    TAIL_UNALIGNED.fetch_add(1, Ordering::Relaxed);
}

/// One tail-page read/compare phase, in microseconds.
pub(crate) fn note_tail_copy(us: u64) {
    TAIL_COPY_US.fetch_add(us, Ordering::Relaxed);
}

pub(crate) fn note_tail_cmp(us: u64) {
    TAIL_CMP_US.fetch_add(us, Ordering::Relaxed);
}

pub(crate) fn note_tail_lock_wait(us: u64) {
    TAIL_LOCK_WAIT_US.fetch_add(us, Ordering::Relaxed);
}

pub(crate) fn note_tail_create(us: u64) {
    TAIL_CREATE_US.fetch_add(us, Ordering::Relaxed);
}

pub(crate) fn note_tail_decode(us: u64) {
    TAIL_DECODE_US.fetch_add(us, Ordering::Relaxed);
}

pub(crate) fn note_tail_mirror(us: u64) {
    TAIL_MIRROR_US.fetch_add(us, Ordering::Relaxed);
}

pub(crate) fn note_tail_probe(us: u64) {
    TAIL_PROBE_US.fetch_add(us, Ordering::Relaxed);
}

pub(crate) fn note_tail_page_seen() {
    TAIL_PAGES_SEEN.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_page_skipped() {
    TAIL_PAGES_SKIPPED.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_cell_changed() {
    TAIL_CELLS_CHANGED.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_null_skipped() {
    TAIL_NULL_SKIPPED.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_skip_unchanged() {
    TAIL_SKIP_UNCHANGED.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_skip_cell_unchanged() {
    TAIL_SKIP_CELL_UNCHANGED.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_skip_cache() {
    TAIL_SKIP_CACHE.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_skip_known() {
    TAIL_SKIP_KNOWN.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_skip_unreadable() {
    TAIL_SKIP_UNREADABLE.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_skip_not_in_table() {
    TAIL_SKIP_NOT_IN_TABLE.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_skip_no_device() {
    TAIL_SKIP_NO_DEVICE.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_plan_copy() {
    TAIL_PLAN_COPY.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_plan_srv_record() {
    TAIL_PLAN_SRV_RECORD.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_plan_image() {
    TAIL_PLAN_IMAGE.fetch_add(1, Ordering::Relaxed);
}

/// Retired: the NVIDIA image layout is now classified as host bytes
/// (`tail_plan_host`), so no plan is created from it. Kept so the profile
/// field and the logged history stay stable.
#[allow(dead_code)]
pub(crate) fn note_tail_plan_xbox() {
    TAIL_PLAN_XBOX.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_plan_buffer() {
    TAIL_PLAN_BUFFER.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_plan_null() {
    TAIL_PLAN_NULL.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_apply_ok() {
    TAIL_APPLY_OK.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_apply_fail() {
    TAIL_APPLY_FAIL.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_desc_gpu_resolved() {
    DESC_GPU_RESOLVED.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_desc_gpu_unresolved() {
    DESC_GPU_UNRESOLVED.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_plan_host() {
    TAIL_PLAN_HOST.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_host_copy() {
    TAIL_HOST_COPY.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_host_copy_dead() {
    TAIL_HOST_COPY_DEAD.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_fail_null() {
    TAIL_FAIL_NULL.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_fail_copy() {
    TAIL_FAIL_COPY.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_fail_host() {
    TAIL_FAIL_HOST.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_fail_srv_record() {
    TAIL_FAIL_SRV_RECORD.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_fail_image() {
    TAIL_FAIL_IMAGE.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_fail_buffer() {
    TAIL_FAIL_BUFFER.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_fail_no_resource() {
    TAIL_FAIL_NO_RESOURCE.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_fail_validator() {
    TAIL_FAIL_VALIDATOR.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_fail_desc() {
    TAIL_FAIL_DESC.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_tail_sync_call() {
    TAIL_SYNC_CALLS.fetch_add(1, Ordering::Relaxed);
}

/// A mapped-shadow host buffer was allocated / dropped.
pub(crate) fn note_shadow_alloc(bytes: u64) {
    SHADOW_BYTES.fetch_add(bytes, Ordering::Relaxed);
    SHADOW_COUNT.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn note_shadow_free(bytes: u64) {
    SHADOW_BYTES.fetch_sub(bytes, Ordering::Relaxed);
    SHADOW_COUNT.fetch_sub(1, Ordering::Relaxed);
}

/// Constant-upload memory: buffers parked after every cell stopped naming them.
pub(crate) fn note_upload_memory(parked: u64, parked_bytes: u64) {
    PARKED_UPLOADS.store(parked, Ordering::Relaxed);
    PARKED_BYTES.store(parked_bytes, Ordering::Relaxed);
}

/// Title pages with a backing in the xmem page table.
pub(crate) fn note_xmem_bytes(bytes: u64) {
    XMEM_BYTES.store(bytes, Ordering::Relaxed);
}

/// The committed and mapped shares of `xmem_bytes`, sampled only when a
/// profile line is due (the split walks the page table).
pub(crate) fn note_xmem_split(committed: u64, mapped: u64) {
    XMEM_COMMITTED.store(committed, Ordering::Relaxed);
    XMEM_MAPPED.store(mapped, Ordering::Relaxed);
}

/// Process private bytes and working set from the OS.
pub(crate) fn note_process_memory(private: u64, working_set: u64) {
    PRIVATE_BYTES.store(private, Ordering::Relaxed);
    WORKING_SET.store(working_set, Ordering::Relaxed);
}

/// The stderr pump's one write: its bytes and its time.
pub(crate) fn note_stderr(bytes: usize, elapsed: std::time::Duration) {
    STDERR_BYTES.fetch_add(bytes as u64, Ordering::Relaxed);
    STDERR_WRITE_NS.fetch_add(nanos(elapsed), Ordering::Relaxed);
}

fn nanos(elapsed: std::time::Duration) -> u64 {
    u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX)
}

/// The live totals. Read once per report.
pub(crate) fn snapshot() -> Counts {
    Counts {
        vq_calls: VQ_CALLS.load(Ordering::Relaxed),
        vq_ns: VQ_NS.load(Ordering::Relaxed),
        refresh_ns: REFRESH_NS.load(Ordering::Relaxed),
        resolve_ns: RESOLVE_NS.load(Ordering::Relaxed),
        create_cbv_ns: CREATE_CBV_NS.load(Ordering::Relaxed),
        execute_ns: EXECUTE_NS.load(Ordering::Relaxed),
        stderr_bytes: STDERR_BYTES.load(Ordering::Relaxed),
        stderr_write_ns: STDERR_WRITE_NS.load(Ordering::Relaxed),
        vq_refresh: VQ_BY_SITE[Site::Refresh.index()].load(Ordering::Relaxed),
        vq_resolve: VQ_BY_SITE[Site::Resolve.index()].load(Ordering::Relaxed),
        vq_cbv: VQ_BY_SITE[Site::CreateCbv.index()].load(Ordering::Relaxed),
        vq_exec: VQ_BY_SITE[Site::Execute.index()].load(Ordering::Relaxed),
        vq_tables: VQ_BY_SITE[Site::Tables.index()].load(Ordering::Relaxed),
        vq_other: VQ_BY_SITE[Site::Other.index()].load(Ordering::Relaxed),
        refresh_uploads: REFRESH_UPLOADS.load(Ordering::Relaxed),
        refresh_regions: REFRESH_REGIONS.load(Ordering::Relaxed),
        live_uploads: LIVE_UPLOADS.load(Ordering::Relaxed),
        live_bytes: LIVE_HOST_BYTES.load(Ordering::Relaxed),
        live_resources: LIVE_HOST_RESOURCES.load(Ordering::Relaxed),
        zero_view_null: ZERO_VIEW_NULL.load(Ordering::Relaxed),
        vram_usage: VRAM_USAGE.load(Ordering::Relaxed),
        vram_budget: VRAM_BUDGET.load(Ordering::Relaxed),
        l0_resources: L0_RESOURCES.load(Ordering::Relaxed),
        l0_attempts: L0_ATTEMPTS.load(Ordering::Relaxed),
        l0_fallbacks: L0_FALLBACKS.load(Ordering::Relaxed),
        l0_bytes: L0_BYTES.load(Ordering::Relaxed),
        desc_translate_hit: DESC_TRANSLATE_HIT.load(Ordering::Relaxed),
        desc_translate_miss: DESC_TRANSLATE_MISS.load(Ordering::Relaxed),
        desc_srv_record_hit: DESC_SRV_RECORD_HIT.load(Ordering::Relaxed),
        desc_decode_image: DESC_DECODE_IMAGE.load(Ordering::Relaxed),
        desc_decode_buffer: DESC_DECODE_BUFFER.load(Ordering::Relaxed),
        desc_decode_no_resource: DESC_DECODE_NO_RESOURCE.load(Ordering::Relaxed),
        desc_decode_reject: DESC_DECODE_REJECT.load(Ordering::Relaxed),
        desc_cell_refresh: DESC_CELL_REFRESH.load(Ordering::Relaxed),
        retire_cells_nulled: RETIRE_CELLS_NULLED.load(Ordering::Relaxed),
        heap_index_max: HEAP_INDEX_MAX.load(Ordering::Relaxed),
        tail_sync_us: TAIL_SYNC_US.load(Ordering::Relaxed),
        tail_sync_cells: TAIL_SYNC_CELLS.load(Ordering::Relaxed),
        tail_dirty_pages: TAIL_DIRTY_PAGES.load(Ordering::Relaxed),
        tail_cbv: TAIL_CBV.load(Ordering::Relaxed),
        tail_cbv_direct: TAIL_CBV_DIRECT.load(Ordering::Relaxed),
        tail_cbv_copied: TAIL_CBV_COPIED.load(Ordering::Relaxed),
        tail_srv: TAIL_SRV.load(Ordering::Relaxed),
        tail_null: TAIL_NULL.load(Ordering::Relaxed),
        tail_unaligned: TAIL_UNALIGNED.load(Ordering::Relaxed),
        tail_copy_us: TAIL_COPY_US.load(Ordering::Relaxed),
        tail_cmp_us: TAIL_CMP_US.load(Ordering::Relaxed),
        tail_lock_wait_us: TAIL_LOCK_WAIT_US.load(Ordering::Relaxed),
        tail_create_us: TAIL_CREATE_US.load(Ordering::Relaxed),
        tail_decode_us: TAIL_DECODE_US.load(Ordering::Relaxed),
        tail_mirror_us: TAIL_MIRROR_US.load(Ordering::Relaxed),
        tail_probe_us: TAIL_PROBE_US.load(Ordering::Relaxed),
        tail_pages_seen: TAIL_PAGES_SEEN.load(Ordering::Relaxed),
        tail_pages_skipped: TAIL_PAGES_SKIPPED.load(Ordering::Relaxed),
        tail_cells_changed: TAIL_CELLS_CHANGED.load(Ordering::Relaxed),
        tail_null_skipped: TAIL_NULL_SKIPPED.load(Ordering::Relaxed),
        tail_skip_unchanged: TAIL_SKIP_UNCHANGED.load(Ordering::Relaxed),
        tail_skip_cell_unchanged: TAIL_SKIP_CELL_UNCHANGED.load(Ordering::Relaxed),
        tail_skip_cache: TAIL_SKIP_CACHE.load(Ordering::Relaxed),
        tail_skip_known: TAIL_SKIP_KNOWN.load(Ordering::Relaxed),
        tail_skip_unreadable: TAIL_SKIP_UNREADABLE.load(Ordering::Relaxed),
        tail_skip_not_in_table: TAIL_SKIP_NOT_IN_TABLE.load(Ordering::Relaxed),
        tail_skip_no_device: TAIL_SKIP_NO_DEVICE.load(Ordering::Relaxed),
        tail_plan_copy: TAIL_PLAN_COPY.load(Ordering::Relaxed),
        tail_plan_srv_record: TAIL_PLAN_SRV_RECORD.load(Ordering::Relaxed),
        tail_plan_image: TAIL_PLAN_IMAGE.load(Ordering::Relaxed),
        tail_plan_xbox: TAIL_PLAN_XBOX.load(Ordering::Relaxed),
        tail_plan_buffer: TAIL_PLAN_BUFFER.load(Ordering::Relaxed),
        tail_plan_null: TAIL_PLAN_NULL.load(Ordering::Relaxed),
        tail_apply_ok: TAIL_APPLY_OK.load(Ordering::Relaxed),
        tail_apply_fail: TAIL_APPLY_FAIL.load(Ordering::Relaxed),
        desc_gpu_resolved: DESC_GPU_RESOLVED.load(Ordering::Relaxed),
        desc_gpu_unresolved: DESC_GPU_UNRESOLVED.load(Ordering::Relaxed),
        tail_plan_host: TAIL_PLAN_HOST.load(Ordering::Relaxed),
        tail_host_copy: TAIL_HOST_COPY.load(Ordering::Relaxed),
        tail_host_copy_dead: TAIL_HOST_COPY_DEAD.load(Ordering::Relaxed),
        tail_fail_null: TAIL_FAIL_NULL.load(Ordering::Relaxed),
        tail_fail_copy: TAIL_FAIL_COPY.load(Ordering::Relaxed),
        tail_fail_host: TAIL_FAIL_HOST.load(Ordering::Relaxed),
        tail_fail_srv_record: TAIL_FAIL_SRV_RECORD.load(Ordering::Relaxed),
        tail_fail_image: TAIL_FAIL_IMAGE.load(Ordering::Relaxed),
        tail_fail_buffer: TAIL_FAIL_BUFFER.load(Ordering::Relaxed),
        tail_fail_no_resource: TAIL_FAIL_NO_RESOURCE.load(Ordering::Relaxed),
        tail_fail_validator: TAIL_FAIL_VALIDATOR.load(Ordering::Relaxed),
        tail_fail_desc: TAIL_FAIL_DESC.load(Ordering::Relaxed),
        tail_sync_calls: TAIL_SYNC_CALLS.load(Ordering::Relaxed),
        submits: crate::hle::d3d12_xs::submits(),
        shadow_bytes: SHADOW_BYTES.load(Ordering::Relaxed),
        shadow_count: SHADOW_COUNT.load(Ordering::Relaxed),
        parked_uploads: PARKED_UPLOADS.load(Ordering::Relaxed),
        parked_bytes: PARKED_BYTES.load(Ordering::Relaxed),
        xmem_bytes: XMEM_BYTES.load(Ordering::Relaxed),
        xmem_committed: XMEM_COMMITTED.load(Ordering::Relaxed),
        xmem_mapped: XMEM_MAPPED.load(Ordering::Relaxed),
        private_bytes: PRIVATE_BYTES.load(Ordering::Relaxed),
        working_set: WORKING_SET.load(Ordering::Relaxed),
    }
}

/// The last report's own duration (the CPU-PROFILE + FPS lines), so the next
/// line can show how much the reporting itself costs.
pub(crate) static REPORT_NS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn note_report(ns: u64) {
    REPORT_NS.store(ns, Ordering::Relaxed);
}

/// Shader translation/preparation and xmem lazy-commit time, for the spike split.
pub(crate) static SHADER_NS: AtomicU64 = AtomicU64::new(0);
pub(crate) static XMEM_NS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn note_shader(ns: u64) {
    SHADER_NS.fetch_add(ns, Ordering::Relaxed);
}

pub(crate) fn note_xmem(ns: u64) {
    XMEM_NS.fetch_add(ns, Ordering::Relaxed);
}

/// The one `CPU-PROFILE` line, integers only, microseconds from nanoseconds.
pub(crate) fn render(frame: u64, window: Counts) -> String {
    format!(
        "CPU-PROFILE frame={frame} report_us={} vq_calls={} vq_us={} refresh_us={} resolve_us={} cbv_us={} execute_us={} stderr_bytes={} stderr_write_us={} vq_refresh={} vq_resolve={} vq_cbv={} vq_exec={} vq_tables={} vq_other={} refresh_uploads={} refresh_regions={} live_uploads={} live_bytes={} live_resources={} zero_view_null={} vram_usage={} vram_budget={} l0_attempts={} l0_resources={} l0_fallbacks={} l0_bytes={} desc_translate_hit={} desc_translate_miss={} desc_srv_record_hit={} desc_decode_image={} desc_decode_buffer={} desc_decode_no_resource={} desc_decode_reject={} desc_cell_refresh={} retire_cells_nulled={} heap_index_max={} tail_sync_us={} tail_sync_cells={} tail_dirty_pages={} tail_cbv={} tail_cbv_direct={} tail_cbv_copied={} tail_srv={} tail_null={} tail_unaligned={} tail_copy_us={} tail_cmp_us={} tail_lock_wait_us={} tail_create_us={} tail_decode_us={} tail_mirror_us={} tail_probe_us={} tail_pages_seen={} tail_pages_skipped={} tail_cells_changed={} tail_null_skipped={} tail_skip_unchanged={} tail_skip_cell_unchanged={} tail_skip_cache={} tail_skip_known={} tail_skip_unreadable={} tail_skip_not_in_table={} tail_skip_no_device={} tail_plan_copy={} tail_plan_srv_record={} tail_plan_image={} tail_plan_xbox={} tail_plan_buffer={} tail_plan_null={} tail_apply_ok={} tail_apply_fail={} desc_gpu_resolved={} desc_gpu_unresolved={} tail_plan_host={} tail_host_copy={} tail_host_copy_dead={} tail_fail_null={} tail_fail_copy={} tail_fail_host={} tail_fail_srv_record={} tail_fail_image={} tail_fail_buffer={} tail_fail_no_resource={} tail_fail_validator={} tail_fail_desc={} tail_sync_calls={} submits={} shadow_bytes={} shadow_count={} parked_uploads={} parked_bytes={} xmem_bytes={} xmem_committed={} xmem_mapped={} private_bytes={} working_set={}",
        REPORT_NS.load(Ordering::Relaxed) / 1_000,
        window.vq_calls,
        window.vq_ns / 1_000,
        window.refresh_ns / 1_000,
        window.resolve_ns / 1_000,
        window.create_cbv_ns / 1_000,
        window.execute_ns / 1_000,
        window.stderr_bytes,
        window.stderr_write_ns / 1_000,
        window.vq_refresh,
        window.vq_resolve,
        window.vq_cbv,
        window.vq_exec,
        window.vq_tables,
        window.vq_other,
        window.refresh_uploads,
        window.refresh_regions,
        window.live_uploads,
        window.live_bytes,
        window.live_resources,
        window.zero_view_null,
        window.vram_usage,
        window.vram_budget,
        window.l0_attempts,
        window.l0_resources,
        window.l0_fallbacks,
        window.l0_bytes,
        window.desc_translate_hit,
        window.desc_translate_miss,
        window.desc_srv_record_hit,
        window.desc_decode_image,
        window.desc_decode_buffer,
        window.desc_decode_no_resource,
        window.desc_decode_reject,
        window.desc_cell_refresh,
        window.retire_cells_nulled,
        window.heap_index_max,
        window.tail_sync_us,
        window.tail_sync_cells,
        window.tail_dirty_pages,
        window.tail_cbv,
        window.tail_cbv_direct,
        window.tail_cbv_copied,
        window.tail_srv,
        window.tail_null,
        window.tail_unaligned,
        window.tail_copy_us,
        window.tail_cmp_us,
        window.tail_lock_wait_us,
        window.tail_create_us,
        window.tail_decode_us,
        window.tail_mirror_us,
        window.tail_probe_us,
        window.tail_pages_seen,
        window.tail_pages_skipped,
        window.tail_cells_changed,
        window.tail_null_skipped,
        window.tail_skip_unchanged,
        window.tail_skip_cell_unchanged,
        window.tail_skip_cache,
        window.tail_skip_known,
        window.tail_skip_unreadable,
        window.tail_skip_not_in_table,
        window.tail_skip_no_device,
        window.tail_plan_copy,
        window.tail_plan_srv_record,
        window.tail_plan_image,
        window.tail_plan_xbox,
        window.tail_plan_buffer,
        window.tail_plan_null,
        window.tail_apply_ok,
        window.tail_apply_fail,
        window.desc_gpu_resolved,
        window.desc_gpu_unresolved,
        window.tail_plan_host,
        window.tail_host_copy,
        window.tail_host_copy_dead,
        window.tail_fail_null,
        window.tail_fail_copy,
        window.tail_fail_host,
        window.tail_fail_srv_record,
        window.tail_fail_image,
        window.tail_fail_buffer,
        window.tail_fail_no_resource,
        window.tail_fail_validator,
        window.tail_fail_desc,
        window.tail_sync_calls,
        window.submits,
        window.shadow_bytes,
        window.shadow_count,
        window.parked_uploads,
        window.parked_bytes,
        window.xmem_bytes,
        window.xmem_committed,
        window.xmem_mapped,
        window.private_bytes,
        window.working_set
    )
}

/// Print the window since the previous report, every 60 presented frames.
pub(crate) fn report(frame: u64) {
    report_at(frame, frame.is_multiple_of(60));
}

/// One report regardless of the 60-frame cadence, for a capture boundary.
pub(crate) fn report_forced(frame: u64) {
    report_at(frame, true);
}

fn report_at(frame: u64, due: bool) {
    if !enabled() || !due {
        return;
    }
    note_xmem_split(
        crate::hle::xmem::committed_bytes(),
        crate::hle::xmem::mapped_bytes(),
    );
    static PREVIOUS: std::sync::Mutex<Counts> = std::sync::Mutex::new(Counts::ZERO);
    let now = snapshot();
    let mut earlier = PREVIOUS.lock().unwrap_or_else(|error| error.into_inner());
    let window = now.window(*earlier);
    *earlier = now;
    eprintln!("{}", render(frame, window));
    let (retired, bytes, revived, pending) = crate::hle::d3d12_xs::host_backing_counters();
    eprintln!("HOST-BACKING retired={retired} bytes={bytes} revived={revived} pending={pending}");
    let (deferred, created, never_used, create_ms) = crate::hle::d3d12_xs::lazy_backing_counters();
    eprintln!(
        "LAZY-BACKING deferred={deferred} created={created} never_used_bytes={never_used} create_ms={create_ms}"
    );
    let (reused, addr_retired, addr_bytes, redirects, in_list) =
        crate::hle::d3d12_xs::address_copy_counters();
    eprintln!(
        "ADDRESS-COPY reused={reused} retired={addr_retired} retired_bytes={addr_bytes} newest_redirects={redirects} revived_in_list={in_list}"
    );
    if let Some(counts) = crate::hle::d3d12_xs::desc_record_counters() {
        eprintln!(
            "DESC-RECORD writes={} inline={} no_shadow={} refused={} refuse_encode={} refuse_stride={} refuse_unreadable={} resolves={} cache_hits={} rebuilds={} stale={} shape_refused={} window={} deferred={} deferred_stale_host={} inplace_inflight={} ns={} rebuild_ns={} epoch_refreshes={} window_out_of_heap={}",
            counts.writes,
            counts.inline,
            counts.no_shadow,
            counts.refused,
            counts.refuse_encode,
            counts.refuse_stride,
            counts.refuse_unreadable,
            counts.resolves,
            counts.cache_hits,
            counts.rebuilds,
            counts.stale,
            counts.shape_refused,
            counts.windows,
            counts.deferred,
            counts.deferred_stale_host,
            counts.inplace_inflight,
            counts.ns,
            counts.rebuild_ns,
            counts.epoch_refreshes,
            counts.window_out_of_heap
        );
        eprintln!(
            "DESC-WINDOW binds={} reused={} filled={} freed={} exhausted={} out_of_heap={}",
            counts.window_binds,
            counts.window_reused,
            counts.window_filled,
            counts.window_freed,
            counts.window_exhausted,
            counts.window_out_of_heap
        );
        let (blocked, named, written, inflight, naming_ns, naming_cells, naming_calls, naming_max) =
            crate::hle::host_cells::counters();
        eprintln!(
            "DESC-CELL-GATE named={} written={} inplace_inflight={} naming_calls={} naming_cells={} naming_max_cells={} naming_ms={} blocked_mirror={} blocked_tail={} blocked_copy={} blocked_creation={} blocked_retirement={} blocked_record={}",
            named,
            written,
            inflight,
            naming_calls,
            naming_cells,
            naming_max,
            naming_ns / 1_000_000,
            blocked[crate::hle::host_cells::Writer::Mirror.slot_public()],
            blocked[crate::hle::host_cells::Writer::Tail.slot_public()],
            blocked[crate::hle::host_cells::Writer::Copy.slot_public()],
            blocked[crate::hle::host_cells::Writer::Creation.slot_public()],
            blocked[crate::hle::host_cells::Writer::Retirement.slot_public()],
            blocked[crate::hle::host_cells::Writer::Record.slot_public()],
        );
        if let Some((writes, resolves, stale, entries)) =
            crate::hle::d3d12_xs::desc_entry_counters()
        {
            eprintln!(
                "DESC-RECORD-ENTRY writes={writes} resolves={resolves} stale={stale} entries={entries}"
            );
        }
        if let Some((resolves, rebuilds, stale)) = crate::hle::d3d12_xs::desc_target_counters() {
            eprintln!("DESC-RECORD-TARGET resolves={resolves} rebuilds={rebuilds} stale={stale}");
        }
    }
    let (eligible, count) = crate::hle::d3d12_xs::gpu_only_counters();
    let (
        decommits,
        bytes,
        faultbacks,
        faultback_ms,
        first_touch,
        first_bytes,
        first_title,
        first_other,
        tracked,
    ) = crate::hle::d3d12_xs::gpu_only_release_counters();
    let avail = crate::hle::d3d12_xs::available_physical_bytes();
    eprintln!(
        "GPU-ONLY frame={frame} eligible_bytes={eligible} eligible={count} decommits={decommits} bytes={bytes} faultbacks={faultbacks} faultback_ms={faultback_ms} first_touch_cpu={first_touch} first_touch_bytes={first_bytes} first_title={first_title} first_other={first_other} tracked_bytes={tracked} avail_phys={avail}"
    );
    eprintln!("{}", crate::hle::gpu_only::census_line(frame));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(vq_calls: u64, vq_ns: u64) -> Counts {
        Counts {
            vq_calls,
            vq_ns,
            refresh_ns: 10_000,
            resolve_ns: 20_000,
            create_cbv_ns: 30_000,
            execute_ns: 40_000,
            stderr_bytes: 1_000,
            stderr_write_ns: 500,
            vq_refresh: 0,
            vq_resolve: 0,
            vq_cbv: 0,
            vq_exec: 0,
            vq_tables: 0,
            vq_other: 0,
            refresh_uploads: 0,
            refresh_regions: 0,
            live_uploads: 0,
            live_bytes: 0,
            live_resources: 0,
            zero_view_null: 0,
            vram_usage: 0,
            vram_budget: 0,
            l0_resources: 0,
            l0_attempts: 0,
            l0_fallbacks: 0,
            l0_bytes: 0,
            desc_translate_hit: 0,
            desc_translate_miss: 0,
            desc_srv_record_hit: 0,
            desc_decode_image: 0,
            desc_decode_buffer: 0,
            desc_decode_no_resource: 0,
            desc_decode_reject: 0,
            desc_cell_refresh: 0,
            retire_cells_nulled: 0,
            heap_index_max: 0,
            tail_sync_us: 0,
            tail_sync_cells: 0,
            tail_dirty_pages: 0,
            tail_cbv: 0,
            tail_cbv_direct: 0,
            tail_cbv_copied: 0,
            tail_srv: 0,
            tail_null: 0,
            tail_unaligned: 0,
            tail_copy_us: 0,
            tail_cmp_us: 0,
            tail_lock_wait_us: 0,
            tail_create_us: 0,
            tail_decode_us: 0,
            tail_mirror_us: 0,
            tail_probe_us: 0,
            tail_pages_seen: 0,
            tail_pages_skipped: 0,
            tail_cells_changed: 0,
            tail_null_skipped: 0,
            tail_skip_unchanged: 0,
            tail_skip_cell_unchanged: 0,
            tail_skip_cache: 0,
            tail_skip_known: 0,
            tail_skip_unreadable: 0,
            tail_skip_not_in_table: 0,
            tail_skip_no_device: 0,
            tail_plan_copy: 0,
            tail_plan_srv_record: 0,
            tail_plan_image: 0,
            tail_plan_xbox: 0,
            tail_plan_buffer: 0,
            tail_plan_null: 0,
            tail_apply_ok: 0,
            tail_apply_fail: 0,
            desc_gpu_resolved: 0,
            desc_gpu_unresolved: 0,
            tail_plan_host: 0,
            tail_host_copy: 0,
            tail_host_copy_dead: 0,
            tail_fail_null: 0,
            tail_fail_copy: 0,
            tail_fail_host: 0,
            tail_fail_srv_record: 0,
            tail_fail_image: 0,
            tail_fail_buffer: 0,
            tail_fail_no_resource: 0,
            tail_fail_validator: 0,
            tail_fail_desc: 0,
            tail_sync_calls: 0,
            submits: 0,
            shadow_bytes: 0,
            shadow_count: 0,
            parked_uploads: 0,
            parked_bytes: 0,
            xmem_bytes: 0,
            xmem_committed: 0,
            xmem_mapped: 0,
            private_bytes: 0,
            working_set: 0,
        }
    }

    #[test]
    fn a_window_is_the_difference_between_two_totals() {
        let earlier = counts(100, 1_000);
        let now = counts(175, 4_000);
        let window = now.window(earlier);
        assert_eq!(window.vq_calls, 75);
        assert_eq!(window.vq_ns, 3_000);
        assert_eq!(window.refresh_ns, 0);
        assert_eq!(window.stderr_bytes, 0);
    }

    #[test]
    fn a_window_saturates_when_a_counter_goes_backwards() {
        let earlier = counts(200, 9_000);
        let now = counts(50, 2_000);
        let window = now.window(earlier);
        assert_eq!(window.vq_calls, 0);
        assert_eq!(window.vq_ns, 0);
    }

    #[test]
    fn a_window_carries_the_l0_totals_forward() {
        let mut earlier = counts(100, 1_000);
        earlier.l0_resources = 40;
        earlier.l0_attempts = 48;
        earlier.l0_fallbacks = 8;
        earlier.l0_bytes = 3_000;
        let mut now = counts(175, 4_000);
        now.l0_resources = 42;
        now.l0_attempts = 50;
        now.l0_fallbacks = 8;
        now.l0_bytes = 3_500;
        let window = now.window(earlier);
        assert_eq!(window.l0_resources, 42);
        assert_eq!(window.l0_attempts, 50);
        assert_eq!(window.l0_fallbacks, 8);
        assert_eq!(window.l0_bytes, 3_500);
    }

    #[test]
    fn the_profile_line_names_every_counter_in_microseconds() {
        let window = Counts {
            vq_calls: 12_345,
            vq_ns: 2_345_678,
            refresh_ns: 12_000_999,
            resolve_ns: 8_000_000,
            create_cbv_ns: 3_000_000,
            execute_ns: 5_000_500,
            stderr_bytes: 1_234_567,
            stderr_write_ns: 400_000,
            vq_refresh: 9_000,
            vq_resolve: 2_000,
            vq_cbv: 800,
            vq_exec: 500,
            vq_tables: 40,
            vq_other: 5,
            refresh_uploads: 11,
            refresh_regions: 3,
            live_uploads: 7,
            live_bytes: 4096,
            live_resources: 2,
            zero_view_null: 23,
            vram_usage: 7_000_000_000,
            vram_budget: 12_000_000_000,
            l0_resources: 42,
            l0_attempts: 50,
            l0_fallbacks: 8,
            l0_bytes: 3_500_000_000,
            desc_translate_hit: 5,
            desc_translate_miss: 7,
            desc_srv_record_hit: 5,
            desc_decode_image: 2,
            desc_decode_buffer: 3,
            desc_decode_no_resource: 4,
            desc_decode_reject: 6,
            desc_cell_refresh: 9,
            retire_cells_nulled: 1,
            heap_index_max: 995_235,
            tail_sync_us: 7,
            tail_sync_cells: 12,
            tail_dirty_pages: 1,
            tail_cbv: 2,
            tail_cbv_direct: 24,
            tail_cbv_copied: 25,
            tail_srv: 3,
            tail_null: 4,
            tail_unaligned: 5,
            tail_copy_us: 11,
            tail_cmp_us: 12,
            tail_lock_wait_us: 13,
            tail_create_us: 14,
            tail_decode_us: 15,
            tail_mirror_us: 22,
            tail_probe_us: 23,
            tail_pages_seen: 16,
            tail_pages_skipped: 17,
            tail_cells_changed: 18,
            tail_null_skipped: 19,
            tail_skip_unchanged: 0,
            tail_skip_cell_unchanged: 0,
            tail_skip_cache: 0,
            tail_skip_known: 0,
            tail_skip_unreadable: 0,
            tail_skip_not_in_table: 0,
            tail_skip_no_device: 0,
            tail_plan_copy: 0,
            tail_plan_srv_record: 0,
            tail_plan_image: 0,
            tail_plan_xbox: 0,
            tail_plan_buffer: 0,
            tail_plan_null: 0,
            tail_apply_ok: 0,
            tail_apply_fail: 0,
            desc_gpu_resolved: 0,
            desc_gpu_unresolved: 0,
            tail_plan_host: 0,
            tail_host_copy: 0,
            tail_host_copy_dead: 0,
            tail_fail_null: 0,
            tail_fail_copy: 0,
            tail_fail_host: 0,
            tail_fail_srv_record: 0,
            tail_fail_image: 0,
            tail_fail_buffer: 0,
            tail_fail_no_resource: 0,
            tail_fail_validator: 0,
            tail_fail_desc: 0,
            tail_sync_calls: 20,
            submits: 21,
            shadow_bytes: 8192,
            shadow_count: 3,
            parked_uploads: 4,
            parked_bytes: 2048,
            xmem_bytes: 65536,
            xmem_committed: 32768,
            xmem_mapped: 32768,
            private_bytes: 100_000,
            working_set: 200_000,
        };
        assert_eq!(
            render(120, window),
            "CPU-PROFILE frame=120 report_us=0 vq_calls=12345 vq_us=2345 refresh_us=12000 resolve_us=8000 cbv_us=3000 execute_us=5000 stderr_bytes=1234567 stderr_write_us=400 vq_refresh=9000 vq_resolve=2000 vq_cbv=800 vq_exec=500 vq_tables=40 vq_other=5 refresh_uploads=11 refresh_regions=3 live_uploads=7 live_bytes=4096 live_resources=2 zero_view_null=23 vram_usage=7000000000 vram_budget=12000000000 l0_attempts=50 l0_resources=42 l0_fallbacks=8 l0_bytes=3500000000 desc_translate_hit=5 desc_translate_miss=7 desc_srv_record_hit=5 desc_decode_image=2 desc_decode_buffer=3 desc_decode_no_resource=4 desc_decode_reject=6 desc_cell_refresh=9 retire_cells_nulled=1 heap_index_max=995235 tail_sync_us=7 tail_sync_cells=12 tail_dirty_pages=1 tail_cbv=2 tail_cbv_direct=24 tail_cbv_copied=25 tail_srv=3 tail_null=4 tail_unaligned=5 tail_copy_us=11 tail_cmp_us=12 tail_lock_wait_us=13 tail_create_us=14 tail_decode_us=15 tail_mirror_us=22 tail_probe_us=23 tail_pages_seen=16 tail_pages_skipped=17 tail_cells_changed=18 tail_null_skipped=19 tail_skip_unchanged=0 tail_skip_cell_unchanged=0 tail_skip_cache=0 tail_skip_known=0 tail_skip_unreadable=0 tail_skip_not_in_table=0 tail_skip_no_device=0 tail_plan_copy=0 tail_plan_srv_record=0 tail_plan_image=0 tail_plan_xbox=0 tail_plan_buffer=0 tail_plan_null=0 tail_apply_ok=0 tail_apply_fail=0 desc_gpu_resolved=0 desc_gpu_unresolved=0 tail_plan_host=0 tail_host_copy=0 tail_host_copy_dead=0 tail_fail_null=0 tail_fail_copy=0 tail_fail_host=0 tail_fail_srv_record=0 tail_fail_image=0 tail_fail_buffer=0 tail_fail_no_resource=0 tail_fail_validator=0 tail_fail_desc=0 tail_sync_calls=20 submits=21 shadow_bytes=8192 shadow_count=3 parked_uploads=4 parked_bytes=2048 xmem_bytes=65536 xmem_committed=32768 xmem_mapped=32768 private_bytes=100000 working_set=200000"
        );
    }

    #[test]
    fn a_render_of_zero_counters_still_names_the_frame() {
        assert_eq!(
            render(60, Counts::ZERO),
            "CPU-PROFILE frame=60 report_us=0 vq_calls=0 vq_us=0 refresh_us=0 resolve_us=0 cbv_us=0 execute_us=0 stderr_bytes=0 stderr_write_us=0 vq_refresh=0 vq_resolve=0 vq_cbv=0 vq_exec=0 vq_tables=0 vq_other=0 refresh_uploads=0 refresh_regions=0 live_uploads=0 live_bytes=0 live_resources=0 zero_view_null=0 vram_usage=0 vram_budget=0 l0_attempts=0 l0_resources=0 l0_fallbacks=0 l0_bytes=0 desc_translate_hit=0 desc_translate_miss=0 desc_srv_record_hit=0 desc_decode_image=0 desc_decode_buffer=0 desc_decode_no_resource=0 desc_decode_reject=0 desc_cell_refresh=0 retire_cells_nulled=0 heap_index_max=0 tail_sync_us=0 tail_sync_cells=0 tail_dirty_pages=0 tail_cbv=0 tail_cbv_direct=0 tail_cbv_copied=0 tail_srv=0 tail_null=0 tail_unaligned=0 tail_copy_us=0 tail_cmp_us=0 tail_lock_wait_us=0 tail_create_us=0 tail_decode_us=0 tail_mirror_us=0 tail_probe_us=0 tail_pages_seen=0 tail_pages_skipped=0 tail_cells_changed=0 tail_null_skipped=0 tail_skip_unchanged=0 tail_skip_cell_unchanged=0 tail_skip_cache=0 tail_skip_known=0 tail_skip_unreadable=0 tail_skip_not_in_table=0 tail_skip_no_device=0 tail_plan_copy=0 tail_plan_srv_record=0 tail_plan_image=0 tail_plan_xbox=0 tail_plan_buffer=0 tail_plan_null=0 tail_apply_ok=0 tail_apply_fail=0 desc_gpu_resolved=0 desc_gpu_unresolved=0 tail_plan_host=0 tail_host_copy=0 tail_host_copy_dead=0 tail_fail_null=0 tail_fail_copy=0 tail_fail_host=0 tail_fail_srv_record=0 tail_fail_image=0 tail_fail_buffer=0 tail_fail_no_resource=0 tail_fail_validator=0 tail_fail_desc=0 tail_sync_calls=0 submits=0 shadow_bytes=0 shadow_count=0 parked_uploads=0 parked_bytes=0 xmem_bytes=0 xmem_committed=0 xmem_mapped=0 private_bytes=0 working_set=0"
        );
    }
}
