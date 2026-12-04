//! Compare the public address-space API with a small page-by-page model.

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::ops::Range;

use riptide_mem::{
    AddressSpace, BuildReport, Directory, MAX_PAGE_INDEX, MemError, PAGE_SIZE, PageNumber,
    PageState,
};

const PAGES: usize = 6;
const BYTES: usize = PAGE_SIZE as usize;
const SEEDS: Range<u64> = 0..64;
const RANDOM_OPS: usize = 200;

struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit as u64) as usize
    }
}

#[derive(Debug)]
enum Op {
    Reserve(Range<usize>),
    Commit(Range<usize>),
    Decommit(Range<usize>),
    Release(Range<usize>),
    AllocatePhysical(usize),
    FreePhysical(Vec<PageNumber>),
    Map(usize, Vec<PageNumber>),
    Unmap(Range<usize>),
    Read(Range<usize>),
    Write(Range<usize>, u64),
}

struct ReservedPage {
    reservation: usize,
    backing: Option<Backing>,
}

enum Backing {
    Private(Vec<u8>),
    Physical(PageNumber),
}

#[derive(Default)]
struct Model {
    pages: [Option<ReservedPage>; PAGES],
    last_reservation: usize,
    // Keep freed handles so we can check stale IDs without assuming how the allocator reuses them.
    physical: BTreeMap<PageNumber, Option<Vec<u8>>>,
}

fn page_address(page: usize) -> u64 {
    page as u64 * PAGE_SIZE
}

fn byte_range(pages: &Range<usize>) -> Range<u64> {
    page_address(pages.start)..page_address(pages.end)
}

fn nonempty(pages: &Range<usize>) -> Result<(), MemError> {
    if pages.is_empty() {
        return Err(MemError::EmptyRange);
    }
    Ok(())
}

fn apply_prefix<T>(
    items: impl IntoIterator<Item = T>,
    mut apply: impl FnMut(T) -> Result<(), MemError>,
) -> Result<(), MemError> {
    // Current behavior, not a documented contract: an error leaves earlier changes in place.
    for item in items {
        apply(item)?;
    }
    Ok(())
}

// Intersect the byte request with each page. Return offsets in the request and in the page.
fn page_parts(bytes: &Range<usize>) -> impl Iterator<Item = (usize, Range<usize>, Range<usize>)> {
    let first = bytes.start / BYTES;
    let limit = if bytes.is_empty() {
        first
    } else {
        bytes.end.div_ceil(BYTES)
    };
    (first..limit).map(move |page| {
        let base = page * BYTES;
        let start = bytes.start.max(base);
        let end = bytes.end.min(base + BYTES);
        (
            page,
            start - bytes.start..end - bytes.start,
            start - base..end - base,
        )
    })
}

impl Model {
    fn reserve(&mut self, pages: Range<usize>) -> Result<(), MemError> {
        nonempty(&pages)?;
        if let Some((start, first)) = pages
            .clone()
            .find_map(|i| self.pages[i].as_ref().map(|page| (i, page)))
        {
            let end = start
                + self.pages[start..pages.end]
                    .iter()
                    .take_while(|page| {
                        page.as_ref()
                            .is_some_and(|p| p.reservation == first.reservation)
                    })
                    .count();
            return Err(MemError::OverlappingReservation {
                start: page_address(start),
                end: page_address(end),
            });
        }
        self.last_reservation += 1;
        for i in pages {
            self.pages[i] = Some(ReservedPage {
                reservation: self.last_reservation,
                backing: None,
            });
        }
        Ok(())
    }

    fn reserved(&self, i: usize) -> Result<&ReservedPage, MemError> {
        self.pages[i]
            .as_ref()
            .ok_or(MemError::NotReserved(page_address(i)))
    }

    fn commit(&mut self, pages: Range<usize>) -> Result<(), MemError> {
        nonempty(&pages)?;
        for i in pages.clone() {
            match self.reserved(i)?.backing {
                None => {}
                Some(Backing::Private(_)) => {
                    return Err(MemError::AlreadyCommitted(page_address(i)));
                }
                Some(Backing::Physical(_)) => return Err(MemError::AlreadyMapped(page_address(i))),
            }
        }
        for page in self.pages[pages].iter_mut().flatten() {
            page.backing = Some(Backing::Private(vec![0; BYTES]));
        }
        Ok(())
    }

    fn decommit(&mut self, pages: Range<usize>) -> Result<(), MemError> {
        nonempty(&pages)?;
        for i in pages.clone() {
            if matches!(
                self.pages[i]
                    .as_ref()
                    .and_then(|page| page.backing.as_ref()),
                Some(Backing::Physical(_))
            ) {
                return Err(MemError::MappedPage(page_address(i)));
            }
        }
        for i in pages {
            if let Some(page) = &mut self.pages[i] {
                page.backing = None;
            }
        }
        Ok(())
    }

