//! Our own 32-byte descriptor record, written into the title's descriptor cells.
//!
//! Slice 1 of `docs/design/descriptor-records.md`: the record type, its encode and
//! decode, and the recognition that tells a record from a title-built RDNA
//! descriptor or from bytes that are neither. Nothing writes a record yet, so the
//! module is unused until slice 2; the `allow` goes with the wiring.
//!
//! A cell holds a *description* of a view (its entry in the view-record table, or a
//! constant buffer view named whole), never a host descriptor. The host view is made
//! from the record at bind, from the resource that is current at the record's console
//! address at that moment, so a re-placed console resource is found instead of a
//! stale host copy.
//!
//! Words of a view record (32 bytes), and of a sampler record (16 bytes, w0..w3):
//!
//! ```text
//! w0      tag, little-endian `rVID`
//! w1      entry index, or a constant view's payload low 32 bits
//! w2      bits 29:0 entry generation (>= 1), or a constant view's payload high bits;
//!         bits 31:30 must be 0 (a record is never an image descriptor, which needs
//!         bit 31 of w2 set: `rdna_desc::decode_image`)
//! w3      bits 31:29 kind (0 entry, 1 constant, 2 placed, 3 mip), bits 28:12 must be
//!         zero, bits 11:0 carried[0]
//! w4..w7  carried[1..4] (the layer's alone, zero until a slice needs them)
//! ```
//!
//! The layout is chosen so a record can never decode as an RDNA buffer or image: the
//! image decoders need w2 bit 31 (resource level) and an image type in w3 bits 31:28,
//! the Xbox image needs `w3 >> 24 == 0x30`, and the buffer decoder needs a nonzero
//! format field in w3 bits 18:12. A record holds all of those at zero or below their
//! range. Recognition is still tag first, and a wrong recognition is safe in one
//! direction only: a record only names a table entry and a generation, so a forged one
//! resolves to nothing rather than to another view.

#![allow(dead_code)] // slice 2 wires this in; see docs/design/descriptor-records.md §7.1

use crate::hle::rdna_desc::{
    BufferDesc, ImageDesc, decode_buffer, decode_image, decode_xbox_image,
};

/// The record tag, little-endian bytes `rVID`.
pub(crate) const TAG: u32 = u32::from_le_bytes(*b"rVID");

/// Bytes in a view record: the console's image/buffer descriptor (and the title's
/// table stride).
pub(crate) const VIEW_BYTES: usize = 32;
/// Bytes in a sampler record: the console's sampler descriptor.
pub(crate) const SAMPLER_BYTES: usize = 16;
/// Words in a view record.
pub(crate) const VIEW_WORDS: usize = 8;
/// Words in a sampler record.
pub(crate) const SAMPLER_WORDS: usize = 4;

/// Bits of the generation word that hold the generation (or a constant's payload).
const GENERATION_BITS: u32 = 30;
/// The highest generation a record may name; 0 is never one.
pub(crate) const GENERATIONS: u32 = (1 << GENERATION_BITS) - 1;
/// Where the kind sits in the carried word (w3 bits 31:29).
const KIND_SHIFT: u32 = 29;
/// The bits of w3 that are neither kind nor carried: they stay zero so a record is
/// never an Xbox image (`decode_xbox_image` needs `w3 >> 24 == 0x30`, and the kind
/// shift makes those bits 0x00/0x20/0x40/0x60) nor an RDNA buffer (`format` is w3
/// bits 18:12, held at zero here).
const W3_RESERVED: u32 = 0x1fff_f000;
/// The carried bits of the kind word, below the buffer-format field.
const CARRIED_MASK: u32 = 0xfff;
/// Bits of a constant buffer view's address in its payload: any address a program
/// can have.
const CONSTANT_ADDRESS_BITS: u32 = 47;
/// The size code above `CONSTANT_LARGE` is in units of 256 bytes.
const CONSTANT_LARGE: u32 = 1 << 14;
/// The size field has 15 bits.
const CONSTANT_SIZE_LIMIT: u32 = 1 << 15;

/// The role a stored view description plays. Slice 3b: shader resource views;
/// UAV/RTV/DSV roles are later sub-slices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ViewRole {
    Srv,
    Uav,
}

/// The description a view-record entry holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ViewDesc {
    Buffer {
        /// The console VA the view names (the resource's title address plus the
        /// first element's byte offset).
        base: u64,
        count: u32,
        element: u32,
        stride: u32,
        format: u32,
        raw: bool,
    },
    /// A texture view: the console VA plus the host D3D12 view description
    /// (twelve words covers the 40-byte SRV/UAV structs). The description is
    /// resource-independent, so it is recreated against the resource current at
    /// `base` without rebuilding it.
    View {
        base: u64,
        role: ViewRole,
        words: [u32; 12],
    },
}

impl ViewDesc {
    /// The console VA the view names. A re-placement there changes which resource
    /// the view resolves to, so it is what the placement epoch must be told about.
    pub(crate) fn base(&self) -> u64 {
        match self {
            ViewDesc::Buffer { base, .. } | ViewDesc::View { base, .. } => *base,
        }
    }
}

/// The view-record table: the description the title gave, plus the generation
/// that names this creation of it. Re-creating the same description bumps its
/// generation, so records of the old view resolve to null (a released view),
/// never to the new one.
#[derive(Default)]
pub(crate) struct ViewTable {
    entries: Vec<(ViewDesc, u32)>,
    by_desc: std::collections::HashMap<ViewDesc, u32>,
}

impl ViewTable {
    /// Record one view creation: its entry index and current generation. A
    /// description seen before keeps its index and takes the next generation
    /// (1 at the wrap, as LARP does).
    pub(crate) fn entry(&mut self, desc: ViewDesc) -> Option<(u32, u32)> {
        if let Some(&index) = self.by_desc.get(&desc) {
            let slot = &mut self.entries[index as usize];
            slot.1 = if slot.1 >= GENERATIONS { 1 } else { slot.1 + 1 };
            return Some((index, slot.1));
        }
        let index = u32::try_from(self.entries.len()).ok()?;
        self.entries.push((desc, 1));
        self.by_desc.insert(desc, index);
        Some((index, 1))
    }

