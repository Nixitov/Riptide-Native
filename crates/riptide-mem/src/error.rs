//! Errors the page model reports instead of guessing.

use std::fmt;

use crate::{BudgetResource, PageNumber};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemError {
    EmptyRange,
    UnalignedRange {
        start: u64,
        end: u64,
    },
    OutOfAddressSpace(u64),
    OverlappingReservation {
        start: u64,
        end: u64,
    },
    NotReserved(u64),
    NotMapped(u64),
    AlreadyCommitted(u64),
    AlreadyMapped(u64),
    CommittedPage(u64),
    MappedPage(u64),
    UnknownPhysicalPage(PageNumber),
    PhysicalPageBusy {
        page: PageNumber,
        refs: u32,
    },
    /// The increase (net of any replacements) would exceed this cap.
    BudgetExceeded {
        resource: BudgetResource,
        requested: u64,
        in_use: u64,
        cap: u64,
    },
    /// The caller tried to release more than was reserved.
    BudgetUnderflow {
        resource: BudgetResource,
        released: u64,
        in_use: u64,
    },
    PageNumberZero,
    PageNumberNotAligned(u64),
    PageNumberOutOfRange(u64),
    LengthMismatch,
    Unmapped(u64),
}

impl fmt::Display for MemError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MemError::EmptyRange => write!(f, "range is empty"),
            MemError::UnalignedRange { start, end } => {
                write!(f, "range {start:#x}..{end:#x} is not 64 KiB aligned")
            }
            MemError::OutOfAddressSpace(address) => {
                write!(f, "address {address:#x} is outside the model")
            }
            MemError::OverlappingReservation { start, end } => {
                write!(
                    f,
                    "reservation {start:#x}..{end:#x} overlaps an existing one"
                )
            }
            MemError::NotReserved(address) => {
                write!(f, "page {address:#x} is not reserved")
            }
            MemError::NotMapped(address) => write!(f, "page {address:#x} is not mapped"),
            MemError::AlreadyCommitted(address) => {
                write!(f, "page {address:#x} is already committed")
            }
            MemError::AlreadyMapped(address) => {
                write!(f, "page {address:#x} is already mapped")
            }
            MemError::CommittedPage(address) => {
                write!(f, "page {address:#x} is committed; decommit it first")
            }
            MemError::MappedPage(address) => {
                write!(f, "page {address:#x} is mapped; unmap it first")
            }
            MemError::UnknownPhysicalPage(page) => {
                write!(f, "physical page {} is not allocated", page.frame())
            }
            MemError::PhysicalPageBusy { page, refs } => {
                write!(
                    f,
                    "physical page {} still has {refs} mapping(s)",
                    page.frame()
                )
            }
            MemError::BudgetExceeded {
                resource,
                requested,
                in_use,
                cap,
            } => write!(
                f,
                "{resource} budget exceeded: requested {requested}, in use {in_use}, cap {cap}"
            ),
            MemError::BudgetUnderflow {
                resource,
                released,
                in_use,
            } => write!(
                f,
                "cannot release {released} {resource} with only {in_use} in use"
            ),
            MemError::PageNumberZero => write!(f, "page number 0 is unused"),
            MemError::PageNumberNotAligned(frame) => {
                write!(f, "frame {frame} is not a multiple of 16")
            }
            MemError::PageNumberOutOfRange(value) => {
                write!(f, "page number {value} exceeds 21 bits after >> 4")
            }
            MemError::LengthMismatch => {
                write!(f, "the range length and the page list disagree")
            }
            MemError::Unmapped(address) => {
                write!(f, "address {address:#x} has no backing")
            }
        }
    }
}

impl std::error::Error for MemError {}
