//! Offline XMem event replay through the device-free address space.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::io::{self, BufRead};
use std::ops::Range;

use crate::{AddressSpace, MAX_ADDRESS, MemError, MemoryBudget, PAGE_SIZE, PageNumber, PageState};

const MEM_COMMIT: u64 = 0x1000;
const MEM_RESERVE: u64 = 0x2000;
const MEM_REPLACE_PLACEHOLDER: u64 = 0x4000;
const MEM_DECOMMIT: u64 = 0x4000;
const MEM_RELEASE: u64 = 0x8000;
const MEM_PRESERVE_PLACEHOLDER: u64 = 0x2;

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
}

pub struct Replay {
    space: AddressSpace,
    physical: HashMap<u64, PageNumber>,
    single_pages: HashSet<u64>,
    // VirtualFree with size zero needs reservation boundaries, not page states.
    regions: BTreeMap<u64, u64>,
    report: Report,
}

impl Replay {
    pub fn new(budget: MemoryBudget) -> Self {
        Self {
            space: AddressSpace::with_budget(budget),
            physical: HashMap::new(),
            single_pages: HashSet::new(),
            regions: BTreeMap::new(),
            report: Report::default(),
        }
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
        let (seq, frame, function, call) =
            parse(text).map_err(|detail| ReplayError::MalformedLine {
                line,
                seq: text.split_ascii_whitespace().next().and_then(number),
                detail,
            })?;
        if let Some(count) = self.report.calls.get_mut(function) {
            *count += 1;
        } else {
            self.report.calls.insert(function.to_owned(), 1);
        }
        let result = self.apply(call);
        let usage = self.space.usage();
        self.report.live_physical_pages = usage.physical_pages.in_use;
        self.report.aliases = usage.alias_pages.in_use;
        self.report.unique_physical_pages = self.single_pages.len();
        result.map_err(|error| ReplayError::Operation {
            line,
            seq,
            frame,
            function: function.to_owned(),
            error,
        })
    }

    fn apply(&mut self, call: Call) -> Result<(), OperationError> {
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
                    self.report.single_page_maps += 1;
                    self.space.map(address, &[self.model_page(*page)?])?;
                    self.single_pages.insert(*page);
                } else {
                    self.space.map(address, &self.translate(&pages)?)?;
                }
            }
            Call::Unmap { address, n } => self.space.unmap(address, n)?,
            Call::Scatter { addresses, pages } => {
                self.report.scatter_calls += 1;
                let zeros = pages.iter().filter(|&&page| page == 0).count();
                self.report.scatter_zero_entries += zeros;
                self.report.scatter_nonzero_entries += pages.len() - zeros;
                for (address, page) in addresses.into_iter().zip(pages) {
                    if page == 0 {
                        self.space.unmap(address, 1)?;
                    } else {
                        self.space.map(address, &[self.model_page(page)?])?;
                    }
                }
            }
            Call::Observe => {}
            Call::Failed => return Err(OperationError::RecordedFailure),
        }
        Ok(())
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
        pages: Vec<u64>,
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
            let addresses = list(field("addresses")?, "addresses", false)?;
            require_len("addresses", addresses.len(), n)?;
            let pages = field("pages")?;
            let pages = if pages == "null" {
                vec![0; n]
            } else {
                list(pages, "pages", true)?
            };
            require_len("pages", pages.len(), n)?;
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
