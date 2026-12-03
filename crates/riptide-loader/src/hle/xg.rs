//! `xg_xs.dll`: the console's texture layout library.
//!
//! The title imports `XGSuggestSwizzleMode` and `XGCreateTextureComputer`.
//! Reference: `victory-hle/src/modules/xg.rs:1-609` (public-v082).
//!
//! `XGSuggestSwizzleMode` writes `0x100 | swizzle`; `XGCreateTextureComputer`
//! returns an opaque, reference-counted object with a layout method. The
//! object is real: the title passes the same pointer back and calls its
//! methods, so a null out-pointer is not acceptable.

#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::sync::atomic::{AtomicU32, Ordering};

use riptide_texture::{Dimension, Layout, Swizzle, Texture, TextureDesc};

use super::xasync::{E_INVALIDARG, E_NOTIMPL};
use super::xgameruntime::{HRESULT, S_OK};

const E_FAIL: HRESULT = 0x8000_4005_u32 as i32;

/// `D3D12_RESOURCE_DESC`, whose layout field carries `0x100 | swizzle mode`
/// on the console (1 row major, 0 "pick one").
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ResourceDesc {
    pub dimension: u32,
    pub alignment: u64,
    pub width: u64,
    pub height: u32,
    pub depth_or_array: u16,
    pub mips: u16,
    pub format: u32,
    pub samples: u32,
    pub quality: u32,
    pub layout: u32,
    pub flags: u32,
}
const _: () = assert!(size_of::<ResourceDesc>() == 0x38);

const SWIZZLED: u32 = 0x100;
const ROW_MAJOR: u32 = 1;
const ALLOW_RENDER_TARGET: u32 = 1;
const ALLOW_DEPTH_STENCIL: u32 = 2;
const TEXTURE_1D: u32 = 2;
const TEXTURE_3D: u32 = 4;

/// The mode the console's library picks for a description: linear for 1D,
/// the XOR render and depth modes for targets, else 4 KiB standard.
///
/// This is the translator's documented shortcut (`victory-hle/src/modules/
/// xg.rs:50-68`): it is the older optimal-mode rule, not a claim about the
/// newer `XGSuggestSwizzleMode` heuristic. The return is `0x100 | mode`.
fn suggested(desc: &ResourceDesc) -> Swizzle {
    if desc.dimension == TEXTURE_1D {
        Swizzle::LINEAR
    } else if desc.flags & ALLOW_DEPTH_STENCIL != 0 {
        Swizzle::SW_64KB_Z_X
    } else if desc.flags & ALLOW_RENDER_TARGET != 0 {
        Swizzle::SW_64KB_R_X
    } else {
        Swizzle::SW_4KB_S
    }
}

/// `(desc, flags, out layout)`. The title passes flags 0 and puts the result in
/// the description's layout field.
pub extern "system" fn XGSuggestSwizzleMode(
    desc: *const ResourceDesc,
    _flags: u32,
    out: *mut u32,
) -> HRESULT {
    // SAFETY: the title passes a description and room for the layout (either
    // may be null).
    match unsafe { (desc.as_ref(), out.as_mut()) } {
        (Some(desc), Some(out)) => {
            *out = SWIZZLED | suggested(desc).0;
            S_OK
        }
        _ => E_INVALIDARG,
    }
}

#[repr(C)]
pub struct Computer {
    vtable: &'static Vtable,
    refs: AtomicU32,
    desc: ResourceDesc,
    mips: u32,
    texture: Texture,
}

type This = *mut Computer;

fn computer<'a>(this: This) -> &'a Computer {
    // SAFETY: called from computer methods only, with a live pointer.
    unsafe { &*this }
}

