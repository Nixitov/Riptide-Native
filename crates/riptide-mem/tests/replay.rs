use riptide_mem::replay::{Mode, OperationError, Replay, ReplayError};
use riptide_mem::{MemError, MemoryBudget, PageState, Profile};

const FIXTURE: &str = include_str!("fixtures/xmem.events");

#[test]
fn replays_maps_in_file_order_and_tracks_live_aliases() {
    let mut replay = Replay::new(MemoryBudget::low_memory());
    let mut lines = FIXTURE.lines();
    for line in lines.by_ref().take(6) {
        replay.run(line.as_bytes(), Mode::Strict).unwrap();
    }
    let mapped = |replay: &Replay, address| match replay.space().query(address) {
        PageState::Mapped { physical } => physical,
        state => panic!("expected a mapped page at {address:#x}, got {state:?}"),
    };
    let first = mapped(&replay, 0x30000);
    assert_ne!(first.frame(), 80, "trace page IDs must be translated");
    assert_eq!(replay.space().query(0x10000), PageState::Reserved);
    assert_eq!(replay.space().query(0x50000), PageState::Free);

    replay
        .run(lines.next().unwrap().as_bytes(), Mode::Strict)
        .unwrap();
    assert_eq!(mapped(&replay, 0x10000), first);
    assert_eq!(replay.space().physical_refcount(first), Some(2));
    assert_eq!(replay.report().aliases, 1);

    replay
        .run(lines.next().unwrap().as_bytes(), Mode::Strict)
        .unwrap();
    let replacement = mapped(&replay, 0x30000);
    assert_ne!(replacement, first);
    assert_eq!(mapped(&replay, 0x10000), first);
    assert_eq!(replay.space().physical_refcount(first), Some(1));
    assert_eq!(replay.report().aliases, 0);

    replay
        .run(lines.next().unwrap().as_bytes(), Mode::Strict)
        .unwrap();
    assert_eq!(mapped(&replay, 0x20000), first);
    assert_eq!(replay.space().query(0x30000), PageState::Reserved);
    assert_eq!(replay.space().query(0x40000), PageState::Reserved);
    assert_eq!(replay.space().physical_refcount(replacement), Some(0));
    assert_eq!(replay.space().usage().profile, Profile::LowMemory);

    let report = replay.report();
    assert_eq!(report.calls["XMemMapPhysicalPages"], 3);
    assert_eq!(report.calls["XMemAlloc"], 1);
    assert_eq!(report.single_page_maps, 3);
    assert_eq!(report.unique_physical_pages, 2);
    assert_eq!(report.aliases, 1);
    assert_eq!(report.scatter_calls, 1);
    assert_eq!(report.scatter_nonzero_entries, 1);
    assert_eq!(report.scatter_zero_entries, 2);
    assert!(report.failures.is_empty());
}

#[test]
fn strict_stops_and_continue_reports_named_failures() {
    let events = "\
1 0 XMemVirtualAlloc at=0x10000 size=65536 kind=0x2000 flags=0
2 0 XMemMapPhysicalPages address=0x10000 n=2 pages=80
3 0 XMemMapPhysicalPages address=0x10000 n=1 pages=80
4 0 XMemAllocatePhysicalPages pages=80
5 0 XMemMapPhysicalPages address=0x10000 n=1 pages=80";
    let mut strict = Replay::new(MemoryBudget::default_profile());
    let error = strict.run(events.as_bytes(), Mode::Strict).unwrap_err();
    assert!(matches!(error, ReplayError::MalformedLine { line: 2, .. }));
    assert!(error.to_string().contains("MalformedLine at line 2"));
    assert_eq!(strict.space().query(0x10000), PageState::Reserved);
    assert_eq!(strict.space().usage().physical_pages.in_use, 0);

    let mut replay = Replay::new(MemoryBudget::default_profile());
    replay.run(events.as_bytes(), Mode::Continue).unwrap();
    let report = replay.report();
    assert_eq!(report.failures.len(), 2);
    assert!(matches!(
        report.failures[1],
        ReplayError::Operation {
            line: 3,
            seq: 3,
            error: OperationError::UnknownTracePage(80),
            ..
        }
    ));
    assert!(report.failures[1].to_string().contains("UnknownTracePage"));
    assert!(matches!(
        replay.space().query(0x10000),
        PageState::Mapped { .. }
    ));
}