    fn release(&mut self, pages: Range<usize>) -> Result<(), MemError> {
        nonempty(&pages)?;
        for i in pages.clone() {
            self.reserved(i)?;
        }
        self.decommit(pages.clone())?;
        self.pages[pages].fill_with(|| None);
        Ok(())
    }

    fn map(&mut self, start: usize, ids: &[PageNumber]) -> Result<(), MemError> {
        let pages = start..start + ids.len();
        for i in pages.clone() {
            if matches!(self.reserved(i)?.backing, Some(Backing::Private(_))) {
                return Err(MemError::CommittedPage(page_address(i)));
            }
        }
        for &id in ids {
            if self.physical.get(&id).and_then(Option::as_ref).is_none() {
                return Err(MemError::UnknownPhysicalPage(id));
            }
        }
        for (page, &id) in self.pages[pages].iter_mut().flatten().zip(ids) {
            page.backing = Some(Backing::Physical(id));
        }
        Ok(())
    }

    fn unmap(&mut self, pages: Range<usize>) -> Result<(), MemError> {
        for i in pages.clone() {
            if matches!(
                self.pages[i]
                    .as_ref()
                    .and_then(|page| page.backing.as_ref()),
                Some(Backing::Private(_))
            ) {
                return Err(MemError::CommittedPage(page_address(i)));
            }
        }
        for page in self.pages[pages].iter_mut().flatten() {
            page.backing = None;
        }
        Ok(())
    }

    fn refs(&self, id: PageNumber) -> u32 {
        self.pages
            .iter()
            .flatten()
            .filter(|page| matches!(page.backing, Some(Backing::Physical(other)) if other == id))
            .count() as u32
    }

    fn free_physical(&mut self, ids: &[PageNumber]) -> Result<(), MemError> {
        for &id in ids {
            if self.physical.get(&id).and_then(Option::as_ref).is_none() {
                return Err(MemError::UnknownPhysicalPage(id));
            }
            let refs = self.refs(id);
            if refs != 0 {
                return Err(MemError::PhysicalPageBusy { page: id, refs });
            }
        }
        for &id in ids {
            self.physical.insert(id, None);
        }
        Ok(())
    }

    fn bytes(&self, i: usize) -> Option<&[u8]> {
        match self.pages.get(i)?.as_ref()?.backing.as_ref()? {
            Backing::Private(bytes) => Some(bytes),
            Backing::Physical(id) => self.physical.get(id)?.as_deref(),
        }
    }

    fn bytes_mut(&mut self, i: usize) -> Option<&mut [u8]> {
        match self.pages.get_mut(i)?.as_mut()?.backing.as_mut()? {
            Backing::Private(bytes) => Some(bytes),
            Backing::Physical(id) => self.physical.get_mut(id)?.as_deref_mut(),
        }
    }

    fn verify(&self, space: &AddressSpace, scratch: &mut [u8]) -> Result<(), String> {
        same(
            space.reserved_pages(),
            self.pages.iter().flatten().count() as u64,
        )
        .map_err(|err| format!("reservation count: {err}"))?;
        for (&id, bytes) in &self.physical {
            same(
                space.physical_refcount(id),
                bytes.as_ref().map(|_| self.refs(id)),
            )
            .map_err(|err| format!("{id:?} refcount: {err}"))?;
        }
        for (i, page) in self.pages.iter().enumerate() {
            let base = page_address(i);
            let state = space.query(base + PAGE_SIZE - 1);
            match (page.as_ref().map(|p| &p.backing), state) {
                (None, PageState::Free) => {}
                (Some(None), PageState::Reserved) => {}
                (Some(Some(Backing::Private(_))), PageState::Committed { .. }) => {}
                (Some(Some(Backing::Physical(id))), PageState::Mapped { physical })
                    if *id == physical => {}
                _ => return Err(format!("page {i}: unexpected state {state:?}")),
            }
            let check = match self.bytes(i) {
                Some(bytes) => {
                    scratch.fill(0xa5);
                    same(space.read(base, scratch), Ok(()))
                        .and_then(|()| same_bytes(scratch, bytes))
                }
                None => same(
                    space.read(base, &mut scratch[..1]),
                    Err(MemError::Unmapped(base)),
                ),
            };
            check.map_err(|err| format!("page {i}: {err}"))?;
        }
        Ok(())
    }
}

fn same<T: Debug + PartialEq>(actual: T, expected: T) -> Result<(), String> {
    if actual != expected {
        return Err(format!("expected {expected:?}, got {actual:?}"));
    }
    Ok(())
}

