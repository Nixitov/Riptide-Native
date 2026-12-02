//! Read-only analysis of PE32+ (x86-64) images.
//!
//! Xbox Series X|S titles are ordinary x86-64 PE32+ images (the console CPU
//! is a Zen 2), so the same parser serves titles, console system DLLs and
//! host binaries alike. This crate never modifies anything; patching lives in
//! `riptide-loader`, which uses the raw offsets exported from [`layout`].
//!
//! To find the exception table range that contains an RVA, run:
//!
//! ```text
//! cargo run -p riptide-pe --example pdata -- <image> <rva>
//! ```
//!
//! Use a decimal RVA or prefix a hexadecimal RVA with `0x`.
//!
//! Ported from `foxhound-polish/crates/victory-pe` at commit
//! `91fa02e8aacdc7a4d6c33a4dc8cd1303936ecba0`; see `NOTICE`.

mod image;
pub mod layout;
mod pdata;

pub use image::{
    CodeViewInfo, ExportInfo, ImageInfo, ImportEntry, ImportModule, ImportSymbol, SectionInfo,
    TlsInfo,
};
pub use pdata::FunctionRange;

/// Errors produced while parsing an image or import library.
#[derive(Debug, thiserror::Error)]
pub enum PeError {
    /// The file is a valid PE but not one we handle (e.g. 32-bit or ARM64).
    #[error("unsupported image: {0}")]
    Unsupported(String),
    /// The file is truncated or internally inconsistent.
    #[error("malformed image: {0}")]
    Malformed(String),
    /// The AMD64 exception directory is invalid at the specified RVA.
    #[error("malformed image: exception table at RVA {rva:#x}: {reason}")]
    MalformedExceptionTable { rva: u32, reason: &'static str },
}

impl From<object::read::Error> for PeError {
    fn from(e: object::read::Error) -> Self {
        PeError::Malformed(e.to_string())
    }
}

/// `IMAGE_FILE_MACHINE_AMD64`.
pub const MACHINE_AMD64: u16 = 0x8664;
