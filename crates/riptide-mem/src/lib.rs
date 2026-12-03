//! The title's address space, modelled without a device.
//!
//! The model follows the ABI split in `docs/decisions/0002-memory-page-table-and-xmem-abi.md`:
//! 64 KiB pages, opaque 4 KiB-frame page numbers, explicit reservations, continued
//! physical mappings and aliases. It is deliberately not `victory-gpu`'s page mirror:
//! this is the owner of the state, not a cache in front of someone else's allocator.
//!
//! ```no_run
//! use riptide_mem::AddressSpace;
//!
//! let mut space = AddressSpace::new();
//! space.reserve(0x10000..0x30000)?;
//! space.commit(0x10000..0x20000)?;
//! space.write(0x10000, &[1, 2, 3, 4])?;
//! let mut bytes = [0u8; 4];
//! space.read(0x10000, &mut bytes)?;
//! assert_eq!(bytes, [1, 2, 3, 4]);
//! # Ok::<(), riptide_mem::MemError>(())
//! ```

#![forbid(unsafe_code)]

mod address;
mod budget;
mod directory;
mod error;
pub mod memory_report;
pub mod replay;
mod space;

pub use address::{
    FRAME_SIZE, FRAMES_PER_PAGE, MAX_ADDRESS, MAX_PAGE_INDEX, PAGE_SIZE, PageNumber, page_base,
    page_offset,
};
pub use budget::{BudgetResource, MemoryBudget, MemoryUsage, Profile, ResourceUsage};
pub use directory::{BuildReport, Directory, DirectoryBuildError};
pub use error::MemError;
pub use memory_report::{Metadata, Row, Value};
pub use space::{AddressSpace, Backing, PageState};