#[test]
fn models_commit_placeholder_replacement_and_frees() {
    let mut replay = Replay::new(MemoryBudget::default_profile());
    let setup = "\
1 0 XMemVirtualAlloc at=0x10000 size=0x30000 kind=0x2000 flags=0
2 0 VirtualFree address=0x10000 size=0x10000 kind=0x8002 return=1
3 0 XMemVirtualAlloc at=0x10000 size=0x10000 kind=0x6000 flags=0
4 0 XMemVirtualAlloc at=0x30000 size=0x10000 kind=0x1000 flags=0
5 0 XMemAllocatePhysicalPages pages=80,96
6 0 XMemMapPhysicalPages address=0x10000 n=2 pages=80,96";
    replay.run(setup.as_bytes(), Mode::Strict).unwrap();
    assert!(matches!(
        replay.space().query(0x30000),
        PageState::Committed { .. }
    ));
    assert!(matches!(
        replay.space().query(0x10000),
        PageState::Mapped { .. }
    ));
    let frees = "\
7 1 XMemMapPhysicalPages address=0x10000 n=2 pages=null
8 1 XMemFreePhysicalPages pages=80,96
9 1 VirtualFree address=0x10000 size=0 kind=0x8000 return=1
10 1 VirtualFree address=0x30000 size=0x10000 kind=0x4000 return=1";
    replay.run(frees.as_bytes(), Mode::Strict).unwrap();
    assert_eq!(replay.space().query(0x10000), PageState::Free);
    assert_eq!(replay.space().query(0x20000), PageState::Reserved);
    assert_eq!(replay.space().query(0x30000), PageState::Reserved);
    assert_eq!(replay.space().usage().physical_pages.in_use, 0);
    assert_eq!(replay.report().single_page_maps, 0);
}

// Adapted from withdrawn #244 (commit 42ccf10); replay-specific coverage is
// not duplicated by #260's AddressSpace conformance tests.
#[test]
fn replay_budget_failures_are_named_and_room_is_reused_after_release() {
    let mut budget = MemoryBudget::low_memory();
    budget.physical_pages = 1;
    budget.alias_pages = 0;
    let mut replay = Replay::new(budget);
    replay
        .run(
            &b"1 0 XMemVirtualAlloc at=0x10000 size=0x20000 kind=0x2000 flags=0\n\
              2 0 XMemAllocatePhysicalPages pages=80"[..],
            Mode::Strict,
        )
        .unwrap();
    let before = replay.space().usage();
    let error = replay
        .run(&b"3 0 XMemAllocatePhysicalPages pages=96"[..], Mode::Strict)
        .unwrap_err();
    assert!(matches!(
        error,
        ReplayError::Operation {
            error: OperationError::Memory(MemError::BudgetExceeded {
                resource: riptide_mem::BudgetResource::PhysicalPages,
                requested: 1,
                in_use: 1,
                cap: 1,
            }),
            ..
        }
    ));
    assert_eq!(replay.space().usage(), before);
    replay
        .run(
            &b"4 0 XMemMapPhysicalPages address=0x10000 n=1 pages=80"[..],
            Mode::Strict,
        )
        .unwrap();
    let before_map = replay.space().usage();
    let error = replay
        .run(
            &b"5 0 XMemMapPhysicalPages address=0x20000 n=1 pages=80"[..],
            Mode::Strict,
        )
        .unwrap_err();
    assert!(matches!(
        error,
        ReplayError::Operation {
            error: OperationError::Memory(MemError::BudgetExceeded {
                resource: riptide_mem::BudgetResource::AliasPages,
                requested: 1,
                in_use: 0,
                cap: 0,
            }),
            ..
        }
    ));
    assert_eq!(replay.space().usage(), before_map);
    assert!(matches!(
        replay.space().query(0x20000),
        PageState::Reserved
    ));
    replay
        .run(
            &b"6 0 XMemMapPhysicalPages address=0x10000 n=1 pages=null\n\
              7 0 XMemFreePhysicalPages pages=80\n\
              8 0 XMemAllocatePhysicalPages pages=96"[..],
            Mode::Strict,
        )
        .unwrap();
    assert_eq!(replay.space().usage().physical_pages.in_use, 1);
}

#[test]
fn scatter_budget_failure_keeps_prefix_and_leaves_failing_entry_unchanged() {
    let mut budget = MemoryBudget::low_memory();
    budget.alias_pages = 0;
    let mut replay = Replay::new(budget);
    replay
        .run(
            &b"1 0 XMemVirtualAlloc at=0x10000 size=0x30000 kind=0x2000 flags=0\n\
              2 0 XMemAllocatePhysicalPages pages=80,96\n\
              3 0 XMemMapPhysicalPages address=0x10000 n=1 pages=80"[..],
            Mode::Strict,
        )
        .unwrap();
    let before = replay.space().usage();
    let error = replay
        .run(
            &b"4 0 XMemMapPhysicalPagesScatter n=2 addresses=0x20000,0x30000 pages=96,80"[..],
            Mode::Strict,
        )
        .unwrap_err();
    assert!(matches!(
        error,
        ReplayError::Operation {
            error: OperationError::Memory(MemError::BudgetExceeded {
                resource: riptide_mem::BudgetResource::AliasPages,
                ..
            }),
            ..
        }
    ));
    assert!(matches!(
        replay.space().query(0x20000),
        PageState::Mapped { .. }
    ));
    assert_eq!(replay.space().usage(), before);
    assert_eq!(replay.space().query(0x30000), PageState::Reserved);
}
