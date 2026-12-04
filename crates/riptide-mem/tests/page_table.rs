//! Synthetic tests for the title memory model. No device, no title.

use riptide_mem::{AddressSpace, MAX_ADDRESS, MemError, PAGE_SIZE, PageNumber, PageState};

const A: u64 = 0x10000;
const B: u64 = 0x20000;
const C: u64 = 0x30000;

#[test]
fn reserve_is_visible_and_release_trims() {
    let mut space = AddressSpace::new();
    space.reserve(A..C).unwrap();
    assert_eq!(space.query(A), PageState::Reserved);
    assert_eq!(space.query(C - 1), PageState::Reserved);
    assert_eq!(space.query(C), PageState::Free);
    assert_eq!(space.reserved_pages(), 2);

    space.release(A..B).unwrap();
    assert_eq!(space.query(A), PageState::Free);
    assert_eq!(space.query(B), PageState::Reserved);
    assert_eq!(space.reserved_pages(), 1);
}

#[test]
fn commit_zeroes_and_recommit_reads_zero() {
    let mut space = AddressSpace::new();
    space.reserve(A..B).unwrap();
    space.commit(A..B).unwrap();
    assert!(matches!(space.query(A), PageState::Committed { .. }));
    space.write(A, &[0xaa; 8]).unwrap();
    let mut bytes = [0u8; 8];
    space.read(A, &mut bytes).unwrap();
    assert_eq!(bytes, [0xaa; 8]);

    space.decommit(A..B).unwrap();
    assert_eq!(space.query(A), PageState::Reserved);
    space.commit(A..B).unwrap();
    let mut bytes = [0u8; 8];
    space.read(A, &mut bytes).unwrap();
    assert_eq!(bytes, [0u8; 8]);
}

#[test]
fn continued_physical_pages_preserve_every_byte() {
    let mut space = AddressSpace::new();
    let end = A + 3 * PAGE_SIZE;
    space.reserve(A..end).unwrap();
    let pages = space.allocate_physical(3).unwrap();
    space.map(A, &pages).unwrap();

    let len = (3 * PAGE_SIZE) as usize;
    let pattern: Vec<u8> = (0..len).map(|index| (index % 251) as u8).collect();
    space.write(A, &pattern).unwrap();
    let mut bytes = vec![0u8; len];
    space.read(A, &mut bytes).unwrap();
    assert_eq!(bytes, pattern);

    for page in &pages {
        assert_eq!(space.physical_refcount(*page), Some(1));
    }
    space.unmap(A, 3).unwrap();
    space.free_physical(&pages).unwrap();
    for page in &pages {
        assert_eq!(space.physical_refcount(*page), None);
    }
}

#[test]
fn commit_requires_a_reservation() {
    let mut space = AddressSpace::new();
    let error = space.commit(A..B).unwrap_err();
    assert_eq!(error, MemError::NotReserved(A));
}

#[test]
fn committed_pages_do_not_alias_implicitly() {
    let mut space = AddressSpace::new();
    space.reserve(A..B).unwrap();
    space.reserve(B..C).unwrap();
    space.commit(A..B).unwrap();
    space.commit(B..C).unwrap();
    space.write(A, &[7; 16]).unwrap();
    let mut bytes = [0u8; 16];
    space.read(B, &mut bytes).unwrap();
    assert_eq!(bytes, [0u8; 16]);
}

#[test]
fn physical_map_and_alias_share_bytes_and_refcounts() {
    let mut space = AddressSpace::new();
    space.reserve(A..B).unwrap();
    space.reserve(B..C).unwrap();
    let pages = space.allocate_physical(1).unwrap();
    assert_eq!(pages[0].frame() % 16, 0);
    assert_eq!(space.physical_refcount(pages[0]), Some(0));

    space.map(A, &pages).unwrap();
    space.write(A, &[9; 32]).unwrap();
    assert_eq!(space.physical_refcount(pages[0]), Some(1));

    space.map(B, &pages).unwrap();
    let mut bytes = [0u8; 32];
    space.read(B, &mut bytes).unwrap();
    assert_eq!(bytes, [9; 32]);
    assert_eq!(space.physical_refcount(pages[0]), Some(2));

    space.unmap(A, 1).unwrap();
    assert_eq!(space.physical_refcount(pages[0]), Some(1));
    space.unmap(B, 1).unwrap();
    assert_eq!(space.physical_refcount(pages[0]), Some(0));
}

