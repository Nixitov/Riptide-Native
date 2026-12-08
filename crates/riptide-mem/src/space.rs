//! The address space: reservations, pages, physical pages and aliases.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use crate::address::{
    FRAMES_PER_PAGE, MAX_ADDRESS, MAX_PAGE_INDEX, PAGE_SIZE, PageNumber, page_base,
};
use crate::budget::{check_increase, check_release};
use crate::{BudgetResource, MemError, MemoryBudget, MemoryUsage, ResourceUsage};

/// An index into an address space's backing slots, not an XMem page number.
/// A slot currently holds one 64 KiB page. Both committed and mapped pages use
/// these slots; aliases of a physical page use the same slot and offset.
pub type Backing = usize;

/// The state of one 64 KiB virtual page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageState {
    Free,
    Reserved,
    Committed { backing: Backing, offset: u64 },
    Mapped { physical: PageNumber },
}

#[derive(Clone, Copy, Debug)]
struct PhysicalPage {
    backing: Backing,
    offset: u64,
    refcount: u32,
}

/// The title's address space.
///
/// `regions` is the reservation set; `pages` only holds pages that have a backing
/// (committed or mapped). A page inside a region with no entry is `Reserved`.
#[derive(Debug)]
pub struct AddressSpace {
    regions: BTreeMap<u64, u64>,
    pages: HashMap<u64, PageState>,
    physical: HashMap<PageNumber, PhysicalPage>,
    next_frame: u64,
    free_frames: Vec<u64>,
    backing: Vec<Option<Vec<u8>>>,
    free_backing: Vec<Backing>,
    budget: MemoryBudget,
    alias_pages: u64,
    staging_bytes: u64,
    shader_directory_entries: u64,
}

impl Default for AddressSpace {
    fn default() -> Self {
        Self::new()
    }
}

impl AddressSpace {
    /// An empty space with the default budget.
    pub fn new() -> Self {
        Self::with_budget(MemoryBudget::default_profile())
    }

    /// An empty space with the selected budget. Physical page numbers start at
    /// `0x10_0000`, but the value is opaque to the title.
    pub fn with_budget(budget: MemoryBudget) -> Self {
        Self {
            regions: BTreeMap::new(),
            pages: HashMap::new(),
            physical: HashMap::new(),
            next_frame: 0x10_0000,
            free_frames: Vec::new(),
            backing: Vec::new(),
            free_backing: Vec::new(),
            budget,
            alias_pages: 0,
            staging_bytes: 0,
            shader_directory_entries: 0,
        }
    }

    /// Current counts and caps for N4/N5 logs.
    pub fn usage(&self) -> MemoryUsage {
        let usage = |in_use, cap| ResourceUsage { in_use, cap };
        MemoryUsage {
            profile: self.budget.profile,
            physical_pages: usage(self.physical.len() as u64, self.budget.physical_pages),
            alias_pages: usage(self.alias_pages, self.budget.alias_pages),
            staging_bytes: usage(self.staging_bytes, self.budget.staging_bytes),
            shader_directory_entries: usage(
                self.shader_directory_entries,
                self.budget.shader_directory_entries,
            ),
        }
    }

    /// Virtual pages with a backing (committed or mapped), in bytes. The
    /// memory profile uses it for the title memory the loader committed.
    pub fn backed_bytes(&self) -> u64 {
        self.pages.len() as u64 * PAGE_SIZE
    }

    /// Virtual pages committed with a backing of their own, in bytes.
    pub fn committed_bytes(&self) -> u64 {
        self.pages
            .values()
            .filter(|state| matches!(state, PageState::Committed { .. }))
            .count() as u64
            * PAGE_SIZE
    }

    /// Virtual pages mapped to physical pages, in bytes. The same physical
    /// page mapped at several VAs counts once per VA.
    pub fn mapped_bytes(&self) -> u64 {
        self.pages
            .values()
            .filter(|state| matches!(state, PageState::Mapped { .. }))
            .count() as u64
            * PAGE_SIZE
    }

    /// N2 staging consumers reserve bytes here before allocating or uploading.
    /// This is accounting only; it does not allocate a buffer.
    pub fn reserve_staging(&mut self, bytes: u64) -> Result<(), MemError> {
        self.staging_bytes = check_increase(
            BudgetResource::StagingBytes,
            bytes,
            self.staging_bytes,
            self.budget.staging_bytes,
        )?;
        Ok(())
    }

