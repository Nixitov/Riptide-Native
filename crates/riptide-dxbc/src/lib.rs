//! Read and repack DXBC containers without running a DXIL bitcode reader.
//!
//! All ranges and error offsets are relative to the start of the input. The
//! parser reads the 16-byte DXBC digest but does not verify the checksum.
#![forbid(unsafe_code)]

pub mod psv0;
pub mod scan;

mod checksum;
mod repack;

pub use repack::ReplaceError;

use std::fmt;
use std::ops::Range;

const HEADER_SIZE: usize = 32;
const CHECKSUM_END: usize = 20;
const PART_HEADER_SIZE: usize = 8;
const PROGRAM_HEADER_SIZE: usize = 24;
const BITCODE_HEADER_OFFSET: usize = 8;
const BITCODE_MAGIC: [u8; 4] = *b"BC\xc0\xde";
const XDAT_HEADER_SIZE: usize = 12;
const XDAT_ENTRY_SIZE: usize = 12;
const XDAT_PROGRAM_KIND: u32 = 0x07;
const XBOP_KIND: u32 = 0x0a;

#[derive(Debug)]
pub struct Container {
    /// Unverified digest from the container header.
    pub digest: [u8; 16],
    pub version: (u16, u16),
    pub size: usize,
    /// Parts in offset-table order.
    pub parts: Vec<Part>,
    pub program_version: u32,
    pub dxil_version: u32,
    pub bitcode_range: Range<usize>,
    pub xdat: Option<Xdat>,
    /// Full indexed compiler options record, including its `xbop` tag.
    pub xbop: Option<Range<usize>>,
    bytes: Vec<u8>,
}

#[derive(Debug)]
pub struct Part {
    pub fourcc: [u8; 4],
    pub header_offset: usize,
    pub data_range: Range<usize>,
}

#[derive(Debug)]
pub struct Xdat {
    /// From the `XDAT` tag to the start of the bitcode.
    pub prefix_range: Range<usize>,
    /// Uninterpreted third word of the XDAT header.
    pub header_word: u32,
    pub entries: Vec<XdatEntry>,
}

#[derive(Debug)]
pub struct XdatEntry {
    pub kind: u32,
    pub data_range: Range<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseError {
    pub kind: ErrorKind,
    /// Byte position of the invalid field or first missing byte.
    pub offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ErrorKind {
    Capacity,
    Truncated,
    ContainerMagic,
    ContainerSize,
    PartCount,
    PartOffset,
    PartSize,
    PartOverlap,
    MissingDxil,
    DuplicateDxil,
    ProgramMagic,
    ProgramSize,
    BitcodeOffset,
    BitcodeSize,
    BitcodeMagic,
    XdatMagic,
    XdatCount,
    XdatEntryOffset,
    XdatEntrySize,
    XdatEntryOverlap,
    XbopOffset,
    XbopSize,
    XbopMagic,
    DuplicateXbop,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} at byte {:#x}", self.kind, self.offset)
    }
}

impl std::error::Error for ParseError {}

/// The stored checksum does not match the DXC retail checksum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChecksumMismatch {
    pub stored: [u8; 16],
    pub computed: [u8; 16],
}

impl fmt::Display for ChecksumMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DXBC retail checksum mismatch")
    }
}

impl std::error::Error for ChecksumMismatch {}

impl ErrorKind {
    fn at(self, offset: usize) -> ParseError {
        ParseError { kind: self, offset }
    }
}

type ConsoleExtras = (Option<Xdat>, Option<Range<usize>>);