fn same_bytes(actual: &[u8], expected: &[u8]) -> Result<(), String> {
    // Keep the successful full-page comparison fast and the failure message short.
    if actual != expected {
        same(actual.len(), expected.len())?;
        let i = actual
            .iter()
            .zip(expected)
            .position(|(a, b)| a != b)
            .unwrap();
        return Err(format!(
            "byte {i:#x}: expected {:#04x}, got {:#04x}",
            expected[i], actual[i]
        ));
    }
    Ok(())
}

impl Op {
    fn run(&self, space: &mut AddressSpace, model: &mut Model) -> Result<(), String> {
        match self {
            Self::Reserve(r) => same(space.reserve(byte_range(r)), model.reserve(r.clone())),
            Self::Commit(r) => same(space.commit(byte_range(r)), model.commit(r.clone())),
            Self::Decommit(r) => same(space.decommit(byte_range(r)), model.decommit(r.clone())),
            Self::Release(r) => same(space.release(byte_range(r)), model.release(r.clone())),
            Self::AllocatePhysical(n) => {
                let ids = space.allocate_physical(*n).map_err(|err| err.to_string())?;
                same(ids.len(), *n)?;
                for id in ids {
                    if model
                        .physical
                        .insert(id, Some(vec![0; BYTES]))
                        .flatten()
                        .is_some()
                    {
                        return Err(format!("allocate returned already live {id:?}"));
                    }
                }
                Ok(())
            }
            Self::FreePhysical(ids) => same(space.free_physical(ids), model.free_physical(ids)),
            Self::Map(start, ids) => {
                same(space.map(page_address(*start), ids), model.map(*start, ids))
            }
            Self::Unmap(r) => same(
                space.unmap(page_address(r.start), r.len()),
                model.unmap(r.clone()),
            ),
            Self::Read(range) => {
                let mut actual = vec![0xa5; range.len()];
                let mut expected = actual.clone();
                let result = apply_prefix(page_parts(range), |(i, request, within)| {
                    let bytes = model
                        .bytes(i)
                        .ok_or(MemError::Unmapped((range.start + request.start) as u64))?;
                    expected[request].copy_from_slice(&bytes[within]);
                    Ok(())
                });
                same(space.read(range.start as u64, &mut actual), result)?;
                same_bytes(&actual, &expected)
            }
            Self::Write(range, pattern) => {
                let mut rng = SplitMix64(*pattern);
                let mut bytes = vec![0; range.len()];
                for chunk in bytes.chunks_mut(8) {
                    chunk.copy_from_slice(&rng.next().to_le_bytes()[..chunk.len()]);
                }
                let result = apply_prefix(page_parts(range), |(i, request, within)| {
                    let dest = model
                        .bytes_mut(i)
                        .ok_or(MemError::Unmapped((range.start + request.start) as u64))?;
                    dest[within].copy_from_slice(&bytes[request]);
                    Ok(())
                });
                same(space.write(range.start as u64, &bytes), result)
            }
        }
    }
}

struct Scenario {
    seed: u64,
    trace: Vec<Op>,
    space: AddressSpace,
    model: Model,
    scratch: Vec<u8>,
}

impl Drop for Scenario {
    fn drop(&mut self) {
        // Include the trace for unexpected panics from the API, not just mismatches.
        if std::thread::panicking() {
            eprintln!("seed {:#018x}", self.seed);
            eprintln!(
                "operations (page indices except read/write byte ranges; write includes the data seed):"
            );
            for (i, op) in self.trace.iter().enumerate() {
                eprintln!("{i:03}: {op:?}");
            }
        }
    }
}

impl Scenario {
    fn step(&mut self, op: Op) {
        self.trace.push(op);
        if let Err(error) = self
            .trace
            .last()
            .unwrap()
            .run(&mut self.space, &mut self.model)
            .and_then(|()| self.model.verify(&self.space, &mut self.scratch))
        {
            panic!("{error}");
        }
    }

    fn random_op(&self, rng: &mut SplitMix64) -> Op {
        let start = rng.below(PAGES);
        let count = match rng.below(8) {
            0 => 0,
            1 | 2 => (2 + rng.below(2)).min(PAGES - start),
            _ => 1,
        };
        let pages = start..start + count;
        let pick_id = |rng: &mut SplitMix64| {
            let live_only = rng.below(4) != 0;
            let ids: Vec<_> = self
                .model
                .physical
                .iter()
                .filter(|(_, bytes)| !live_only || bytes.is_some())
                .map(|(&id, _)| id)
                .collect();
            if ids.is_empty() {
                // The prelude has allocated and freed at least one handle.
                *self.model.physical.keys().next().unwrap()
            } else {
                ids[rng.below(ids.len())]
            }
        };
        match rng.below(13) {
            0 => Op::Reserve(pages),
            1 => Op::Commit(pages),
            2 => Op::Decommit(pages),
            3 => Op::Release(pages),
            4 => Op::AllocatePhysical(rng.below(4)),
            5 => Op::FreePhysical(vec![pick_id(rng)]),
            6 | 7 => Op::Map(start, (0..count).map(|_| pick_id(rng)).collect()),
            8 => Op::Unmap(pages),
            choice => {
                let offset = if rng.below(2) == 0 {
                    BYTES - 1 - rng.below(32)
                } else {
                    rng.below(BYTES)
                };
                let address = start * BYTES + offset;
                let range = address..address + rng.below(128);
                if choice == 9 {
                    Op::Read(range)
                } else {
                    Op::Write(range, rng.next())
                }
            }
        }
    }