    /// Returns staging bytes to the budget. An over-release changes nothing.
    pub fn release_staging(&mut self, bytes: u64) -> Result<(), MemError> {
        self.staging_bytes =
            check_release(BudgetResource::StagingBytes, bytes, self.staging_bytes)?;
        Ok(())
    }

    /// N3 shader directory consumers reserve entries here before allocating them.
    /// This is accounting only; it does not allocate a directory.
    pub fn reserve_directory_entries(&mut self, n: u64) -> Result<(), MemError> {
        self.shader_directory_entries = check_increase(
            BudgetResource::ShaderDirectoryEntries,
            n,
            self.shader_directory_entries,
            self.budget.shader_directory_entries,
        )?;
        Ok(())
    }

    /// Returns directory entries to the budget. An over-release changes nothing.
    pub fn release_directory_entries(&mut self, n: u64) -> Result<(), MemError> {
        self.shader_directory_entries = check_release(
            BudgetResource::ShaderDirectoryEntries,
            n,
            self.shader_directory_entries,
        )?;
        Ok(())
    }

    /// Reserves a page-aligned range. Pages become `Reserved`; no backing yet.
    pub fn reserve(&mut self, range: Range<u64>) -> Result<(), MemError> {
        validate_range(&range)?;
        for (&start, &end) in self.regions.range(..range.end) {
            if end > range.start {
                return Err(MemError::OverlappingReservation {
                    start: start.max(range.start),
                    end: end.min(range.end),
                });
            }
        }
        for &page in self.pages.keys() {
            if range.contains(&page) {
                return Err(MemError::OverlappingReservation {
                    start: page,
                    end: page + PAGE_SIZE,
                });
            }
        }
        self.regions.insert(range.start, range.end);
        Ok(())
    }

    /// Commits every page in a reserved range. The backing is zeroed.
    pub fn commit(&mut self, range: Range<u64>) -> Result<(), MemError> {
        validate_range(&range)?;
        let pages: Vec<u64> = pages_of(&range).collect();
        for &page in &pages {
            self.region_of(page).ok_or(MemError::NotReserved(page))?;
            match self.pages.get(&page) {
                Some(PageState::Committed { .. }) => {
                    return Err(MemError::AlreadyCommitted(page));
                }
                Some(PageState::Mapped { .. }) => return Err(MemError::AlreadyMapped(page)),
                _ => {}
            }
        }
        for page in pages {
            let backing = self.alloc_backing();
            self.pages
                .insert(page, PageState::Committed { backing, offset: 0 });
        }
        Ok(())
    }

    /// Drops the backing of committed pages; the reservation remains and the next
    /// commit reads zero. A mapped page rejects the whole range before any backing
    /// is freed.
    pub fn decommit(&mut self, range: Range<u64>) -> Result<(), MemError> {
        validate_range(&range)?;
        for page in pages_of(&range) {
            if matches!(self.pages.get(&page), Some(PageState::Mapped { .. })) {
                return Err(MemError::MappedPage(page));
            }
        }
        for page in pages_of(&range) {
            if let Some(PageState::Committed { backing, .. }) = self.pages.get(&page).copied() {
                self.free_backing(backing);
                self.pages.remove(&page);
            }
        }
        Ok(())
    }

    /// Releases a reserved range. Mapped pages must be unmapped first; a mapped
    /// page rejects the whole range before any backing is freed.
    pub fn release(&mut self, range: Range<u64>) -> Result<(), MemError> {
        validate_range(&range)?;
        for page in pages_of(&range) {
            self.region_of(page).ok_or(MemError::NotReserved(page))?;
        }
        for page in pages_of(&range) {
            if matches!(self.pages.get(&page), Some(PageState::Mapped { .. })) {
                return Err(MemError::MappedPage(page));
            }
        }
        for page in pages_of(&range) {
            if let Some(PageState::Committed { backing, .. }) = self.pages.get(&page).copied() {
                self.free_backing(backing);
                self.pages.remove(&page);
            }
        }
        self.trim_regions(&range);
        Ok(())
    }