impl Container {
    /// Parse the container at the start of `bytes`. Ignore bytes after its
    /// declared size. PC DXIL has no XDAT prefix or indexed `xbop` record.
    pub fn parse(bytes: &[u8]) -> Result<Self, ParseError> {
        use ErrorKind::*;

        let (bytes, parts) = parse_layout(bytes)?;
        let size = bytes.len();

        let mut programs = parts.iter().filter(|p| p.fourcc == *b"DXIL");
        let dxil = programs.next().ok_or_else(|| MissingDxil.at(28))?;
        if let Some(duplicate) = programs.next() {
            return Err(DuplicateDxil.at(duplicate.header_offset));
        }
        let base = dxil.data_range.start;
        if dxil.data_range.len() < PROGRAM_HEADER_SIZE {
            return Err(Truncated.at(dxil.data_range.end));
        }
        let program_size = (word(bytes, base + 4)? as usize)
            .checked_mul(4)
            .filter(|size| (PROGRAM_HEADER_SIZE..=dxil.data_range.len()).contains(size))
            .ok_or_else(|| ProgramSize.at(base + 4))?;
        let program_end = base + program_size;
        if field::<4>(bytes, base + BITCODE_HEADER_OFFSET)? != *b"DXIL" {
            return Err(ProgramMagic.at(base + BITCODE_HEADER_OFFSET));
        }
        let offset = word(bytes, base + 16)? as usize;
        if !(PROGRAM_HEADER_SIZE - BITCODE_HEADER_OFFSET..=program_size - BITCODE_HEADER_OFFSET)
            .contains(&offset)
        {
            return Err(BitcodeOffset.at(base + 16));
        }
        let start = base + BITCODE_HEADER_OFFSET + offset;
        let len = word(bytes, base + 20)? as usize;
        if !(BITCODE_MAGIC.len()..=program_end - start).contains(&len) {
            return Err(BitcodeSize.at(base + 20));
        }
        let bitcode_range = start..start + len;
        if field::<4>(bytes, start)? != BITCODE_MAGIC {
            return Err(BitcodeMagic.at(start));
        }

        let (xdat, xbop) = parse_xdat(bytes, base, &bitcode_range, program_end)?;
        let mut original = Vec::new();
        original
            .try_reserve_exact(size)
            .map_err(|_| Capacity.at(24))?;
        original.extend_from_slice(bytes);
        Ok(Self {
            digest: field(bytes, 4)?,
            version: (
                u16::from_le_bytes(field(bytes, 20)?),
                u16::from_le_bytes(field(bytes, 22)?),
            ),
            size,
            program_version: word(bytes, base)?,
            dxil_version: word(bytes, base + 12)?,
            parts,
            bitcode_range,
            xdat,
            xbop,
            bytes: original,
        })
    }

    /// Read only the part layout, even if a part's contents are invalid.
    /// The same bounds as `parse` apply to the header, table and part ranges.
    pub fn parse_parts(bytes: &[u8]) -> Result<Vec<Part>, ParseError> {
        parse_layout(bytes).map(|(_, parts)| parts)
    }

    /// Compute the DXC retail checksum without parsing any parts. Pass exactly
    /// the declared container bytes. Returns `None` if the header is too short.
    pub fn retail_checksum(bytes: &[u8]) -> Option<[u8; 16]> {
        (bytes.len() >= HEADER_SIZE).then(|| checksum::retail(&bytes[CHECKSUM_END..]))
    }

    /// Check the original bytes with DXC's retail checksum. `parse` does not
    /// call this method: console containers may use a different checksum.
    pub fn verify_checksum(&self) -> Result<(), ChecksumMismatch> {
        let mut stored = [0; 16];
        stored.copy_from_slice(&self.bytes[4..CHECKSUM_END]);
        let computed = checksum::retail(&self.bytes[CHECKSUM_END..]);
        if stored == computed {
            Ok(())
        } else {
            Err(ChecksumMismatch { stored, computed })
        }
    }

    /// Copy the original declared bytes, without checking or updating the checksum.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.bytes.clone()
    }
}

fn parse_layout(bytes: &[u8]) -> Result<(&[u8], Vec<Part>), ParseError> {
    use ErrorKind::*;

    if field::<4>(bytes, 0)? != *b"DXBC" {
        return Err(ContainerMagic.at(0));
    }
    if bytes.len() < HEADER_SIZE {
        return Err(Truncated.at(bytes.len()));
    }
    let size = word(bytes, 24)? as usize;
    if !(HEADER_SIZE..=bytes.len()).contains(&size) {
        return Err(ContainerSize.at(24));
    }
    let bytes = &bytes[..size];
    let count = word(bytes, 28)? as usize;
    if count == 0 || count > (size - HEADER_SIZE) / 4 {
        return Err(PartCount.at(28));
    }
    let table_end = HEADER_SIZE + count * 4;
    let mut parts = Vec::new();
    let mut occupied = Vec::new();
    for at in (HEADER_SIZE..table_end).step_by(4) {
        let start = word(bytes, at)? as usize;
        if !(table_end..=size - PART_HEADER_SIZE).contains(&start) {
            return Err(PartOffset.at(at));
        }
        let data_start = start + PART_HEADER_SIZE;
        let data_size = word(bytes, start + 4)? as usize;
        if data_size > size - data_start {
            return Err(PartSize.at(start + 4));
        }
        let end = data_start + data_size;
        push(&mut occupied, (start..end, at), at)?;
        push(
            &mut parts,
            Part {
                fourcc: field(bytes, start)?,
                header_offset: start,
                data_range: data_start..end,
            },
            at,
        )?;
    }
    reject_overlap(&mut occupied, PartOverlap)?;
    Ok((bytes, parts))
}

