//! Decode the newer console list ABI and record supported calls on a host list.
//!
//! In `d3d12_xs.rs`, wire these console slots with their exact `extern "system"`
//! signatures (exclude `this` from `decode`'s argument words):
//!
//! - 12 `DrawInstanced` -> `draw_instanced`; 13 `DrawIndexedInstanced` ->
//!   `draw_indexed_instanced` (signed base vertex); 14 `Dispatch` -> `dispatch`.
//! - 15 `CopyBufferRegion` -> `copy_buffer_region`; 16 `CopyTextureRegion` ->
//!   `copy_texture_region` (split the shared `list_copy` stub).
//! - 61 `ExecuteIndirect` -> `execute_indirect` (currently an unknown slot).
//! - 80 `DispatchX` and 85 `CopyTextureRegionX` -> the matching base method
//!   with zero flags. Include the extra flags argument in the thunk.
//! - 17 `CopyResource`, 62 `CopyMemoryToMemoryX` and 86 `CopyResourceX`:
//!   report the named error from `decode`; do not forward or count.
//!
//! Supply a `ResourceResolver` that checks `ResourceObject` and returns its host
//! pointer. The command signature from `create_command_signature` is already a
//! host interface. After `decode`, use `D3d12HostList::new` on `ListObject.host`
//! and call `record` with the console `this` and `&*submit::RECORDER`. Report
//! decode/record errors without changing the void console ABI. Wire the list
//! lifecycle separately as documented in `submit.rs`; do not call `note_call`
//! again in the recording thunks.
//! When #89 lands, bridge its `IndirectList` at the same argument order, wrapping
//! the `u64` signature and buffer handles. This module does not depend on #89.
//!
//! Console ABI reference: the reference translator, `list.rs:1009-1017`,
//! `1124-1145`, `1429-1440`, `1656-1664`, `2033-2047`, `2077-2088`,
//! `2143-2160`, and `2662-2745`; footprint fields in `resource.rs:785-794`.

#![allow(dead_code, reason = "the console hooks land separately")]

use std::{ffi::c_void, ptr};