    fn verify_directory(&mut self, rng: &mut SplitMix64) {
        let directory = Directory::build(&mut self.space).unwrap();
        let mut ids = Vec::new();
        let mut aliases = 0;
        for page in 0..PAGES {
            let base = page_address(page);
            let Some(bytes) = self.model.bytes(page) else {
                assert_eq!(directory.resolve(base), None, "hole at page {page}");
                assert_eq!(
                    directory.resolve(base + PAGE_SIZE - 1),
                    None,
                    "hole at page {page}"
                );
                continue;
            };
            let (backing, offset) = directory.resolve(base).unwrap();
            let physical = match &self.model.pages[page].as_ref().unwrap().backing {
                Some(Backing::Physical(id)) => Some(*id),
                _ => None,
            };
            for &(other_slot, other_physical) in &ids {
                let expected_alias = physical.is_some() && physical == other_physical;
                assert_eq!(
                    backing == other_slot,
                    expected_alias,
                    "alias for page {page}"
                );
            }
            aliases +=
                u64::from(physical.is_some() && ids.iter().any(|&(_, other)| other == physical));
            ids.push((backing, physical));

            let backing_bytes = self.space.backing_bytes(backing).unwrap();
            let start = offset as usize;
            same_bytes(&backing_bytes[start..start + BYTES], bytes).unwrap();
            let within = rng.below(BYTES) as u64;
            assert_eq!(
                directory.resolve(base + within),
                Some((backing, offset + within)),
                "byte offset in page {page}",
            );
        }
        assert_eq!(
            directory.report(),
            BuildReport {
                mapped_pages: ids.len() as u64,
                holes: MAX_PAGE_INDEX - ids.len() as u64,
                aliases,
            }
        );
        drop(directory);
        self.space
            .release_directory_entries(MAX_PAGE_INDEX)
            .unwrap();
    }
}

#[test]
fn randomized_address_space_matches_model() {
    for seed in SEEDS {
        let mut rng = SplitMix64(seed);
        let mut directory_rng = SplitMix64(seed);
        let mut scenario = Scenario {
            seed,
            trace: Vec::new(),
            space: AddressSpace::new(),
            model: Model::default(),
            scratch: vec![0; BYTES],
        };

        // Every seed exercises a continued run, an alias, a double free and a recommit
        // before the random mix. Vary the bytes and offsets even in this prelude.
        scenario.step(Op::Reserve(0..5));
        scenario.step(Op::AllocatePhysical(3));
        let ids: Vec<_> = scenario.model.physical.keys().copied().collect();
        let alias_source = rng.below(2);
        let cross = BYTES - 1 - rng.below(32);
        let offset = rng.below(BYTES - 32);
        let at = |page| page * BYTES + offset..page * BYTES + offset + 32;
        let ops = [
            Op::Map(0, ids[..2].to_vec()),
            Op::Write(0..2 * BYTES, rng.next()),
            Op::Map(2, ids[2..].to_vec()),
            Op::Read(0..3 * BYTES),
            Op::Write(cross..cross + 2 * BYTES, rng.next()),
            Op::Read(0..3 * BYTES),
            Op::Map(3, vec![ids[alias_source]]),
            Op::Commit(4..5),
            Op::Write(at(alias_source), rng.next()),
            Op::Write(at(3), rng.next()),
            Op::Write(at(4), rng.next()),
            Op::Unmap(3..5),
        ];
        for op in ops {
            scenario.step(op);
        }
        scenario.verify_directory(&mut directory_rng);
        let ops = [
            Op::FreePhysical(ids.clone()),
            Op::Unmap(0..4),
            Op::FreePhysical(ids.clone()),
            Op::FreePhysical(ids),
            Op::Commit(0..2),
            Op::Write(cross..cross + 64, rng.next()),
            Op::Decommit(0..1),
            Op::Commit(0..1),
            Op::Release(0..1),
        ];
        for op in ops {
            scenario.step(op);
        }
        for _ in 0..RANDOM_OPS {
            scenario.step(scenario.random_op(&mut rng));
        }
        scenario.verify_directory(&mut directory_rng);
    }
}
