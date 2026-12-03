//! The capture directory: page directory plus arena files.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use crate::header::{HeaderError, StructureHeader};
use crate::pages::{PAGE, PageDirectory, ParseError, Resolved};

struct Arena {
    file: File,
    len: u64,
}

/// A capture directory.
pub struct Dump {
    dir: PathBuf,
    pages: PageDirectory,
    arenas: BTreeMap<u32, Arena>,
}

/// One plausible structure header found by [`Dump::scan`].
#[derive(Clone, Copy, Debug)]
pub struct ScanEntry {
    pub arena: u32,
    pub offset: u64,
    pub header: StructureHeader,
    pub raw: [u8; 64],
}

/// The result of scanning every arena at 64-byte alignment.
#[derive(Clone, Debug, Default)]
pub struct Scan {
    pub entries: Vec<ScanEntry>,
    /// Every 64-byte window examined.
    pub candidates: u64,
}

impl Scan {
    pub fn by_marks(&self) -> BTreeMap<u16, usize> {
        let mut counts = BTreeMap::new();
        for entry in &self.entries {
            *counts.entry(entry.header.marks).or_insert(0) += 1;
        }
        counts
    }

    pub fn total_bytes(&self) -> u64 {
        self.entries
            .iter()
            .map(|entry| entry.header.total_bytes())
            .sum()
    }
}

impl Dump {
    /// Opens `<dir>/pages.txt` and every `arena-<n>.bin` beside it.
    pub fn open(dir: impl AsRef<Path>) -> Result<Self, Error> {
        let dir = dir.as_ref().to_path_buf();
        let pages = PageDirectory::parse_file(&dir.join("pages.txt")).map_err(Error::Pages)?;

        let mut arenas = BTreeMap::new();
        let read = fs::read_dir(&dir).map_err(|source| Error::io(&dir, source))?;
        for entry in read {
            let entry = entry.map_err(|source| Error::io(&dir, source))?;
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let Some(number) = name
                .strip_prefix("arena-")
                .and_then(|rest| rest.strip_suffix(".bin"))
                .and_then(|number| number.parse::<u32>().ok())
            else {
                continue;
            };
            if arenas.contains_key(&number) {
                return Err(Error::DuplicateArena(number));
            }
            let file = File::open(&path).map_err(|source| Error::io(&path, source))?;
            let len = file
                .metadata()
                .map_err(|source| Error::io(&path, source))?
                .len();
            arenas.insert(number, Arena { file, len });
        }
        if arenas.is_empty() {
            return Err(Error::NoArenas(dir));
        }
        Ok(Dump { dir, pages, arenas })
    }

    pub fn directory(&self) -> &Path {
        &self.dir
    }

    pub fn pages(&self) -> &PageDirectory {
        &self.pages
    }

    pub fn arena_count(&self) -> usize {
        self.arenas.len()
    }

    pub fn arena_len(&self, arena: u32) -> Option<u64> {
        self.arenas.get(&arena).map(|arena| arena.len)
    }

    /// Resolves an address without reading anything.
    pub fn resolve(&self, address: u64) -> Option<Resolved> {
        self.pages.resolve(address)
    }

    /// Reads `out.len()` bytes starting at a title address, crossing pages.
    pub fn read(&self, address: u64, out: &mut [u8]) -> Result<(), Error> {
        let mut done = 0usize;
        while done < out.len() {
            let current = address
                .checked_add(done as u64)
                .ok_or(Error::Unmapped(address))?;
            let resolved = self
                .pages
                .resolve(current)
                .ok_or(Error::Unmapped(current))?;
            let arena = self
                .arenas
                .get(&resolved.arena)
                .ok_or(Error::ArenaMissing(resolved.arena))?;
            let within = current & (PAGE - 1);
            let take = ((PAGE - within) as usize).min(out.len() - done);
            let end = resolved
                .offset
                .checked_add(take as u64)
                .ok_or(Error::Bounds {
                    address: current,
                    arena: resolved.arena,
                    arena_len: arena.len,
                })?;
            if end > arena.len {
                return Err(Error::Bounds {
                    address: current,
                    arena: resolved.arena,
                    arena_len: arena.len,
                });
            }
            read_exact_at(&arena.file, &mut out[done..done + take], resolved.offset).map_err(
                |source| {
                    Error::io(
                        &self.dir.join(format!("arena-{}.bin", resolved.arena)),
                        source,
                    )
                },
            )?;
            done += take;
        }
        Ok(())
    }