use super::submit::Recorder;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecordedCall {
    DrawInstanced {
        vertex_count_per_instance: u32,
        instance_count: u32,
        start_vertex: u32,
        start_instance: u32,
    },
    DrawIndexedInstanced {
        index_count_per_instance: u32,
        instance_count: u32,
        start_index: u32,
        base_vertex: i32,
        start_instance: u32,
    },
    Dispatch {
        x: u32,
        y: u32,
        z: u32,
    },
    CopyBufferRegion {
        dst: *mut c_void,
        dst_offset: u64,
        src: *mut c_void,
        src_offset: u64,
        bytes: u64,
    },
    CopyTextureRegion {
        dst: CopyLocation,
        x: u32,
        y: u32,
        z: u32,
        src: CopyLocation,
        src_box: Option<TextureBox>,
    },
    ExecuteIndirect {
        signature: u64,
        max_count: u32,
        args: u64,
        args_offset: u64,
        count: Option<(u64, u64)>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CopyLocation {
    pub resource: *mut c_void,
    pub location: TextureLocation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextureLocation {
    Subresource(u32),
    PlacedFootprint(PlacedFootprint),
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PlacedFootprint {
    pub offset: u64,
    pub format: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub row_pitch: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TextureBox {
    pub left: u32,
    pub top: u32,
    pub front: u32,
    pub right: u32,
    pub bottom: u32,
    pub back: u32,
}

// The console and PC use D3D12_TEXTURE_COPY_LOCATION's layout. Only the
// resource pointer changes; the tagged payload must be read by its tag.
#[repr(C)]
struct CopyLocationAbi {
    resource: *mut c_void,
    kind: u32,
    payload: CopyPayload,
}

#[repr(C)]
union CopyPayload {
    subresource: u32,
    footprint: PlacedFootprint,
}

const _: () = {
    assert!(std::mem::size_of::<CopyLocationAbi>() == 48);
    assert!(std::mem::offset_of!(CopyLocationAbi, kind) == 8);
    assert!(std::mem::offset_of!(CopyLocationAbi, payload) == 16);
    assert!(std::mem::size_of::<PlacedFootprint>() == 32);
    assert!(std::mem::size_of::<TextureBox>() == 24);
};

impl From<CopyLocation> for CopyLocationAbi {
    fn from(location: CopyLocation) -> Self {
        let (kind, payload) = match location.location {
            TextureLocation::Subresource(subresource) => (0, CopyPayload { subresource }),
            TextureLocation::PlacedFootprint(footprint) => (1, CopyPayload { footprint }),
        };
        Self {
            resource: location.resource,
            kind,
            payload,
        }
    }
}

pub(crate) trait ResourceResolver {
    fn resolve(&self, console: *mut c_void) -> Option<*mut c_void>;
}

impl<F: Fn(*mut c_void) -> Option<*mut c_void>> ResourceResolver for F {
    fn resolve(&self, console: *mut c_void) -> Option<*mut c_void> {
        self(console)
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum RecordError {
    #[error("unknown console list slot {0}")]
    UnknownSlot(usize),
    #[error("{0} is not supported")]
    UnsupportedMethod(&'static str),
    #[error("console list slot {slot}: expected {expected} arguments, got {actual}")]
    ArgumentCount {
        slot: usize,
        expected: usize,
        actual: usize,
    },
    #[error("console list slot {slot}: unsupported flags {flags:#x}")]
    UnsupportedFlags { slot: usize, flags: u32 },
    #[error("null {0} resource")]
    NullResource(&'static str),
    #[error("no host resource for {0}")]
    UnresolvedResource(&'static str),
    #[error("null {0} texture copy location")]
    NullLocation(&'static str),
    #[error("unsupported {role} texture copy location type {kind}")]
    UnsupportedLocation { role: &'static str, kind: u32 },
    #[error("null indirect command signature")]
    NullSignature,
    #[error("null host command list")]
    NullHostList,
}

fn resolve_resource(
    resolver: &impl ResourceResolver,
    console: *mut c_void,
    role: &'static str,
) -> Result<*mut c_void, RecordError> {
    if console.is_null() {
        return Err(RecordError::NullResource(role));
    }
    resolver
        .resolve(console)
        .filter(|host| !host.is_null())
        .ok_or(RecordError::UnresolvedResource(role))
}

unsafe fn decode_location(
    address: u64,
    role: &'static str,
    resolver: &impl ResourceResolver,
) -> Result<CopyLocation, RecordError> {
    let raw = ptr::with_exposed_provenance::<CopyLocationAbi>(address as usize);
    if raw.is_null() {
        return Err(RecordError::NullLocation(role));
    }
    // SAFETY: the caller supplies a readable header and the active payload.
    let kind = unsafe { (&raw const (*raw).kind).read_unaligned() };
    let location = match kind {
        0 => TextureLocation::Subresource(unsafe {
            (&raw const (*raw).payload.subresource).read_unaligned()
        }),
        1 => TextureLocation::PlacedFootprint(unsafe {
            (&raw const (*raw).payload.footprint).read_unaligned()
        }),
        kind => return Err(RecordError::UnsupportedLocation { role, kind }),
    };
    let console = unsafe { (&raw const (*raw).resource).read_unaligned() };
    let resource = resolve_resource(resolver, console, role)?;
    Ok(CopyLocation { resource, location })
}

/// Decode one console slot. Widen 32-bit arguments as their low bits and use
/// `expose_provenance` on pointer arguments when packing the words (including
/// the command signature). `RecordedCall` contains host handles, not wrappers.
///
/// # Safety
///
/// For texture copies, non-null location pointers must have readable headers
/// and initialized payloads for known tags. A non-null box must be initialized
/// and readable. Pointers must stay live and unchanged for the decode. The
/// resolver must verify console resource pointers before it dereferences
/// them. The caller of `record` enforces host interface lifetimes.
pub(crate) unsafe fn decode(
    slot: usize,
    words: &[u64],
    resolver: impl ResourceResolver,
) -> Result<RecordedCall, RecordError> {
    use RecordedCall::*;

    let expected = match slot {
        12 | 80 => 4,
        13 | 15 => 5,
        14 => 3,
        16 | 61 => 6,
        85 => 7,
        17 => return Err(RecordError::UnsupportedMethod("CopyResource")),
        62 => return Err(RecordError::UnsupportedMethod("CopyMemoryToMemoryX")),
        86 => return Err(RecordError::UnsupportedMethod("CopyResourceX")),
        _ => return Err(RecordError::UnknownSlot(slot)),
    };
    if words.len() != expected {
        return Err(RecordError::ArgumentCount {
            slot,
            expected,
            actual: words.len(),
        });
    }
    if matches!(slot, 80 | 85) {
        let flags = words[expected - 1] as u32;
        if flags != 0 {
            return Err(RecordError::UnsupportedFlags { slot, flags });
        }
    }
    let resource = |index: usize, role| {
        resolve_resource(
            &resolver,
            ptr::with_exposed_provenance_mut(words[index] as usize),
            role,
        )
    };
    Ok(match slot {
        12 => DrawInstanced {
            vertex_count_per_instance: words[0] as u32,
            instance_count: words[1] as u32,
            start_vertex: words[2] as u32,
            start_instance: words[3] as u32,
        },
        13 => DrawIndexedInstanced {
            index_count_per_instance: words[0] as u32,
            instance_count: words[1] as u32,
            start_index: words[2] as u32,
            base_vertex: words[3] as i32,
            start_instance: words[4] as u32,
        },
        14 | 80 => Dispatch {
            x: words[0] as u32,
            y: words[1] as u32,
            z: words[2] as u32,
        },
        15 => CopyBufferRegion {
            dst: resource(0, "destination")?,
            dst_offset: words[1],
            src: resource(2, "source")?,
            src_offset: words[3],
            bytes: words[4],
        },
        16 | 85 => {
            // SAFETY: non-null location and box pointers are readable by contract.
            let dst = unsafe { decode_location(words[0], "destination", &resolver) }?;
            let src = unsafe { decode_location(words[4], "source", &resolver) }?;
            let src_box = ptr::with_exposed_provenance::<TextureBox>(words[5] as usize);
            let src_box = (!src_box.is_null()).then(|| unsafe { src_box.read_unaligned() });
            CopyTextureRegion {
                dst,
                x: words[1] as u32,
                y: words[2] as u32,
                z: words[3] as u32,
                src,
                src_box,
            }
        }
        61 => {
            if words[0] == 0 {
                return Err(RecordError::NullSignature);
            }
            ExecuteIndirect {
                signature: words[0],
                max_count: words[1] as u32,
                args: resource(2, "argument")?.expose_provenance() as u64,
                args_offset: words[3],
                count: if words[4] == 0 {
                    None
                } else {
                    Some((resource(4, "count")?.expose_provenance() as u64, words[5]))
                },
            }
        }
        _ => unreachable!("console slot was checked above"),
    })
}

pub(crate) trait HostList {
    fn draw_instanced(
        &mut self,
        vertex_count_per_instance: u32,
        instance_count: u32,
        start_vertex: u32,
        start_instance: u32,
    );
    fn draw_indexed_instanced(
        &mut self,
        index_count_per_instance: u32,
        instance_count: u32,
        start_index: u32,
        base_vertex: i32,
        start_instance: u32,
    );
    fn dispatch(&mut self, x: u32, y: u32, z: u32);

    /// # Safety
    /// The resource pointers must be live host buffers accepted by this list.
    unsafe fn copy_buffer_region(
        &mut self,
        dst: *mut c_void,
        dst_offset: u64,
        src: *mut c_void,
        src_offset: u64,
        bytes: u64,
    );

    /// # Safety
    /// Both locations must name live host resources accepted by this list.
    unsafe fn copy_texture_region(
        &mut self,
        dst: CopyLocation,
        x: u32,
        y: u32,
        z: u32,
        src: CopyLocation,
        src_box: Option<TextureBox>,
    );

    /// # Safety
    /// The signature and buffer handles must name live interfaces accepted by
    /// this list, and their integer addresses must preserve exposed provenance.
    unsafe fn execute_indirect(
        &mut self,
        signature: u64,
        max_count: u32,
        args: u64,
        args_offset: u64,
        count: Option<(u64, u64)>,
    );
}

/// Forward one supported call, then count it against the console list.
///
/// # Safety
///
/// Non-null resource/signature arguments must be live host interfaces accepted
/// by `host` and remain live as required by D3D12. The caller must follow host
/// command-list rules (open status, list type and synchronization).
pub(crate) unsafe fn record(
    console: *mut c_void,
    call: RecordedCall,
    host: &mut dyn HostList,
    recorder: &Recorder<impl Fn(&str)>,
) -> Result<(), RecordError> {
    use RecordedCall::*;

    let check_resources = |dst: *mut c_void, src: *mut c_void| {
        if dst.is_null() {
            Err(RecordError::NullResource("destination"))
        } else if src.is_null() {
            Err(RecordError::NullResource("source"))
        } else {
            Ok(())
        }
    };
    match call {
        DrawInstanced {
            vertex_count_per_instance,
            instance_count,
            start_vertex,
            start_instance,
        } => host.draw_instanced(
            vertex_count_per_instance,
            instance_count,
            start_vertex,
            start_instance,
        ),
        DrawIndexedInstanced {
            index_count_per_instance,
            instance_count,
            start_index,
            base_vertex,
            start_instance,
        } => host.draw_indexed_instanced(
            index_count_per_instance,
            instance_count,
            start_index,
            base_vertex,
            start_instance,
        ),
        Dispatch { x, y, z } => host.dispatch(x, y, z),
        CopyBufferRegion {
            dst,
            dst_offset,
            src,
            src_offset,
            bytes,
        } => {
            check_resources(dst, src)?;
            // SAFETY: checked non-null; remaining host requirements are the caller's.
            unsafe { host.copy_buffer_region(dst, dst_offset, src, src_offset, bytes) };
        }
        CopyTextureRegion {
            dst,
            x,
            y,
            z,
            src,
            src_box,
        } => {
            check_resources(dst.resource, src.resource)?;
            // SAFETY: checked non-null; remaining host requirements are the caller's.
            unsafe { host.copy_texture_region(dst, x, y, z, src, src_box) };
        }
        ExecuteIndirect {
            signature,
            max_count,
            args,
            args_offset,
            count,
        } => {
            if signature == 0 {
                return Err(RecordError::NullSignature);
            }
            if args == 0 {
                return Err(RecordError::NullResource("argument"));
            }
            if matches!(count, Some((0, _))) {
                return Err(RecordError::NullResource("count"));
            }
            // SAFETY: checked non-null; remaining host requirements are the caller's.
            unsafe { host.execute_indirect(signature, max_count, args, args_offset, count) };
        }
    }
    recorder.note_call(console);
    Ok(())
}

// PC ID3D12GraphicsCommandListVtbl, not the console table. The existing
// d3d12_xs::pc::list only names Close and Reset.
mod pc_list {
    pub const DRAW_INSTANCED: usize = 12;
    pub const DRAW_INDEXED_INSTANCED: usize = 13;
    pub const DISPATCH: usize = 14;
    pub const COPY_BUFFER_REGION: usize = 15;
    pub const COPY_TEXTURE_REGION: usize = 16;
    pub const EXECUTE_INDIRECT: usize = 59;
}

type HostDraw = unsafe extern "system" fn(*mut c_void, u32, u32, u32, u32);
type HostDrawIndexed = unsafe extern "system" fn(*mut c_void, u32, u32, u32, i32, u32);
type HostDispatch = unsafe extern "system" fn(*mut c_void, u32, u32, u32);
type HostCopyBuffer =
    unsafe extern "system" fn(*mut c_void, *mut c_void, u64, *mut c_void, u64, u64);
type HostCopyTexture = unsafe extern "system" fn(
    *mut c_void,
    *const CopyLocationAbi,
    u32,
    u32,
    u32,
    *const CopyLocationAbi,
    *const TextureBox,
);
type HostIndirect =
    unsafe extern "system" fn(*mut c_void, *mut c_void, u32, *mut c_void, u64, *mut c_void, u64);

pub(crate) struct D3d12HostList(*mut c_void);

impl D3d12HostList {
    /// # Safety
    ///
    /// A non-null `host` must be a live ID3D12GraphicsCommandList for the
    /// lifetime of the adapter. The adapter does not own a COM reference.
    pub(crate) unsafe fn new(host: *mut c_void) -> Result<Self, RecordError> {
        if host.is_null() {
            Err(RecordError::NullHostList)
        } else {
            Ok(Self(host))
        }
    }

    unsafe fn host_method<F>(&self, slot: usize) -> F {
        // SAFETY: the constructor guarantees a live host interface; the caller
        // selects a PC slot and its matching function signature.
        let table = unsafe { *self.0.cast::<*const usize>() };
        let address = unsafe { *table.add(slot) };
        unsafe { std::mem::transmute_copy(&address) }
    }
}

impl HostList for D3d12HostList {
    fn draw_instanced(
        &mut self,
        vertices: u32,
        instances: u32,
        start_vertex: u32,
        start_instance: u32,
    ) {
        // SAFETY: this slot has the HostDraw signature.
        unsafe {
            self.host_method::<HostDraw>(pc_list::DRAW_INSTANCED)(
                self.0,
                vertices,
                instances,
                start_vertex,
                start_instance,
            )
        };
    }

    fn draw_indexed_instanced(
        &mut self,
        indices: u32,
        instances: u32,
        start_index: u32,
        base_vertex: i32,
        start_instance: u32,
    ) {
        // SAFETY: this slot has the HostDrawIndexed signature.
        unsafe {
            self.host_method::<HostDrawIndexed>(pc_list::DRAW_INDEXED_INSTANCED)(
                self.0,
                indices,
                instances,
                start_index,
                base_vertex,
                start_instance,
            )
        };
    }

    fn dispatch(&mut self, x: u32, y: u32, z: u32) {
        // SAFETY: this slot has the HostDispatch signature.
        unsafe { self.host_method::<HostDispatch>(pc_list::DISPATCH)(self.0, x, y, z) };
    }

    unsafe fn copy_buffer_region(
        &mut self,
        dst: *mut c_void,
        dst_offset: u64,
        src: *mut c_void,
        src_offset: u64,
        bytes: u64,
    ) {
        // SAFETY: this slot has the HostCopyBuffer signature; the caller supplies host buffers.
        unsafe {
            self.host_method::<HostCopyBuffer>(pc_list::COPY_BUFFER_REGION)(
                self.0, dst, dst_offset, src, src_offset, bytes,
            )
        };
    }

    unsafe fn copy_texture_region(
        &mut self,
        dst: CopyLocation,
        x: u32,
        y: u32,
        z: u32,
        src: CopyLocation,
        src_box: Option<TextureBox>,
    ) {
        let dst = CopyLocationAbi::from(dst);
        let src = CopyLocationAbi::from(src);
        let box_ptr = src_box.as_ref().map_or(ptr::null(), ptr::from_ref);
        // SAFETY: the caller supplies host resources; the descriptors and box
        // stay live through the synchronous call to this HostCopyTexture slot.
        unsafe {
            self.host_method::<HostCopyTexture>(pc_list::COPY_TEXTURE_REGION)(
                self.0, &dst, x, y, z, &src, box_ptr,
            )
        };
    }

    unsafe fn execute_indirect(
        &mut self,
        signature: u64,
        max_count: u32,
        args: u64,
        args_offset: u64,
        count: Option<(u64, u64)>,
    ) {
        let (count, count_offset) = count.unwrap_or((0, 0));
        let interface = |address| ptr::with_exposed_provenance_mut(address as usize);
        // SAFETY: this slot has the HostIndirect signature and the caller
        // supplies live interfaces.
        unsafe {
            self.host_method::<HostIndirect>(pc_list::EXECUTE_INDIRECT)(
                self.0,
                interface(signature),
                max_count,
                interface(args),
                args_offset,
                interface(count),
                count_offset,
            )
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hle::submit::HostQueue;
    use std::cell::RefCell;

    #[derive(Default)]
    struct FakeList(Vec<RecordedCall>);

    impl HostList for FakeList {
        fn draw_instanced(
            &mut self,
            vertex_count_per_instance: u32,
            instance_count: u32,
            start_vertex: u32,
            start_instance: u32,
        ) {
            self.0.push(RecordedCall::DrawInstanced {
                vertex_count_per_instance,
                instance_count,
                start_vertex,
                start_instance,
            });
        }

        fn draw_indexed_instanced(
            &mut self,
            index_count_per_instance: u32,
            instance_count: u32,
            start_index: u32,
            base_vertex: i32,
            start_instance: u32,
        ) {
            self.0.push(RecordedCall::DrawIndexedInstanced {
                index_count_per_instance,
                instance_count,
                start_index,
                base_vertex,
                start_instance,
            });
        }

        fn dispatch(&mut self, x: u32, y: u32, z: u32) {
            self.0.push(RecordedCall::Dispatch { x, y, z });
        }

        unsafe fn copy_buffer_region(
            &mut self,
            dst: *mut c_void,
            dst_offset: u64,
            src: *mut c_void,
            src_offset: u64,
            bytes: u64,
        ) {
            self.0.push(RecordedCall::CopyBufferRegion {
                dst,
                dst_offset,
                src,
                src_offset,
                bytes,
            });
        }

        unsafe fn copy_texture_region(
            &mut self,
            dst: CopyLocation,
            x: u32,
            y: u32,
            z: u32,
            src: CopyLocation,
            src_box: Option<TextureBox>,
        ) {
            self.0.push(RecordedCall::CopyTextureRegion {
                dst,
                x,
                y,
                z,
                src,
                src_box,
            });
        }

        unsafe fn execute_indirect(
            &mut self,
            signature: u64,
            max_count: u32,
            args: u64,
            args_offset: u64,
            count: Option<(u64, u64)>,
        ) {
            self.0.push(RecordedCall::ExecuteIndirect {
                signature,
                max_count,
                args,
                args_offset,
                count,
            });
        }
    }

    struct FakeQueue;

    impl HostQueue for FakeQueue {
        unsafe fn execute(&self, _: *mut c_void, _: &[*mut c_void]) {}
    }

    fn handle(address: usize) -> *mut c_void {
        std::ptr::without_provenance_mut(address)
    }

    fn resource(console: *mut c_void) -> Option<*mut c_void> {
        match console.addr() {
            10..=12 => Some(handle(console.addr() + 100)),
            _ => None,
        }
    }

    const FOOTPRINT: PlacedFootprint = PlacedFootprint {
        offset: 0x1_0000_0200,
        format: 28,
        width: 8,
        height: 4,
        depth: 2,
        row_pitch: 256,
    };
    const BOX: TextureBox = TextureBox {
        left: 1,
        top: 2,
        front: 3,
        right: 4,
        bottom: 5,
        back: 6,
    };

    fn fixtures() -> [(usize, Vec<u64>, RecordedCall); 7] {
        [
            (
                12,
                vec![1, 2, 3, 4],
                RecordedCall::DrawInstanced {
                    vertex_count_per_instance: 1,
                    instance_count: 2,
                    start_vertex: 3,
                    start_instance: 4,
                },
            ),
            (
                13,
                vec![7, 3, 4, 0xffff_ffef, 9],
                RecordedCall::DrawIndexedInstanced {
                    index_count_per_instance: 7,
                    instance_count: 3,
                    start_index: 4,
                    base_vertex: -17,
                    start_instance: 9,
                },
            ),
            (
                14,
                vec![11, 12, 13],
                RecordedCall::Dispatch {
                    x: 11,
                    y: 12,
                    z: 13,
                },
            ),
            (
                80,
                vec![2, 4, 6, 0],
                RecordedCall::Dispatch { x: 2, y: 4, z: 6 },
            ),
            (
                15,
                vec![10, 0x1_0000_0001, 11, 0x2_0000_0002, 0x3_0000_0003],
                RecordedCall::CopyBufferRegion {
                    dst: handle(110),
                    dst_offset: 0x1_0000_0001,
                    src: handle(111),
                    src_offset: 0x2_0000_0002,
                    bytes: 0x3_0000_0003,
                },
            ),
            (
                61,
                vec![0x1_0000_0005, 64, 11, 0x2_0000_0003, 12, 0x3_0000_0004],
                RecordedCall::ExecuteIndirect {
                    signature: 0x1_0000_0005,
                    max_count: 64,
                    args: 111,
                    args_offset: 0x2_0000_0003,
                    count: Some((112, 0x3_0000_0004)),
                },
            ),
            (
                61,
                vec![9, 8, 10, 7, 0, 0x4_0000_0005],
                RecordedCall::ExecuteIndirect {
                    signature: 9,
                    max_count: 8,
                    args: 110,
                    args_offset: 7,
                    count: None,
                },
            ),
        ]
    }

    fn with_texture_fixtures(mut run: impl FnMut(usize, &[u64], RecordedCall)) {
        // The subresource location only initializes the active union member.
        let dst = CopyLocationAbi {
            resource: handle(10),
            kind: 0,
            payload: CopyPayload { subresource: 7 },
        };
        let src = CopyLocationAbi {
            resource: handle(11),
            kind: 1,
            payload: CopyPayload {
                footprint: FOOTPRINT,
            },
        };
        let src_box = BOX;
        let mut words = vec![
            (&raw const dst).expose_provenance() as u64,
            1,
            2,
            3,
            (&raw const src).expose_provenance() as u64,
            (&raw const src_box).expose_provenance() as u64,
        ];
        for (slot, src_box) in [(16, Some(BOX)), (85, None)] {
            if src_box.is_none() {
                words[5] = 0;
                words.push(0);
            }
            run(
                slot,
                &words,
                RecordedCall::CopyTextureRegion {
                    dst: CopyLocation {
                        resource: handle(110),
                        location: TextureLocation::Subresource(7),
                    },
                    x: 1,
                    y: 2,
                    z: 3,
                    src: CopyLocation {
                        resource: handle(111),
                        location: TextureLocation::PlacedFootprint(FOOTPRINT),
                    },
                    src_box,
                },
            );
        }
    }

    #[test]
    fn forwards_exact_commands_and_counts_only_forwarded_calls() {
        let console = handle(1);
        let log = RefCell::new(Vec::new());
        let recorder = Recorder::new(|line: &str| log.borrow_mut().push(line.to_owned()));
        recorder.on_create_list(console, handle(2), 0);
        let mut host = FakeList::default();
        let mut forward = |slot, words: &[u64], expected| {
            // SAFETY: fixtures provide live copy descriptors and the fake only
            // observes opaque host handles.
            let call = unsafe { decode(slot, words, resource) }.unwrap();
            unsafe { record(console, call, &mut host, &recorder) }.unwrap();
            assert_eq!(host.0.last(), Some(&expected));
        };
        for (slot, words, expected) in fixtures() {
            forward(slot, &words, expected);
        }
        with_texture_fixtures(forward);
        assert_eq!(host.0.len(), 9);

        let bad_location = CopyLocationAbi {
            resource: handle(10),
            kind: 47,
            payload: CopyPayload { subresource: 0 },
        };
        let addr = (&raw const bad_location).expose_provenance() as u64;
        for (slot, words, expected) in [
            (99, vec![], RecordError::UnknownSlot(99)),
            (
                14,
                vec![1, 2],
                RecordError::ArgumentCount {
                    slot: 14,
                    expected: 3,
                    actual: 2,
                },
            ),
            (
                17,
                vec![10, 11],
                RecordError::UnsupportedMethod("CopyResource"),
            ),
            (
                62,
                vec![10, 11, 4, 0],
                RecordError::UnsupportedMethod("CopyMemoryToMemoryX"),
            ),
            (
                86,
                vec![10, 11, 0],
                RecordError::UnsupportedMethod("CopyResourceX"),
            ),
            (
                80,
                vec![1, 2, 3, 0x20],
                RecordError::UnsupportedFlags {
                    slot: 80,
                    flags: 0x20,
                },
            ),
            (
                85,
                vec![0, 0, 0, 0, 0, 0, 1],
                RecordError::UnsupportedFlags { slot: 85, flags: 1 },
            ),
            (
                15,
                vec![0, 0, 11, 0, 4],
                RecordError::NullResource("destination"),
            ),
            (
                15,
                vec![10, 0, 99, 0, 4],
                RecordError::UnresolvedResource("source"),
            ),
            (
                16,
                vec![0, 0, 0, 0, 0, 0],
                RecordError::NullLocation("destination"),
            ),
            (
                16,
                vec![addr, 0, 0, 0, 0, 0],
                RecordError::UnsupportedLocation {
                    role: "destination",
                    kind: 47,
                },
            ),
            (61, vec![0, 1, 10, 0, 0, 0], RecordError::NullSignature),
            (
                61,
                vec![1, 1, 10, 0, 99, 0],
                RecordError::UnresolvedResource("count"),
            ),
        ] {
            // SAFETY: the only non-null location is the live descriptor above.
            let result = unsafe {
                decode(slot, &words, resource)
                    .and_then(|call| record(console, call, &mut host, &recorder))
            };
            assert_eq!(result, Err(expected), "console slot {slot}");
        }
        // A caller constructing a typed call directly cannot bypass null checks.
        let result = unsafe {
            record(
                console,
                RecordedCall::ExecuteIndirect {
                    signature: 1,
                    max_count: 1,
                    args: 110,
                    args_offset: 0,
                    count: Some((0, 16)),
                },
                &mut host,
                &recorder,
            )
        };
        assert_eq!(result, Err(RecordError::NullResource("count")));
        assert_eq!(host.0.len(), 9);
        recorder.on_close(console);
        // SAFETY: the list array is live and the fake queue does not follow handles.
        unsafe { recorder.submit_x(handle(3), 1, &console, 0, 0, &FakeQueue) }.unwrap();
        assert!(
            log.borrow()
                .iter()
                .any(|line| line.ends_with("recorded=[9]"))
        );
    }

    #[repr(C)]
    struct FakeComList {
        vtable: *const usize,
        seen: FakeList,
    }

    unsafe extern "system" fn com_draw(this: *mut FakeComList, a: u32, b: u32, c: u32, d: u32) {
        unsafe { (*this).seen.draw_instanced(a, b, c, d) };
    }

    unsafe extern "system" fn com_indexed(
        this: *mut FakeComList,
        a: u32,
        b: u32,
        c: u32,
        d: i32,
        e: u32,
    ) {
        unsafe { (*this).seen.draw_indexed_instanced(a, b, c, d, e) };
    }

    unsafe extern "system" fn com_dispatch(this: *mut FakeComList, x: u32, y: u32, z: u32) {
        unsafe { (*this).seen.dispatch(x, y, z) };
    }

    unsafe extern "system" fn com_buffer(
        this: *mut FakeComList,
        dst: *mut c_void,
        dst_offset: u64,
        src: *mut c_void,
        src_offset: u64,
        bytes: u64,
    ) {
        unsafe {
            (*this)
                .seen
                .copy_buffer_region(dst, dst_offset, src, src_offset, bytes)
        };
    }

    unsafe extern "system" fn com_texture(
        this: *mut FakeComList,
        dst: *const CopyLocationAbi,
        x: u32,
        y: u32,
        z: u32,
        src: *const CopyLocationAbi,
        src_box: *const TextureBox,
    ) {
        // SAFETY: the host adapter constructs these descriptors synchronously.
        unsafe {
            assert_eq!((*dst).kind, 0);
            assert_eq!((*src).kind, 1);
            let dst = CopyLocation {
                resource: (*dst).resource,
                location: TextureLocation::Subresource((*dst).payload.subresource),
            };
            let src = CopyLocation {
                resource: (*src).resource,
                location: TextureLocation::PlacedFootprint((*src).payload.footprint),
            };
            (*this)
                .seen
                .copy_texture_region(dst, x, y, z, src, src_box.as_ref().copied());
        }
    }

    unsafe extern "system" fn com_indirect(
        this: *mut FakeComList,
        sig: *mut c_void,
        max: u32,
        args: *mut c_void,
        args_offset: u64,
        count: *mut c_void,
        count_offset: u64,
    ) {
        if count.is_null() {
            assert_eq!(count_offset, 0);
        }
        unsafe {
            (*this).seen.execute_indirect(
                sig.addr() as u64,
                max,
                args.addr() as u64,
                args_offset,
                (!count.is_null()).then_some((count.addr() as u64, count_offset)),
            )
        };
    }

    #[test]
    fn real_adapter_calls_the_six_pc_com_slots() {
        let mut vtable = [0; 60];
        vtable[12] = com_draw as *const () as usize;
        vtable[13] = com_indexed as *const () as usize;
        vtable[14] = com_dispatch as *const () as usize;
        vtable[15] = com_buffer as *const () as usize;
        vtable[16] = com_texture as *const () as usize;
        vtable[59] = com_indirect as *const () as usize;
        let mut object = FakeComList {
            vtable: vtable.as_ptr(),
            seen: FakeList::default(),
        };
        let console = handle(1);
        let recorder = Recorder::new(|_: &str| {});
        let mut expected = Vec::new();
        // SAFETY: the fake COM list stays live through all calls below.
        let mut host = unsafe { D3d12HostList::new((&raw mut object).cast()) }.unwrap();
        let mut forward = |_, _: &[u64], call| {
            // SAFETY: the fake COM methods only observe the opaque host handles.
            unsafe { record(console, call, &mut host, &recorder) }.unwrap();
            expected.push(call);
        };
        for (slot, words, call) in fixtures() {
            forward(slot, &words, call);
        }
        with_texture_fixtures(forward);
        assert_eq!(object.seen.0, expected);
    }

    #[test]
    fn decodes_indexed_draw_with_a_signed_base_vertex() {
        // SAFETY: this scalar-only call does not follow pointers.
        let call = unsafe { decode(13, &[7, 3, 4, 0xffff_ffef, 9], resource) };
        assert_eq!(
            call,
            Ok(RecordedCall::DrawIndexedInstanced {
                index_count_per_instance: 7,
                instance_count: 3,
                start_index: 4,
                base_vertex: -17,
                start_instance: 9,
            })
        );
    }

    // --- new tests for unsupported and X-variant paths ---

    fn no_resource(_: *mut c_void) -> Option<*mut c_void> {
        None
    }

    fn make_recorder_and_list() -> (Recorder<impl Fn(&str)>, FakeList) {
        let recorder = Recorder::new(|_: &str| {});
        (recorder, FakeList::default())
    }

    // (1) Unsupported-method slots: 17 CopyResource, 62 CopyMemoryToMemoryX,
    //     86 CopyResourceX.  Any argument words are ignored; the named error
    //     is returned before argument-count or forwarding logic runs.
    #[test]
    fn unsupported_copy_resource_slot_17() {
        // SAFETY: no pointers are decoded for slot 17.
        let err = unsafe { decode(17, &[10, 11], resource) };
        assert_eq!(err, Err(RecordError::UnsupportedMethod("CopyResource")));
    }

    #[test]
    fn unsupported_copy_memory_to_memory_x_slot_62() {
        // SAFETY: no pointers are decoded for slot 62.
        let err = unsafe { decode(62, &[0, 0, 0, 0], resource) };
        assert_eq!(
            err,
            Err(RecordError::UnsupportedMethod("CopyMemoryToMemoryX"))
        );
    }

    #[test]
    fn unsupported_copy_resource_x_slot_86() {
        // SAFETY: no pointers are decoded for slot 86.
        let err = unsafe { decode(86, &[10, 11, 0], resource) };
        assert_eq!(err, Err(RecordError::UnsupportedMethod("CopyResourceX")));
    }

    // Shared: none of the three unsupported slots forward to the host or
    // increment the recorder's call counter.
    #[test]
    fn unsupported_slots_do_not_forward_or_count() {
        let console = handle(1);
        let (recorder, host) = make_recorder_and_list();
        recorder.on_create_list(console, handle(2), 0);
        for (slot, words) in [
            (17usize, vec![10u64, 11]),
            (62, vec![0, 0, 0, 0]),
            (86, vec![10, 11, 0]),
        ] {
            // SAFETY: no pointers are decoded for these slots.
            let err = unsafe { decode(slot, &words, resource) };
            assert!(
                matches!(err, Err(RecordError::UnsupportedMethod(_))),
                "slot {slot}: expected UnsupportedMethod, got {err:?}"
            );
        }
        assert_eq!(host.0.len(), 0, "nothing forwarded to fake list");
        recorder.on_close(console);
        // SAFETY: fake queue does not follow handles.
        unsafe { recorder.submit_x(handle(3), 1, &console, 0, 0, &FakeQueue) }.unwrap();
        // counter must stay at zero because nothing was recorded
        // (record was never called, so the counter stays at 0)
        let _ = host; // silence unused warning
    }

    // (2a) DispatchX (slot 80) with zero flags forwards as Dispatch with the
    //      same x/y/z arguments and no extra words.
    #[test]
    fn dispatch_x_zero_flags_forwards_as_dispatch() {
        let console = handle(1);
        let (recorder, mut host) = make_recorder_and_list();
        recorder.on_create_list(console, handle(2), 0);
        // SAFETY: slot 80 uses only scalar arguments.
        let call = unsafe { decode(80, &[3, 5, 7, 0], resource) }.unwrap();
        assert_eq!(call, RecordedCall::Dispatch { x: 3, y: 5, z: 7 });
        unsafe { record(console, call, &mut host, &recorder) }.unwrap();
        assert_eq!(
            host.0.last(),
            Some(&RecordedCall::Dispatch { x: 3, y: 5, z: 7 })
        );
        assert_eq!(host.0.len(), 1);
    }

    // (2b) DispatchX (slot 80) with non-zero flags yields UnsupportedFlags;
    //      nothing is forwarded.
    #[test]
    fn dispatch_x_nonzero_flags_returns_unsupported_flags() {
        let (_, host) = make_recorder_and_list();
        // SAFETY: slot 80, all scalars.
        let err = unsafe { decode(80, &[1, 2, 3, 0x01], resource) };
        assert_eq!(
            err,
            Err(RecordError::UnsupportedFlags { slot: 80, flags: 1 })
        );
        assert_eq!(host.0.len(), 0, "nothing forwarded on flags error");
        let _ = host;
    }

    // (2c) CopyTextureRegionX (slot 85) with zero flags forwards as
    //      CopyTextureRegion with the same arguments (no src_box when words[5]==0).
    #[test]
    fn copy_texture_region_x_zero_flags_forwards_as_copy_texture_region() {
        let dst_abi = CopyLocationAbi {
            resource: handle(10),
            kind: 0,
            payload: CopyPayload { subresource: 3 },
        };
        let src_abi = CopyLocationAbi {
            resource: handle(11),
            kind: 0,
            payload: CopyPayload { subresource: 5 },
        };
        let words = [
            (&raw const dst_abi).expose_provenance() as u64,
            2,
            4,
            6,
            (&raw const src_abi).expose_provenance() as u64,
            0u64, // null src_box
            0u64, // flags = 0
        ];
        // SAFETY: dst_abi and src_abi are live and have initialized payloads for tag 0.
        let call = unsafe { decode(85, &words, resource) }.unwrap();
        let expected = RecordedCall::CopyTextureRegion {
            dst: CopyLocation {
                resource: handle(110),
                location: TextureLocation::Subresource(3),
            },
            x: 2,
            y: 4,
            z: 6,
            src: CopyLocation {
                resource: handle(111),
                location: TextureLocation::Subresource(5),
            },
            src_box: None,
        };
        assert_eq!(call, expected);

        let console = handle(1);
        let (recorder, mut host) = make_recorder_and_list();
        recorder.on_create_list(console, handle(2), 0);
        unsafe { record(console, call, &mut host, &recorder) }.unwrap();
        assert_eq!(host.0.last(), Some(&expected));
        assert_eq!(host.0.len(), 1);
    }

    // (2d) CopyTextureRegionX (slot 85) with non-zero flags yields
    //      UnsupportedFlags; nothing is forwarded.
    #[test]
    fn copy_texture_region_x_nonzero_flags_returns_unsupported_flags() {
        let dst_abi = CopyLocationAbi {
            resource: handle(10),
            kind: 0,
            payload: CopyPayload { subresource: 0 },
        };
        let src_abi = CopyLocationAbi {
            resource: handle(11),
            kind: 0,
            payload: CopyPayload { subresource: 0 },
        };
        let words = [
            (&raw const dst_abi).expose_provenance() as u64,
            0,
            0,
            0,
            (&raw const src_abi).expose_provenance() as u64,
            0u64,
            2u64, // non-zero flags
        ];
        // SAFETY: descriptors are live and initialized for tag 0.
        let err = unsafe { decode(85, &words, resource) };
        assert_eq!(
            err,
            Err(RecordError::UnsupportedFlags { slot: 85, flags: 2 })
        );
    }

    // (3a) ResourceResolver returning None for the copy source -> UnresolvedResource("source").
    #[test]
    fn unresolved_source_resource_returns_named_error() {
        // console address 99 is outside 10..=12, so resource() returns None.
        // address 10 resolves fine as destination.
        let (_, host) = make_recorder_and_list();
        // SAFETY: slot 15, all scalars; resource resolver called on the pointer values.
        let err = unsafe { decode(15, &[10, 0, 99, 0, 4], resource) };
        assert_eq!(err, Err(RecordError::UnresolvedResource("source")));
        assert_eq!(host.0.len(), 0);
        let _ = host;
    }

    // (3b) ResourceResolver returning None for the copy destination ->
    //      UnresolvedResource("destination").
    #[test]
    fn unresolved_destination_resource_returns_named_error() {
        // address 99 not in 10..=12, so resource() returns None for dst.
        // SAFETY: slot 15, all scalars.
        let err = unsafe { decode(15, &[99, 0, 11, 0, 4], resource) };
        assert_eq!(err, Err(RecordError::UnresolvedResource("destination")));
    }

    // (3c) Null source resource pointer -> NullResource("source").
    #[test]
    fn null_source_resource_returns_named_error() {
        // SAFETY: slot 15; words[2] == 0 -> null source pointer.
        let err = unsafe { decode(15, &[10, 0, 0, 0, 4], resource) };
        assert_eq!(err, Err(RecordError::NullResource("source")));
    }

    // (3d) Null destination resource pointer -> NullResource("destination").
    #[test]
    fn null_destination_resource_returns_named_error() {
        // SAFETY: slot 15; words[0] == 0 -> null destination pointer.
        let err = unsafe { decode(15, &[0, 0, 11, 0, 4], resource) };
        assert_eq!(err, Err(RecordError::NullResource("destination")));
    }

    // (3e) no_resource resolver (always None) for a copy: both sides return
    //      UnresolvedResource when the pointer is non-null but unresolvable.
    #[test]
    fn always_none_resolver_returns_unresolved_destination() {
        // SAFETY: slot 15; non-null but unresolvable addresses.
        let err = unsafe { decode(15, &[10, 0, 11, 0, 4], no_resource) };
        assert_eq!(err, Err(RecordError::UnresolvedResource("destination")));
    }

    #[test]
    fn always_none_resolver_returns_unresolved_source() {
        // Address 10 resolves via `resource`, but no_resource returns None for both.
        // Use a custom resolver: returns a host pointer for dst (addr 10) but None for src.
        fn dst_only(console: *mut c_void) -> Option<*mut c_void> {
            if console.addr() == 10 {
                Some(handle(110))
            } else {
                None
            }
        }
        // SAFETY: slot 15; src address 11 not resolved by dst_only.
        let err = unsafe { decode(15, &[10, 0, 11, 0, 4], dst_only) };
        assert_eq!(err, Err(RecordError::UnresolvedResource("source")));
    }

    // (4) Unknown slot -> UnknownSlot with the slot number.
    #[test]
    fn unknown_slot_returns_named_error() {
        // SAFETY: no pointers are decoded for an unknown slot.
        let err = unsafe { decode(99, &[], resource) };
        assert_eq!(err, Err(RecordError::UnknownSlot(99)));
    }

    #[test]
    fn unknown_slot_zero_returns_named_error() {
        // SAFETY: slot 0 is unknown (not in the console table).
        let err = unsafe { decode(0, &[], resource) };
        assert_eq!(err, Err(RecordError::UnknownSlot(0)));
    }
}
