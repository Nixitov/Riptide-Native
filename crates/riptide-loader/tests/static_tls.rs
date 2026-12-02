#![cfg(all(windows, target_arch = "x86_64"))]

use riptide_loader::{prepare, win};
use riptide_pe::{MACHINE_AMD64, layout};

const IMAGE_BASE: u64 = 0x1_8000_0000;
const DATA_RVA: u32 = 0x1000;
const DATA_RAW: usize = 0x200;
const INDEX_OFFSET: usize = 0x40;
const TEMPLATE_OFFSET: usize = 0x48;
const IMPORT_OFFSET: usize = 0x60;
const RELOC_OFFSET: usize = 0x80;
const TEMPLATE: [u8; 8] = [0x52, 0x69, 0x70, 0x54, 0x4c, 0x53, 0xa5, 0x5a];

#[test]
fn mapping_a_prepared_dll_assigns_static_tls() {
    let original = synthetic_dll();
    let prepared = prepare(&original).expect("prepare the synthetic PE32+ DLL");
    let dir = std::env::temp_dir().join(format!("riptide-static-tls-{}", std::process::id()));
    let image = win::load(&prepared, &dir).expect("map the DLL through the Windows loader");

    let index_at = image.base() + DATA_RVA as usize + INDEX_OFFSET;
    // SAFETY: the fixture puts an aligned DWORD at this address in the mapped section.
    let index = unsafe { (index_at as *const u32).read() };
    let template = if index != 0 {
        // SAFETY: the index starts at zero. Only the OS writes the assigned
        // index and installs its template for the current thread.
        unsafe { read_tls_template(index) }
    } else {
        None
    };

    // SAFETY: the fixture has no entry point or callbacks; nothing uses the
    // module or its pointers after this call.
    unsafe { image.unload() };
    std::fs::remove_dir_all(dir).expect("remove the mapped copy after unloading");

    assert_ne!(index, 0, "mapping left the static TLS index at zero");
    assert_eq!(template, Some(TEMPLATE), "template in the assigned slot");
}

/// The OS must have assigned this index to the fixture and installed its
/// template for the current thread.
unsafe fn read_tls_template(index: u32) -> Option<[u8; TEMPLATE.len()]> {
    let array: *const *const [u8; TEMPLATE.len()];
    // SAFETY: on x64 Windows, GS:0x58 is TEB.ThreadLocalStoragePointer.
    unsafe {
        std::arch::asm!("mov {}, gs:[0x58]", out(reg) array, options(readonly, nostack, preserves_flags))
    };
    if array.is_null() {
        return None;
    }
    // SAFETY: the caller guarantees the slot and template were installed.
    unsafe { array.add(index as usize).read().as_ref().copied() }
}

/// One writable section with static TLS, an empty import descriptor, and
/// relocations for the three nonzero TLS VAs. There is no executable code.
fn synthetic_dll() -> Vec<u8> {
    let mut bytes = vec![0; 0x400];
    let mut put = |at: usize, value: &[u8]| bytes[at..at + value.len()].copy_from_slice(value);

    put(0, b"MZ");
    put(layout::DOS_E_LFANEW, &0x40u32.to_le_bytes());
    put(0x40, b"PE\0\0");
    put(0x44, &MACHINE_AMD64.to_le_bytes());
    put(0x46, &1u16.to_le_bytes()); // NumberOfSections
    put(0x54, &240u16.to_le_bytes()); // SizeOfOptionalHeader
    put(0x56, &0x2022u16.to_le_bytes()); // DLL, large address aware, executable image

    let opt = 0x58;
    put(opt, &0x20bu16.to_le_bytes()); // PE32+
    put(opt + 8, &0x200u32.to_le_bytes()); // SizeOfInitializedData
    put(opt + 24, &IMAGE_BASE.to_le_bytes());
    put(opt + 32, &0x1000u32.to_le_bytes()); // SectionAlignment
    put(opt + 36, &0x200u32.to_le_bytes()); // FileAlignment
    put(opt + 40, &6u16.to_le_bytes()); // MajorOperatingSystemVersion
    put(opt + 48, &6u16.to_le_bytes()); // MajorSubsystemVersion
    put(opt + 56, &0x2000u32.to_le_bytes()); // SizeOfImage
    put(opt + 60, &0x200u32.to_le_bytes()); // SizeOfHeaders
    put(opt + 68, &layout::subsystem::WINDOWS_CUI.to_le_bytes());
    put(opt + 70, &layout::dll_flags::DYNAMIC_BASE.to_le_bytes());
    put(
        opt + layout::OPT_NUMBER_OF_RVA_AND_SIZES,
        &16u32.to_le_bytes(),
    );
    for (directory, offset, size) in [
        (layout::dir::IMPORT, IMPORT_OFFSET, 20u32),
        (layout::dir::BASERELOC, RELOC_OFFSET, 16),
        (9, 0, 40), // IMAGE_TLS_DIRECTORY64
    ] {
        let at = opt + layout::OPT_DATA_DIRECTORY + directory * layout::DATA_DIRECTORY_SIZE;
        put(at, &(DATA_RVA + offset as u32).to_le_bytes());
        put(at + 4, &size.to_le_bytes());
    }

    let section = opt + 240;
    put(section, b".data");
    put(section + 8, &0x200u32.to_le_bytes()); // VirtualSize
    put(section + 12, &DATA_RVA.to_le_bytes());
    put(section + 16, &0x200u32.to_le_bytes()); // SizeOfRawData
    put(section + 20, &(DATA_RAW as u32).to_le_bytes());
    put(section + 36, &0xc000_0040u32.to_le_bytes()); // initialized data, read/write

    let data_va = IMAGE_BASE + u64::from(DATA_RVA);
    let start_va = data_va + TEMPLATE_OFFSET as u64;
    put(DATA_RAW, &start_va.to_le_bytes());
    put(
        DATA_RAW + 8,
        &(start_va + TEMPLATE.len() as u64).to_le_bytes(),
    );
    put(
        DATA_RAW + 16,
        &(data_va + INDEX_OFFSET as u64).to_le_bytes(),
    );
    // AddressOfCallbacks and the index DWORD both start at zero.
    put(DATA_RAW + TEMPLATE_OFFSET, &TEMPLATE);

    let reloc = DATA_RAW + RELOC_OFFSET;
    put(reloc, &DATA_RVA.to_le_bytes());
    put(reloc + 4, &16u32.to_le_bytes()); // SizeOfBlock
    for (entry, offset) in [0, 8, 16].into_iter().enumerate() {
        put(reloc + 8 + entry * 2, &(0xa000u16 | offset).to_le_bytes()); // DIR64
    }
    bytes
}
