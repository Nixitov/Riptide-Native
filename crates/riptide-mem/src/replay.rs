//! Offline XMem event replay through the device-free address space.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::io::{self, BufRead};
use std::ops::{Range, RangeInclusive};

use crate::{AddressSpace, MAX_ADDRESS, MemError, MemoryBudget, PAGE_SIZE, PageNumber, PageState};

const MEM_COMMIT: u64 = 0x1000;
const MEM_RESERVE: u64 = 0x2000;
const MEM_REPLACE_PLACEHOLDER: u64 = 0x4000;
const MEM_DECOMMIT: u64 = 0x4000;
const MEM_RELEASE: u64 = 0x8000;
const MEM_PRESERVE_PLACEHOLDER: u64 = 0x2;
const MAX_SCATTER_PAGES: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Stop after the first malformed line or failed operation.
    Strict,
    /// Record a failure and continue with the next line.
    Continue,
}

#[derive(Debug)]
pub enum ReplayError {
    Input {
        line: usize,
        error: io::Error,
    },
    MalformedLine {
        line: usize,
        seq: Option<u64>,
        detail: String,
    },
    Operation {
        line: usize,
        seq: u64,
        frame: u64,
        function: String,
        error: OperationError,
    },
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input { line, error } => write!(f, "Input at line {line}: {error}"),
            Self::MalformedLine { line, seq, detail } => {
                write!(f, "MalformedLine at line {line}")?;
                if let Some(seq) = seq {
                    write!(f, " (seq {seq})")?;
                }
                write!(f, ": {detail}")
            }
            Self::Operation {
                line,
                seq,
                frame,
                function,
                error,
            } => write!(
                f,
                "{function} at line {line} (seq {seq}, frame {frame}): {error}"
            ),
        }
    }
}

impl std::error::Error for ReplayError {}

#[derive(Debug, PartialEq, Eq)]
pub enum OperationError {
    UnknownTracePage(u64),
    DuplicateTracePage(u64),
    NullTracePage,
    RecordedFailure,
    UnsupportedFreeKind(u64),
    Memory(MemError),
}

impl From<MemError> for OperationError {
    fn from(error: MemError) -> Self {
        Self::Memory(error)
    }
}

impl fmt::Display for OperationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Memory(error) => write!(f, "{error:?}: {error}"),
            _ => write!(f, "{self:?}"),
        }
    }
}

/// A named inclusive frame range. Each event counts in all matching windows.
/// A range with no matching frames (including a reversed range) has zero counts.
#[derive(Debug)]
pub struct Window {
    pub name: String,
    pub frames: RangeInclusive<u64>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct DuplicateWindowName(pub String);

impl fmt::Display for DuplicateWindowName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "duplicate replay window name: {:?}", self.0)
    }
}

impl std::error::Error for DuplicateWindowName {}