    /// Allocates `n` physical pages. The numbers are opaque but keep the console
    /// shape: a 4 KiB frame number, multiple of 16, 21-bit index.
    pub fn allocate_physical(&mut self, n: usize) -> Result<Vec<PageNumber>, MemError> {
        let requested = n as u64;
        let available =
            self.free_frames.len() as u64 + MAX_PAGE_INDEX.saturating_sub(self.next_frame >> 4);
        if requested > available {
            return Err(MemError::PhysicalPageLimit {
                requested,
                available,
            });
        }
        check_increase(
            BudgetResource::PhysicalPages,
            requested,
            self.physical.len() as u64,
            self.budget.physical_pages,
        )?;
        let mut numbers = Vec::with_capacity(n);
        for _ in 0..n {
            let frame = if let Some(frame) = self.free_frames.pop() {
                frame
            } else {
                let frame = self.next_frame;
                let next = frame
                    .checked_add(FRAMES_PER_PAGE)
                    .ok_or(MemError::PageNumberOutOfRange(frame))?;
                PageNumber::from_frame(frame)?;
                self.next_frame = next;
                frame
            };
            let page = PageNumber::from_frame(frame)?;
            let backing = self.alloc_backing();
            self.physical.insert(
                page,
                PhysicalPage {
                    backing,
                    offset: 0,
                    refcount: 0,
                },
            );
            numbers.push(page);
        }
        Ok(numbers)
    }

    /// Frees physical pages. A page that is still mapped fails loudly.
    pub fn free_physical(&mut self, pages: &[PageNumber]) -> Result<(), MemError> {
        let mut release = Vec::with_capacity(pages.len());
        let mut seen = HashSet::with_capacity(pages.len());
        for &page in pages {
            if !seen.insert(page) {
                return Err(MemError::DuplicatePhysicalPage(page));
            }
            let physical = self
                .physical
                .get(&page)
                .ok_or(MemError::UnknownPhysicalPage(page))?;
            if physical.refcount != 0 {
                return Err(MemError::PhysicalPageBusy {
                    page,
                    refs: physical.refcount,
                });
            }
            release.push(page);
        }
        for page in release {
            if let Some(physical) = self.physical.remove(&page) {
                self.free_backing(physical.backing);
                self.free_frames.push(page.frame());
            }
        }
        Ok(())
    }

    /// Maps physical pages at `address`, replacing any mapping already there.
    /// The alias cap applies to the final mappings of the whole request.
    pub fn map(&mut self, address: u64, pages: &[PageNumber]) -> Result<(), MemError> {
        if pages.is_empty() {
            return Ok(());
        }
        let range = checked_range(address, pages.len())?;
        validate_range(&range)?;
        let targets: Vec<u64> = pages_of(&range).collect();
        for &page in &targets {
            self.region_of(page).ok_or(MemError::NotReserved(page))?;
            if let Some(PageState::Committed { .. }) = self.pages.get(&page) {
                return Err(MemError::CommittedPage(page));
            }
        }
        for &page in pages {
            if !self.physical.contains_key(&page) {
                return Err(MemError::UnknownPhysicalPage(page));
            }
        }
        self.check_alias_budget(&targets, pages)?;
        for &page in &targets {
            self.unmap_page(page);
        }
        for (&page, &physical) in targets.iter().zip(pages) {
            self.pages.insert(page, PageState::Mapped { physical });
            if let Some(entry) = self.physical.get_mut(&physical) {
                self.alias_pages += u64::from(entry.refcount > 0);
                entry.refcount += 1;
            }
        }
        Ok(())
    }

    /// Unmaps `n` pages. Reserved and absent pages are unchanged.
    /// A committed page rejects the whole range before any mapping is removed.
    pub fn unmap(&mut self, address: u64, n: usize) -> Result<(), MemError> {
        if n == 0 {
            return Ok(());
        }
        let range = checked_range(address, n)?;
        validate_range(&range)?;
        for page in pages_of(&range) {
            if matches!(self.pages.get(&page), Some(PageState::Committed { .. })) {
                return Err(MemError::CommittedPage(page));
            }
        }
        for page in pages_of(&range) {
            self.unmap_page(page);
        }
        Ok(())
    }