#[test]
fn freeing_a_mapped_physical_page_fails() {
    let mut space = AddressSpace::new();
    space.reserve(A..B).unwrap();
    let pages = space.allocate_physical(1).unwrap();
    space.map(A, &pages).unwrap();
    assert!(matches!(
        space.free_physical(&pages),
        Err(MemError::PhysicalPageBusy { refs: 1, .. })
    ));
    space.unmap(A, 1).unwrap();
    space.free_physical(&pages).unwrap();
    assert_eq!(space.physical_refcount(pages[0]), None);
}

#[test]
fn duplicate_physical_pages_are_rejected_atomically() {
    let mut space = AddressSpace::new();
    let pages = space.allocate_physical(2).unwrap();
    let before = space.usage();
    assert_eq!(
        space.free_physical(&[pages[0], pages[0]]),
        Err(MemError::DuplicatePhysicalPage(pages[0]))
    );
    assert_eq!(space.usage(), before);
    assert_eq!(space.physical_refcount(pages[0]), Some(0));
    assert_eq!(space.physical_refcount(pages[1]), Some(0));
    space.free_physical(&pages).unwrap();
}

#[test]
fn a_freed_page_number_is_reused() {
    let mut space = AddressSpace::new();
    let pages = space.allocate_physical(2).unwrap();
    space.free_physical(&pages[..1]).unwrap();
    let again = space.allocate_physical(1).unwrap();
    assert_eq!(again[0], pages[0]);
}

#[test]
fn unmap_refuses_a_committed_page_without_touching_the_prefix() {
    let mut space = AddressSpace::new();
    space.reserve(A..C + PAGE_SIZE).unwrap();
    space.commit(B..C).unwrap();
    let pages = space.allocate_physical(1).unwrap();
    space.map(A, &pages).unwrap();
    space.map(C, &pages).unwrap();
    space.write(A, &[7; 8]).unwrap();
    space.write(B, &[9; 8]).unwrap();
    let committed = space.query(B);
    let usage = space.usage();

    assert_eq!(space.unmap(A, 2), Err(MemError::CommittedPage(B)));
    assert_eq!(space.query(A), PageState::Mapped { physical: pages[0] });
    assert_eq!(space.query(B), committed);
    assert_eq!(space.physical_refcount(pages[0]), Some(2));
    assert_eq!(space.usage(), usage);

    let mut bytes = [0; 8];
    space.read(A, &mut bytes).unwrap();
    assert_eq!(bytes, [7; 8]);
    space.read(B, &mut bytes).unwrap();
    assert_eq!(bytes, [9; 8]);
}

#[test]
fn malformed_ranges_are_rejected() {
    let mut space = AddressSpace::new();
    assert_eq!(space.reserve(A..A).unwrap_err(), MemError::EmptyRange);
    assert!(matches!(
        space.reserve(A + 1..B).unwrap_err(),
        MemError::UnalignedRange { .. }
    ));
    assert_eq!(
        space.reserve(0..MAX_ADDRESS + PAGE_SIZE).unwrap_err(),
        MemError::OutOfAddressSpace(MAX_ADDRESS + PAGE_SIZE)
    );
}

#[test]
fn release_refuses_a_mapped_page() {
    let mut space = AddressSpace::new();
    space.reserve(A..B).unwrap();
    let pages = space.allocate_physical(1).unwrap();
    space.map(A, &pages).unwrap();
    assert_eq!(space.release(A..B).unwrap_err(), MemError::MappedPage(A));
}

#[test]
fn decommit_refuses_a_mapped_page() {
    let mut space = AddressSpace::new();
    space.reserve(A..B).unwrap();
    let pages = space.allocate_physical(1).unwrap();
    space.map(A, &pages).unwrap();
    assert_eq!(space.decommit(A..B).unwrap_err(), MemError::MappedPage(A));
}

#[test]
fn decommit_refuses_a_mapped_page_without_touching_the_prefix() {
    let mut space = AddressSpace::new();
    space.reserve(A..C).unwrap();
    space.commit(A..B).unwrap();
    let pages = space.allocate_physical(1).unwrap();
    space.map(B, &pages).unwrap();

    assert_eq!(space.decommit(A..C).unwrap_err(), MemError::MappedPage(B));
    assert!(matches!(space.query(A), PageState::Committed { .. }));
    assert!(matches!(space.query(B), PageState::Mapped { .. }));
}