#[derive(Debug)]
pub struct WindowReport {
    pub frames: RangeInclusive<u64>,
    pub counts: WindowCounts,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct WindowCounts {
    /// All well-formed calls, including operation failures and observations.
    pub calls: BTreeMap<String, u64>,
    /// Non-null, one-page contiguous map attempts. Scatter is separate.
    pub single_page_maps: u64,
    /// Trace pages first seen in a successful one-page contiguous map in the
    /// entire replay. Earlier allocations, larger maps and scatter do not count.
    pub first_mapped_pages: u64,
    /// Pages allocated by successful explicit physical allocation calls.
    /// Freeing them later does not reduce the count.
    pub pages_allocated: u64,
    /// New aliases from successful one-page contiguous maps. A map adds an
    /// alias if the page already has another live mapping. An unchanged
    /// address-to-page binding does not count. Unmaps do not reduce the count.
    pub aliases_created: u64,
    /// Well-formed scatter attempts, including operation failures.
    pub scatter_calls: u64,
    /// New aliases from scatter only, including the successful prefix of a
    /// failed call. The same rules apply as for `aliases_created`.
    pub scatter_aliases: u64,
    /// Nonzero page entries supplied to well-formed scatter attempts.
    pub scatter_nonzero_entries: u64,
    /// Zero/unmap entries supplied to well-formed scatter attempts.
    pub scatter_zero_entries: u64,
    /// Failed operations and malformed lines with a valid frame token, in
    /// either mode. A line without a valid frame cannot count in a window.
    pub failures: u64,
}

/// Exact expected counts for one named window. Missing call counters are zero.
#[derive(Debug)]
pub struct WindowExpectation {
    pub window: String,
    pub counts: WindowCounts,
}

#[derive(Debug, PartialEq, Eq)]
pub struct WindowMismatch {
    pub window: String,
    pub field: String,
    pub expected: u64,
    pub actual: u64,
}

impl WindowExpectation {
    /// List all differing counters. An unknown window gives a single
    /// `window` mismatch (expected present: 1, actual absent: 0).
    pub fn check(&self, report: &Report) -> Result<(), Vec<WindowMismatch>> {
        let mismatch = |field, expected, actual| WindowMismatch {
            window: self.window.clone(),
            field,
            expected,
            actual,
        };
        let Some(window) = report.windows.get(&self.window) else {
            return Err(vec![mismatch("window".into(), 1, 0)]);
        };
        let expected = &self.counts;
        let actual = &window.counts;
        let mut differences = Vec::new();
        let functions: BTreeSet<_> = expected.calls.keys().chain(actual.calls.keys()).collect();
        for function in functions {
            let want = expected.calls.get(function).copied().unwrap_or(0);
            let got = actual.calls.get(function).copied().unwrap_or(0);
            if want != got {
                differences.push(mismatch(format!("calls.{function}"), want, got));
            }
        }
        for (field, want, got) in [
            (
                "single_page_maps",
                expected.single_page_maps,
                actual.single_page_maps,
            ),
            (
                "first_mapped_pages",
                expected.first_mapped_pages,
                actual.first_mapped_pages,
            ),
            (
                "pages_allocated",
                expected.pages_allocated,
                actual.pages_allocated,
            ),
            (
                "aliases_created",
                expected.aliases_created,
                actual.aliases_created,
            ),
            (
                "scatter_calls",
                expected.scatter_calls,
                actual.scatter_calls,
            ),
            (
                "scatter_aliases",
                expected.scatter_aliases,
                actual.scatter_aliases,
            ),
            (
                "scatter_nonzero_entries",
                expected.scatter_nonzero_entries,
                actual.scatter_nonzero_entries,
            ),
            (
                "scatter_zero_entries",
                expected.scatter_zero_entries,
                actual.scatter_zero_entries,
            ),
            ("failures", expected.failures, actual.failures),
        ] {
            if want != got {
                differences.push(mismatch(field.into(), want, got));
            }
        }
        if differences.is_empty() {
            Ok(())
        } else {
            Err(differences)
        }
    }
}

#[derive(Debug, Default)]
pub struct Report {
    /// All well-formed calls, including failed operations and observations.
    pub calls: BTreeMap<String, usize>,
    /// Non-null, one-page contiguous map calls, including failed operations.
    pub single_page_maps: usize,
    /// Distinct trace page numbers in successful one-page contiguous map calls.
    pub unique_physical_pages: usize,
    /// Live physical allocations, including pages not yet mapped.
    pub live_physical_pages: u64,
    /// Live aliases across all paths, from the address space's accounting.
    pub aliases: u64,
    pub scatter_calls: usize,
    pub scatter_nonzero_entries: usize,
    pub scatter_zero_entries: usize,
    /// Failures retained in continue mode. Strict mode returns the error instead.
    pub failures: Vec<ReplayError>,
    /// Window reports by name, including windows with zero events.
    pub windows: BTreeMap<String, WindowReport>,
}

/// One successfully applied contiguous one-page map, in replay order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppliedMap {
    pub seq: u64,
    pub frame: u64,
    pub address: u64,
    pub trace_page: u64,
}

/// One fully applied scatter call, with `(address, trace_page)` pairs in
/// application order. Trace page zero represents an unmap.
#[derive(Debug, PartialEq, Eq)]
pub struct AppliedScatter {
    pub seq: u64,
    pub frame: u64,
    pub entries: Vec<(u64, u64)>,
}

impl fmt::Display for AppliedScatter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.seq, self.frame)?;
        for &(address, page) in &self.entries {
            write!(f, " {address:#x} {page}")?;
        }
        Ok(())
    }
}

