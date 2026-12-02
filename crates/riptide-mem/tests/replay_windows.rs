use std::ops::RangeInclusive;

use riptide_mem::replay::{
    DuplicateWindowName, Mode, Replay, Window, WindowCounts, WindowExpectation, WindowMismatch,
};
use riptide_mem::{MemoryBudget, PageState};

const EVENTS: &str = include_str!("fixtures/replay-windows.events");
const BUDGET: MemoryBudget = MemoryBudget::low_memory();

fn window(name: &str, frames: RangeInclusive<u64>) -> Window {
    Window {
        name: name.into(),
        frames,
    }
}

#[test]
fn counts_interleaved_events_in_each_window_without_changing_replay() {
    let mut replay = Replay::with_windows(
        BUDGET,
        vec![
            window("boot", 0..=0),
            window("filler", 2..=3),
            window("ring", 5..=5),
            window("scatter", 6..=6),
            window("overlap", 3..=5),
            window("empty", 4..=4),
            window("reversed", RangeInclusive::new(5, 3)),
            window("repeat", 7..=7),
        ],
    )
    .unwrap();
    replay.run(EVENTS.as_bytes(), Mode::Continue).unwrap();

    let report = replay.report();
    assert_eq!(
        report.windows["boot"].counts,
        WindowCounts {
            calls: [
                ("D3D12ConfigureVirtualMemoryX".into(), 1),
                ("XMemAllocatePhysicalPages".into(), 1),
                ("XMemVirtualAlloc".into(), 1),
            ]
            .into(),
            pages_allocated: 2,
            ..WindowCounts::default()
        }
    );
    assert_eq!(
        report.windows["filler"].counts,
        WindowCounts {
            calls: [
                ("XMemAlloc".into(), 1),
                ("XMemAllocatePhysicalPages".into(), 1),
                ("XMemFreePhysicalPages".into(), 1),
            ]
            .into(),
            pages_allocated: 1,
            ..WindowCounts::default()
        }
    );
    assert_eq!(
        report.windows["ring"].counts,
        WindowCounts {
            calls: [("XMemMapPhysicalPages".into(), 6)].into(),
            single_page_maps: 6,
            first_mapped_pages: 2,
            aliases_created: 2,
            failures: 1,
            ..WindowCounts::default()
        }
    );
    assert_eq!(
        report.windows["scatter"].counts,
        WindowCounts {
            calls: [("XMemMapPhysicalPagesScatter".into(), 2)].into(),
            scatter_calls: 2,
            scatter_aliases: 2,
            scatter_nonzero_entries: 3,
            scatter_zero_entries: 3,
            failures: 2,
            ..WindowCounts::default()
        }
    );
    // The first frame-6 scatter maps its first entry, then fails on unknown
    // trace page 99. Its successful prefix alias is charged to this window.
    assert_eq!(
        report.windows["overlap"].counts,
        WindowCounts {
            calls: [
                ("XMemAllocatePhysicalPages".into(), 1),
                ("XMemFreePhysicalPages".into(), 1),
                ("XMemMapPhysicalPages".into(), 6),
            ]
            .into(),
            single_page_maps: 6,
            first_mapped_pages: 2,
            pages_allocated: 1,
            aliases_created: 2,
            failures: 1,
            ..WindowCounts::default()
        }
    );
    assert_eq!(report.windows["empty"].counts, WindowCounts::default());
    assert_eq!(report.windows["reversed"].counts, WindowCounts::default());
    assert_eq!(
        report.windows["repeat"].counts,
        WindowCounts {
            calls: [("XMemMapPhysicalPages".into(), 1)].into(),
            single_page_maps: 1,
            ..WindowCounts::default()
        }
    );

    let mut baseline = Replay::new(BUDGET);
    baseline.run(EVENTS.as_bytes(), Mode::Continue).unwrap();
    let global = baseline.report();
    assert_eq!(report.calls, global.calls);
    assert_eq!(report.single_page_maps, global.single_page_maps);
    assert_eq!(report.unique_physical_pages, global.unique_physical_pages);
    assert_eq!(report.live_physical_pages, global.live_physical_pages);
    assert_eq!(report.aliases, global.aliases);
    assert_eq!(report.scatter_calls, global.scatter_calls);
    assert_eq!(
        report.scatter_nonzero_entries,
        global.scatter_nonzero_entries
    );
    assert_eq!(report.scatter_zero_entries, global.scatter_zero_entries);
    let errors = |r: &Replay| {
        r.report()
            .failures
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    };
    assert_eq!(errors(&replay), errors(&baseline));
    assert_eq!(
        report.calls,
        [
            ("D3D12ConfigureVirtualMemoryX".into(), 1),
            ("XMemAlloc".into(), 3),
            ("XMemAllocatePhysicalPages".into(), 2),
            ("XMemFreePhysicalPages".into(), 1),
            ("XMemMapPhysicalPages".into(), 7),
            ("XMemMapPhysicalPagesScatter".into(), 2),
            ("XMemVirtualAlloc".into(), 1),
        ]
        .into()
    );
    assert_eq!(
        (
            report.single_page_maps,
            report.unique_physical_pages,
            report.live_physical_pages,
            report.aliases,
            report.scatter_calls,
            report.scatter_nonzero_entries,
            report.scatter_zero_entries,
            report.failures.len(),
        ),
        (7, 2, 2, 1, 2, 3, 3, 4)
    );

    // The frame-5 remap overwrites the earlier frame-6 scatter entry.
    assert_ne!(replay.space().query(0x20000), replay.space().query(0x50000));
    assert!(matches!(
        replay.space().query(0x20000),
        PageState::Mapped { .. }
    ));
    assert_eq!(replay.space().query(0x30000), PageState::Reserved);
    assert_eq!(replay.space().query(0x40000), replay.space().query(0x50000));
}