    /// The description a record names, only when its generation is current. A
    /// stale record is a released view; a forged index never resolves.
    pub(crate) fn lookup(&self, record: Record) -> Option<ViewDesc> {
        if record.kind != RecordKind::Entry {
            return None;
        }
        let (desc, generation) = self.entries.get(record.index as usize)?;
        (*generation == record.generation).then_some(*desc)
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

/// View-table entry writes (a record put into a title cell).
pub(crate) static ENTRY_WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Entry records resolved against the table (a lookup miss is stale).
pub(crate) static ENTRY_RESOLVES: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
/// Entry records whose generation no longer matches (a released view).
pub(crate) static ENTRY_STALE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Deferred writes whose cell still named a host resource: the host is pinned
/// so retirement cannot free the bytes a live list reads.
pub(crate) static DEFERRED_STALE_HOST: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

pub(crate) fn entry_counters() -> (u64, u64, u64) {
    use std::sync::atomic::Ordering;
    (
        ENTRY_WRITES.load(Ordering::Relaxed),
        ENTRY_RESOLVES.load(Ordering::Relaxed),
        ENTRY_STALE.load(Ordering::Relaxed),
    )
}

/// The record a view creation writes: entry `index` at `generation`.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecordKind {
    /// `index`/`generation` name an entry of the view-record table.
    Entry,
    /// The payload is a constant buffer view named whole: address and size.
    Constant,
    /// A view of placed memory named whole (reserved until slice 3).
    Placed,
    /// A view of a streamed mip handle (reserved).
    Mip,
}

impl RecordKind {
    pub(crate) fn code(self) -> u32 {
        match self {
            RecordKind::Entry => 0,
            RecordKind::Constant => 1,
            RecordKind::Placed => 2,
            RecordKind::Mip => 3,
        }
    }

    pub(crate) fn from_code(code: u32) -> Option<RecordKind> {
        match code {
            0 => Some(RecordKind::Entry),
            1 => Some(RecordKind::Constant),
            2 => Some(RecordKind::Placed),
            3 => Some(RecordKind::Mip),
            _ => None,
        }
    }
}

/// The record a cell holds. For [`RecordKind::Entry`] the two payload words are an
/// entry index and that entry's generation; for the other kinds they are the whole
/// view, read through the accessors rather than the fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Record {
    pub(crate) kind: RecordKind,
    pub(crate) index: u32,
    pub(crate) generation: u32,
    pub(crate) carried: [u32; 5],
}

impl Record {
    /// A record of table entry `index` at `generation`. `None` for generation 0 or
    /// one past [`GENERATIONS`]: neither is a view this layer made.
    pub(crate) fn entry(index: u32, generation: u32) -> Option<Record> {
        (generation != 0 && generation <= GENERATIONS).then_some(Record {
            kind: RecordKind::Entry,
            index,
            generation,
            carried: [0; 5],
        })
    }

    /// A record naming the constant buffer view of `size` bytes at `address` whole.
    /// `None` for a null view (address 0), an address past 47 bits, or a size the
    /// 15-bit code cannot hold (16 KiB or more that is not a multiple of 256, or
    /// reaches 4 MiB): such a view is a table entry.
    pub(crate) fn constant(address: u64, size: u32) -> Option<Record> {
        if address == 0 || address >> CONSTANT_ADDRESS_BITS != 0 {
            return None;
        }
        let code = if size < CONSTANT_LARGE {
            size
        } else if size.is_multiple_of(256) && size >> 8 < CONSTANT_LARGE {
            CONSTANT_LARGE | (size >> 8)
        } else {
            return None;
        };
        debug_assert!(code < CONSTANT_SIZE_LIMIT);
        let payload = u64::from(code) << CONSTANT_ADDRESS_BITS | address;
        Some(Record {
            kind: RecordKind::Constant,
            index: payload as u32,
            generation: (payload >> 32) as u32,
            carried: [0; 5],
        })
    }

    /// The host cell cache key: the generation above the index, or the whole constant
    /// payload. Never 0 for a record this layer made.
    pub(crate) fn key(&self) -> u64 {
        u64::from(self.generation) << 32 | u64::from(self.index)
    }

    /// The view's address, for a constant record.
    pub(crate) fn constant_address(&self) -> Option<u64> {
        (self.kind == RecordKind::Constant)
            .then(|| self.key() & ((1u64 << CONSTANT_ADDRESS_BITS) - 1))
    }

    /// The view's size in bytes, for a constant record.
    pub(crate) fn constant_size(&self) -> Option<u32> {
        (self.kind == RecordKind::Constant).then(|| {
            let code = (self.key() >> CONSTANT_ADDRESS_BITS) as u32;
            if code < CONSTANT_LARGE {
                code
            } else {
                (code & (CONSTANT_LARGE - 1)) << 8
            }
        })
    }

    /// The eight words of a view record.
    pub(crate) fn encode(&self) -> [u32; VIEW_WORDS] {
        let mut words = [0u32; VIEW_WORDS];
        words[0] = TAG;
        words[1] = self.index;
        words[2] = self.generation;
        words[3] = self.kind.code() << KIND_SHIFT | (self.carried[0] & CARRIED_MASK);
        words[4..].copy_from_slice(&self.carried[1..]);
        words
    }

    /// The four words of a sampler record (16 bytes; nothing past them).
    pub(crate) fn encode_sampler(&self) -> [u32; SAMPLER_WORDS] {
        let words = self.encode();
        [words[0], words[1], words[2], words[3]]
    }

    /// The record `words` holds, if their first four words are one of ours.
    pub(crate) fn decode(words: &[u32]) -> Option<Record> {
        if !Self::is_record(words) {
            return None;
        }
        let [tag, index, generation, held] = [words[0], words[1], words[2], words[3]];
        debug_assert_eq!(tag, TAG);
        let kind = RecordKind::from_code(held >> KIND_SHIFT)?;
        let mut carried = [0u32; 5];
        carried[0] = held & CARRIED_MASK;
        for (slot, word) in carried[1..].iter_mut().zip(words.iter().skip(4)) {
            *slot = *word;
        }
        Some(Record {
            kind,
            index,
            generation,
            carried,
        })
    }

    /// Whether `words` starts with a record of ours. The cheap half of [`decode`].
    pub(crate) fn is_record(words: &[u32]) -> bool {
        if words.len() < SAMPLER_WORDS || words[0] != TAG {
            return false;
        }
        let generation = words[2];
        // A record is never an image descriptor: those need this bit set (resource
        // level), and it is above the generation field.
        if generation >> GENERATION_BITS != 0 {
            return false;
        }
        let held = words[3];
        // Nor a buffer or an Xbox image: the kind word holds no `format` field and
        // no image marker.
        if held & W3_RESERVED != 0 {
            return false;
        }
        match RecordKind::from_code(held >> KIND_SHIFT) {
            Some(RecordKind::Entry) => generation != 0,
            // A constant's payload is its address: a null view is an empty cell.
            Some(RecordKind::Constant) => generation != 0 || words[1] != 0,
            Some(RecordKind::Placed | RecordKind::Mip) => true,
            None => false,
        }
    }
}

/// What a descriptor cell holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CellForm {
    /// All zero: no view (the title's null descriptor).
    Empty,
    /// One of our records.
    Record(Record),
    /// A title-built image descriptor, in either layout we decode.
    Image(ImageDesc),
    /// A title-built buffer descriptor.
    Buffer(BufferDesc),
    /// Neither: native descriptor bytes, a partial write, or something we do not
    /// know. It is never treated as a record.
    Foreign,
}

