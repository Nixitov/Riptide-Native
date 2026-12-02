#![cfg(all(windows, target_arch = "x86_64"))]

use std::sync::Mutex;

use riptide_loader::{prepare, win};
use riptide_pe::{MACHINE_AMD64, layout};

const IMAGE_BASE: u64 = 0x1_8000_0000;
const DATA_RVA: u32 = 0x1000;
const DATA_RAW: usize = 0x200;
const INDEX_OFFSET: usize = 0x40;
const TEMPLATE_OFFSET: usize = 0x48;
const IMPORT_OFFSET: usize = 0x60;
const RELOC_OFFSET: usize = 0x80;
const CODE_RVA: u32 = 0x2000;
const CODE_RAW: usize = 0x400;
const TEMPLATE: [u8; 8] = [0x52, 0x69, 0x70, 0x54, 0x4c, 0x53, 0xa5, 0x5a];
// mov rax, gs:[0x58]; ret. Returns the slot address, not the block.
const TLS_PROBE: [u8; 10] = [0x65, 0x48, 0x8b, 0x04, 0x25, 0x58, 0, 0, 0, 0xc3];

// Serialize fixture loads so another test cannot change the thread TLS array
// while the probe selects its slot.
static TLS_LOADS: Mutex<()> = Mutex::new(());