    pub fn read_vec(&self, address: u64, len: usize) -> Result<Vec<u8>, Error> {
        let mut bytes = vec![0u8; len];
        self.read(address, &mut bytes)?;
        Ok(bytes)
    }

    /// Reads and parses the 64-byte header at an address.
    pub fn header(&self, address: u64) -> Result<StructureHeader, Error> {
        let mut bytes = [0u8; 64];
        self.read(address, &mut bytes)?;
        StructureHeader::parse(&bytes).map_err(Error::Header)
    }

    /// Scans every arena at 64-byte alignment for headers that pass the layout
    /// check. This is a convenience for verification, not a substitute for the
    /// page directory.
    pub fn scan(&self) -> Result<Scan, Error> {
        const CHUNK: usize = 8 << 20;
        let mut scan = Scan::default();
        for (number, arena) in &self.arenas {
            let mut offset = 0u64;
            let mut buffer = vec![0u8; CHUNK];
            while offset < arena.len {
                let want = ((arena.len - offset) as usize).min(CHUNK);
                let want = want - (want % 64);
                if want == 0 {
                    break;
                }
                read_exact_at(&arena.file, &mut buffer[..want], offset).map_err(|source| {
                    Error::io(&self.dir.join(format!("arena-{number}.bin")), source)
                })?;
                for relative in (0..want).step_by(64) {
                    scan.candidates += 1;
                    let window: &[u8; 64] = buffer[relative..relative + 64]
                        .try_into()
                        .expect("a 64-byte window");
                    if let Ok(header) = StructureHeader::parse(window) {
                        scan.entries.push(ScanEntry {
                            arena: *number,
                            offset: offset + relative as u64,
                            header,
                            raw: *window,
                        });
                    }
                }
                offset += want as u64;
            }
        }
        Ok(scan)
    }
}

#[cfg(windows)]
fn read_exact_at(file: &File, mut buffer: &mut [u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buffer.is_empty() {
        let read = file.seek_read(buffer, offset)?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "arena ends inside a read",
            ));
        }
        buffer = &mut buffer[read..];
        offset += read as u64;
    }
    Ok(())
}

#[cfg(unix)]
fn read_exact_at(file: &File, mut buffer: &mut [u8], mut offset: u64) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    while !buffer.is_empty() {
        let read = file.read_at(buffer, offset)?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "arena ends inside a read",
            ));
        }
        buffer = &mut buffer[read..];
        offset += read as u64;
    }
    Ok(())
}

#[derive(Debug)]
pub enum Error {
    Io {
        path: PathBuf,
        source: io::Error,
    },
    Pages(ParseError),
    Header(HeaderError),
    NoArenas(PathBuf),
    DuplicateArena(u32),
    ArenaMissing(u32),
    Unmapped(u64),
    Bounds {
        address: u64,
        arena: u32,
        arena_len: u64,
    },
}