#[test]
fn release_refuses_a_mapped_page_without_touching_the_prefix() {
    let mut space = AddressSpace::new();
    space.reserve(A..C).unwrap();
    space.commit(A..B).unwrap();
    let pages = space.allocate_physical(1).unwrap();
    space.map(B, &pages).unwrap();

    assert_eq!(space.release(A..C).unwrap_err(), MemError::MappedPage(B));
    assert!(matches!(space.query(A), PageState::Committed { .. }));
    assert!(matches!(space.query(B), PageState::Mapped { .. }));
}

#[test]
fn read_and_write_cross_a_page_boundary() {
    let mut space = AddressSpace::new();
    space.reserve(A..C).unwrap();
    space.commit(A..C).unwrap();
    let at = B - 8;
    let pattern: Vec<u8> = (0..24).collect();
    space.write(at, &pattern).unwrap();
    let mut bytes = vec![0u8; 24];
    space.read(at, &mut bytes).unwrap();
    assert_eq!(bytes, pattern);
}

#[test]
fn a_mapping_replaces_the_previous_one() {
    let mut space = AddressSpace::new();
    space.reserve(A..B).unwrap();
    let pages = space.allocate_physical(2).unwrap();
    space.map(A, &pages[..1]).unwrap();
    space.write(A, &[1; 8]).unwrap();
    space.map(A, &pages[1..]).unwrap();
    let mut bytes = [0u8; 8];
    space.read(A, &mut bytes).unwrap();
    assert_eq!(bytes, [0u8; 8], "the second physical page is zero");
    assert_eq!(space.physical_refcount(pages[0]), Some(0));
    assert_eq!(space.physical_refcount(pages[1]), Some(1));
}

#[test]
fn mapping_an_unknown_physical_page_fails() {
    let mut space = AddressSpace::new();
    space.reserve(A..B).unwrap();
    let unknown = PageNumber::from_frame(0x10_0000).unwrap();
    assert_eq!(
        space.map(A, &[unknown]).unwrap_err(),
        MemError::UnknownPhysicalPage(unknown)
    );
}

#[test]
fn alias_requires_a_mapped_source() {
    let mut space = AddressSpace::new();
    space.reserve(A..C).unwrap();
    assert_eq!(
        space.alias(B, A, PAGE_SIZE).unwrap_err(),
        MemError::NotMapped(A)
    );
}

#[test]
fn an_overlapping_alias_keeps_a_snapshot() {
    let mut space = AddressSpace::new();
    space.reserve(A..A + 3 * PAGE_SIZE).unwrap();
    let pages = space.allocate_physical(2).unwrap();
    space.map(A, &pages).unwrap();
    space.write(A, &[5; 8]).unwrap();

    // Source A..A+2 pages is [p0, p1]; target A+1 page..A+3 pages overlaps p1.
    space.alias(A + PAGE_SIZE, A, 2 * PAGE_SIZE).unwrap();
    assert_eq!(space.query(A), PageState::Mapped { physical: pages[0] });
    assert_eq!(
        space.query(A + PAGE_SIZE),
        PageState::Mapped { physical: pages[0] }
    );
    assert_eq!(
        space.query(A + 2 * PAGE_SIZE),
        PageState::Mapped { physical: pages[1] }
    );

    let mut bytes = [0u8; 8];
    space.read(A + PAGE_SIZE, &mut bytes).unwrap();
    assert_eq!(bytes, [5; 8], "the snapshot kept the source's bytes");
    assert_eq!(space.physical_refcount(pages[0]), Some(2));
    assert_eq!(space.physical_refcount(pages[1]), Some(1));
}

#[test]
fn the_model_represents_the_captured_page_count() {
    let mut space = AddressSpace::new();
    let count = 36_025u64;
    space.reserve(0..count * PAGE_SIZE).unwrap();
    assert_eq!(space.reserved_pages(), count);
    assert_eq!(space.region_count(), 1);
    assert_eq!(space.query((count - 1) * PAGE_SIZE), PageState::Reserved);
    assert_eq!(space.query(count * PAGE_SIZE), PageState::Free);
}