#[derive(Default)]
struct EventCounts {
    single_page_maps: usize,
    first_mapped_pages: u64,
    pages_allocated: u64,
    aliases_created: u64,
    scatter_calls: usize,
    scatter_aliases: u64,
    scatter_nonzero_entries: usize,
    scatter_zero_entries: usize,
}

pub struct Replay {
    space: AddressSpace,
    physical: HashMap<u64, PageNumber>,
    single_pages: HashSet<u64>,
    // VirtualFree with size zero needs reservation boundaries, not page states.
    regions: BTreeMap<u64, u64>,
    report: Report,
    transcript_enabled: bool,
    transcript: Vec<AppliedMap>,
    scatter_transcript: Vec<AppliedScatter>,
}

impl Replay {
    pub fn new(budget: MemoryBudget) -> Self {
        Self {
            space: AddressSpace::with_budget(budget),
            physical: HashMap::new(),
            single_pages: HashSet::new(),
            regions: BTreeMap::new(),
            report: Report::default(),
            transcript_enabled: false,
            transcript: Vec::new(),
            scatter_transcript: Vec::new(),
        }
    }

    /// Enable recording of successful contiguous one-page maps and scatter calls.
    pub fn with_transcript(mut self) -> Self {
        self.transcript_enabled = true;
        self
    }

    /// Successful one-page maps in trace order; empty unless enabled.
    pub fn transcript(&self) -> &[AppliedMap] {
        &self.transcript
    }

    /// Fully applied scatter calls in trace order; empty unless enabled.
    pub fn scatter_transcript(&self) -> &[AppliedScatter] {
        &self.scatter_transcript
    }

