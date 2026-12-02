use riptide_pe::{ImageInfo, PeError};

const TABLE_RVA: u32 = 0x1000;
const TABLE_OFFSET: usize = 0x200;
const DIRECTORY_OFFSET: usize = 0x58 + 112 + 3 * 8;

/// An in-memory AMD64 PE32+ with one file-backed section at RVA 0x1000.
fn image(rows: &[[u32; 3]]) -> Vec<u8> {
    let mut data = vec![0; 0x400];
    data[..2].copy_from_slice(b"MZ");
    put_u32(&mut data, 0x3c, 0x40);
    data[0x40..0x44].copy_from_slice(b"PE\0\0");
    data[0x44..0x46].copy_from_slice(&0x8664u16.to_le_bytes());
    data[0x46..0x48].copy_from_slice(&1u16.to_le_bytes()); // sections
    data[0x54..0x56].copy_from_slice(&240u16.to_le_bytes()); // optional header size
    data[0x58..0x5a].copy_from_slice(&0x20bu16.to_le_bytes());
    put_u32(&mut data, 0x58 + 56, 0x2000); // image size
    put_u32(&mut data, 0x58 + 60, 0x200); // header size
    put_u32(&mut data, 0x58 + 108, 16); // data directory count
    put_u32(&mut data, DIRECTORY_OFFSET, TABLE_RVA);
    put_u32(&mut data, DIRECTORY_OFFSET + 4, (rows.len() * 12) as u32);
    let section = 0x58 + 240;
    data[section..section + 6].copy_from_slice(b".pdata");
    put_u32(&mut data, section + 8, 0x200); // virtual size
    put_u32(&mut data, section + 12, TABLE_RVA);
    put_u32(&mut data, section + 16, 0x200); // file size
    put_u32(&mut data, section + 20, TABLE_OFFSET as u32);
    for (i, &value) in rows.iter().flatten().enumerate() {
        put_u32(&mut data, TABLE_OFFSET + 4 * i, value);
    }
    data
}