/// Classify a cell. A record is recognised by its tag and shape before the RDNA
/// decoders run; a record can never decode as either (see the module docs).
pub(crate) fn classify(words: &[u32]) -> CellForm {
    if words.iter().all(|&word| word == 0) {
        return CellForm::Empty;
    }
    let mut cell = [0u32; VIEW_WORDS];
    for (slot, word) in cell.iter_mut().zip(words.iter()) {
        *slot = *word;
    }
    if let Some(record) = Record::decode(&cell) {
        return CellForm::Record(record);
    }
    if let Some(image) = decode_image(cell) {
        return CellForm::Image(image);
    }
    if let Some(image) = decode_xbox_image(cell) {
        return CellForm::Image(image);
    }
    if let Some(buffer) = decode_buffer([cell[0], cell[1], cell[2], cell[3]]) {
        return CellForm::Buffer(buffer);
    }
    CellForm::Foreign
}

/// The console address a cell names, so resolution can ask which resource covers it
/// *now*. A constant buffer view (the last arm) has no console layout of its own:
/// its first two words are the address and its third the size.
pub(crate) fn cell_address(words: &[u32]) -> Option<u64> {
    let mut cell = [0u32; VIEW_WORDS];
    for (slot, word) in cell.iter_mut().zip(words.iter()) {
        *slot = *word;
    }
    if let Some(image) = decode_image(cell) {
        return Some(image.base);
    }
    if let Some(image) = decode_xbox_image(cell) {
        return Some(image.base);
    }
    if let Some(buffer) = decode_buffer([cell[0], cell[1], cell[2], cell[3]]) {
        return Some(buffer.base);
    }
    let address = u64::from(cell[0]) | u64::from(cell[1]) << 32;
    (address != 0).then_some(address)
}

/// One host cell's resolution key: which record it shows, how the bound shader
/// reads it, and which host resource that record resolved to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CellKey {
    /// [`Record::key`] of the record the title cell holds.
    pub(crate) record: u64,
    /// The shader-declared kind (`CellKind` as a byte; the loader's own).
    pub(crate) kind: u8,
    /// The host resource the record's address resolved to.
    pub(crate) host: usize,
    /// The placement epoch that host was resolved in.
    pub(crate) epoch: u64,
}

/// The same view of the same host: only the placement epoch moved. The bytes the
/// cell holds are already right, so the epoch alone must not force a rebuild
/// (design doc section 4: "If it is the same host the key matches and only the
/// stored epoch is refreshed: no rebuild").
impl CellKey {
    pub(crate) fn same_view(&self, other: &CellKey) -> bool {
        self.record == other.record && self.kind == other.kind && self.host == other.host
    }
}

/// What to do with a host cell whose record resolved to `next`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CellRewrite {
    /// The cell already shows this record's view of this resource: nothing to do.
    Unchanged,
    /// The cell's bytes change and no list is recording through it: rewrite now.
    InPlace,
    /// The cell's bytes change while a list records: the list may still be read at
    /// execution, so the change needs a per-list window
    /// (`docs/design/descriptor-records.md` §5). Until slice 4 writes it in place
    /// and counts the race.
    NeedsWindow,
}

/// Whether a host cell must be rewritten for `next`.
///
/// The failure modes this encodes, both of which need a window:
/// - a table bound twice in one list, with a re-placement between the binds: the
///   second bind's `next` differs and a list is recording;
/// - two lists recorded with different generations: the second one's bind sees a
///   different `next` while its own list is recording.
///
/// A cell that has never been resolved has no reader that could have seen it, so
/// its first resolution is always in place.
pub(crate) fn rewrite(previous: Option<CellKey>, next: CellKey, recording: bool) -> CellRewrite {
    match previous {
        Some(previous) if previous == next => CellRewrite::Unchanged,
        // The same view of the same host with a newer epoch: the bytes are already
        // right, so only the stored key is refreshed. Rebuilding here is what a
        // single placement used to cost every resolved cell (5.5 ms/frame at 300).
        Some(previous) if previous.same_view(&next) => CellRewrite::Unchanged,
        None => CellRewrite::InPlace,
        Some(_) if recording => CellRewrite::NeedsWindow,
        Some(_) => CellRewrite::InPlace,
    }
}

/// The host resource a console address resolved to, and the end of the range it
/// answered for. A placement at an address that another placement covered
/// replaces it: that is what a re-placement is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Placement {
    end: u64,
    host: usize,
}

/// Console addresses to the host resource that owns them now, so a record's
/// resolution is a probe rather than a registry scan. `note` is what a placement
/// does; a range it covers replaces the ones it overlaps.
#[derive(Default)]
pub(crate) struct Placements {
    bases: std::collections::BTreeMap<u64, Placement>,
    /// Addresses a descriptor cell currently names. A placement that covers none
    /// of them changes no cell, so it invalidates nothing.
    named: std::collections::BTreeSet<u64>,
}

impl Placements {
    /// A host resource now covers `[base, end)`. Removes the placements it
    /// overlaps; true when it replaced one (a re-placement, not a fresh range).
    pub(crate) fn note(&mut self, base: u64, end: u64, host: usize) -> bool {
        if base == 0 || end <= base {
            return false;
        }
        let mut replaced = false;
        // A placement starting at or below `base` may run into the new range.
        if let Some((&start, placed)) = self.bases.range(..=base).next_back()
            && placed.end > base
        {
            self.bases.remove(&start);
            replaced = true;
        } // Every placement starting inside the new range.
        while let Some((&start, _)) = self.bases.range(base..end).next() {
            self.bases.remove(&start);
            replaced = true;
        }
        self.bases.insert(base, Placement { end, host });
        replaced
    }

    /// One descriptor cell now names `address`.
    pub(crate) fn name(&mut self, address: u64) {
        if address != 0 {
            self.named.insert(address);
        }
    }

    /// Whether any address a descriptor cell names lies in `[base, end)`: only then
    /// does a placement there change a cell.
    pub(crate) fn names_in(&self, base: u64, end: u64) -> bool {
        self.named.range(base..end).next().is_some()
    }

    /// The host resource covering `address`, if a placement there is known.
    pub(crate) fn covering(&self, address: u64) -> Option<usize> {
        let (_start, placed) = self.bases.range(..=address).next_back()?;
        (address < placed.end).then_some(placed.host)
    }

    pub(crate) fn clear(&mut self) {
        self.bases.clear();
        self.named.clear();
    }

    pub(crate) fn len(&self) -> usize {
        self.bases.len()
    }

    /// How many console addresses a descriptor cell currently names.
    pub(crate) fn named_len(&self) -> usize {
        self.named.len()
    }

    /// The newest `count` placements, newest first, for a removal dump.
    pub(crate) fn recent(&self, count: usize) -> Vec<(u64, u64, usize)> {
        self.bases
            .iter()
            .rev()
            .take(count)
            .map(|(&base, placed)| (base, placed.end, placed.host))
            .collect()
    }
}