    /// Add named views of the same replay. Windows affect reporting only, not
    /// application order or memory state.
    pub fn with_windows(
        budget: MemoryBudget,
        windows: Vec<Window>,
    ) -> Result<Self, DuplicateWindowName> {
        let mut replay = Self::new(budget);
        for Window { name, frames } in windows {
            match replay.report.windows.entry(name) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(WindowReport {
                        frames,
                        counts: WindowCounts::default(),
                    });
                }
                std::collections::btree_map::Entry::Occupied(entry) => {
                    return Err(DuplicateWindowName(entry.key().clone()));
                }
            }
        }
        Ok(replay)
    }

    pub fn space(&self) -> &AddressSpace {
        &self.space
    }

    pub fn report(&self) -> &Report {
        &self.report
    }

    /// Apply the next batch in file order. Line numbers are relative to this batch.
    /// A scatter failure leaves its successful prefix in place.
    pub fn run(&mut self, input: impl BufRead, mode: Mode) -> Result<(), ReplayError> {
        for (index, raw) in input.lines().enumerate() {
            let line = index + 1;
            let raw = raw.map_err(|error| ReplayError::Input { line, error })?;
            let text = raw.trim();
            if text.is_empty() || text.starts_with('#') {
                continue;
            }
            if let Err(error) = self.step(text, line) {
                if mode == Mode::Strict {
                    return Err(error);
                }
                self.report.failures.push(error);
            }
        }
        Ok(())
    }

    fn step(&mut self, text: &str, line: usize) -> Result<(), ReplayError> {
        let (seq, frame, function, call) = parse(text).map_err(|detail| {
            let mut tokens = text.split_ascii_whitespace();
            let seq = tokens.next().and_then(number);
            if let Some(frame) = tokens.next().and_then(number) {
                for counts in self.matching_windows(frame) {
                    counts.failures += 1;
                }
            }
            ReplayError::MalformedLine { line, seq, detail }
        })?;
        count_call(&mut self.report.calls, function);
        let mut event = EventCounts::default();
        let result = self.apply(call, &mut event, seq, frame);
        let usage = self.space.usage();
        self.report.live_physical_pages = usage.physical_pages.in_use;
        self.report.aliases = usage.alias_pages.in_use;
        self.report.unique_physical_pages = self.single_pages.len();
        self.report.single_page_maps += event.single_page_maps;
        self.report.scatter_calls += event.scatter_calls;
        self.report.scatter_nonzero_entries += event.scatter_nonzero_entries;
        self.report.scatter_zero_entries += event.scatter_zero_entries;
        for counts in self.matching_windows(frame) {
            count_call(&mut counts.calls, function);
            counts.single_page_maps += event.single_page_maps as u64;
            counts.first_mapped_pages += event.first_mapped_pages;
            counts.pages_allocated += event.pages_allocated;
            counts.aliases_created += event.aliases_created;
            counts.scatter_calls += event.scatter_calls as u64;
            counts.scatter_aliases += event.scatter_aliases;
            counts.scatter_nonzero_entries += event.scatter_nonzero_entries as u64;
            counts.scatter_zero_entries += event.scatter_zero_entries as u64;
            counts.failures += u64::from(result.is_err());
        }
        result.map_err(|error| ReplayError::Operation {
            line,
            seq,
            frame,
            function: function.to_owned(),
            error,
        })
    }

    fn matching_windows(&mut self, frame: u64) -> impl Iterator<Item = &mut WindowCounts> {
        self.report
            .windows
            .values_mut()
            .filter(move |window| window.frames.contains(&frame))
            .map(|window| &mut window.counts)
    }

    fn apply(
        &mut self,
        call: Call,
        event: &mut EventCounts,
        seq: u64,
        frame: u64,
    ) -> Result<(), OperationError> {
        match call {
            Call::VirtualAlloc { at, size, kind } => self.virtual_alloc(at, size, kind)?,
            Call::VirtualFree {
                address,
                size,
                kind,
            } => self.virtual_free(address, size, kind)?,
            Call::Allocate(pages) => {
                let mut seen = HashSet::with_capacity(pages.len());
                for &page in &pages {
                    if page == 0 {
                        return Err(OperationError::NullTracePage);
                    }
                    if self.physical.contains_key(&page) || !seen.insert(page) {
                        return Err(OperationError::DuplicateTracePage(page));
                    }
                }
                let model = self.space.allocate_physical(pages.len())?;
                event.pages_allocated = model.len() as u64;
                self.physical.extend(pages.into_iter().zip(model));
            }
            Call::Free(pages) => {
                self.space.free_physical(&self.translate(&pages)?)?;
                for page in pages {
                    self.physical.remove(&page);
                }
            }
            Call::Map { address, pages } => {
                if let [page] = pages.as_slice() {
                    event.single_page_maps = 1;
                    event.aliases_created = self.map_one(address, *page)?;
                    event.first_mapped_pages = u64::from(self.single_pages.insert(*page));
                    if self.transcript_enabled {
                        self.transcript.push(AppliedMap {
                            seq,
                            frame,
                            address,
                            trace_page: *page,
                        });
                    }
                } else {
                    self.space.map(address, &self.translate(&pages)?)?;
                }
            }
            Call::Unmap { address, n } => self.space.unmap(address, n)?,
            Call::Scatter { addresses, pages } => {
                event.scatter_calls = 1;
                if let Some(pages) = &pages {
                    event.scatter_zero_entries = pages.iter().filter(|&&page| page == 0).count();
                    event.scatter_nonzero_entries = pages.len() - event.scatter_zero_entries;
                } else {
                    event.scatter_zero_entries = addresses.len();
                }
                // An absent page array means unmap every address.
                let pages = pages.as_deref().unwrap_or_default().iter().copied();
                let entries = addresses
                    .iter()
                    .copied()
                    .zip(pages.chain(std::iter::repeat(0)));
                for (address, page) in entries.clone() {
                    if page == 0 {
                        self.space.unmap(address, 1)?;
                    } else {
                        event.scatter_aliases += self.map_one(address, page)?;
                    }
                }
                if self.transcript_enabled {
                    self.scatter_transcript.push(AppliedScatter {
                        seq,
                        frame,
                        entries: entries.collect(),
                    });
                }
            }
            Call::Observe => {}
            Call::Failed => return Err(OperationError::RecordedFailure),
        }
        Ok(())
    }

    fn map_one(&mut self, address: u64, page: u64) -> Result<u64, OperationError> {
        let physical = self.model_page(page)?;
        let adds_alias = !self.report.windows.is_empty()
            && self.space.query(address) != (PageState::Mapped { physical })
            && self.space.physical_refcount(physical).unwrap_or(0) > 0;
        self.space.map(address, &[physical])?;
        Ok(u64::from(adds_alias))
    }

    fn model_page(&self, trace: u64) -> Result<PageNumber, OperationError> {
        self.physical
            .get(&trace)
            .copied()
            .ok_or(OperationError::UnknownTracePage(trace))
    }

    fn translate(&self, pages: &[u64]) -> Result<Vec<PageNumber>, OperationError> {
        pages.iter().map(|&page| self.model_page(page)).collect()
    }

    fn containing_region(&self, range: &Range<u64>) -> Option<(u64, u64)> {
        self.regions
            .range(..=range.start)
            .next_back()
            .and_then(|(&start, &end)| (range.end <= end).then_some((start, end)))
    }

    fn virtual_alloc(&mut self, at: u64, size: u64, kind: u64) -> Result<(), OperationError> {
        let range = virtual_range(at, size)?;
        let commit = kind & MEM_COMMIT != 0;
        if kind & MEM_REPLACE_PLACEHOLDER != 0 && !commit {
            if self.containing_region(&range) != Some((range.start, range.end)) {
                return Err(MemError::NotReserved(at).into());
            }
            if let Some(address) = page_addresses(&range)
                .find(|&address| self.space.query(address) != PageState::Reserved)
            {
                return Err(MemError::OverlappingReservation {
                    start: address,
                    end: address + PAGE_SIZE,
                }
                .into());
            }
            return Ok(());
        }
        if !commit || kind & MEM_RESERVE != 0 || self.space.query(at) == PageState::Free {
            self.space.reserve(range.clone())?;
            self.regions.insert(range.start, range.end);
        }
        if commit {
            self.space.commit(range)?;
        }
        Ok(())
    }

    fn virtual_free(&mut self, at: u64, size: u64, kind: u64) -> Result<(), OperationError> {
        let range = if size == 0 {
            at..*self.regions.get(&at).ok_or(MemError::NotReserved(at))?
        } else {
            virtual_range(at, size)?
        };
        match kind {
            MEM_DECOMMIT => self.space.decommit(range)?,
            MEM_RELEASE => {
                // release() can decommit a prefix before hitting a mapped page.
                if let Some(address) = page_addresses(&range)
                    .find(|&address| matches!(self.space.query(address), PageState::Mapped { .. }))
                {
                    return Err(MemError::MappedPage(address).into());
                }
                self.space.release(range.clone())?;
                let before = std::mem::take(&mut self.regions);
                for (start, end) in before {
                    if end <= range.start || start >= range.end {
                        self.regions.insert(start, end);
                    } else {
                        if start < range.start {
                            self.regions.insert(start, range.start);
                        }
                        if range.end < end {
                            self.regions.insert(range.end, end);
                        }
                    }
                }
            }
            // Preserve the AddressSpace reservation and split only its replay metadata.
            kind if kind == MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER => {
                let (start, end) = self
                    .containing_region(&range)
                    .ok_or(MemError::NotReserved(at))?;
                if start < at {
                    self.regions.insert(start, at);
                }
                self.regions.insert(at, range.end);
                if range.end < end {
                    self.regions.insert(range.end, end);
                }
            }
            _ => return Err(OperationError::UnsupportedFreeKind(kind)),
        }
        Ok(())
    }
}