#[test]
fn duplicate_windows_report_the_name() {
    let Err(error) =
        Replay::with_windows(BUDGET, vec![window("same", 0..=0), window("same", 5..=5)])
    else {
        panic!("duplicate window name accepted");
    };
    assert_eq!(error, DuplicateWindowName("same".into()));
    assert!(error.to_string().contains("\"same\""));
}

#[test]
fn an_expectation_lists_every_differing_counter_and_call() {
    let mut replay = Replay::with_windows(BUDGET, vec![window("ring", 5..=5)]).unwrap();
    replay.run(EVENTS.as_bytes(), Mode::Continue).unwrap();
    let expected = WindowCounts {
        calls: [("XMemAlloc".into(), 1), ("XMemMapPhysicalPages".into(), 8)].into(),
        single_page_maps: 7,
        first_mapped_pages: 4,
        pages_allocated: 2,
        aliases_created: 3,
        scatter_calls: 2,
        scatter_aliases: 3,
        scatter_nonzero_entries: 4,
        scatter_zero_entries: 5,
        failures: 2,
    };
    let expectation = WindowExpectation {
        window: "ring".into(),
        counts: expected,
    };
    let report = replay.report();
    let mismatch = |field: &str, expected, actual| WindowMismatch {
        window: "ring".into(),
        field: field.into(),
        expected,
        actual,
    };
    assert_eq!(
        expectation.check(report),
        Err(vec![
            mismatch("calls.XMemAlloc", 1, 0),
            mismatch("calls.XMemMapPhysicalPages", 8, 6),
            mismatch("single_page_maps", 7, 6),
            mismatch("first_mapped_pages", 4, 2),
            mismatch("pages_allocated", 2, 0),
            mismatch("aliases_created", 3, 2),
            mismatch("scatter_calls", 2, 0),
            mismatch("scatter_aliases", 3, 0),
            mismatch("scatter_nonzero_entries", 4, 0),
            mismatch("scatter_zero_entries", 5, 0),
            mismatch("failures", 2, 1),
        ])
    );

    let mut exact = WindowExpectation {
        window: "ring".into(),
        counts: WindowCounts {
            calls: [("XMemMapPhysicalPages".into(), 6)].into(),
            single_page_maps: 6,
            first_mapped_pages: 2,
            aliases_created: 2,
            failures: 1,
            ..WindowCounts::default()
        },
    };
    assert_eq!(exact.check(report), Ok(()));
    exact.counts.calls.clear();
    assert_eq!(
        exact.check(report),
        Err(vec![mismatch("calls.XMemMapPhysicalPages", 0, 6)])
    );
    exact.window = "missing".into();
    assert_eq!(
        exact.check(report),
        Err(vec![WindowMismatch {
            window: "missing".into(),
            field: "window".into(),
            expected: 1,
            actual: 0,
        }])
    );
}

