//! Synthetic N2 placement tests. No external event data is used.

use std::{collections::HashSet, fmt::Write};

use riptide_mem::replay::{Mode, OperationError, Replay, ReplayError};
use riptide_mem::{FRAMES_PER_PAGE, MemoryBudget, PAGE_SIZE, PageState};

const BASE: u64 = 0xe_1fe0_0000;
const FIRST_TRACE_PAGE: u64 = 0x20_0000;
const SCALED: RingExpectation = RingExpectation {
    maps: 361,
    physical_pages: 63,
    aliases: 298,
};
const FULL: RingExpectation = RingExpectation {
    maps: 36_146,
    physical_pages: 6_345,
    aliases: 29_801,
};

#[derive(Clone, Copy)]
struct RingExpectation {
    maps: u64,
    physical_pages: u64,
    aliases: u64,
}

#[derive(Debug, PartialEq, Eq)]
enum RingMismatch {
    Count {
        field: &'static str,
        expected: u64,
        actual: u64,
    },
    Page {
        address: u64,
        expected: PageState,
        actual: PageState,
    },
}

impl RingExpectation {
    fn check(self, replay: &Replay) -> Result<(), RingMismatch> {
        let report = replay.report();
        for (field, expected, actual) in [
            (
                "single_page_maps",
                self.maps,
                report.single_page_maps as u64,
            ),
            (
                "unique_physical_pages",
                self.physical_pages,
                report.unique_physical_pages as u64,
            ),
            (
                "live_physical_pages",
                self.physical_pages,
                report.live_physical_pages,
            ),
            ("aliases", self.aliases, report.aliases),
            ("reserved_pages", self.maps, replay.space().reserved_pages()),
        ] {
            if expected != actual {
                return Err(RingMismatch::Count {
                    field,
                    expected,
                    actual,
                });
            }
        }
        Ok(())
    }
}

fn check_page(replay: &Replay, address: u64, expected: PageState) -> Result<(), RingMismatch> {
    let actual = replay.space().query(address);
    if expected != actual {
        return Err(RingMismatch::Page {
            address,
            expected,
            actual,
        });
    }
    Ok(())
}

fn address(slot: u64) -> u64 {
    BASE + slot * PAGE_SIZE
}

fn ring_events(shape: RingExpectation) -> (String, usize) {
    let size = shape.maps * PAGE_SIZE;
    let mut events = String::from("1 0 XMemAllocatePhysicalPages pages=");
    for page in 0..shape.physical_pages {
        if page != 0 {
            events.push(',');
        }
        write!(events, "{}", FIRST_TRACE_PAGE + page * FRAMES_PER_PAGE).unwrap();
    }
    writeln!(
        events,
        "\n2 89 XMemVirtualAlloc at={BASE:#x} size={size} kind=0x2000 flags=0"
    )
    .unwrap();

    // Start high-to-low, but swap the first two alias calls so neither address
    // sort preserves the event order. Keep the same final alias layout.
    let mut first_alias = 0;
    for position in 0..shape.maps {
        let index = if position == shape.physical_pages {
            first_alias = events.len();
            position + 1
        } else if position == shape.physical_pages + 1 {
            position - 1
        } else {
            position
        };
        let seq = position + 3;
        let target = address(shape.maps - index - 1);
        let page = FIRST_TRACE_PAGE + (index % shape.physical_pages) * FRAMES_PER_PAGE;
        writeln!(
            events,
            "{seq} 89 XMemMapPhysicalPages address={target:#x} n=1 pages={page}"
        )
        .unwrap();
    }
    (events, first_alias)
}

fn exercise_ring(shape: RingExpectation) {
    let (events, first_alias) = ring_events(shape);
    let mut replay = Replay::new(MemoryBudget::low_memory());
    let (prefix, suffix) = events.split_at(first_alias);
    replay.run(prefix.as_bytes(), Mode::Strict).unwrap();

    // The first pass maps the high end only; the low end is still reserved.
    let split = shape.maps - shape.physical_pages;
    check_page(&replay, address(split - 1), PageState::Reserved).unwrap();
    check_page(&replay, BASE, PageState::Reserved).unwrap();
    assert_eq!(replay.report().aliases, 0);
    let first_pass: Vec<_> = (split..shape.maps)
        .map(|slot| match replay.space().query(address(slot)) {
            PageState::Mapped { physical } => physical,
            state => panic!("expected a mapping at slot {slot}, got {state:?}"),
        })
        .collect();
    let distinct: HashSet<_> = first_pass.iter().collect();
    assert_eq!(distinct.len() as u64, shape.physical_pages);

    replay.run(suffix.as_bytes(), Mode::Strict).unwrap();
    shape.check(&replay).unwrap();
    check_page(&replay, BASE - 1, PageState::Free).unwrap();
    check_page(&replay, address(shape.maps), PageState::Free).unwrap();
    // The high-end mappings stay in place. Each lower mapping aliases the
    // page one physical-pool stride above it.
    for (slot, physical) in (split..shape.maps).zip(first_pass) {
        check_page(&replay, address(slot), PageState::Mapped { physical }).unwrap();
    }
    for slot in (0..split).rev() {
        let source = replay.space().query(address(slot + shape.physical_pages));
        check_page(&replay, address(slot), source).unwrap();
    }
}

#[test]
fn full_ring_replays_in_file_order() {
    exercise_ring(FULL);
}

#[test]
fn wrong_alias_expectation_reports_a_named_mismatch() {
    let (events, _) = ring_events(SCALED);
    let mut replay = Replay::new(MemoryBudget::low_memory());
    replay.run(events.as_bytes(), Mode::Strict).unwrap();

    let wrong = RingExpectation {
        aliases: 299,
        ..SCALED
    };
    assert_eq!(
        wrong.check(&replay),
        Err(RingMismatch::Count {
            field: "aliases",
            expected: 299,
            actual: 298,
        })
    );
}

#[test]
fn wrong_page_stops_the_ring_at_the_file_order_prefix() {
    let (mut events, first_alias) = ring_events(SCALED);
    let high_alias_slot = SCALED.maps - SCALED.physical_pages - 1;
    let target = address(high_alias_slot - 1);
    let missing_page = FIRST_TRACE_PAGE + SCALED.physical_pages * FRAMES_PER_PAGE;
    let bad_line_end = first_alias + events[first_alias..].find('\n').unwrap();
    let seq = SCALED.physical_pages + 3;
    events.replace_range(
        first_alias..bad_line_end,
        &format!("{seq} 89 XMemMapPhysicalPages address={target:#x} n=1 pages={missing_page}"),
    );

    // One batch: if replay sorts the maps by virtual address, it applies a
    // different prefix before it reaches the bad line.
    let mut replay = Replay::new(MemoryBudget::low_memory());
    let error = replay.run(events.as_bytes(), Mode::Strict).unwrap_err();
    assert!(matches!(
        error,
        ReplayError::Operation {
            seq: failed_seq,
            error: OperationError::UnknownTracePage(page),
            ..
        } if failed_seq == seq && page == missing_page
    ));
    assert_eq!(
        replay.report().unique_physical_pages as u64,
        SCALED.physical_pages
    );
    assert_eq!(replay.report().aliases, 0);
    check_page(&replay, target, PageState::Reserved).unwrap();
    check_page(&replay, address(high_alias_slot), PageState::Reserved).unwrap();
    check_page(&replay, BASE, PageState::Reserved).unwrap();
    assert!(matches!(
        replay.space().query(address(SCALED.maps - 1)),
        PageState::Mapped { .. }
    ));
}