fn count_call<T: std::ops::AddAssign + From<u8>>(calls: &mut BTreeMap<String, T>, function: &str) {
    if let Some(count) = calls.get_mut(function) {
        *count += 1.into();
    } else {
        calls.insert(function.to_owned(), 1.into());
    }
}

fn virtual_range(at: u64, size: u64) -> Result<Range<u64>, MemError> {
    if size == 0 {
        return Err(MemError::EmptyRange);
    }
    let end = at
        .checked_add(size)
        .filter(|&end| end <= MAX_ADDRESS)
        .ok_or(MemError::OutOfAddressSpace(at))?;
    if !at.is_multiple_of(PAGE_SIZE) || !end.is_multiple_of(PAGE_SIZE) {
        return Err(MemError::UnalignedRange { start: at, end });
    }
    Ok(at..end)
}

fn page_addresses(range: &Range<u64>) -> impl Iterator<Item = u64> + use<> {
    range.clone().step_by(PAGE_SIZE as usize)
}

enum Call {
    VirtualAlloc {
        at: u64,
        size: u64,
        kind: u64,
    },
    VirtualFree {
        address: u64,
        size: u64,
        kind: u64,
    },
    Allocate(Vec<u64>),
    Free(Vec<u64>),
    Map {
        address: u64,
        pages: Vec<u64>,
    },
    Unmap {
        address: u64,
        n: usize,
    },
    Scatter {
        addresses: Vec<u64>,
        pages: Option<Vec<u64>>,
    },
    Observe,
    Failed,
}

