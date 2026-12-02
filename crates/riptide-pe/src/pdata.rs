use object::LittleEndian as LE;
use object::pe::ImageRuntimeFunctionEntry;
use object::read::pe::{PeFile64, SectionTable};

use crate::{PeError, layout::dir};

const ENTRY_SIZE: usize = size_of::<ImageRuntimeFunctionEntry>();
const UNWIND_HEADER_SIZE: usize = 4;
const UNW_FLAG_CHAININFO: u8 = 4;
const MAX_CHAIN_LINKS: usize = 8;

/// An AMD64 `RUNTIME_FUNCTION` range from the exception directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FunctionRange {
    /// First RVA in the range.
    pub begin: u32,
    /// First RVA after the range.
    pub end: u32,
    /// Raw unwind field. Bit 0 marks an indirect `RUNTIME_FUNCTION` RVA.
    pub unwind: u32,
    primary_begin: Option<u32>,
}

pub(crate) fn parse(
    file: &PeFile64<'_>,
    image_size: u32,
    headers_size: u32,
) -> Result<Vec<FunctionRange>, PeError> {
    // `data_directory` hides entries with zero RVA, even if their size is nonzero.
    let Some(directory) = file.data_directories().iter().nth(dir::EXCEPTION) else {
        return Ok(Vec::new());
    };
    let rva = directory.virtual_address.get(LE);
    let size = directory.size.get(LE);
    if size == 0 {
        return Ok(Vec::new());
    }
    if rva == 0 {
        return Err(malformed(rva, "non-empty table has no RVA"));
    }
    if !fits_image(rva, size, image_size) {
        return Err(malformed(rva, "table extends outside the image"));
    }
    let size = size as usize;
    if !size.is_multiple_of(ENTRY_SIZE) {
        return Err(malformed(rva, "size is not a multiple of 12"));
    }

    let image = ImageBytes {
        data: file.data(),
        sections: file.section_table(),
        image_size,
        headers_size,
    };
    let bytes = image
        .at(rva, size)
        .ok_or_else(|| malformed(rva, "table is not backed by file data"))?;
    let (rows, _) =
        object::pod::slice_from_bytes::<ImageRuntimeFunctionEntry>(bytes, size / ENTRY_SIZE)
            .map_err(|()| malformed(rva, "invalid function records"))?;
    let mut ranges = Vec::<FunctionRange>::with_capacity(rows.len());
    for row in rows {
        let mut range = FunctionRange::from_record(row);
        range.validate(image_size)?;
        if let Some(previous) = ranges.last() {
            if range.begin < previous.begin {
                return Err(malformed(range.begin, "entries are not sorted"));
            }
            if range.begin < previous.end {
                return Err(malformed(range.begin, "entries overlap"));
            }
        }
        range.primary_begin = image.primary_begin(range);
        ranges.push(range);
    }
    Ok(ranges)
}

impl FunctionRange {
    /// Returns the start RVA of the primary function for a resolved chain.
    ///
    /// Returns `None` if the range is not chained or the chain could not be read.
    pub fn primary_begin(&self) -> Option<u32> {
        self.primary_begin
    }

    fn from_record(row: &ImageRuntimeFunctionEntry) -> Self {
        Self {
            begin: row.begin_address.get(LE),
            end: row.end_address.get(LE),
            unwind: row.unwind_info_address_or_data.get(LE),
            primary_begin: None,
        }
    }

    fn validate(&self, image_size: u32) -> Result<(), PeError> {
        if self.begin >= self.end {
            return Err(malformed(self.begin, "begin is not before end"));
        }
        if self.begin >= image_size {
            return Err(malformed(self.begin, "begin is outside the image"));
        }
        if self.end > image_size {
            return Err(malformed(self.end, "end is outside the image"));
        }
        let (rva, size) = if self.unwind & 1 != 0 {
            (self.unwind & !1, ENTRY_SIZE as u32)
        } else {
            (self.unwind, UNWIND_HEADER_SIZE as u32)
        };
        if !fits_image(rva, size, image_size) {
            return Err(malformed(rva, "unwind data is outside the image"));
        }
        Ok(())
    }
}

struct ImageBytes<'data> {
    data: &'data [u8],
    sections: SectionTable<'data>,
    image_size: u32,
    headers_size: u32,
}

impl<'data> ImageBytes<'data> {
    fn at(&self, rva: u32, size: usize) -> Option<&'data [u8]> {
        let size_u32 = u32::try_from(size).ok()?;
        if !fits_image(rva, size_u32, self.image_size) {
            return None;
        }
        if fits_image(rva, size_u32, self.headers_size) {
            let start = rva as usize;
            return self.data.get(start..start + size);
        }
        self.sections.pe_data_at(self.data, rva)?.get(..size)
    }

    fn primary_begin(&self, mut range: FunctionRange) -> Option<u32> {
        // Keep the original range and unwind value if a link cannot be read
        // or the chain does not end within the traversal limit.
        for links in 0..=MAX_CHAIN_LINKS {
            let rva = range.unwind;
            let next = if rva & 1 != 0 {
                rva & !1
            } else {
                let header = self.at(rva, UNWIND_HEADER_SIZE)?;
                if !matches!(header[0] & 7, 1 | 2) {
                    return None;
                }
                let flags = header[0] >> 3;
                if flags & UNW_FLAG_CHAININFO == 0 {
                    return (links != 0).then_some(range.begin);
                }
                if flags != UNW_FLAG_CHAININFO {
                    return None;
                }
                // CountOfCodes uses two-byte slots, padded to an even count.
                let codes = u32::from(header[2]);
                let offset = UNWIND_HEADER_SIZE as u32 + ((codes + 1) & !1) * 2;
                rva.checked_add(offset)?
            };
            if links == MAX_CHAIN_LINKS {
                return None;
            }
            let (row, _) = object::pod::from_bytes(self.at(next, ENTRY_SIZE)?).ok()?;
            range = FunctionRange::from_record(row);
            range.validate(self.image_size).ok()?;
        }
        None
    }
}

fn fits_image(rva: u32, size: u32, limit: u32) -> bool {
    rva.checked_add(size).is_some_and(|end| end <= limit)
}

fn malformed(rva: u32, reason: &'static str) -> PeError {
    PeError::MalformedExceptionTable { rva, reason }
}
