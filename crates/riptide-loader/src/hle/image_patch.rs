//! Named title-image deviations.
//!
//! A deviation is a single small byte patch at a fixed title RVA with a name,
//! the exact original bytes, the exact replacement, the expected effect, the
//! removal condition and the environment variable that enables it. The patch is
//! refused by name when the original bytes do not match, so a title build that
//! moved the site cannot be silently patched. Nothing here runs unless its
//! variable is set.

use std::ffi::c_void;

/// One titled byte deviation.
pub struct Deviation {
    /// Stable identifier used in the log and in evidence.
    pub id: &'static str,
    /// Title image RVA (not a VA).
    pub rva: usize,
    /// The bytes the site must hold for the patch to apply.
    pub original: &'static [u8],
    /// The replacement bytes.
    pub patched: &'static [u8],
    /// What the change is expected to do.
    pub effect: &'static str,
    /// When the deviation can be removed.
    pub removal: &'static str,
    /// Environment variable that enables this deviation.
    pub env: &'static str,
}

/// The checked-in deviations. Each is enabled only by its environment variable.
pub const DEVIATIONS: &[Deviation] = &[Deviation {
    id: "av-copy-size-89",
    // `0x1854d0`'s default branch (`[rdi+0x10] == 0`): `mov eax, 0x100`.
    // The destination is in a 4 KiB SBA page (`dest & !0xfff` header magic
    // `0x5fc0`). The table's bucket array is at `dest+0x890`, the page end
    // minus 0x50; the 0x8e0 page remainder overwrites it.
    rva: 0x185560,
    original: &[0xb8, 0x00, 0x01, 0x00, 0x00],
    patched: &[0xb8, 0x89, 0x00, 0x00, 0x00],
    effect: "0x89 float4s (0x890 bytes) stops at the table bucket array at dest+0x890; the page remainder 0x8e0 overwrites the bucket array and the insert faults",
    removal: "when the dynamic hook av-copy-size-page (RIPTIDE_DYNAMIC_COPY_SIZE) is enabled, or the resource descriptor carries the destination length",
    env: "RIPTIDE_PATCH_AV_COPY_SIZE",
}];

fn enabled(deviation: &Deviation) -> bool {
    std::env::var_os(deviation.env).is_some()
}

/// Apply every enabled deviation to the title image at `base`. Returns the
/// number applied. A site whose bytes differ is refused and logged.
///
/// # Safety
/// `base` must be the mapped title image base and stay mapped for the call;
/// each deviation writes only its fixed site.
pub unsafe fn apply(base: usize) -> usize {
    let mut applied = 0;
    for deviation in DEVIATIONS {
        if !enabled(deviation) {
            continue;
        }
        let address = base.wrapping_add(deviation.rva);
        let length = deviation.original.len();
        if length != deviation.patched.len() || length == 0 {
            eprintln!(
                "IMAGE-PATCH REFUSED id={} site={:#x} reason=length mismatch",
                deviation.id, address
            );
            continue;
        }
        // SAFETY: the caller names the mapped title image; the range is the
        // fixed site the deviation was written for.
        let current = unsafe { std::slice::from_raw_parts(address as *const u8, length) };
        if current != deviation.original {
            let hex: String = current.iter().map(|byte| format!("{byte:02x}")).collect();
            let want: String = deviation
                .original
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            eprintln!(
                "IMAGE-PATCH REFUSED id={} site={:#x} found={hex} want={want}",
                deviation.id, address
            );
            continue;
        }
        let mut old = 0u32;
        // SAFETY: the title image is mapped; the page is made writable for the
        // single fixed write and restored to its previous protection.
        let writable = unsafe {
            windows_sys::Win32::System::Memory::VirtualProtect(
                address as *const c_void,
                length,
                windows_sys::Win32::System::Memory::PAGE_EXECUTE_READWRITE,
                &mut old,
            )
        };
        if writable == 0 {
            eprintln!(
                "IMAGE-PATCH REFUSED id={} site={:#x} reason=VirtualProtect",
                deviation.id, address
            );
            continue;
        }
        // SAFETY: the range is writable and holds `length` bytes.
        unsafe {
            std::ptr::copy_nonoverlapping(deviation.patched.as_ptr(), address as *mut u8, length);
            windows_sys::Win32::System::Memory::VirtualProtect(
                address as *const c_void,
                length,
                old,
                &mut old,
            );
        }
        applied += 1;
        let original: String = deviation
            .original
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let patched: String = deviation
            .patched
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        eprintln!(
            "IMAGE-PATCH applied id={} site={:#x} original={original} patched={patched} effect={} removal={}",
            deviation.id, address, deviation.effect, deviation.removal
        );
    }
    applied
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_av_copy_size_deviation_is_well_formed_and_off_by_default() {
        let deviation = &DEVIATIONS[0];
        assert_eq!(deviation.id, "av-copy-size-89");
        assert_eq!(deviation.rva, 0x185560);
        assert_eq!(deviation.env, "RIPTIDE_PATCH_AV_COPY_SIZE");
        assert_eq!(
            deviation.original,
            &[0xb8, 0x00, 0x01, 0x00, 0x00],
            "the site is the copy ctor's `mov eax,0x100`"
        );
        assert_eq!(
            deviation.patched,
            &[0xb8, 0x89, 0x00, 0x00, 0x00],
            "0x89 = 0x890 / 0x10 float4s"
        );
        assert_eq!(deviation.original.len(), deviation.patched.len());
        assert!(
            std::env::var_os(deviation.env).is_none(),
            "the deviation is off unless {} is set",
            deviation.env
        );
    }
}