pub extern "system" fn XGCreateTextureComputer(
    desc: *const ResourceDesc,
    out: *mut This,
) -> HRESULT {
    // SAFETY: the title passes a description and room for a pointer.
    let (Some(&desc), false) = (unsafe { desc.as_ref() }, out.is_null()) else {
        return E_INVALIDARG;
    };
    let Some(texture) = texture(&desc) else {
        eprintln!("XG-TEXTURE no layout for desc={desc:?}");
        return E_INVALIDARG;
    };
    let mips = texture.planes[0].layout.mips().len() as u32;
    eprintln!(
        "XG-TEXTURE create width={} height={} format={} layout={:#x} size={} mips={mips}",
        desc.width, desc.height, desc.format, desc.layout, texture.size
    );
    let computer = Box::new(Computer {
        vtable: &VTABLE,
        refs: AtomicU32::new(1),
        desc,
        mips,
        texture,
    });
    // SAFETY: checked non-null.
    unsafe { out.write(Box::into_raw(computer)) };
    S_OK
}

fn texture(desc: &ResourceDesc) -> Option<Texture> {
    let dimension = match desc.dimension {
        TEXTURE_1D => Dimension::Tex1d,
        3 => Dimension::Tex2d,
        TEXTURE_3D => Dimension::Tex3d,
        _ => return None,
    };
    let swizzle = match desc.layout {
        0 => suggested(desc),
        ROW_MAJOR => Swizzle::LINEAR,
        l if l & !0xff == SWIZZLED => Swizzle(l & 0xff),
        _ => return None,
    };
    let texture = Texture::new(&TextureDesc {
        dimension,
        width: u32::try_from(desc.width).ok()?,
        height: desc.height,
        depth_or_array: u32::from(desc.depth_or_array),
        mips: u32::from(desc.mips),
        format: desc.format,
        samples: desc.samples.max(1),
        swizzle,
    })
    .ok()?;
    // The layout struct has room for 15 mips.
    (texture.planes[0].layout.mips().len() <= MIPS).then_some(texture)
}

const MIPS: usize = 15;