    /// Maps what `from..from + len` shows at `to` as well.
    pub fn alias(&mut self, to: u64, from: u64, len: u64) -> Result<(), MemError> {
        if len == 0 {
            return Ok(());
        }
        let end = from
            .checked_add(len)
            .ok_or(MemError::OutOfAddressSpace(from))?;
        let source_range = from..end;
        validate_range(&source_range)?;
        let mut snapshot = Vec::new();
        for page in pages_of(&source_range) {
            match self.pages.get(&page).copied() {
                Some(PageState::Mapped { physical }) => snapshot.push(physical),
                _ => return Err(MemError::NotMapped(page)),
            }
        }
        self.map(to, &snapshot)
    }

    /// The state of the page containing `address`.
    pub fn query(&self, address: u64) -> PageState {
        let page = page_base(address);
        if let Some(state) = self.pages.get(&page) {
            return *state;
        }
        if self.region_of(page).is_some() {
            PageState::Reserved
        } else {
            PageState::Free
        }
    }

    /// Bytes in a live backing slot. The slot can be reused after it is freed.
    pub fn backing_bytes(&self, backing: Backing) -> Option<&[u8]> {
        self.backing.get(backing)?.as_deref()
    }

    /// The backing and byte offset of a physical page number, when one exists.
    pub fn physical_backing(&self, page: PageNumber) -> Option<(Backing, u64)> {
        self.physical
            .get(&page)
            .map(|page| (page.backing, page.offset))
    }

    /// Every virtual page base whose backing is `(backing, offset)`, sorted.
    /// Committed pages have a backing of their own; mapped physical pages can
    /// share one, so this names every alias without any host call.
    pub fn aliases_of_backing(&self, backing: Backing, offset: u64) -> Vec<u64> {
        let mut aliases: Vec<u64> = self
            .pages
            .iter()
            .filter_map(|(&page, state)| {
                let matches = match state {
                    PageState::Committed {
                        backing: b,
                        offset: o,
                    } => *b == backing && *o == offset,
                    PageState::Mapped { physical } => self
                        .physical
                        .get(physical)
                        .is_some_and(|entry| entry.backing == backing && entry.offset == offset),
                    PageState::Free | PageState::Reserved => false,
                };
                matches.then_some(page)
            })
            .collect();
        aliases.sort_unstable();
        aliases
    }

    /// Reads bytes, crossing pages. Mapped and committed pages are readable.
    pub fn read(&self, address: u64, out: &mut [u8]) -> Result<(), MemError> {
        let mut done = 0usize;
        while done < out.len() {
            let current = address
                .checked_add(done as u64)
                .ok_or(MemError::Unmapped(address))?;
            let page = page_base(current);
            let within = (current - page) as usize;
            let take = (PAGE_SIZE as usize - within).min(out.len() - done);
            let (backing, offset) = self.backing_of(page).ok_or(MemError::Unmapped(current))?;
            let bytes = self
                .backing_bytes(backing)
                .ok_or(MemError::Unmapped(current))?;
            let start = offset as usize + within;
            let end = start + take;
            if end > bytes.len() {
                return Err(MemError::Unmapped(current));
            }
            out[done..done + take].copy_from_slice(&bytes[start..end]);
            done += take;
        }
        Ok(())
    }

    /// Writes bytes, crossing pages. A mapped page is written through its physical
    /// backing, so an alias sees the change.
    pub fn write(&mut self, address: u64, bytes_in: &[u8]) -> Result<(), MemError> {
        let mut done = 0usize;
        while done < bytes_in.len() {
            let current = address
                .checked_add(done as u64)
                .ok_or(MemError::Unmapped(address))?;
            let page = page_base(current);
            let within = (current - page) as usize;
            let take = (PAGE_SIZE as usize - within).min(bytes_in.len() - done);
            let (backing, offset) = self.backing_of(page).ok_or(MemError::Unmapped(current))?;
            let bytes = self
                .backing
                .get_mut(backing)
                .and_then(|bytes| bytes.as_mut())
                .ok_or(MemError::Unmapped(current))?;
            let start = offset as usize + within;
            let end = start + take;
            if end > bytes.len() {
                return Err(MemError::Unmapped(current));
            }
            bytes[start..end].copy_from_slice(&bytes_in[done..done + take]);
            done += take;
        }
        Ok(())
    }

    /// The refcount of a physical page, for tests and diagnostics.
    pub fn physical_refcount(&self, page: PageNumber) -> Option<u32> {
        self.physical.get(&page).map(|page| page.refcount)
    }

    /// Pages covered by reservations, for tests.
    pub fn reserved_pages(&self) -> u64 {
        self.regions
            .iter()
            .map(|(&start, &end)| (end - start) / PAGE_SIZE)
            .sum()
    }