#[test]
fn mapping_a_prepared_dll_assigns_static_tls() {
    let _serial = TLS_LOADS.lock().unwrap();
    let original = synthetic_image(true);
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

#[test]
fn mapping_a_prepared_exe_preserves_static_tls() {
    check_exe_static_tls(false);
}

#[test]
#[should_panic(expected = "template after redirect")]
fn mapping_a_prepared_exe_without_slot_capture_fails_the_template_check() {
    check_exe_static_tls(true);
}

fn check_exe_static_tls(skip_slot_capture: bool) {
    let serial = TLS_LOADS.lock().unwrap();
    let prepared = prepare(&synthetic_image(false)).expect("prepare the synthetic PE32+ EXE");
    assert!(!prepared.info.is_dll(), "keep the original EXE metadata");
    let dir = std::env::temp_dir().join(format!("riptide-exe-static-tls-{}", std::process::id()));

    // Keep the prepared file mapped, but defer the redirect for the first load.
    let mut before = prepared.clone();
    before.info.characteristics |= layout::file_flags::DLL;
    let before = win::load(&before, &dir).expect("map the prepared file before redirect");
    let index_at = (before.base() + DATA_RVA as usize + INDEX_OFFSET) as *mut u32;
    // SAFETY: the fixture puts an aligned DWORD at this address.
    let index = unsafe { index_at.read() };
    let before_template = if index != 0 {
        // SAFETY: the nonzero index was assigned by the OS to this mapping.
        unsafe { read_tls_template(index) }
    } else {
        None
    };

    if skip_slot_capture {
        // SAFETY: the fixture index is writable and no fixture code is running.
        // The redirect sees zero and returns without capturing the OS index.
        unsafe { index_at.write(0) };
    }
    let after = win::load(&prepared, &dir);
    // SAFETY: the first reference still keeps the index mapped.
    let cleared_index = unsafe { index_at.read() };
    let redirected_template = after
        .as_ref()
        .ok()
        .filter(|image| image.base() == before.base() && index != 0)
        .and_then(|image| {
            // SAFETY: the same mapping is still live and its probe returns a slot
            // address. Read the block only if it selected the assigned slot.
            unsafe {
                let probe: extern "system" fn() -> *const *const [u8; TEMPLATE.len()] =
                    std::mem::transmute(image.base() + CODE_RVA as usize);
                if probe() == tls_array().wrapping_add(index as usize) {
                    read_tls_template(index)
                } else {
                    None
                }
            }
        });
    // SAFETY: the index is still writable. Wine uses it during unload, so
    // restore the OS value for cleanup after recording the observations.
    unsafe {
        index_at.write(index);
    }
    let reused_mapping = after.map(|image| {
        let reused = image.base() == before.base();
        // SAFETY: the probe returned and no pointers into the image are used again.
        unsafe { image.unload() };
        reused
    });
    // SAFETY: the last reference is no longer in use.
    unsafe { before.unload() };
    std::fs::remove_dir_all(dir).expect("remove the mapped copy after unloading");
    drop(serial);

    assert_ne!(index, 0, "the OS did not assign a nonzero TLS index");
    assert_eq!(before_template, Some(TEMPLATE), "template before redirect");
    // The same live mapping makes both readings comparable: one OS slot.
    assert!(
        reused_mapping.expect("run the original EXE's TLS redirect"),
        "second load reused the mapping"
    );
    // Zero is for the EXE's TLS code; the redirect keeps its OS slot reachable.
    assert_eq!(cleared_index, 0, "image TLS index after redirect");
    assert_eq!(
        redirected_template,
        Some(TEMPLATE),
        "template after redirect"
    );
}

/// The OS must have assigned this index to the fixture and installed its
/// template for the current thread.
unsafe fn read_tls_template(index: u32) -> Option<[u8; TEMPLATE.len()]> {
    let array = tls_array();
    if array.is_null() {
        return None;
    }
    // SAFETY: the caller guarantees the slot and template were installed.
    unsafe { array.add(index as usize).read().as_ref().copied() }
}

fn tls_array() -> *const *const [u8; TEMPLATE.len()] {
    let array: *const *const [u8; TEMPLATE.len()];
    // SAFETY: on x64 Windows, GS:0x58 is TEB.ThreadLocalStoragePointer.
    unsafe {
        std::arch::asm!("mov {}, gs:[0x58]", out(reg) array, options(readonly, nostack, preserves_flags))
    };
    array
}

/// One writable section with static TLS, an empty import descriptor, and
/// relocations for the three nonzero TLS VAs. The EXE adds a TLS probe in .text.
fn synthetic_image(dll: bool) -> Vec<u8> {
    let (sections, image_size, file_size) = if dll {
        (1u16, 0x2000u32, CODE_RAW)
    } else {
        (2, 0x3000, CODE_RAW + 0x200)
    };
    let mut bytes = vec![0; file_size];
    let mut put = |at: usize, value: &[u8]| bytes[at..at + value.len()].copy_from_slice(value);

    put(0, b"MZ");
    put(layout::DOS_E_LFANEW, &0x40u32.to_le_bytes());
    put(0x40, b"PE\0\0");
    put(0x44, &MACHINE_AMD64.to_le_bytes());
    put(0x46, &sections.to_le_bytes()); // NumberOfSections
    put(0x54, &240u16.to_le_bytes()); // SizeOfOptionalHeader
    let characteristics = 0x0022 | if dll { layout::file_flags::DLL } else { 0 };
    put(0x56, &characteristics.to_le_bytes()); // large address aware, executable image

    let opt = 0x58;
    put(opt, &0x20bu16.to_le_bytes()); // PE32+
    if !dll {
        put(opt + 4, &0x200u32.to_le_bytes()); // SizeOfCode
        put(opt + 20, &CODE_RVA.to_le_bytes()); // BaseOfCode
    }
    put(opt + 8, &0x200u32.to_le_bytes()); // SizeOfInitializedData
    put(opt + 24, &IMAGE_BASE.to_le_bytes());
    put(opt + 32, &0x1000u32.to_le_bytes()); // SectionAlignment
    put(opt + 36, &0x200u32.to_le_bytes()); // FileAlignment
    put(opt + 40, &6u16.to_le_bytes()); // MajorOperatingSystemVersion
    put(opt + 48, &6u16.to_le_bytes()); // MajorSubsystemVersion
    put(opt + 56, &image_size.to_le_bytes()); // SizeOfImage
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

    if !dll {
        let text = section + 40;
        put(text, b".text");
        put(text + 8, &(TLS_PROBE.len() as u32).to_le_bytes()); // VirtualSize
        put(text + 12, &CODE_RVA.to_le_bytes());
        put(text + 16, &0x200u32.to_le_bytes()); // SizeOfRawData
        put(text + 20, &(CODE_RAW as u32).to_le_bytes());
        put(text + 36, &0x6000_0020u32.to_le_bytes()); // code, read/execute
        put(CODE_RAW, &TLS_PROBE);
    }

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
