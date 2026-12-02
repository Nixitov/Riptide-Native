//! Exercise page state and accounting against an independent small model.

use std::collections::BTreeMap;

use riptide_mem::{
    AddressSpace, BudgetResource, MAX_PAGE_INDEX, MemError, MemoryBudget, PAGE_SIZE, PageNumber,
    PageState, Profile, ResourceUsage,
};

const PAGE_COUNT: usize = 8;
const PHYSICAL_CAP: u64 = 4;
const SEEDS: [u64; 20] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19,
];
const OPERATIONS_PER_SEED: usize = 2_500;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Free,
    Reserved,
    Committed,
    Mapped(PageNumber),
}

#[derive(Debug)]
enum Operation {
    Allocate(usize),
    Commit(usize),
    Decommit(usize),
    Release(usize),
    Map(usize, usize),
    Alias(usize, usize),
    Unmap(usize),
    Query(usize),
}

#[derive(Default)]
struct Model {
    pages: [State; PAGE_COUNT],
    physical: BTreeMap<PageNumber, bool>,
    keep_committed_on_decommit: bool,
}

impl Model {
    fn aliases(&self) -> u64 {
        let mut counts = BTreeMap::<PageNumber, u64>::new();
        for page in self.pages {
            if let State::Mapped(id) = page {
                *counts.entry(id).or_default() += 1;
            }
        }
        counts.values().map(|count| count.saturating_sub(1)).sum()
    }

    fn apply(&mut self, operation: &Operation, space: &mut AddressSpace) {
        match *operation {
            Operation::Allocate(count) => {
                let ids = space.allocate_physical(count).expect("bounded allocation");
                for id in ids {
                    assert_eq!(self.physical.insert(id, true), None, "reused live id");
                }
            }
            Operation::Commit(page) => {
                if self.pages[page] == State::Reserved {
                    space.commit(range(page)).expect("reserved page commits");
                    self.pages[page] = State::Committed;
                }
            }
            Operation::Decommit(page) => {
                if matches!(self.pages[page], State::Reserved | State::Committed) {
                    space
                        .decommit(range(page))
                        .expect("unmapped page decommits");
                    if !self.keep_committed_on_decommit {
                        self.pages[page] = State::Reserved;
                    }
                }
            }
            Operation::Release(page) => {
                if matches!(self.pages[page], State::Reserved | State::Committed) {
                    space.release(range(page)).expect("unmapped page releases");
                    self.pages[page] = State::Free;
                }
            }
            Operation::Map(target, physical_index) => {
                let id = self.live_ids()[physical_index];
                if matches!(self.pages[target], State::Reserved | State::Mapped(_)) {
                    space
                        .map(address(target), &[id])
                        .expect("reserved page maps");
                    self.pages[target] = State::Mapped(id);
                }
            }
            Operation::Alias(target, source) => {
                if let State::Mapped(id) = self.pages[source]
                    && matches!(self.pages[target], State::Reserved | State::Mapped(_))
                {
                    space
                        .alias(address(target), address(source), PAGE_SIZE)
                        .expect("mapped source aliases");
                    self.pages[target] = State::Mapped(id);
                }
            }
            Operation::Unmap(page) => {
                if matches!(self.pages[page], State::Mapped(_)) {
                    space.unmap(address(page), 1).expect("mapped page unmaps");
                    self.pages[page] = State::Reserved;
                } else if self.pages[page] == State::Committed {
                    assert_eq!(
                        space.unmap(address(page), 1),
                        Err(MemError::CommittedPage(address(page)))
                    );
                } else {
                    space
                        .unmap(address(page), 1)
                        .expect("unmapped page is a no-op");
                }
            }
            Operation::Query(page) => {
                let actual = space.query(address(page));
                assert_eq!(
                    std::mem::discriminant(&actual),
                    match self.pages[page] {
                        State::Free => std::mem::discriminant(&PageState::Free),
                        State::Reserved => std::mem::discriminant(&PageState::Reserved),
                        State::Committed => {
                            std::mem::discriminant(&PageState::Committed {
                                backing: 0,
                                offset: 0,
                            })
                        }
                        State::Mapped(_) => {
                            std::mem::discriminant(&PageState::Mapped {
                                physical: self.live_ids()[0],
                            })
                        }
                    },
                    "{operation:?}"
                );
            }
        }
    }

    fn live_ids(&self) -> Vec<PageNumber> {
        self.physical
            .iter()
            .filter_map(|(&id, &live)| live.then_some(id))
            .collect()
    }