fn put_u32(data: &mut [u8], offset: usize, value: u32) {
    data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

#[test]
fn finds_sorted_half_open_function_ranges() {
    let bytes = image(&[
        [0x1040, 0x1060, 0x1100],
        [0x1060, 0x1080, 0x1104],
        [0x10a0, 0x10c0, 0x1108],
    ]);
    let info = ImageInfo::parse(&bytes).unwrap();
    let ranges = info.function_ranges();
    assert_eq!(ranges.len(), 3);
    assert_eq!(
        (ranges[0].begin, ranges[0].end, ranges[0].unwind),
        (0x1040, 0x1060, 0x1100)
    );
    assert_eq!(info.range_containing(0x1040).unwrap().begin, 0x1040);
    assert_eq!(info.range_containing(0x105f).unwrap().begin, 0x1040);
    assert_eq!(info.range_containing(0x1060).unwrap().begin, 0x1060);
    assert_eq!(info.range_containing(0x10a1).unwrap().begin, 0x10a0);
    for rva in [0x103f, 0x1080, 0x10c0] {
        assert!(info.range_containing(rva).is_none());
    }
}

fn assert_malformed(bytes: &[u8], offending_rva: u32, reason: &str) {
    let error = ImageInfo::parse(bytes).unwrap_err();
    assert!(
        matches!(
            error,
            PeError::MalformedExceptionTable { rva, reason: actual }
                if rva == offending_rva && actual == reason
        ),
        "{error}"
    );
    assert!(error.to_string().contains(&format!("{offending_rva:#x}")));
}

#[test]
fn accepts_an_absent_exception_table() {
    let info = ImageInfo::parse(&image(&[])).unwrap();
    assert!(!info.has_exception_table);
    assert!(info.function_ranges().is_empty());
    assert!(info.range_containing(0x1000).is_none());
}

#[test]
fn rejects_malformed_table_bounds() {
    let mut bytes = image(&[[0x1040, 0x1060, 0x1100]]);
    put_u32(&mut bytes, DIRECTORY_OFFSET + 4, 13);
    assert_malformed(&bytes, TABLE_RVA, "size is not a multiple of 12");

    put_u32(&mut bytes, DIRECTORY_OFFSET + 4, 12);
    put_u32(&mut bytes, DIRECTORY_OFFSET, 0x11fc);
    assert_malformed(&bytes, 0x11fc, "table is not backed by file data");

    put_u32(&mut bytes, DIRECTORY_OFFSET, 0xffff_fffc);
    assert_malformed(&bytes, 0xffff_fffc, "table extends outside the image");

    put_u32(&mut bytes, DIRECTORY_OFFSET, 0);
    assert_malformed(&bytes, 0, "non-empty table has no RVA");
}

#[test]
fn rejects_invalid_function_ranges() {
    let rows = [[0x1060, 0x1080, 0x1100], [0x1040, 0x1060, 0x1100]];
    assert_malformed(&image(&rows), 0x1040, "entries are not sorted");

    let rows = [[0x1040, 0x1080, 0x1100], [0x1060, 0x10a0, 0x1100]];
    assert_malformed(&image(&rows), 0x1060, "entries overlap");

    for end in [0x1040, 0x103f] {
        let rows = [[0x1040, end, 0x1100]];
        assert_malformed(&image(&rows), 0x1040, "begin is not before end");
    }
}

#[test]
fn validates_entry_rvas_against_image_size() {
    let bytes = image(&[[0x1040, 0x2000, 0x1100]]);
    assert!(
        ImageInfo::parse(&bytes)
            .unwrap()
            .range_containing(0x1fff)
            .is_some()
    );

    let rows = [[0x2000, 0x2001, 0x1100]];
    assert_malformed(&image(&rows), 0x2000, "begin is outside the image");
    let rows = [[0x1040, 0x2001, 0x1100]];
    assert_malformed(&image(&rows), 0x2001, "end is outside the image");
    for unwind in [0x2000, 0x1ff9, 0xffff_ffff] {
        let rows = [[0x1040, 0x1060, unwind]];
        assert_malformed(
            &image(&rows),
            unwind & !1,
            "unwind data is outside the image",
        );
    }
}

#[test]
fn resolves_indirect_and_inline_chain_records_without_changing_the_ranges() {
    let mut bytes = image(&[
        [0x1040, 0x1060, 0x1100],
        [0x1060, 0x1080, 0x1001], // Indirect pointer to the first table entry.
        [0x1080, 0x10a0, 0x1110],
    ]);
    bytes[0x300] = 1; // UNWIND_INFO v1, no flags.
    bytes[0x310] = (4 << 3) | 1; // UNW_FLAG_CHAININFO, version 1.
    bytes[0x312] = 1; // One unwind code, padded to two slots.
    bytes.copy_within(0x200..0x20c, 0x318);

    let info = ImageInfo::parse(&bytes).unwrap();
    let primary = info.range_containing(0x1040).unwrap();
    assert_eq!(primary.primary_begin(), None);
    let indirect = info.range_containing(0x1070).unwrap();
    assert_eq!((indirect.begin, indirect.unwind), (0x1060, 0x1001));
    assert_eq!(indirect.primary_begin(), Some(primary.begin));
    let inline = info.range_containing(0x1090).unwrap();
    assert_eq!((inline.begin, inline.unwind), (0x1080, 0x1110));
    assert_eq!(inline.primary_begin(), Some(primary.begin));
}

#[test]
fn preserves_cyclic_or_unreadable_chains() {
    let mut bytes = image(&[
        [0x1040, 0x1060, 0x1001], // Indirect pointer to itself.
        [0x1060, 0x1080, 0x11fc], // Header fits, but chain record does not.
        [0x1080, 0x10a0, 0x1801], // Indirect pointer to a non-file-backed RVA.
    ]);
    bytes[0x3fc] = (4 << 3) | 1;
    let info = ImageInfo::parse(&bytes).unwrap();
    let chains: Vec<_> = info
        .function_ranges()
        .iter()
        .map(|range| (range.unwind, range.primary_begin()))
        .collect();
    assert_eq!(chains, [(0x1001, None), (0x11fc, None), (0x1801, None)]);
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
fn finds_a_known_function_in_its_own_test_executable() {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    }

    let bytes = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    let info = ImageInfo::parse(&bytes).unwrap();
    // SAFETY: A null name requests the current executable's module handle.
    let base = unsafe { GetModuleHandleW(std::ptr::null()) };
    assert!(!base.is_null());
    let function = finds_a_known_function_in_its_own_test_executable as *const ();
    let rva = u32::try_from(function as usize - base as usize).unwrap();
    assert_eq!(info.range_containing(rva).unwrap().begin, rva);
}