/// One mip in the layout the title reads (offsets 0x00, 0x08, 0x10 and 0x1c
/// are read by the title; the rest follow the library's older public shape).
#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct MipOut {
    pub size: u64,
    pub offset: u64,
    pub slice_size: u64,
    pub pitch_texels: u32,
    pub pitch_bytes: u32,
    pub alignment: u32,
    /// Width, height in elements, depth or array size.
    pub padded: [u32; 3],
    pub elements: [u32; 2],
    pub texels: [u32; 2],
    pub depth_or_array: u32,
    pub samples: u32,
    pub swizzle: u32,
    pub bank_rotation: [u64; 2],
    pub slice_depth: u32,
    pub in_tail: u32,
    /// Where a tail mip starts in elements: x bits 0-10, y 11-21.
    pub tail_position: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PlaneOut {
    /// 1 data, 7 depth, 8 stencil (metadata planes are not made).
    pub usage: u32,
    pub size: u64,
    pub slice_size: u64,
    pub offset: u64,
    pub alignment: u64,
    pub element_bytes: u32,
    pub standard_mips: u32,
    pub tail_mips: u32,
    pub mips: [MipOut; MIPS],
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct LayoutOut {
    pub size: u64,
    pub alignment: u64,
    pub mips: u32,
    pub planes: u32,
    pub plane: [PlaneOut; 4],
    pub dimension: u32,
}
const _: () = assert!(size_of::<MipOut>() == 0x70);
const _: () = assert!(size_of::<PlaneOut>() == 0x6c8);
const _: () = assert!(size_of::<LayoutOut>() == 0x1b40);

#[repr(C)]
pub struct PackedMips {
    pub standard: u8,
    pub packed: u8,
    pub tiles: u32,
    pub start: u32,
}

#[repr(C)]
pub struct SubresourceTiling {
    pub width: u32,
    pub height: u16,
    pub depth: u16,
    pub start: u32,
}

const TILE: u64 = 64 << 10;

/// The mode a tail mip is reported in: the 256-byte one of its kind, or the
/// depth mode itself.
fn tail_swizzle(swizzle: Swizzle) -> u32 {
    match swizzle.0 {
        2 | 6 | 10 | 18 | 22 | 26 => Swizzle::SW_256B_D.0,
        23 | 27 => 3,
        24 => swizzle.0,
        _ => Swizzle::SW_256B_S.0,
    }
}

fn mip_out(desc: &ResourceDesc, layout: &Layout, i: usize) -> MipOut {
    let m = &layout.mips()[i];
    let l_desc = layout.desc();
    let bpe = u64::from(l_desc.element_bytes);
    let block = layout.block_dimensions();
    let three_d = desc.dimension == TEXTURE_3D;
    let array = u32::from(desc.depth_or_array).max(1);
    let mut out = MipOut {
        // `m.pitch` is in elements; `Desc::block` is texels per element side.
        pitch_texels: m.pitch * l_desc.block,
        pitch_bytes: m.pitch * l_desc.element_bytes,
        padded: [m.pitch, m.rows, if three_d { m.depth_pitch } else { array }],
        elements: [m.width, m.height],
        texels: [((desc.width >> i) as u32).max(1), (desc.height >> i).max(1)],
        depth_or_array: if three_d { m.depth } else { array },
        samples: l_desc.samples,
        slice_depth: block[2],
        ..MipOut::default()
    };
    let slice = u64::from(m.pitch) * u64::from(m.rows) * bpe;
    let depth = u64::from(if three_d { m.depth_pitch } else { 1 });
    match m.tail {
        None => {
            out.offset = m.offset;
            out.slice_size = slice * u64::from(l_desc.samples);
            out.size = out.slice_size * depth;
            out.alignment = layout.alignment() as u32;
            out.swizzle = l_desc.swizzle.0;
        }
        Some(t) => {
            out.in_tail = 1;
            out.alignment = 256;
            out.swizzle = tail_swizzle(l_desc.swizzle);
            if layout.is_thick() {
                // A 3D tail mip is placed by position, not by offset.
                out.slice_size = layout.alignment() / u64::from(block[2]);
                out.tail_position = t.x | t.y << 11;
            } else {
                out.offset = u64::from(t.offset);
                out.slice_size = slice;
            }
            out.size = out.slice_size * depth;
        }
    }
    out
}

extern "system" fn add_ref(this: This) -> u32 {
    computer(this).refs.fetch_add(1, Ordering::Relaxed) + 1
}

extern "system" fn release(this: This) -> u32 {
    let left = computer(this).refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 {
        // SAFETY: made by Box::into_raw in XGCreateTextureComputer; the last
        // reference is gone.
        drop(unsafe { Box::from_raw(this) });
    }
    left
}

extern "system" fn layout(this: This, out: *mut LayoutOut) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    let c = computer(this);
    // SAFETY: the title passes room for the layout; every field is plain
    // data, so zeroes are a valid start.
    let out = unsafe {
        out.write_bytes(0, 1);
        &mut *out
    };
    out.size = c.texture.size;
    out.alignment = c.texture.alignment;
    out.mips = c.mips;
    out.planes = c.texture.planes.len() as u32;
    out.dimension = c.desc.dimension;
    // The library calls a depth plane "depth" only beside stencil or without
    // mips.
    let depth =
        c.desc.flags & ALLOW_DEPTH_STENCIL != 0 && (c.texture.planes.len() > 1 || c.mips == 1);
    for (plane, p) in out.plane.iter_mut().zip(&c.texture.planes) {
        let l = &p.layout;
        plane.usage = match (p.stencil, depth) {
            (true, _) => 8,
            (false, true) => 7,
            (false, false) => 1,
        };
        plane.size = l.size();
        plane.slice_size = l.slice_size();
        plane.offset = p.offset;
        plane.alignment = l.alignment();
        plane.element_bytes = l.desc().element_bytes;
        plane.standard_mips = l.first_tail_mip();
        plane.tail_mips = c.mips - l.first_tail_mip();
        for (i, mip) in plane.mips.iter_mut().take(l.mips().len()).enumerate() {
            *mip = mip_out(&c.desc, l, i);
        }
    }
    S_OK
}

/// The plane, its mip and array slice for a subresource index, and the tiled
/// and linear byte counts the copy touches.
struct CopyArgs<'a> {
    layout: &'a Layout,
    mip: u32,
    slice: u32,
    tiled: usize,
    linear: usize,
}

