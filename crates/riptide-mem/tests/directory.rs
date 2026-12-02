//! Device-free directory tests with synthetic data.

use std::io::{self, Write};

use riptide_mem::{
    AddressSpace, BudgetResource, BuildReport, Directory, DirectoryBuildError, MemError,
    MemoryBudget, PAGE_SIZE, PageState,
};

/// A writer that returns an error after exactly `fail_after` bytes.
struct FailingWriter {
    buf: Vec<u8>,
    fail_after: usize,
}

impl FailingWriter {
    fn new(fail_after: usize) -> Self {
        Self {
            buf: Vec::new(),
            fail_after,
        }
    }
}

impl Write for FailingWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let remaining = self.fail_after.saturating_sub(self.buf.len());
        if remaining == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "synthetic write failure",
            ));
        }
        let n = data.len().min(remaining);
        self.buf.extend_from_slice(&data[..n]);
        if n < data.len() {
            Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "synthetic write failure",
            ))
        } else {
            Ok(n)
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

const ENTRIES: u64 = 1 << 21;
const LIMIT: u64 = 1 << 37;
const HIGH: u64 = (1 << 40) - PAGE_SIZE;

#[test]
fn resolves_the_bytes_on_both_sides_of_a_page_boundary() {
    let mut space = AddressSpace::new();
    space.reserve(0..2 * PAGE_SIZE).unwrap();
    space.commit(0..2 * PAGE_SIZE).unwrap();
    space.write(0, &[0x17]).unwrap();
    space
        .write(PAGE_SIZE - 2, &[0x29, 0x3b, 0x4d, 0x5f])
        .unwrap();
    space.write(2 * PAGE_SIZE - 1, &[0x61]).unwrap();

    let directory = Directory::build(&mut space).unwrap();
    for (address, expected_offset, expected_byte) in [
        (0, 0, 0x17),
        (PAGE_SIZE - 2, PAGE_SIZE - 2, 0x29),
        (PAGE_SIZE - 1, PAGE_SIZE - 1, 0x3b),
        (PAGE_SIZE, 0, 0x4d),
        (PAGE_SIZE + 1, 1, 0x5f),
        (2 * PAGE_SIZE - 1, PAGE_SIZE - 1, 0x61),
    ] {
        let (backing, offset) = directory.resolve(address).unwrap();
        let mut direct = [0];
        space.read(address, &mut direct).unwrap();
        assert_eq!(offset, expected_offset);
        assert_eq!(
            space.backing_bytes(backing).unwrap()[offset as usize],
            direct[0]
        );
        assert_eq!(direct, [expected_byte]);
    }
    assert_ne!(
        directory.resolve(0).unwrap().0,
        directory.resolve(PAGE_SIZE).unwrap().0
    );
}

#[test]
fn synthetic_40_bit_layout_reports_mappings_holes_and_out_of_range_pages() {
    let private = PAGE_SIZE;
    let mapped = 1_u64 << 32;
    let alias = LIMIT - PAGE_SIZE;
    let unmapped = mapped + PAGE_SIZE;
    let mut space = AddressSpace::with_budget(MemoryBudget::low_memory());
    for base in [private, mapped, unmapped, alias, HIGH] {
        space.reserve(base..base + PAGE_SIZE).unwrap();
    }
    space.commit(private..private + PAGE_SIZE).unwrap();
    let physical = space.allocate_physical(1).unwrap();
    space.map(mapped, &physical).unwrap();
    space.map(unmapped, &physical).unwrap();
    space.unmap(unmapped, 1).unwrap();
    space.alias(alias, mapped, PAGE_SIZE).unwrap();
    space.write(mapped, &[0x31]).unwrap();
    space.write(alias + PAGE_SIZE - 1, &[0x72]).unwrap();

    let directory = Directory::build(&mut space).unwrap();
    let report = directory.report();
    let usage = space.usage();
    println!("{report:?}");
    println!(
        "{} directory entries: {:?}",
        usage.profile.name(),
        usage.shader_directory_entries
    );
    assert_eq!(
        report,
        BuildReport {
            mapped_pages: 3,
            holes: ENTRIES - 3,
            aliases: 1,
        }
    );
    assert_eq!(space.query(unmapped), PageState::Reserved);
    assert_eq!(space.query(HIGH), PageState::Reserved);
    for address in [0, unmapped, LIMIT, HIGH, u64::MAX] {
        assert_eq!(directory.resolve(address), None, "{address:#x}");
    }
    let first = directory.resolve(mapped).unwrap();
    assert_ne!(directory.resolve(private).unwrap().0, first.0);
    for (within, expected) in [(0, 0x31), (PAGE_SIZE - 1, 0x72)] {
        let (backing, offset) = directory.resolve(alias + within).unwrap();
        assert_eq!(Some((backing, offset)), directory.resolve(mapped + within));
        assert_eq!(offset, within);
        let mut direct = [0];
        space.read(alias + within, &mut direct).unwrap();
        assert_eq!(
            space.backing_bytes(backing).unwrap()[offset as usize],
            direct[0]
        );
        assert_eq!(direct, [expected]);
    }

    // Later page table changes do not alter the captured mappings.
    space.unmap(mapped, 1).unwrap();
    assert_eq!(directory.resolve(mapped), Some(first));
    assert_eq!(space.query(mapped), PageState::Reserved);
    drop(directory);
    space.release_directory_entries(ENTRIES).unwrap();

    space.reserve(LIMIT..LIMIT + 3 * PAGE_SIZE).unwrap();
    space.commit(LIMIT..LIMIT + PAGE_SIZE).unwrap();
    space.alias(LIMIT + PAGE_SIZE, alias, PAGE_SIZE).unwrap();
    space.map(HIGH, &physical).unwrap();
    let before = space.usage();
    let error = Directory::build(&mut space).unwrap_err();
    println!("{error}");
    assert_eq!(
        error,
        DirectoryBuildError::AddressOutOfRange {
            ranges: vec![LIMIT..LIMIT + 2 * PAGE_SIZE, HIGH..1 << 40],
        },
    );
    assert_eq!(space.usage(), before);
}

#[test]
fn serializes_every_entry_in_little_endian_page_order() {
    let mut space = AddressSpace::new();
    space.reserve(0..PAGE_SIZE).unwrap();
    space.commit(0..PAGE_SIZE).unwrap();
    space.reserve(LIMIT - PAGE_SIZE..LIMIT).unwrap();
    space.commit(LIMIT - PAGE_SIZE..LIMIT).unwrap();
    let directory = Directory::build(&mut space).unwrap();
    let serialized = directory.serialize();

    assert_eq!(serialized.len(), 16 * 1024 * 1024);
    // The first allocated slot (ID 0) must not be encoded as a hole.
    assert_eq!(&serialized[..8], &[1, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(
        &serialized[serialized.len() - 8..],
        &[2, 0, 0, 0, 0, 0, 0, 0]
    );
    let (entries, trailing) = serialized.as_chunks::<8>();
    assert!(trailing.is_empty());
    for (page, entry) in entries.iter().enumerate() {
        let id = u32::from_le_bytes(entry[..4].try_into().unwrap());
        let offset = u32::from_le_bytes(entry[4..].try_into().unwrap());
        if id == 0 {
            assert_eq!(offset, 0, "hole at page {page}");
        }
        let address = page as u64 * PAGE_SIZE + PAGE_SIZE - 1;
        let decoded = id
            .checked_sub(1)
            .map(|id| (id as usize, u64::from(offset) + PAGE_SIZE - 1));
        assert_eq!(decoded, directory.resolve(address), "page {page}");
    }
}

#[test]
fn low_memory_charges_all_entries_before_allowing_another_build() {
    let mut space = AddressSpace::with_budget(MemoryBudget::low_memory());
    let directory = Directory::build(&mut space).unwrap();
    let full = space.usage();
    assert_eq!(full.shader_directory_entries.in_use, ENTRIES);
    assert_eq!(
        Directory::build(&mut space).unwrap_err(),
        DirectoryBuildError::Budget(MemError::BudgetExceeded {
            resource: BudgetResource::ShaderDirectoryEntries,
            requested: ENTRIES,
            in_use: ENTRIES,
            cap: ENTRIES,
        }),
    );
    assert_eq!(space.usage(), full);

    drop(directory);
    space.release_directory_entries(ENTRIES).unwrap();
    assert_eq!(space.usage().shader_directory_entries.in_use, 0);
    assert!(Directory::build(&mut space).is_ok());
}

#[test]
fn write_to_is_byte_identical_to_serialize_for_holes_and_aliases() {
    // Build a layout with two backed pages (one alias) and a hole in between.
    let mut space = AddressSpace::new();
    let mapped = 1_u64 << 32;
    let alias = mapped + 2 * PAGE_SIZE; // one hole between mapped and alias
    for base in [mapped, alias] {
        space.reserve(base..base + PAGE_SIZE).unwrap();
    }
    let physical = space.allocate_physical(1).unwrap();
    space.map(mapped, &physical).unwrap();
    space.alias(alias, mapped, PAGE_SIZE).unwrap();

    let directory = Directory::build(&mut space).unwrap();
    let via_serialize = directory.serialize();
    let mut via_write_to = Vec::new();
    directory.write_to(&mut via_write_to).unwrap();

    assert_eq!(via_write_to, via_serialize);
}

#[test]
fn write_to_is_byte_identical_to_serialize_for_full_16_mib_directory() {
    let mut space = AddressSpace::new();
    space.reserve(0..PAGE_SIZE).unwrap();
    space.commit(0..PAGE_SIZE).unwrap();
    space.reserve(LIMIT - PAGE_SIZE..LIMIT).unwrap();
    space.commit(LIMIT - PAGE_SIZE..LIMIT).unwrap();

    let directory = Directory::build(&mut space).unwrap();
    let via_serialize = directory.serialize();
    let mut via_write_to = Vec::new();
    directory.write_to(&mut via_write_to).unwrap();

    assert_eq!(via_write_to.len(), 16 * 1024 * 1024);
    assert_eq!(via_write_to, via_serialize);
}

#[test]
fn write_to_propagates_writer_error_at_chunk_boundary() {
    // The fixed stack buffer is 4096 bytes; fail exactly at that boundary.
    let mut space = AddressSpace::new();
    space.reserve(0..PAGE_SIZE).unwrap();
    space.commit(0..PAGE_SIZE).unwrap();
    let directory = Directory::build(&mut space).unwrap();

    let mut writer = FailingWriter::new(4096);
    let err = directory.write_to(&mut writer).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::WriteZero);
}

#[test]
fn write_to_propagates_writer_error_mid_chunk() {
    // Fail mid-way through the first chunk (100 bytes in).
    let mut space = AddressSpace::new();
    space.reserve(0..PAGE_SIZE).unwrap();
    space.commit(0..PAGE_SIZE).unwrap();
    let directory = Directory::build(&mut space).unwrap();

    let mut writer = FailingWriter::new(100);
    let err = directory.write_to(&mut writer).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::WriteZero);
}