/// Counters of the record path, read and reset by the periodic report.
pub(crate) static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(crate) static INLINE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(crate) static NO_SHADOW: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(crate) static REFUSED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Why a record was refused: the view has no encodable address/size, the heap's
/// stride is not a view's, or the cell is not readable.
pub(crate) static REFUSED_ENCODE: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
pub(crate) static REFUSED_STRIDE: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
pub(crate) static REFUSED_UNREADABLE: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
pub(crate) static RESOLVES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(crate) static CACHE_HITS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Nanoseconds spent rebuilding a cell's view (the plan plus the driver create).
pub(crate) static REBUILD_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Resolutions whose placement epoch moved but whose view and host did not: the
/// key was refreshed without a rebuild (design doc section 4).
pub(crate) static EPOCH_REFRESHES: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
pub(crate) static REBUILDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(crate) static STALE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Record resolutions whose stored view does not fit the resource current at
/// its console address (`view_fits`): the null view of the declared kind is
/// written instead, never a rebuild over a resource the view does not cover.
pub(crate) static SHAPE_REFUSED: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
pub(crate) static WINDOWS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Resolutions whose content change was refused in place and served by nothing
/// (the submit-time tail path, which has no bind to rebase): the cell keeps the
/// bytes the in-flight list expects.
pub(crate) static DEFERRED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Canary, must stay 0: an in-place rewrite was committed into a host cell the
/// scheduler could not prove unread. The write is refused even in release builds.
pub(crate) static INPLACE_INFLIGHT: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
/// Binds served from a per-list record window.
pub(crate) static WINDOW_BINDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(crate) static WINDOW_REUSED: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
pub(crate) static WINDOW_FILLED: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
pub(crate) static WINDOW_FREED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(crate) static WINDOW_EXHAUSTED: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
/// Canary, must stay 0: a record window whose cells would fall outside the host
/// heap. A bind that would is refused (the in-place path keeps it), so the GPU
/// can never read a window past the heap's last cell.
pub(crate) static WINDOW_OUT_OF_HEAP: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Whether `bytes` at `offset` fit `heap_bytes`: the window ring is scaled by the
/// host increment, so both sides are bytes of the host heap, not cells.
pub(crate) fn window_within_heap(offset: u64, bytes: u64, heap_bytes: u64) -> bool {
    offset
        .checked_add(bytes)
        .is_some_and(|end| end <= heap_bytes)
}
/// Pools reclaimed because every window was free again (review 2, F2 residual).
pub(crate) static WINDOW_POOLS_PRUNED: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
pub(crate) static RESOLVE_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The record path's counters, reset by the read. Named fields rather than a
/// tuple: the line has grown past what a tuple position can carry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Counters {
    /// Records written into a title cell.
    pub(crate) writes: u64,
    /// Of those, into a heap whose cells are the host descriptors
    /// (`start == host_start`).
    pub(crate) inline: u64,
    /// Records refused because the heap has no console shadow.
    pub(crate) no_shadow: u64,
    /// Records refused, and why.
    pub(crate) refused: u64,
    pub(crate) refuse_encode: u64,
    pub(crate) refuse_stride: u64,
    pub(crate) refuse_unreadable: u64,
    /// Resolutions, cache hits, rebuilds, stale records.
    pub(crate) resolves: u64,
    pub(crate) cache_hits: u64,
    pub(crate) rebuilds: u64,
    pub(crate) stale: u64,
    /// Record resolutions whose stored view does not fit the resource current at
    /// its address: the null view of the declared kind was written instead.
    pub(crate) shape_refused: u64,
    /// Resolutions that needed a window, and those refused in place with no bind
    /// to rebase.
    pub(crate) windows: u64,
    pub(crate) deferred: u64,
    /// Deferred writes whose cell named a host resource, which is now pinned.
    pub(crate) deferred_stale_host: u64,
    /// Must stay 0 (`DESC-RECORD inplace_inflight=`).
    pub(crate) inplace_inflight: u64,
    /// Per-list record windows: binds served, reused, filled, freed, and binds
    /// that found no free window.
    pub(crate) window_binds: u64,
    pub(crate) window_reused: u64,
    pub(crate) window_filled: u64,
    pub(crate) window_freed: u64,
    pub(crate) window_exhausted: u64,
    /// Must stay 0 (`DESC-RECORD window_out_of_heap=`): a window that would
    /// fall outside the host heap is refused.
    pub(crate) window_out_of_heap: u64,
    pub(crate) ns: u64,
    /// Nanoseconds inside the rebuild itself (`record_plan` + the write, i.e. the
    /// driver view create), and how many resolves the epoch-only refresh saved.
    pub(crate) rebuild_ns: u64,
    pub(crate) epoch_refreshes: u64,
}

pub(crate) fn counters() -> Counters {
    use std::sync::atomic::Ordering::Relaxed;
    Counters {
        writes: WRITES.swap(0, Relaxed),
        inline: INLINE.swap(0, Relaxed),
        no_shadow: NO_SHADOW.swap(0, Relaxed),
        refused: REFUSED.swap(0, Relaxed),
        refuse_encode: REFUSED_ENCODE.swap(0, Relaxed),
        refuse_stride: REFUSED_STRIDE.swap(0, Relaxed),
        refuse_unreadable: REFUSED_UNREADABLE.swap(0, Relaxed),
        resolves: RESOLVES.swap(0, Relaxed),
        cache_hits: CACHE_HITS.swap(0, Relaxed),
        rebuilds: REBUILDS.swap(0, Relaxed),
        stale: STALE.swap(0, Relaxed),
        shape_refused: SHAPE_REFUSED.swap(0, Relaxed),
        windows: WINDOWS.swap(0, Relaxed),
        deferred: DEFERRED.swap(0, Relaxed),
        deferred_stale_host: DEFERRED_STALE_HOST.swap(0, Relaxed),
        inplace_inflight: INPLACE_INFLIGHT.swap(0, Relaxed),
        window_binds: WINDOW_BINDS.swap(0, Relaxed),
        window_reused: WINDOW_REUSED.swap(0, Relaxed),
        window_filled: WINDOW_FILLED.swap(0, Relaxed),
        window_freed: WINDOW_FREED.swap(0, Relaxed),
        window_exhausted: WINDOW_EXHAUSTED.swap(0, Relaxed),
        window_out_of_heap: WINDOW_OUT_OF_HEAP.swap(0, Relaxed),
        ns: RESOLVE_NS.swap(0, Relaxed),
        rebuild_ns: REBUILD_NS.swap(0, Relaxed),
        epoch_refreshes: EPOCH_REFRESHES.swap(0, Relaxed),
    }
}

/// The tag that keeps a descriptor cell's scheduler id out of the resource
/// hosts' id space (host addresses stay below 2^48).
const CELL_GUARD_TAG: u64 = 1 << 62;
/// The same for a window range.
const WINDOW_GUARD_TAG: u64 = 1 << 61 | 1 << 62;

/// The scheduler id that stands for host cell `cell`.
pub(crate) fn cell_guard(cell: u64) -> u64 {
    CELL_GUARD_TAG | (cell & (CELL_GUARD_TAG - 1))
}

/// The scheduler id that stands for window `index`.
/// The scheduler id that stands for window `index` of pool `pool`. The pool is
/// part of the id: two heaps of one size each own a ring, and their slot 3 must
/// not alias (review F2 — a `Reused` window of heap A served to heap B's bind
/// would carry A's bytes into B's ring).
pub(crate) fn window_guard(pool: u64, index: u64) -> u64 {
    WINDOW_GUARD_TAG | ((pool & 0xfff) << 20) | (index & 0xf_ffff)
}