fn copy_args(
    c: &Computer,
    plane: u32,
    subresource: u32,
    row: u32,
    depth: u32,
) -> Option<CopyArgs<'_>> {
    let p = c.texture.planes.get(plane as usize)?;
    let l = &p.layout;
    let (mip, slice) = (subresource % c.mips, subresource / c.mips);
    let m = l.mips().get(mip as usize)?;
    let bytes = m.width as usize * l.desc().element_bytes as usize;
    let depths = m.depth as usize;
    let linear = (depths - 1) * depth as usize + (m.height as usize - 1) * row as usize + bytes;
    Some(CopyArgs {
        layout: l,
        mip,
        slice,
        tiled: (p.offset + l.size()) as usize,
        linear,
    })
}

fn result(r: Result<(), riptide_texture::Error>) -> HRESULT {
    match r {
        Ok(()) => S_OK,
        Err(riptide_texture::Error::Unsupported) => E_NOTIMPL,
        Err(_) => E_INVALIDARG,
    }
}

/// `(tiled base, plane, subresource, linear, row pitch, depth pitch)`.
extern "system" fn copy_into(
    this: This,
    tiled: *mut u8,
    plane: u32,
    subresource: u32,
    linear: *const u8,
    row: u32,
    depth: u32,
) -> HRESULT {
    let c = computer(this);
    let Some(a) = copy_args(c, plane, subresource, row, depth) else {
        return E_INVALIDARG;
    };
    if tiled.is_null() || linear.is_null() {
        return E_INVALIDARG;
    }
    let offset = c.texture.planes[plane as usize].offset as usize;
    // SAFETY: the title's memory holds the whole texture and its rows.
    let (tiled, linear) = unsafe {
        (
            std::slice::from_raw_parts_mut(tiled.add(offset), a.tiled - offset),
            std::slice::from_raw_parts(linear, a.linear),
        )
    };
    let r = a
        .layout
        .tile(tiled, a.mip, a.slice, linear, row as usize, depth as usize);
    if r.is_err() {
        eprintln!(
            "XG-TILE into failed desc={:?} subresource={subresource}",
            c.desc
        );
    }
    result(r)
}

/// `(linear, plane, subresource, sample, tiled base, row pitch, depth pitch)`.
#[allow(clippy::too_many_arguments)]
extern "system" fn copy_from(
    this: This,
    linear: *mut u8,
    plane: u32,
    subresource: u32,
    _sample: u32,
    tiled: *const u8,
    row: u32,
    depth: u32,
) -> HRESULT {
    let c = computer(this);
    let Some(a) = copy_args(c, plane, subresource, row, depth) else {
        return E_INVALIDARG;
    };
    if tiled.is_null() || linear.is_null() {
        return E_INVALIDARG;
    }
    let offset = c.texture.planes[plane as usize].offset as usize;
    // SAFETY: the title's memory holds the whole texture and its rows.
    let (tiled, linear) = unsafe {
        (
            std::slice::from_raw_parts(tiled.add(offset), a.tiled - offset),
            std::slice::from_raw_parts_mut(linear, a.linear),
        )
    };
    let r = a
        .layout
        .detile(tiled, a.mip, a.slice, linear, row as usize, depth as usize);
    if r.is_err() {
        eprintln!(
            "XG-TILE from failed desc={:?} subresource={subresource}",
            c.desc
        );
    }
    result(r)
}

/// Slot 0x30 `(plane, mip, x, y, z or slice, sample, bit position)`: an
/// element's byte offset from the texture's start. 0 if outside.
extern "system" fn element_offset(
    this: This,
    plane: u32,
    mip: u32,
    x: u64,
    y: u32,
    z: u32,
    _sample: u32,
    bit: *mut u32,
) -> u64 {
    if !bit.is_null() {
        // SAFETY: the caller passes room for the bit position or null.
        unsafe { bit.write(0) };
    }
    let Some(p) = computer(this).texture.planes.get(plane as usize) else {
        return 0;
    };
    let x = u32::try_from(x).unwrap_or(u32::MAX);
    match p.layout.offset(mip, x, y, z) {
        Ok(at) => p.offset + at,
        Err(e) => {
            eprintln!("XG-TEXEL outside mip={mip} x={x} y={y} z={z}: {e}");
            0
        }
    }
}