    /// Reservation segments, for tests.
    pub fn region_count(&self) -> usize {
        self.regions.len()
    }

    fn region_of(&self, page: u64) -> Option<(u64, u64)> {
        self.regions
            .range(..=page)
            .next_back()
            .and_then(|(&start, &end)| (page < end).then_some((start, end)))
    }

    fn check_alias_budget(&self, targets: &[u64], pages: &[PageNumber]) -> Result<(), MemError> {
        let cap = self.budget.alias_pages;
        // A new mapping can add at most one alias. Only project exact refcounts
        // when that upper bound does not fit.
        if pages.len() as u64 <= cap - self.alias_pages {
            return Ok(());
        }
        let mut refs = HashMap::new();
        let mut projected = self.alias_pages;
        for target in targets {
            if let Some(PageState::Mapped { physical }) = self.pages.get(target) {
                let count = refs
                    .entry(*physical)
                    .or_insert(self.physical[physical].refcount);
                projected -= u64::from(*count > 1);
                *count -= 1;
            }
        }
        for page in pages {
            let count = refs.entry(*page).or_insert(self.physical[page].refcount);
            projected += u64::from(*count > 0);
            *count += 1;
        }
        check_increase(
            BudgetResource::AliasPages,
            projected.saturating_sub(self.alias_pages),
            self.alias_pages,
            cap,
        )?;
        Ok(())
    }

    fn unmap_page(&mut self, page: u64) {
        if let Some(PageState::Mapped { physical }) = self.pages.get(&page).copied() {
            if let Some(entry) = self.physical.get_mut(&physical) {
                self.alias_pages -= u64::from(entry.refcount > 1);
                entry.refcount = entry.refcount.saturating_sub(1);
            }
            self.pages.remove(&page);
        }
    }

    pub(crate) fn backed_pages(&self) -> impl Iterator<Item = (u64, Backing, u64)> + '_ {
        self.pages.iter().filter_map(|(&page, &state)| {
            let (backing, offset) = self.backing_for(state)?;
            Some((page, backing, offset))
        })
    }

    fn backing_of(&self, page: u64) -> Option<(Backing, u64)> {
        self.backing_for(*self.pages.get(&page)?)
    }

    fn backing_for(&self, state: PageState) -> Option<(Backing, u64)> {
        match state {
            PageState::Committed { backing, offset } => Some((backing, offset)),
            PageState::Mapped { physical } => {
                let physical = self.physical.get(&physical)?;
                Some((physical.backing, physical.offset))
            }
            PageState::Free | PageState::Reserved => None,
        }
    }

    fn trim_regions(&mut self, range: &Range<u64>) {
        let mut next = BTreeMap::new();
        for (&start, &end) in &self.regions {
            if end <= range.start || start >= range.end {
                next.insert(start, end);
                continue;
            }
            if start < range.start {
                next.insert(start, range.start);
            }
            if end > range.end {
                next.insert(range.end, end);
            }
        }
        self.regions = next;
    }

    fn alloc_backing(&mut self) -> Backing {
        if let Some(id) = self.free_backing.pop() {
            self.backing[id] = Some(vec![0; PAGE_SIZE as usize]);
            id
        } else {
            let id = self.backing.len();
            self.backing.push(Some(vec![0; PAGE_SIZE as usize]));
            id
        }
    }

    fn free_backing(&mut self, id: Backing) {
        if let Some(slot) = self.backing.get_mut(id)
            && slot.is_some()
        {
            *slot = None;
            self.free_backing.push(id);
        }
    }
}

fn pages_of(range: &Range<u64>) -> impl Iterator<Item = u64> + '_ {
    (range.start..range.end).step_by(PAGE_SIZE as usize)
}

fn validate_range(range: &Range<u64>) -> Result<(), MemError> {
    if range.start >= range.end {
        return Err(MemError::EmptyRange);
    }
    if !range.start.is_multiple_of(PAGE_SIZE) || !range.end.is_multiple_of(PAGE_SIZE) {
        return Err(MemError::UnalignedRange {
            start: range.start,
            end: range.end,
        });
    }
    if range.end > MAX_ADDRESS {
        return Err(MemError::OutOfAddressSpace(range.end));
    }
    Ok(())
}