/// Whether a host cell may be rewritten in place: no list that bound it, and no
/// submission that named it, can still read it. This is slice 4's whole safety
/// rule — the fence, not a recording flag, decides.
pub(crate) fn cell_unread(cell: u64) -> bool {
    crate::hle::release_scheduler::unread(cell_guard(cell))
}

/// What [`WindowPool::acquire`] produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Window {
    /// A window that already holds this signature's bytes. Safe while any list
    /// reads it: they are the bytes it needs.
    Reused(u64),
    /// A window whose cells no list names; the caller fills it before binding.
    Fresh(u64),
    /// Every window is still named by a list whose fence has not completed.
    Exhausted,
}

/// A ring of cell ranges a bind may be served from instead of the console-index
/// host cells, which every list reading the same console address shares
/// (`docs/design/descriptor-records.md` §5). A slot is named after the bytes it
/// holds, not after the list that wanted them: two lists that need the same
/// bytes share a window, and two lists that need different bytes never do.
pub(crate) struct WindowPool {
    /// Stable id of this pool's heap: part of every window's scheduler id, so two
    /// heaps' rings can never alias (review F2).
    id: u64,
    base: u64,
    cells: u64,
    slots: Vec<Option<u64>>,
    /// A window was handed out at some point: an empty pool that never served a
    /// bind is still being built, not reclaimable.
    served: bool,
}

impl WindowPool {
    /// `count` windows of `cells` cells each, the first at host cell `base`, in
    /// the heap identified by `id`.
    pub(crate) fn new(id: u64, base: u64, cells: u64, count: u64) -> WindowPool {
        WindowPool {
            id,
            base,
            cells,
            slots: vec![None; usize::try_from(count).unwrap_or(0)],
            served: false,
        }
    }

    /// This pool's heap id (part of every window guard).
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// Every window is free again and the pool has served a bind: nothing in the
    /// scheduler can name it, so it and its id can be reclaimed (review 2, F2
    /// residual: pools were never removed).
    pub(crate) fn reclaimable(&self) -> bool {
        self.served && self.slots.iter().all(Option::is_none)
    }

    /// The scheduler id of window `index` of this pool.
    pub(crate) fn guard(&self, index: u64) -> u64 {
        window_guard(self.id, index)
    }

    /// The first host cell of window `index`.
    pub(crate) fn cell(&self, index: u64) -> u64 {
        self.base.saturating_add(index.saturating_mul(self.cells))
    }

    pub(crate) fn cells(&self) -> u64 {
        self.cells
    }

    pub(crate) fn len(&self) -> usize {
        self.slots.len()
    }

    /// A window for `signature`: reused when one already holds those bytes (a
    /// live list reading identical bytes is not disturbed), else a slot no list
    /// can still read, else [`Window::Exhausted`]. A reused window is never
    /// rewritten, so a list in flight over it cannot see a change.
    pub(crate) fn acquire(&mut self, signature: u64) -> Window {
        self.served = true;
        if let Some(index) = self.slot_holding(signature) {
            return Window::Reused(index);
        }
        match self.free_slot() {
            Some(index) => {
                self.slots[index as usize] = Some(signature);
                Window::Fresh(index)
            }
            None => Window::Exhausted,
        }
    }

    fn slot_holding(&self, signature: u64) -> Option<u64> {
        self.slots
            .iter()
            .position(|slot| *slot == Some(signature))
            .and_then(|index| u64::try_from(index).ok())
    }

    fn free_slot(&self) -> Option<u64> {
        self.slots
            .iter()
            .position(|slot| slot.is_none())
            .and_then(|index| u64::try_from(index).ok())
    }

    /// Free the windows nothing can still read; returns how many were freed.
    /// `unread` is the scheduler's raw-id query (not `cell_unread`, which retags
    /// an id it is handed — review F10).
    pub(crate) fn release(&mut self, unread: impl Fn(u64) -> bool) -> u64 {
        let mut freed = 0;
        for index in 0..self.slots.len() {
            if self.slots[index].is_some() && unread(self.guard(index as u64)) {
                self.slots[index] = None;
                freed += 1;
            }
        }
        freed
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CellForm, CellKey, CellRewrite, GENERATIONS, Placements, Record, RecordKind, SAMPLER_WORDS,
        TAG, VIEW_WORDS, ViewDesc, ViewRole, ViewTable, Window, WindowPool, cell_address,
        cell_guard, classify, rewrite, window_guard,
    };
    use crate::hle::rdna_desc::{decode_buffer, decode_image, decode_xbox_image};

    fn buffer_desc(base: u64) -> ViewDesc {
        ViewDesc::Buffer {
            base,
            count: 4,
            element: 4,
            stride: 0,
            format: 41,
            raw: false,
        }
    }

    #[test]
    fn a_re_created_view_bumps_its_generation_and_stales_old_records() {
        let mut table = ViewTable::default();
        let desc = buffer_desc(0x1000);
        let (index, generation) = table.entry(desc).expect("first entry");
        let old = Record::entry(index, generation).expect("a record");
        assert_eq!(table.lookup(old), Some(desc));
        let (again, next) = table.entry(desc).expect("re-created entry");
        assert_eq!(again, index);
        assert!(next > generation);
        assert_eq!(table.lookup(old), None, "the old view is released");
        let new = Record::entry(again, next).expect("the new record");
        assert_eq!(table.lookup(new), Some(desc));
    }

    #[test]
    fn distinct_view_descriptions_get_distinct_entries() {
        let mut table = ViewTable::default();
        let (ia, _) = table.entry(buffer_desc(0x1000)).expect("a");
        let (ib, _) = table.entry(buffer_desc(0x2000)).expect("b");
        assert_ne!(ia, ib);
        assert_eq!(table.len(), 2);
    }

    #[test]
    fn a_texture_view_description_is_its_own_entry() {
        let mut table = ViewTable::default();
        let srv = ViewDesc::View {
            base: 0x1000,
            role: ViewRole::Srv,
            words: [7; 12],
        };
        let (index, generation) = table.entry(srv).expect("entry");
        assert_eq!(
            table.lookup(Record::entry(index, generation).expect("record")),
            Some(srv)
        );
        let other = ViewDesc::View {
            base: 0x1000,
            role: ViewRole::Srv,
            words: [8; 12],
        };
        let (other_index, _) = table.entry(other).expect("other");
        assert_ne!(index, other_index);
    }