/// `(total tiles, packed mips, tile shape in texels, in: room / out: count,
/// first, subresource tilings)`, in 64 KiB tiles of plane 0, for 2D 64 KiB
/// modes only (others fail, as on the console).
extern "system" fn tiling(
    this: This,
    tiles: *mut u32,
    packed: *mut PackedMips,
    shape: *mut [u32; 3],
    count: *mut u32,
    first: u32,
    out: *mut SubresourceTiling,
) -> HRESULT {
    let c = computer(this);
    let l = &c.texture.planes[0].layout;
    if l.alignment() != TILE {
        return E_FAIL;
    }
    if l.is_thick() {
        return E_NOTIMPL;
    }
    let standard = l.first_tail_mip();
    let tail = standard < c.mips;
    let tail_tiles = match standard {
        0 => l.slice_size() / TILE,
        s if s < c.mips => l.mips()[s as usize - 1].offset / TILE,
        _ => 0,
    };
    let block = l.block_dimensions();
    let l_desc = l.desc();
    // SAFETY: each output is null or room for its value; `out` has room for
    // `*count` entries.
    unsafe {
        if let Some(t) = tiles.as_mut() {
            *t = (l.size() / TILE) as u32;
        }
        if let Some(p) = packed.as_mut() {
            *p = PackedMips {
                standard: standard as u8,
                packed: (c.mips - standard) as u8,
                tiles: tail_tiles as u32,
                start: 0,
            };
        }
        if let Some(s) = shape.as_mut() {
            *s = [block[0] * l_desc.block, block[1] * l_desc.block, block[2]];
        }
        if let Some(n) = count.as_mut() {
            let slices = if tail { l.slices().min(2) } else { l.slices() };
            let wanted = (standard * slices).saturating_sub(first).min(*n);
            for i in 0..wanted {
                let (slice, mip) = ((first + i) / standard, (first + i) % standard);
                let m = &l.mips()[mip as usize];
                let entry = if tail && slice > 0 {
                    SubresourceTiling {
                        width: 0,
                        height: 0,
                        depth: 0,
                        start: 0,
                    }
                } else {
                    SubresourceTiling {
                        width: m.pitch / block[0],
                        height: (m.rows / block[1]) as u16,
                        depth: 1,
                        start: ((u64::from(slice) * l.slice_size() + m.offset) / TILE) as u32,
                    }
                };
                out.add(i as usize).write(entry);
            }
            *n = wanted;
        }
    }
    S_OK
}

/// Slots the title does not call yet: size, alignment, offsets, coordinates,
/// view descriptor. Named rather than silently wrong.
extern "system" fn unused(this: This) -> HRESULT {
    eprintln!("XG-UNUSED desc={:?}", computer(this).desc);
    E_NOTIMPL
}

#[repr(C)]
struct Vtable([*const (); 13]);
// SAFETY: function addresses only.
unsafe impl Sync for Vtable {}

static VTABLE: Vtable = Vtable([
    add_ref as *const (),        // 0x00
    release as *const (),        // 0x08
    layout as *const (),         // 0x10
    unused as *const (),         // 0x18 size
    unused as *const (),         // 0x20 alignment
    unused as *const (),         // 0x28 mip offset
    element_offset as *const (), // 0x30
    unused as *const (),         // 0x38 element coordinate
    copy_into as *const (),      // 0x40
    copy_from as *const (),      // 0x48
    tiling as *const (),         // 0x50
    unused as *const (),         // 0x58 view descriptor
    unused as *const (),         // 0x60 tiled resource?
]);