fn number(token: &str) -> Option<u64> {
    if let Some(hex) = token
        .strip_prefix("0x")
        .or_else(|| token.strip_prefix("0X"))
    {
        u64::from_str_radix(hex, 16).ok()
    } else {
        token.parse().ok()
    }
}

fn parse(text: &str) -> Result<(u64, u64, &str, Call), String> {
    let mut tokens = text.split_ascii_whitespace();
    let seq = tokens.next().and_then(number).ok_or("invalid seq")?;
    let frame = tokens.next().and_then(number).ok_or("invalid frame")?;
    let function = tokens.next().ok_or("missing function")?;
    let mut fields = BTreeMap::new();
    for token in tokens {
        let (key, value) = token
            .split_once('=')
            .ok_or_else(|| format!("expected key=value, got {token}"))?;
        if fields.insert(key, value).is_some() {
            return Err(format!("duplicate field {key}"));
        }
    }
    let mut field = |key| fields.remove(key).ok_or_else(|| format!("missing {key}"));
    let scalar =
        |value: &str, key: &str| number(value).ok_or_else(|| format!("invalid {key}: {value}"));
    let count =
        |value| usize::try_from(scalar(value, "n")?).map_err(|_| "n does not fit usize".to_owned());
    let list = |value: &str, key, allow_null| {
        if value == "-" {
            return Ok(Vec::new());
        }
        value
            .split(',')
            .map(|item| match item {
                "null" if allow_null => Ok(0),
                _ => scalar(item, key),
            })
            .collect()
    };
    let require_len = |key, len, n| {
        if len == n {
            Ok(())
        } else {
            Err(format!("{key} length {len} does not match n={n}"))
        }
    };
    let call = match function {
        "XMemVirtualAlloc" => {
            let at = scalar(field("at")?, "at")?;
            let size = scalar(field("size")?, "size")?;
            let kind = scalar(field("kind")?, "kind")?;
            scalar(field("flags")?, "flags")?;
            if at == 0 {
                Call::Failed
            } else {
                Call::VirtualAlloc { at, size, kind }
            }
        }
        "VirtualFree" => {
            let address = scalar(field("address")?, "address")?;
            let size = scalar(field("size")?, "size")?;
            let kind = scalar(field("kind")?, "kind")?;
            if scalar(field("return")?, "return")? == 0 {
                Call::Failed
            } else {
                Call::VirtualFree {
                    address,
                    size,
                    kind,
                }
            }
        }
        "XMemAllocatePhysicalPages" => Call::Allocate(list(field("pages")?, "pages", false)?),
        "XMemFreePhysicalPages" => Call::Free(list(field("pages")?, "pages", false)?),
        "XMemMapPhysicalPages" => {
            let address = scalar(field("address")?, "address")?;
            let n = count(field("n")?)?;
            let pages = field("pages")?;
            if pages == "null" {
                Call::Unmap { address, n }
            } else {
                let pages = list(pages, "pages", false)?;
                require_len("pages", pages.len(), n)?;
                Call::Map { address, pages }
            }
        }
        "XMemMapPhysicalPagesScatter" => {
            let n = count(field("n")?)?;
            if n > MAX_SCATTER_PAGES {
                return Err(format!(
                    "scatter n {n} exceeds the {MAX_SCATTER_PAGES}-page limit"
                ));
            }
            let addresses = list(field("addresses")?, "addresses", false)?;
            require_len("addresses", addresses.len(), n)?;
            let pages = field("pages")?;
            let pages = if pages == "null" {
                None
            } else {
                let pages = list(pages, "pages", true)?;
                require_len("pages", pages.len(), n)?;
                Some(pages)
            };
            Call::Scatter { addresses, pages }
        }
        "D3D12ConfigureVirtualMemoryX" => {
            scalar(field("page_table_pages")?, "page_table_pages")?;
            Call::Observe
        }
        "XMemAlloc" | "XMemFree" | "XMemGetWorkingSetStatistics" => Call::Observe,
        _ => return Err(format!("unknown function {function}")),
    };
    if let Some((key, _)) = fields.first_key_value() {
        return Err(format!("unexpected field {key}"));
    }
    Ok((seq, frame, function, call))
}