    fn verify(&self, space: &AddressSpace, seed: u64, operation: usize) -> Result<(), String> {
        let usage = space.usage();
        assert_eq!(
            usage.physical_pages.in_use,
            self.physical.values().filter(|&&live| live).count() as u64,
            "seed {seed}, operation {operation}: physical usage"
        );
        assert_eq!(
            usage.alias_pages.in_use,
            self.aliases(),
            "seed {seed}, operation {operation}: alias usage"
        );
        assert_eq!(usage.profile, Profile::LowMemory);
        assert_eq!(
            usage.physical_pages,
            ResourceUsage {
                in_use: self.physical.values().filter(|&&live| live).count() as u64,
                cap: PHYSICAL_CAP,
            }
        );
        assert_eq!(
            usage.alias_pages,
            ResourceUsage {
                in_use: self.aliases(),
                cap: 8,
            }
        );
        assert_eq!(usage.staging_bytes.in_use, 0);
        assert_eq!(usage.shader_directory_entries.in_use, 0);
        for page in 0..PAGE_COUNT {
            let actual = space.query(address(page) + PAGE_SIZE - 1);
            let matches = match (self.pages[page], actual) {
                (State::Free, PageState::Free) | (State::Reserved, PageState::Reserved) => true,
                (State::Committed, PageState::Committed { offset: 0, .. }) => true,
                (State::Mapped(expected), PageState::Mapped { physical }) => expected == physical,
                _ => false,
            };
            if !matches {
                return Err(format!(
                    "seed {seed}, operation {operation}, page {page}: expected {:?}, got {actual:?}",
                    self.pages[page]
                ));
            }
        }
        Ok(())
    }
}

fn address(page: usize) -> u64 {
    page as u64 * PAGE_SIZE
}

fn range(page: usize) -> std::ops::Range<u64> {
    address(page)..address(page + 1)
}

struct Generator(u64);

impl Generator {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^ (value >> 31)
    }
}

#[test]
fn deterministic_page_operations_match_reference_model() {
    for seed in SEEDS {
        let mut budget = MemoryBudget::low_memory();
        budget.physical_pages = PHYSICAL_CAP;
        budget.alias_pages = 8;
        let mut space = AddressSpace::with_budget(budget);
        let mut model = Model::default();
        let mut rng = Generator(seed);
        for page in 0..PAGE_COUNT {
            space.reserve(range(page)).unwrap();
            model.pages[page] = State::Reserved;
        }
        let mut history = Vec::new();

        for step in 0..OPERATIONS_PER_SEED {
            let target = (rng.next() as usize) % PAGE_COUNT;
            let ids = model.live_ids();
            let operation = match rng.next() % 8 {
                0 => {
                    let available = PHYSICAL_CAP as usize
                        - model.physical.values().filter(|&&live| live).count();
                    Operation::Allocate(if available == 0 {
                        0
                    } else {
                        (rng.next() as usize % available.min(2)) + 1
                    })
                }
                1 => Operation::Commit(target),
                2 => Operation::Decommit(target),
                3 => Operation::Release(target),
                4 if !ids.is_empty() => Operation::Map(target, (rng.next() as usize) % ids.len()),
                5 => {
                    let source = (rng.next() as usize) % PAGE_COUNT;
                    Operation::Alias(target, source)
                }
                6 => Operation::Unmap(target),
                _ => Operation::Query(target),
            };
            history.push(format!("{operation:?}"));
            model.apply(&operation, &mut space);
            model
                .verify(&space, seed, step)
                .unwrap_or_else(|mismatch| panic!("{mismatch}"));
        }
        assert_eq!(history.len(), OPERATIONS_PER_SEED);
    }
}

#[test]
fn page_number_boundaries_and_exact_remaining_budget_are_named() {
    let mut budget = MemoryBudget::low_memory();
    budget.physical_pages = 2;
    let mut space = AddressSpace::with_budget(budget);
    assert_eq!(PageNumber::from_index(0), Err(MemError::PageNumberZero));
    assert_eq!(
        PageNumber::from_index(MAX_PAGE_INDEX),
        Err(MemError::PageNumberOutOfRange(MAX_PAGE_INDEX))
    );

    let pages = space.allocate_physical(2).unwrap();
    assert_eq!(pages.len(), 2, "exactly the remaining budget succeeds");
    assert_eq!(
        space.allocate_physical(1),
        Err(MemError::BudgetExceeded {
            resource: BudgetResource::PhysicalPages,
            requested: 1,
            in_use: 2,
            cap: 2,
        })
    );

    let boundary = (MAX_PAGE_INDEX - 1) * PAGE_SIZE;
    assert_eq!(
        space.map(boundary, &[pages[0], pages[1]]),
        Err(MemError::NotReserved(boundary))
    );
}

#[test]
fn negative_control_names_a_decommit_transition_mismatch() {
    let mut budget = MemoryBudget::low_memory();
    budget.physical_pages = PHYSICAL_CAP;
    budget.alias_pages = 8;
    let mut space = AddressSpace::with_budget(budget);
    let mut model = Model::default();
    space.reserve(range(0)).unwrap();
    model.pages[0] = State::Reserved;
    space.commit(range(0)).unwrap();
    model.pages[0] = State::Committed;
    model.keep_committed_on_decommit = true;
    model.apply(&Operation::Decommit(0), &mut space);
    assert_eq!(
        model.verify(&space, 0, 1),
        Err("seed 0, operation 1, page 0: expected Committed, got Reserved".into())
    );
}