fn parse_xdat(
    bytes: &[u8],
    base: usize,
    bitcode: &Range<usize>,
    program_end: usize,
) -> Result<ConsoleExtras, ParseError> {
    use ErrorKind::*;

    let prefix = base + PROGRAM_HEADER_SIZE..bitcode.start;
    if prefix.is_empty() {
        return Ok((None, None));
    }
    if prefix.len() < 4 {
        return Err(Truncated.at(prefix.end));
    }
    if field::<4>(bytes, prefix.start)? != *b"XDAT" {
        return Err(XdatMagic.at(prefix.start));
    }
    if prefix.len() < XDAT_HEADER_SIZE {
        return Err(Truncated.at(prefix.end));
    }
    let count = word(bytes, prefix.start + 4)? as usize;
    if count > (prefix.len() - XDAT_HEADER_SIZE) / XDAT_ENTRY_SIZE {
        return Err(XdatCount.at(prefix.start + 4));
    }
    let table_start = prefix.start + XDAT_HEADER_SIZE;
    let table_end = table_start + count * XDAT_ENTRY_SIZE;
    let mut entries = Vec::new();
    let mut occupied = Vec::new();
    let mut xbop = None;
    for at in (table_start..table_end).step_by(XDAT_ENTRY_SIZE) {
        let kind = word(bytes, at)?;
        let offset = word(bytes, at + 4)? as usize;
        if offset > program_end - base {
            return Err(XdatEntryOffset.at(at + 4));
        }
        let start = base + offset;
        let size = word(bytes, at + 8)? as usize;
        if size > program_end - start {
            return Err(XdatEntrySize.at(at + 8));
        }
        let end = start + size;
        if kind == XBOP_KIND {
            if xbop.is_some() {
                return Err(DuplicateXbop.at(at));
            }
            if start < bitcode.end {
                return Err(XbopOffset.at(at + 4));
            }
            if size < 4 {
                return Err(XbopSize.at(at + 8));
            }
            if field::<4>(bytes, start)? != *b"xbop" {
                return Err(XbopMagic.at(start));
            }
            xbop = Some(start..end);
        }
        if size != 0 {
            // The program record can describe the DXIL header and bitcode
            // already present in the part.
            let is_program_alias = kind == XDAT_PROGRAM_KIND && start == base;
            if !is_program_alias
                && (start < table_end || (start < bitcode.end && bitcode.start < end))
            {
                return Err(XdatEntryOverlap.at(at + 4));
            }
            push(&mut occupied, (start..end, at + 4), at)?;
        }
        push(
            &mut entries,
            XdatEntry {
                kind,
                data_range: start..end,
            },
            at,
        )?;
    }
    reject_overlap(&mut occupied, XdatEntryOverlap)?;
    Ok((
        Some(Xdat {
            header_word: word(bytes, prefix.start + 8)?,
            prefix_range: prefix,
            entries,
        }),
        xbop,
    ))
}

fn reject_overlap(ranges: &mut [(Range<usize>, usize)], kind: ErrorKind) -> Result<(), ParseError> {
    ranges.sort_unstable_by_key(|(range, at)| (range.start, *at));
    let mut end = 0;
    for (range, at) in ranges {
        if range.start < end {
            return Err(kind.at(*at));
        }
        end = range.end;
    }
    Ok(())
}

fn field<const N: usize>(bytes: &[u8], at: usize) -> Result<[u8; N], ParseError> {
    bytes
        .get(at..)
        .and_then(|tail| tail.first_chunk::<N>())
        .copied()
        .ok_or_else(|| ErrorKind::Truncated.at(bytes.len()))
}

fn word(bytes: &[u8], at: usize) -> Result<u32, ParseError> {
    field(bytes, at).map(u32::from_le_bytes)
}

fn push<T>(items: &mut Vec<T>, item: T, at: usize) -> Result<(), ParseError> {
    items
        .try_reserve(1)
        .map_err(|_| ErrorKind::Capacity.at(at))?;
    items.push(item);
    Ok(())
}