fn checked_range(address: u64, pages: usize) -> Result<Range<u64>, MemError> {
    let len = (pages as u64)
        .checked_mul(PAGE_SIZE)
        .ok_or(MemError::OutOfAddressSpace(address))?;
    let end = address
        .checked_add(len)
        .ok_or(MemError::OutOfAddressSpace(address))?;
    Ok(address..end)
}

#[cfg(test)]
mod physical_limit_tests {
    use super::*;

    #[test]
    fn physical_allocation_starts_at_the_documented_frame() {
        let mut space = AddressSpace::new();
        let [page] = space.allocate_physical(1).unwrap().try_into().unwrap();
        assert_eq!(page.frame(), 0x10_0000);
    }

    #[test]
    fn a_physical_page_reports_its_backing_and_offset() {
        let mut space = AddressSpace::new();
        let [physical] = space.allocate_physical(1).unwrap().try_into().unwrap();
        let backing = space.physical_backing(physical).expect("physical backing");
        assert_eq!(backing.1, 0);
        space.reserve(0x1_0000..0x2_0000).unwrap();
        space.map(0x1_0000, &[physical]).unwrap();
        assert_eq!(space.query(0x1_0000), PageState::Mapped { physical });
        assert_eq!(space.physical_backing(physical), Some(backing));
    }

    #[test]
    fn physical_allocation_checks_capacity_and_reuses_freed_frames() {
        let mut space = AddressSpace::new();
        space.next_frame = (MAX_PAGE_INDEX - 1) * FRAMES_PER_PAGE;

        assert_eq!(
            space.allocate_physical(2),
            Err(MemError::PhysicalPageLimit {
                requested: 2,
                available: 1
            })
        );
        assert_eq!(space.usage().physical_pages.in_use, 0);

        let [last] = space.allocate_physical(1).unwrap().try_into().unwrap();
        assert_eq!(last.frame(), (MAX_PAGE_INDEX - 1) * FRAMES_PER_PAGE);
        assert_eq!(
            space.allocate_physical(1),
            Err(MemError::PhysicalPageLimit {
                requested: 1,
                available: 0
            })
        );
        space.free_physical(&[last]).unwrap();
        let [reused] = space.allocate_physical(1).unwrap().try_into().unwrap();
        assert_eq!(reused, last);
    }

    #[test]
    fn committed_and_mapped_bytes_split_the_backed_pages() {
        let mut space = AddressSpace::new();
        assert_eq!(space.committed_bytes(), 0);
        assert_eq!(space.mapped_bytes(), 0);
        space.reserve(0x1_0000..0x4_0000).unwrap();
        space.commit(0x1_0000..0x2_0000).unwrap();
        assert_eq!(space.committed_bytes(), PAGE_SIZE);
        assert_eq!(space.mapped_bytes(), 0);
        let [physical] = space.allocate_physical(1).unwrap().try_into().unwrap();
        space.map(0x2_0000, &[physical]).unwrap();
        assert_eq!(space.committed_bytes(), PAGE_SIZE);
        assert_eq!(space.mapped_bytes(), PAGE_SIZE);
        assert_eq!(space.backed_bytes(), 2 * PAGE_SIZE);
    }

    #[test]
    fn a_committed_page_has_no_aliases_of_its_backing() {
        let mut space = AddressSpace::new();
        space.reserve(0x1_0000..0x3_0000).unwrap();
        space.commit(0x1_0000..0x3_0000).unwrap();
        let (backing, offset) = match space.query(0x1_0000) {
            PageState::Committed { backing, offset } => (backing, offset),
            other => panic!("expected committed, got {other:?}"),
        };
        assert_eq!(space.aliases_of_backing(backing, offset), vec![0x1_0000]);
    }

    #[test]
    fn a_mapped_physical_page_reports_every_virtual_alias() {
        let mut space = AddressSpace::new();
        let [physical] = space.allocate_physical(1).unwrap().try_into().unwrap();
        space.reserve(0x1_0000..0x3_0000).unwrap();
        space.map(0x1_0000, &[physical]).unwrap();
        space.map(0x2_0000, &[physical]).unwrap();
        let (backing, offset) = space.physical_backing(physical).unwrap();
        assert_eq!(
            space.aliases_of_backing(backing, offset),
            vec![0x1_0000, 0x2_0000]
        );
    }
}
