//! A device-free directory for the shader address window in ADR 0002.

use std::{fmt, ops::Range};

use crate::{AddressSpace, Backing, MAX_PAGE_INDEX, MemError, PAGE_SIZE, page_offset};

const ADDRESS_LIMIT: u64 = MAX_PAGE_INDEX * PAGE_SIZE;

/// Counts for the complete shader address window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuildReport {
    /// Virtual pages with backing, including committed pages and aliases.
    pub mapped_pages: u64,
    /// Free or reserved virtual pages with no backing.
    pub holes: u64,
    /// Additional mappings beyond the first mapping of each physical page.
    pub aliases: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum DirectoryBuildError {
    /// Every backed page at or above 2^37, in sorted, coalesced byte ranges.
    AddressOutOfRange { ranges: Vec<Range<u64>> },
    /// The page's backing ID or base offset does not fit in its directory word.
    EntryOutOfRange { address: u64 },
    /// The budget did not have room for the dense directory.
    Budget(MemError),
}

impl fmt::Display for DirectoryBuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AddressOutOfRange { ranges } => {
                write!(
                    f,
                    "backed ranges outside the shader directory: {ranges:#x?}"
                )
            }
            Self::EntryOutOfRange { address } => {
                write!(
                    f,
                    "backing for page {address:#x} does not fit in a directory entry"
                )
            }
            Self::Budget(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for DirectoryBuildError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Budget(error) => Some(error),
            _ => None,
        }
    }
}

/// A snapshot of mappings, not of the bytes in their backings. It does not
/// keep backing slots alive. Rebuild it after changes to those mappings.
pub struct Directory {
    entries: Vec<[u32; 2]>,
    report: BuildReport,
}

impl fmt::Debug for Directory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Directory")
            .field("report", &self.report)
            .finish_non_exhaustive()
    }
}

impl Directory {
    /// Builds the directory and charges all 2^21 entries, including holes, to
    /// `space`. A failed build leaves the budget unchanged. The caller must
    /// drop the directory, then call [`AddressSpace::release_directory_entries`]
    /// with [`MAX_PAGE_INDEX`] on the same space to return the charge.
    pub fn build(space: &mut AddressSpace) -> Result<Self, DirectoryBuildError> {
        let ranges = out_of_range(space);
        if !ranges.is_empty() {
            return Err(DirectoryBuildError::AddressOutOfRange { ranges });
        }
        space
            .reserve_directory_entries(MAX_PAGE_INDEX)
            .map_err(DirectoryBuildError::Budget)?;
        let result = Self::encode(space);
        if result.is_err() {
            space
                .release_directory_entries(MAX_PAGE_INDEX)
                .expect("the directory build just reserved these entries");
        }
        result
    }

    fn encode(space: &AddressSpace) -> Result<Self, DirectoryBuildError> {
        let mut entries = vec![[0; 2]; MAX_PAGE_INDEX as usize];
        let mut mapped_pages = 0;
        for (address, backing, offset) in space.backed_pages() {
            let invalid = || DirectoryBuildError::EntryOutOfRange { address };
            let id = u32::try_from(backing).ok().and_then(|id| id.checked_add(1));
            entries[(address / PAGE_SIZE) as usize] = [
                id.ok_or_else(invalid)?,
                u32::try_from(offset).map_err(|_| invalid())?,
            ];
            mapped_pages += 1;
        }
        Ok(Self {
            entries,
            report: BuildReport {
                mapped_pages,
                holes: MAX_PAGE_INDEX - mapped_pages,
                // Range validation passed, so all mappings are in the window.
                aliases: space.usage().alias_pages.in_use,
            },
        })
    }

    /// Gets the backing slot and byte offset for an address. A hole or an
    /// address outside `[0, 2^37)` has no entry.
    pub fn resolve(&self, address: u64) -> Option<(Backing, u64)> {
        if address >= ADDRESS_LIMIT {
            return None;
        }
        let [id, offset] = self.entries[(address / PAGE_SIZE) as usize];
        Some((
            id.checked_sub(1)? as Backing,
            u64::from(offset) + page_offset(address),
        ))
    }

    /// Counts from the mapping snapshot.
    pub const fn report(&self) -> BuildReport {
        self.report
    }

    /// Streams entries in virtual page order as pairs of little-endian `u32`s:
    /// `(backing + 1, page base offset)` or `(0, 0)` for a hole.
    ///
    /// Uses a fixed 4 KiB stack buffer; each full buffer is flushed before
    /// the next is filled. Returns the first [`std::io::Error`] encountered.
    pub fn write_to(&self, w: &mut impl std::io::Write) -> std::io::Result<()> {
        const BUF_SIZE: usize = 4096;
        let mut buf = [0u8; BUF_SIZE];
        let mut pos = 0usize;

        for [id, offset] in &self.entries {
            // Each entry is 8 bytes; BUF_SIZE is a multiple of 8, so an entry
            // never straddles a buffer boundary.
            buf[pos..pos + 4].copy_from_slice(&id.to_le_bytes());
            buf[pos + 4..pos + 8].copy_from_slice(&offset.to_le_bytes());
            pos += 8;
            if pos == BUF_SIZE {
                w.write_all(&buf)?;
                pos = 0;
            }
        }
        if pos > 0 {
            w.write_all(&buf[..pos])?;
        }
        Ok(())
    }

    /// Writes entries in virtual page order as pairs of little-endian `u32`s:
    /// `(backing + 1, page base offset)` or `(0, 0)` for a hole.
    ///
    /// Equivalent to `write_to` into a `Vec<u8>`.
    pub fn serialize(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.entries.len() * 8);
        self.write_to(&mut bytes)
            .expect("Vec<u8> write is infallible");
        bytes
    }
}

fn out_of_range(space: &AddressSpace) -> Vec<Range<u64>> {
    let mut pages: Vec<_> = space
        .backed_pages()
        .map(|(address, _, _)| address)
        .filter(|&address| address >= ADDRESS_LIMIT)
        .collect();
    pages.sort_unstable();

    let mut ranges: Vec<Range<u64>> = Vec::new();
    for page in pages {
        if let Some(last) = ranges.last_mut()
            && last.end == page
        {
            last.end += PAGE_SIZE;
        } else {
            ranges.push(page..page + PAGE_SIZE);
        }
    }
    ranges
}
