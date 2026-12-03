use riptide_mem::MemoryBudget;
use riptide_mem::replay::{Mode, Replay};

const BUDGET: MemoryBudget = MemoryBudget::low_memory();

fn replay(events: &str) -> Replay {
    let mut replay = Replay::new(BUDGET).with_transcript();
    replay.run(events.as_bytes(), Mode::Continue).unwrap();
    replay
}

#[test]
fn transcript_preserves_map_order_when_counts_and_final_mappings_match() {
    let first = replay(
        "\
1 0 XMemVirtualAlloc at=0x10000 size=0x20000 kind=0x2000 flags=0
2 0 XMemAllocatePhysicalPages pages=11,12
3 1 XMemMapPhysicalPages address=0x10000 n=1 pages=11
4 2 XMemMapPhysicalPages address=0x20000 n=1 pages=12",
    );
    let second = replay(
        "\
1 0 XMemVirtualAlloc at=0x10000 size=0x20000 kind=0x2000 flags=0
2 0 XMemAllocatePhysicalPages pages=11,12
3 2 XMemMapPhysicalPages address=0x20000 n=1 pages=12
4 1 XMemMapPhysicalPages address=0x10000 n=1 pages=11",
    );

    assert_eq!(
        first.report().single_page_maps,
        second.report().single_page_maps
    );
    assert_eq!(first.report().calls, second.report().calls);
    assert_eq!(first.space().query(0x10000), second.space().query(0x10000));
    assert_eq!(first.space().query(0x20000), second.space().query(0x20000));
    assert_ne!(first.transcript(), second.transcript());
}

#[test]
fn failed_single_page_map_is_not_recorded_as_applied() {
    let replay = replay(
        "\
1 0 XMemVirtualAlloc at=0x10000 size=0x10000 kind=0x2000 flags=0
2 0 XMemAllocatePhysicalPages pages=11
3 1 XMemMapPhysicalPages address=0x10000 n=1 pages=11
4 2 XMemMapPhysicalPages address=0x10000 n=1 pages=99",
    );

    assert_eq!(replay.transcript().len(), 1);
    assert_eq!(replay.transcript()[0].seq, 3);
    assert_eq!(replay.report().failures.len(), 1);
}

#[test]
fn transcript_is_empty_by_default() {
    let mut replay = Replay::new(BUDGET);
    replay
        .run(
            "1 0 XMemVirtualAlloc at=0x10000 size=0x10000 kind=0x2000 flags=0\n2 0 XMemAllocatePhysicalPages pages=11\n3 1 XMemMapPhysicalPages address=0x10000 n=1 pages=11".as_bytes(),
            Mode::Strict,
        )
        .unwrap();
    assert!(replay.transcript().is_empty());
}