pub fn module() -> super::HleModule {
    super::HleModule {
        dlls: &["xg_xs.dll"],
        exports: vec![
            super::HleExport {
                name: "XGCreateTextureComputer",
                address: XGCreateTextureComputer as *const () as usize,
            },
            super::HleExport {
                name: "XGSuggestSwizzleMode",
                address: XGSuggestSwizzleMode as *const () as usize,
            },
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desc(width: u64, height: u32, mips: u16, format: u32, layout: u32) -> ResourceDesc {
        ResourceDesc {
            dimension: 3,
            alignment: 0,
            width,
            height,
            depth_or_array: 1,
            mips,
            format,
            samples: 1,
            quality: 0,
            layout,
            flags: 0,
        }
    }

    fn slot<T: Copy>(computer: This, index: usize) -> T {
        // SAFETY: the computer is live; T is the slot's function type.
        unsafe { std::mem::transmute_copy(&(*computer).vtable.0[index]) }
    }

    #[test]
    fn suggestions_follow_the_use() {
        let mut out = 0;
        let mut d = desc(256, 256, 1, 98, 0);
        assert_eq!(XGSuggestSwizzleMode(&d, 0, &mut out), S_OK);
        assert_eq!(out, 0x105, "an ordinary 2D texture is 4KB_S");
        d.flags = ALLOW_RENDER_TARGET;
        XGSuggestSwizzleMode(&d, 0, &mut out);
        assert_eq!(out, 0x11b, "a render target is 64KB_R_X");
        d.flags = ALLOW_DEPTH_STENCIL;
        XGSuggestSwizzleMode(&d, 0, &mut out);
        assert_eq!(out, 0x118, "a depth target is 64KB_Z_X");
        d.dimension = TEXTURE_1D;
        XGSuggestSwizzleMode(&d, 0, &mut out);
        assert_eq!(out, 0x100, "a 1D texture is linear");
    }

    #[test]
    fn the_texture_computer_is_a_real_non_null_object() {
        let d = desc(256, 256, 0, 98, 0x10a);
        let mut computer: This = std::ptr::null_mut();
        assert_eq!(XGCreateTextureComputer(&d, &mut computer), S_OK);
        assert!(
            !computer.is_null(),
            "the title stores this pointer and calls it back"
        );

        let layout: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(computer, 2);
        // SAFETY: plain output data, filled by the call.
        let mut out: LayoutOut = unsafe { std::mem::zeroed() };
        assert_eq!(layout(computer, &mut out), S_OK);
        assert_eq!(
            (out.size, out.alignment, out.mips, out.planes),
            (131_072, 65_536, 9, 1),
            "the 256x256 BC7 chain is nine mips in one plane"
        );

        let release: extern "system" fn(This) -> u32 = slot(computer, 1);
        assert_eq!(release(computer), 0, "the last reference frees it");
    }

    #[test]
    fn a_bad_description_is_refused_without_writing_a_pointer() {
        let mut computer: This = std::ptr::null_mut();
        let bad = desc(256, 256, 1, 0, 0x10a);
        assert_eq!(XGCreateTextureComputer(&bad, &mut computer), E_INVALIDARG);
        assert!(computer.is_null());
    }

    #[test]
    fn element_offsets_follow_the_layout() {
        type Offset = extern "system" fn(This, u32, u32, u64, u32, u32, u32, *mut u32) -> u64;
        let mut computer: This = std::ptr::null_mut();
        let d = desc(128, 4, 1, 11, 0x100);
        assert_eq!(XGCreateTextureComputer(&d, &mut computer), S_OK);
        let offset: Offset = slot(computer, 6);
        let mut bit = 7;
        assert_eq!(
            offset(computer, 0, 0, 3, 1, 0, 0, &mut bit),
            (128 + 3) * 8,
            "row 1, element 3 of the 1 KiB rows"
        );
        assert_eq!(bit, 0);
        assert_eq!(
            offset(computer, 0, 0, 128, 0, 0, 0, std::ptr::null_mut()),
            0,
            "outside the texture is 0, not an error code"
        );
        let release: extern "system" fn(This) -> u32 = slot(computer, 1);
        release(computer);
    }

    #[test]
    fn a_linear_pitch_is_reported_in_texels_and_bytes() {
        // 128x4, 8-byte linear format: 128 texels, 1 KiB rows.
        let d = desc(128, 4, 1, 11, 0x100);
        let mut computer: This = std::ptr::null_mut();
        assert_eq!(XGCreateTextureComputer(&d, &mut computer), S_OK);

        // SAFETY: plain output data, filled by the call.
        let mut out: LayoutOut = unsafe { std::mem::zeroed() };
        let layout: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(computer, 2);
        assert_eq!(layout(computer, &mut out), S_OK);
        assert_eq!(
            (
                out.plane[0].mips[0].pitch_texels,
                out.plane[0].mips[0].pitch_bytes
            ),
            (128, 1_024),
            "a linear mip's pitch is its texel count, not the row alignment"
        );

        let release: extern "system" fn(This) -> u32 = slot(computer, 1);
        assert_eq!(release(computer), 0);
    }

    #[test]
    fn layout_copies_and_tiling_are_real() {
        // 256x256 BC7, full chain, 64 KiB display mode.
        let d = desc(256, 256, 0, 98, 0x10a);
        let mut computer: This = std::ptr::null_mut();
        assert_eq!(XGCreateTextureComputer(&d, &mut computer), S_OK);

        // SAFETY: plain data, filled by the call.
        let mut l: Box<LayoutOut> = Box::new(unsafe { std::mem::zeroed() });
        let get: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(computer, 2);
        assert_eq!(get(computer, &mut *l), S_OK);
        let p = &l.plane[0];
        assert_eq!((p.standard_mips, p.tail_mips, p.element_bytes), (1, 8, 16));
        assert_eq!(
            (
                p.mips[0].offset,
                p.mips[0].pitch_texels,
                p.mips[0].pitch_bytes
            ),
            (65_536, 256, 1_024),
            "a BC7 mip is 256 texels wide, 1024 bytes"
        );
        assert_eq!((p.mips[1].offset, p.mips[1].in_tail), (32_768, 1));

        type Into = extern "system" fn(This, *mut u8, u32, u32, *const u8, u32, u32) -> HRESULT;
        type From =
            extern "system" fn(This, *mut u8, u32, u32, u32, *const u8, u32, u32) -> HRESULT;
        let (into, from): (Into, From) = (slot(computer, 8), slot(computer, 9));
        let mut tiled = vec![0u8; l.size as usize];
        for mip in 0..9u32 {
            let m = &p.mips[mip as usize];
            let row = m.elements[0] * 16;
            let rows: Vec<u8> = (0..row * m.elements[1]).map(|i| (i ^ mip) as u8).collect();
            assert_eq!(
                into(computer, tiled.as_mut_ptr(), 0, mip, rows.as_ptr(), row, 0),
                S_OK
            );
            let mut back = vec![0u8; rows.len()];
            assert_eq!(
                from(
                    computer,
                    back.as_mut_ptr(),
                    0,
                    mip,
                    0,
                    tiled.as_ptr(),
                    row,
                    0
                ),
                S_OK
            );
            assert_eq!(back, rows, "mip {mip}");
        }

        type Tiling = extern "system" fn(
            This,
            *mut u32,
            *mut PackedMips,
            *mut [u32; 3],
            *mut u32,
            u32,
            *mut SubresourceTiling,
        ) -> HRESULT;
        let tiling: Tiling = slot(computer, 10);
        let (mut tiles, mut shape, mut n) = (0, [0; 3], 4);
        let mut packed = PackedMips {
            standard: 0,
            packed: 0,
            tiles: 0,
            start: 0,
        };
        let mut subs: Vec<SubresourceTiling> = (0..4)
            .map(|_| SubresourceTiling {
                width: 0,
                height: 0,
                depth: 0,
                start: 0,
            })
            .collect();
        assert_eq!(
            tiling(
                computer,
                &mut tiles,
                &mut packed,
                &mut shape,
                &mut n,
                0,
                subs.as_mut_ptr()
            ),
            S_OK
        );
        assert_eq!(
            (tiles, packed.standard, packed.packed, packed.tiles),
            (2, 1, 8, 1)
        );
        assert_eq!((shape, n, subs[0].start), ([256, 256, 1], 1, 1));

        let release: extern "system" fn(This) -> u32 = slot(computer, 1);
        assert_eq!(release(computer), 0);
    }
}