#[test]
fn multi_page_maps_do_not_contribute_to_single_page_counts() {
    let mut replay = Replay::with_windows(BUDGET, vec![window("all", 0..=2)]).unwrap();
    let events = "\
1 0 XMemVirtualAlloc at=0x10000 size=0x30000 kind=0x2000 flags=0
2 0 XMemAllocatePhysicalPages pages=17
3 1 XMemMapPhysicalPages address=0x10000 n=2 pages=17,17
4 2 XMemMapPhysicalPages address=0x30000 n=1 pages=17
5 2 XMemMapPhysicalPages address=0x20000 n=1 pages=null";
    replay.run(events.as_bytes(), Mode::Strict).unwrap();
    let counts = &replay.report().windows["all"].counts;
    assert_eq!(counts.calls["XMemMapPhysicalPages"], 3);
    assert_eq!(counts.single_page_maps, 1);
    assert_eq!(counts.first_mapped_pages, 1);
    assert_eq!(counts.aliases_created, 1);
    assert_eq!(replay.report().aliases, 1);
}

#[test]
fn disjoint_windows_sum_to_global_event_totals_at_every_boundary() {
    let mut replay = Replay::with_windows(
        BUDGET,
        vec![
            window("boot", 0..=1),
            window("between", 2..=4),
            window("ring", 5..=6),
            window("tail", 7..=7),
            window("frame-89", 89..=89),
        ],
    )
    .unwrap();
    replay.run(EVENTS.as_bytes(), Mode::Continue).unwrap();
    let report = replay.report();
    let windows: Vec<_> = ["boot", "between", "ring", "tail", "frame-89"]
        .into_iter()
        .map(|name| &report.windows[name].counts)
        .collect();
    let sum =
        |field: fn(&WindowCounts) -> u64| windows.iter().map(|counts| field(counts)).sum::<u64>();
    let sum_calls = |function: &str| {
        windows
            .iter()
            .map(|counts| counts.calls.get(function).copied().unwrap_or(0))
            .sum::<u64>()
    };

    // Event counts shared by windows and the global report are calls by
    // function, single-page maps, scatter calls, and scatter entry counts.
    // State/set fields (live aliases, live physical pages, unique physical
    // pages) are snapshots, not additive event counts, and do not sum.
    // Frames 0..=7 and 89 are partitioned once; boundary events at 2, 5, 6,
    // 7, and 89 therefore belong to exactly one window.
    for function in report.calls.keys() {
        let after_last_window = u64::from(function == "XMemAlloc");
        assert_eq!(
            sum_calls(function),
            report.calls[function] as u64 - after_last_window
        );
    }
    assert_eq!(
        sum(|counts| counts.single_page_maps),
        report.single_page_maps as u64
    );
    assert_eq!(
        sum(|counts| counts.scatter_calls),
        report.scatter_calls as u64
    );
    assert_eq!(
        sum(|counts| counts.scatter_nonzero_entries),
        report.scatter_nonzero_entries as u64
    );
    assert_eq!(
        sum(|counts| counts.scatter_zero_entries),
        report.scatter_zero_entries as u64
    );
    let alias_events = sum(|counts| counts.aliases_created) + sum(|counts| counts.scatter_aliases);
    assert_eq!(sum(|counts| counts.aliases_created), 2);
    assert!(report.aliases <= alias_events);
    // Successful allocations include a later-freed page, while unique mapped
    // pages are a set of trace IDs; each unique ID must have been allocated.
    assert_eq!(sum(|counts| counts.pages_allocated), 3);
    assert!(report.unique_physical_pages as u64 <= sum(|counts| counts.pages_allocated));
    // Frame 90 is after the final window: global calls include it, while
    // windows intentionally remain bounded views and omit it.
    assert_eq!(sum_calls("XMemAlloc"), 2);
    assert_eq!(report.calls["XMemAlloc"], 3);
}