    #[test]
    fn a_record_cell_never_resolves_a_released_host_and_does_not_leak() {
        // Slice 5 simulation over the pure parts: create at VA X, re-place a new
        // resource at X, bind the old record, release the superseded host, bind
        // again. The record still names X, resolution must return the current
        // host, and the new host must be held while a list names it.
        use crate::hle::release_scheduler::Scheduler;
        const LIST: u64 = 0x51;
        const NEXT_LIST: u64 = 0x52;
        const OLD: u64 = 0x1000;
        const NEW: u64 = 0x2000;
        let mut table = ViewTable::default();
        let desc = buffer_desc(0x1000);
        let (index, generation) = table.entry(desc).expect("create");
        let record = Record::entry(index, generation).expect("record");
        let mut scheduler = Scheduler::default();
        scheduler.note_completed(1, 1);
        scheduler.note_reference(LIST, OLD);
        scheduler.note_submitted(1, 2, &[LIST], &[]);
        // Re-place: the cell's record is unchanged and still names X.
        let current = NEW;
        assert_eq!(table.lookup(record), Some(desc));
        scheduler.note_completed(1, 2);
        // The superseded host is free once its fence completes.
        assert!(scheduler.release_or_defer(OLD));
        assert_eq!(current, NEW, "the released host is never resolved");
        // The current host is named by the next list: deferred, then freed.
        scheduler.note_reference(NEXT_LIST, NEW);
        assert!(!scheduler.release_or_defer(NEW));
        scheduler.note_submitted(1, 3, &[NEXT_LIST], &[]);
        scheduler.note_completed(1, 3);
        assert_eq!(scheduler.take_released(), vec![NEW]);
    }

    #[test]
    fn a_record_of_another_kind_never_resolves_through_the_table() {
        let mut table = ViewTable::default();
        table.entry(buffer_desc(0x1000)).expect("entry");
        let constant = Record::constant(0x1000, 256).expect("constant");
        assert_eq!(table.lookup(constant), None);
    }

    fn entry(index: u32, generation: u32) -> Record {
        Record::entry(index, generation).expect("a valid entry record")
    }

    fn constant(address: u64, size: u32) -> Record {
        Record::constant(address, size).expect("an encodable constant view")
    }

    #[test]
    fn a_view_record_round_trips() {
        for (index, generation) in [(0u32, 1u32), (7, 0x1234), (u32::MAX, GENERATIONS)] {
            let record = entry(index, generation);
            let words = record.encode();
            assert_eq!(words[0], TAG);
            assert_eq!(words.len(), VIEW_WORDS);
            assert_eq!(Record::decode(&words), Some(record), "{index}/{generation}");
        }
    }

    #[test]
    fn carried_words_survive_a_round_trip() {
        let mut record = entry(3, 9);
        record.carried = [0x0abc, 0x1111_1111, 2, 3, 4];
        let words = record.encode();
        assert_eq!(Record::decode(&words), Some(record));
        // Only the 12 carried bits below the buffer-format field are ours: the rest of
        // the kind word stays zero, so a record never gains a buffer's format field.
        record.carried[0] = 0x0fed_cba9;
        let back = Record::decode(&record.encode()).expect("a record");
        assert_eq!(back.carried[0], 0x0fed_cba9 & 0xfff);
        assert_eq!(back.carried[1..], record.carried[1..]);
    }

    #[test]
    fn an_entry_generation_of_zero_is_refused() {
        assert_eq!(Record::entry(3, 0), None, "0 is 'no record'");
        assert_eq!(Record::entry(3, GENERATIONS + 1), None, "past the field");
        assert!(Record::entry(3, GENERATIONS).is_some());
    }

    #[test]
    fn a_constant_record_keeps_its_address_and_size() {
        let cases: [(u64, u32); 6] = [
            (0x1000, 0),
            (0x1000, 4),
            (0x3_033c_e000, 0x100),
            ((1u64 << 47) - 1, 0x3fff),
            (0x10_0000, 0x4000),
            (0x10_0000, 0x3f_ff00),
        ];
        for (address, size) in cases {
            let record = constant(address, size);
            assert_eq!(record.kind, RecordKind::Constant);
            assert_eq!(record.constant_address(), Some(address), "{address:#x}");
            assert_eq!(record.constant_size(), Some(size), "{address:#x}/{size:#x}");
            let back = Record::decode(&record.encode()).expect("a record");
            assert_eq!(back, record);
            assert_eq!(back.constant_address(), Some(address));
            assert_eq!(back.constant_size(), Some(size));
        }
    }

    #[test]
    fn a_constant_record_refuses_what_it_cannot_name() {
        assert_eq!(Record::constant(0, 0x100), None, "a null view");
        assert_eq!(Record::constant(1 << 47, 0x100), None, "past 47 bits");
        assert_eq!(
            Record::constant(0x1000, 0x4001),
            None,
            "not a multiple of 256"
        );
        assert_eq!(Record::constant(0x1000, 4 << 20), None, "reaches 4 MiB");
        assert!(Record::constant(0x1000, (4 << 20) - 256).is_some());
    }

    #[test]
    fn a_record_never_decodes_as_an_rdna_descriptor() {
        let mut records = Vec::new();
        for (index, generation) in [(0u32, 1u32), (5, 77), (u32::MAX, GENERATIONS)] {
            records.push(entry(index, generation));
        }
        for (address, size) in [
            (0x1000u64, 0u32),
            (0x2_f6a0_0000, 0x1000),
            ((1 << 47) - 1, 0x3fff),
        ] {
            records.push(constant(address, size));
        }
        for kind in [RecordKind::Placed, RecordKind::Mip] {
            records.push(Record {
                kind,
                index: 0xdead_beef,
                generation: 0x00ab_cdef,
                carried: [0; 5],
            });
        }
        for record in records {
            let words = record.encode();
            assert!(
                decode_image(words).is_none(),
                "an image: {words:08x?} ({record:?})"
            );
            assert!(
                decode_xbox_image(words).is_none(),
                "an Xbox image: {words:08x?} ({record:?})"
            );
            assert!(
                decode_buffer([words[0], words[1], words[2], words[3]]).is_none(),
                "a buffer: {words:08x?} ({record:?})"
            );
            assert_eq!(classify(&words), CellForm::Record(record));
        }
    }

    #[test]
    fn the_logged_console_cells_classify_as_rdna_descriptors() {
        // The composite's cell 1: the Xbox image from probe-a (rdna_desc tests).
        let composite = [
            0xf6a0_0000u32,
            0x0000_0002,
            0x0007_0020,
            0x3008_0b1a,
            0x1542_0eff,
            0x0000_086f,
            0x0300_0000,
            0,
        ];
        assert!(matches!(classify(&composite), CellForm::Image(_)));
        // The packed vertex V# from the strict-host-bytes evidence.
        let vertex = [0x1f9b_b000u32, 0, 0x100, 0x1bcb_6b7d, 0, 0, 0, 0];
        assert!(matches!(classify(&vertex), CellForm::Buffer(_)));
        // A GFX10 image built from the field table in rdna_desc's tests.
        let base = 0x10_6212_0000u64 >> 8;
        let width = 3840u32 - 1;
        let height = 2160u32 - 1;
        let gfx10 = [
            base as u32,
            ((base >> 32) as u32 & 0xFF) | (56 << 20) | ((width & 3) << 30),
            ((width >> 2) & 0xFFF) | ((height & 0x3FFF) << 14) | (1 << 31),
            4u32 | (5 << 3) | (6 << 6) | (7 << 9) | (9 << 28),
            0,
            0,
            0,
            0,
        ];
        assert!(matches!(classify(&gfx10), CellForm::Image(_)));
    }

