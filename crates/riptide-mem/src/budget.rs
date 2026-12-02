//! Memory caps and usage reports for the device-free address space.

use std::fmt;

use crate::{MemError, PAGE_SIZE};

/// The profile used to select the budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    /// The 12 GB target (no additional caps).
    Default,
    /// The 8 GB target. UNVERIFIED on 8 GB hardware.
    LowMemory,
}

impl Profile {
    /// Stable name for N4/N5 reports.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::LowMemory => "LowMemory",
        }
    }
}

/// Hard caps for one address space. `u64::MAX` means no added cap within the
/// counter's range; the address space's architectural limits still apply.
/// Caps can be adjusted before use without changing the profile label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryBudget {
    pub(crate) profile: Profile,
    /// Live 64 KiB pages allocated by `AddressSpace::allocate_physical`.
    pub physical_pages: u64,
    /// Additional virtual mappings beyond the first mapping of each physical page.
    pub alias_pages: u64,
    /// Bytes reserved by staging consumers.
    pub staging_bytes: u64,
    /// Entries reserved by shader directory consumers.
    pub shader_directory_entries: u64,
}

impl MemoryBudget {
    /// The 12 GB target. All four resources were uncapped, so preserve that
    /// behavior. In particular, there was no staging or directory allocator here.
    pub const fn default_profile() -> Self {
        Self {
            profile: Profile::Default,
            physical_pages: u64::MAX,
            alias_pages: u64::MAX,
            staging_bytes: u64::MAX,
            shader_directory_entries: u64::MAX,
        }
    }

    /// The 8 GB target (ADR 0007 section 2). UNVERIFIED on 8 GB hardware.
    ///
    /// Leave 1 GiB out of the physical pool: 7 GiB covers the 114,096 physical
    /// pages in the ADR 0003 boot trace, including the 6,345-page ring pool.
    /// The 262,144 alias slots cover even the sum of all non-zero map entries
    /// in that trace (214,704), an upper bound on its simultaneous aliases.
    /// Limit staging to 256 MiB of the remaining headroom as an initial policy.
    /// Keep room for the dense 2^21-entry directory described in ADR 0002
    /// (16 MiB at two `u32`s per entry).
    pub const fn low_memory() -> Self {
        Self {
            profile: Profile::LowMemory,
            physical_pages: (7_u64 << 30) / PAGE_SIZE,
            alias_pages: 1 << 18,
            staging_bytes: 256 << 20,
            shader_directory_entries: 1 << 21,
        }
    }
}

/// Resource named in budget errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetResource {
    PhysicalPages,
    AliasPages,
    StagingBytes,
    ShaderDirectoryEntries,
}

impl fmt::Display for BudgetResource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::PhysicalPages => "physical pages",
            Self::AliasPages => "alias pages",
            Self::StagingBytes => "staging bytes",
            Self::ShaderDirectoryEntries => "shader directory entries",
        })
    }
}

/// Current usage and cap, in the units of the named resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceUsage {
    pub in_use: u64,
    pub cap: u64,
}

/// Snapshot for N4/N5 logs. Use [`Profile::name`] for the profile label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryUsage {
    pub profile: Profile,
    pub physical_pages: ResourceUsage,
    pub alias_pages: ResourceUsage,
    pub staging_bytes: ResourceUsage,
    pub shader_directory_entries: ResourceUsage,
}

pub(crate) fn check_increase(
    resource: BudgetResource,
    requested: u64,
    in_use: u64,
    cap: u64,
) -> Result<u64, MemError> {
    in_use
        .checked_add(requested)
        .filter(|&total| total <= cap)
        .ok_or(MemError::BudgetExceeded {
            resource,
            requested,
            in_use,
            cap,
        })
}

pub(crate) fn check_release(
    resource: BudgetResource,
    released: u64,
    in_use: u64,
) -> Result<u64, MemError> {
    in_use
        .checked_sub(released)
        .ok_or(MemError::BudgetUnderflow {
            resource,
            released,
            in_use,
        })
}