impl Error {
    fn io(path: &Path, source: io::Error) -> Self {
        Error::Io {
            path: path.to_path_buf(),
            source,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Error::Pages(error) => write!(f, "{error}"),
            Error::Header(error) => write!(f, "{error}"),
            Error::NoArenas(dir) => write!(f, "{} has no arena-*.bin files", dir.display()),
            Error::DuplicateArena(arena) => write!(f, "duplicate numeric arena ID {arena}"),
            Error::ArenaMissing(arena) => write!(f, "arena-{arena}.bin is not open"),
            Error::Unmapped(address) => write!(f, "title address {address:#x} is not mapped"),
            Error::Bounds {
                address,
                arena,
                arena_len,
            } => write!(
                f,
                "title address {address:#x} points past arena-{arena}.bin ({arena_len} bytes)"
            ),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { source, .. } => Some(source),
            Error::Pages(error) => Some(error),
            Error::Header(error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, SeekFrom, Write};

    fn known_header() -> [u8; 64] {
        let words: [u32; 16] = [
            0x8002_0006,
            0x0000_001f,
            0,
            0x0000_0010,
            0,
            0,
            0,
            0,
            0,
            0,
            0x0000_0500,
            0,
            0x0000_001c,
            0x0000_0100,
            0,
            0,
        ];
        let mut bytes = [0u8; 64];
        for (index, word) in words.iter().enumerate() {
            bytes[index * 4..index * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
        bytes
    }

    struct Fixture {
        dir: PathBuf,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("riptide-dump-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Fixture { dir }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn reads_a_header_through_the_page_directory() {
        let fixture = Fixture::new("header");
        fs::write(
            fixture.dir.join("pages.txt"),
            "0x10000 0 0x0\n0x20000 0 0x10000\n",
        )
        .unwrap();
        let arena = fixture.dir.join("arena-0.bin");
        let mut file = File::create(&arena).unwrap();
        file.write_all(&known_header()).unwrap();
        file.set_len(0x20000).unwrap();
        file.seek(SeekFrom::Start(0x10000)).unwrap();
        file.write_all(&[0xab; 64]).unwrap();

        let dump = Dump::open(&fixture.dir).unwrap();
        assert_eq!(dump.arena_count(), 1);
        let header = dump.header(0x10000).unwrap();
        assert_eq!(header.version, 6);
        assert_eq!(header.elements, 16);
        assert_eq!(header.total_bytes(), 32 * 64);
    }

    #[test]
    fn reads_across_a_page_boundary() {
        let fixture = Fixture::new("cross");
        fs::write(
            fixture.dir.join("pages.txt"),
            "0x10000 0 0x0\n0x20000 0 0x10000\n",
        )
        .unwrap();
        let arena = fixture.dir.join("arena-0.bin");
        let mut file = File::create(&arena).unwrap();
        let mut pages = vec![0u8; 0x20000];
        for (index, byte) in pages.iter_mut().enumerate() {
            *byte = (index & 0xff) as u8;
        }
        file.write_all(&pages).unwrap();

        let dump = Dump::open(&fixture.dir).unwrap();
        let bytes = dump.read_vec(0x1fff0, 32).unwrap();
        for (index, byte) in bytes.iter().enumerate() {
            assert_eq!(*byte, ((0x1fff0 + index) & 0xff) as u8);
        }
    }

    #[test]
    fn an_unmapped_address_is_an_error() {
        let fixture = Fixture::new("unmapped");
        fs::write(fixture.dir.join("pages.txt"), "0x10000 0 0x0\n").unwrap();
        File::create(fixture.dir.join("arena-0.bin"))
            .unwrap()
            .set_len(0x10000)
            .unwrap();
        let dump = Dump::open(&fixture.dir).unwrap();
        assert!(matches!(
            dump.read_vec(0x20000, 4),
            Err(Error::Unmapped(0x20000))
        ));
    }

    #[test]
    fn rejects_duplicate_numeric_arena_ids_and_reads_a_single_arena() {
        let duplicate = Fixture::new("duplicate");
        fs::write(duplicate.dir.join("pages.txt"), "0x10000 7 0x0\n").unwrap();
        fs::write(duplicate.dir.join("arena-7.bin"), [1, 2, 3, 4]).unwrap();
        fs::write(duplicate.dir.join("arena-007.bin"), [5, 6, 7, 8]).unwrap();

        let error = match Dump::open(&duplicate.dir) {
            Ok(_) => panic!("duplicate arena ID was accepted"),
            Err(error) => error,
        };
        assert!(error.to_string().contains("7"));

        let single = Fixture::new("single");
        fs::write(single.dir.join("pages.txt"), "0x10000 7 0x0\n").unwrap();
        fs::write(single.dir.join("arena-7.bin"), [1, 2, 3, 4]).unwrap();

        let dump = Dump::open(&single.dir).unwrap();
        assert_eq!(dump.read_vec(0x10000, 4).unwrap(), [1, 2, 3, 4]);
    }
}