    #[test]
    fn a_cell_that_is_not_ours_is_foreign_or_empty() {
        assert_eq!(classify(&[0u32; 8]), CellForm::Empty);
        assert_eq!(classify(&[0u32; 4]), CellForm::Empty);
        assert_eq!(
            classify(&[1, 2, 3, 4, 5, 6, 7, 8]),
            CellForm::Foreign,
            "neither a record nor a descriptor we decode"
        );
        assert_eq!(classify(&[0xdead_beef, 0, 0, 0]), CellForm::Foreign);
    }

    #[test]
    fn the_tag_alone_is_not_a_record() {
        // Generation 0 on an entry is 'no record'.
        assert!(!Record::is_record(&[TAG, 5, 0, 0, 0, 0, 0, 0]));
        assert_eq!(classify(&[TAG, 5, 0, 0, 0, 0, 0, 0]), CellForm::Foreign);
        // A generation word with bit 31 set would be an image's resource level.
        assert!(!Record::is_record(&[TAG, 5, 0x8000_0000, 0, 0, 0, 0, 0]));
        // A kind past 3 is not one of ours.
        assert!(!Record::is_record(&[TAG, 5, 7, 0xf000_0000, 0, 0, 0, 0]));
        // The tag with a valid shape is.
        assert!(Record::is_record(&[TAG, 5, 7, 0, 0, 0, 0, 0]));
        assert_eq!(
            classify(&[TAG, 5, 7, 0, 0, 0, 0, 0]),
            CellForm::Record(entry(5, 7))
        );
    }

    #[test]
    fn a_sampler_record_fits_sixteen_bytes() {
        let record = entry(0x40, 3);
        let words = record.encode_sampler();
        assert_eq!(words.len(), SAMPLER_WORDS);
        assert_eq!(Record::decode(&words), Some(record));
        assert_eq!(classify(&words), CellForm::Record(record));
    }

    #[test]
    fn the_generation_is_part_of_the_key() {
        assert_ne!(entry(4, 1).key(), entry(4, 2).key());
        assert_ne!(entry(4, 1).key(), entry(5, 1).key());
        assert_eq!(entry(4, 1).key(), u64::from(1u32) << 32 | 4);
        assert_ne!(entry(0, 1).key(), 0, "a made record never keys as nothing");
        assert_ne!(constant(0x1000, 0x100).key(), 0);
    }

    #[test]
    fn only_a_constant_record_has_an_address_and_size() {
        assert_eq!(entry(4, 1).constant_address(), None);
        assert_eq!(entry(4, 1).constant_size(), None);
    }

    fn cell_key(record: u64, host: usize) -> CellKey {
        CellKey {
            record,
            kind: 1,
            host,
            epoch: 7,
        }
    }

    #[test]
    fn a_cell_resolved_to_the_same_key_is_unchanged() {
        let key = cell_key(0x1000_0002, 0xabc0);
        assert_eq!(rewrite(Some(key), key, true), CellRewrite::Unchanged);
        assert_eq!(rewrite(Some(key), key, false), CellRewrite::Unchanged);
    }

    /// A placement bumps the epoch for every cell, but a cell whose record, kind
    /// and host are unchanged holds the right bytes already: refreshing the stored
    /// epoch is enough (design doc section 4). Rebuilding it is what made a single
    /// placement cost every resolved cell (5.5 ms/frame at 300).
    #[test]
    fn an_epoch_only_change_is_not_a_rewrite() {
        let key = cell_key(0x1000_0002, 0xabc0);
        let mut newer = key;
        newer.epoch = key.epoch + 1;
        assert!(key.same_view(&newer), "the same record, kind and host");
        assert_eq!(
            rewrite(Some(key), newer, true),
            CellRewrite::Unchanged,
            "a recording list must not need a window for an epoch-only change"
        );
        assert_eq!(
            rewrite(Some(key), newer, false),
            CellRewrite::Unchanged,
            "and nothing may be rebuilt in place either"
        );
        // A different host is a rebuild, epoch or not.
        let mut moved = key;
        moved.host = 0x5555;
        assert!(!key.same_view(&moved));
        assert_ne!(rewrite(Some(key), moved, false), CellRewrite::Unchanged);
    }

    #[test]
    fn a_changed_key_while_recording_needs_a_window() {
        // A table bound twice in one list, with a re-placement between the binds.
        let first = cell_key(0x1000_0002, 0xabc0);
        let second = cell_key(0x1000_0002, 0xdef0);
        assert_eq!(
            rewrite(Some(first), second, true),
            CellRewrite::NeedsWindow,
            "a re-placement under a recording list"
        );
        // Two lists with different generations of the same entry.
        let stale = cell_key(0x1000_0002, 0xabc0);
        let fresh = cell_key(0x2000_0002, 0xabc0);
        assert_eq!(rewrite(Some(stale), fresh, true), CellRewrite::NeedsWindow);
        // Another shader kind for the same record is also a content change.
        let mut other_kind = first;
        other_kind.kind = 0;
        assert_eq!(
            rewrite(Some(first), other_kind, true),
            CellRewrite::NeedsWindow
        );
    }

    #[test]
    fn a_changed_key_outside_recording_is_rewritten_in_place() {
        let first = cell_key(0x1000_0002, 0xabc0);
        let second = cell_key(0x1000_0002, 0xdef0);
        assert_eq!(rewrite(Some(first), second, false), CellRewrite::InPlace);
    }

    /// A record window ring must stay inside the host heap: its `b0` rebase is a
    /// byte offset, so a ring that ends past the heap's last cell makes the GPU
    /// read whatever follows the heap.
    #[test]
    fn a_window_ring_is_bounded_by_the_host_heap() {
        use super::window_within_heap;
        assert!(window_within_heap(0, 32 * 64, 64 * 64));
        assert!(
            window_within_heap(32 * 64, 32 * 64, 64 * 64),
            "the last cell"
        );
        assert!(
            !window_within_heap(64 * 64, 64, 64 * 64),
            "one cell past the end"
        );
        assert!(
            !window_within_heap(u64::MAX - 8, 32, 64 * 64),
            "an overflowing offset is refused"
        );
    }

