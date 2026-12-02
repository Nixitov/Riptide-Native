//! Device-free directory tests with synthetic data.

use riptide_mem::{
    AddressSpace, BudgetResource, BuildReport, Directory, DirectoryBuildError, MemError,
    MemoryBudget, PAGE_SIZE, PageState,
};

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