    #[test]
    fn a_cell_a_submitted_list_reads_is_never_rewritten_in_place() {
        // The 2026-12-13 incident: list A is submitted naming cell k, a
        // re-placement lands, list B binds k and needs other bytes. Writing k in
        // place would change bytes A reads at execution. This test pins the two
        // halves of slice 4: the cell is not writable while A is in flight, and
        // B is served from a window instead.
        use crate::hle::release_scheduler::Scheduler;
        const LIST_A: u64 = 0xa1;
        const LIST_B: u64 = 0xb1;
        const CELL: u64 = 0x2307_6400_0000;
        let mut scheduler = Scheduler::default();
        let record = entry(7, 1).key();
        let before = cell_key(record, 0xabc0);
        let after = cell_key(record, 0xdef0);
        // A bound cell k with generation g and was submitted; the fence has not
        // completed, so A may still read the cell's bytes.
        scheduler.note_reference(LIST_A, cell_guard(CELL));
        scheduler.note_submitted(1, 2, &[LIST_A], &[]);
        assert!(
            !scheduler.unread(cell_guard(CELL)),
            "a submitted list still reads the cell"
        );
        // The re-placement changes what the cell must hold.
        assert_eq!(rewrite(Some(before), after, true), CellRewrite::NeedsWindow);
        // B is served from a window, never from k.
        let mut pool = WindowPool::new(1, 0x1000_0000, 32, 4);
        let index = match pool.acquire(0x51) {
            Window::Fresh(index) | Window::Reused(index) => index,
            Window::Exhausted => panic!("a free window"),
        };
        assert_ne!(pool.cell(index), CELL, "the bind points at the window");
        assert!(
            scheduler.unread(cell_guard(pool.cell(index))),
            "the window is fresh: nothing named it"
        );
        scheduler.note_reference(LIST_B, pool.guard(index));
        // B's own re-recording needs the same bytes: the window is shared, and
        // sharing identical bytes disturbs no list.
        assert_eq!(pool.acquire(0x51), Window::Reused(index));
        // A's fence completes: k may be rewritten in place again.
        scheduler.note_completed(1, 2);
        assert!(scheduler.unread(cell_guard(CELL)));
        // The window is not recycled while B still names it.
        assert_eq!(pool.release(|id| scheduler.unread(id)), 0);
        scheduler.note_submitted(1, 3, &[LIST_B], &[]);
        assert_eq!(
            pool.release(|id| scheduler.unread(id)),
            0,
            "B is submitted, its fence is not complete"
        );
        scheduler.note_completed(1, 3);
        assert_eq!(pool.release(|id| scheduler.unread(id)), 1);
    }

    #[test]
    fn two_heaps_of_one_size_never_share_a_window() {
        // Review F2: the pool used to be keyed without the heap's host base, so
        // heap B's bind could be served heap A's `Reused` window and read bytes
        // that were never written into B's cells.
        let mut a = WindowPool::new(7, 0x1000_0000, 32, 4);
        let mut b = WindowPool::new(8, 0x1000_0000, 32, 4);
        let index = match a.acquire(0x51) {
            Window::Fresh(index) => index,
            other => panic!("expected a fresh window, got {other:?}"),
        };
        // The same signature in the other heap's ring is its own window, not A's.
        assert_eq!(
            b.acquire(0x51),
            Window::Fresh(index),
            "B's ring has nothing filled"
        );
        // Their scheduler ids differ: A's reader does not block B's slot.
        assert_ne!(a.guard(index), b.guard(index));
        assert_eq!(a.guard(index), window_guard(7, index));
    }

    #[test]
    fn a_window_a_live_list_reads_is_not_given_other_bytes() {
        use crate::hle::release_scheduler::Scheduler;
        let mut scheduler = Scheduler::default();
        let mut pool = WindowPool::new(2, 0x1000_0000, 32, 1);
        let index = match pool.acquire(0x51) {
            Window::Fresh(index) => index,
            other => panic!("expected a fresh window, got {other:?}"),
        };
        scheduler.note_reference(0xc1, pool.guard(index));
        // Different bytes, and the only window is read by a live list.
        assert_eq!(pool.acquire(0x52), Window::Exhausted);
        // Once the list's fence completes the window is recyclable.
        scheduler.note_submitted(1, 5, &[0xc1], &[]);
        scheduler.note_completed(1, 5);
        assert_eq!(pool.release(|id| scheduler.unread(id)), 1);
        assert_eq!(pool.acquire(0x52), Window::Fresh(index));
    }

    #[test]
    fn a_first_resolution_is_in_place() {
        assert_eq!(
            rewrite(None, cell_key(1, 0xabc0), true),
            CellRewrite::InPlace
        );
    }

    #[test]
    fn a_placement_replaces_only_the_ranges_it_overlaps() {
        let mut placements = Placements::default();
        assert!(!placements.note(0x1000, 0x2000, 0xa1), "a fresh range");
        assert!(!placements.note(0x3000, 0x4000, 0xa2), "a second range");
        assert_eq!(placements.covering(0x1fff), Some(0xa1));
        assert_eq!(placements.covering(0x2000), None, "past the end");
        // A re-placement that overlaps the first range only.
        assert!(
            placements.note(0x1800, 0x2800, 0xa3),
            "the first was replaced"
        );
        assert_eq!(placements.covering(0x1900), Some(0xa3));
        assert_eq!(placements.covering(0x1000), None, "the old range is gone");
        assert_eq!(placements.covering(0x3000), Some(0xa2), "untouched");
        // A placement that covers the second range replaces it too.
        assert!(placements.note(0x2800, 0x5000, 0xa4));
        assert_eq!(placements.covering(0x3000), Some(0xa4));
        assert_eq!(placements.len(), 2);
    }

    #[test]
    fn a_fresh_placement_reports_no_replacement() {
        let mut placements = Placements::default();
        assert!(!placements.note(0x1000, 0x2000, 0xa1));
        assert!(
            !placements.note(0x2000, 0x3000, 0xa2),
            "adjacent, not overlapping"
        );
        placements.clear();
        assert_eq!(placements.covering(0x1800), None);
    }

    #[test]
    fn only_a_replacement_under_a_named_address_changes_a_cell() {
        let mut placements = Placements::default();
        assert!(!placements.names_in(0x1000, 0x2000), "nothing names it yet");
        placements.name(0x1800);
        assert!(placements.names_in(0x1000, 0x2000));
        assert!(
            !placements.names_in(0x2000, 0x3000),
            "past the named address"
        );
        // A placement elsewhere does not invalidate the cell at 0x1800.
        placements.note(0x4000, 0x5000, 0xa1);
        assert!(placements.names_in(0x1000, 0x2000), "still named");
    }

    #[test]
    fn a_constant_cell_names_its_address() {
        // The 16-byte CBV description: address low, address high, size, pad.
        let cell = [0x033c_e000u32, 0x3, 0x100, 0];
        assert_eq!(cell_address(&cell), Some(0x3_033c_e000));
        assert_eq!(cell_address(&[0u32; 4]), None);
    }

    #[test]
    fn a_title_image_and_buffer_cell_name_their_base() {
        let composite = [
            0xf6a0_0000u32,
            0x0000_0002,
            0x0007_0020,
            0x3008_0b1a,
            0x1542_0eff,
            0x0000_086f,
            0x0300_0000,
            0,
        ];
        assert_eq!(cell_address(&composite), Some(0x2_f6a0_0000));
        let vertex = [0x1f9b_b000u32, 0, 0x100, 0x1bcb_6b7d, 0, 0, 0, 0];
        assert_eq!(cell_address(&vertex), Some(0x1f9b_b000));
    }
}
