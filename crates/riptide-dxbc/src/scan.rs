//! Scan one regular file for embedded DXBC containers and write pack-build census lines.
//!
//! The scan does not infer pipeline groupings or translate shaders.

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
    time::{Duration, Instant},
};

use crate::{Container, HEADER_SIZE, word};

const CHUNK_SIZE: usize = 64 * 1024;
const MAGIC: &[u8; 4] = b"DXBC";
const OVERLAP: usize = MAGIC.len() - 1;

/// Bounds for a single module scan.
#[derive(Clone, Copy, Debug)]
pub struct ScanLimits {
    /// Skip the file if its initial length exceeds this limit.
    pub max_file_bytes: u64,
    /// Skip a candidate if its declared length exceeds this limit.
    pub max_container_bytes: u64,
    /// Stop at the next chunk or candidate checkpoint. Does not interrupt I/O.
    pub timeout: Duration,
}

impl Default for ScanLimits {
    fn default() -> Self {
        Self {
            max_file_bytes: 512 * 1024 * 1024,
            max_container_bytes: 16 * 1024 * 1024,
            timeout: Duration::from_secs(30),
        }
    }
}

/// Write one single-stage pipeline per recognized container, in file-offset order.
///
/// The source hash is BLAKE3 over exactly the declared DXBC container bytes.
/// Flags are empty because no canonical pipeline flags are available from the
/// scan. Unknown stages, malformed candidates and limit stops are comments.
/// The caller must keep the file unchanged during the scan.
pub fn write_census(path: &Path, limits: ScanLimits, mut out: impl Write) -> io::Result<()> {
    let metadata = path.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not-a-file"));
    }
    let size = metadata.len();
    let module = module_token(path);
    if size > limits.max_file_bytes {
        return writeln!(
            out,
            "# skip-file-cap module={module} size={size} limit={}",
            limits.max_file_bytes
        );
    }

    let start = Instant::now();
    let mut file = File::open(path)?;
    let mut chunk = [0; CHUNK_SIZE + OVERLAP];
    let mut container = Vec::new();
    let mut next = 0;
    let mut carry = 0;
    while next < size {
        let base = next - carry as u64;
        if start.elapsed() >= limits.timeout {
            return writeln!(out, "# timeout module={module} offset={base:#x}");
        }
        let read = (size - next).min(CHUNK_SIZE as u64) as usize;
        file.seek(SeekFrom::Start(next))?;
        file.read_exact(&mut chunk[carry..carry + read])?;
        let end = carry + read;
        for (index, magic) in chunk[..end].windows(MAGIC.len()).enumerate() {
            if magic != MAGIC {
                continue;
            }
            let offset = base + index as u64;
            if start.elapsed() >= limits.timeout {
                return writeln!(out, "# timeout module={module} offset={offset:#x}");
            }
            file.seek(SeekFrom::Start(offset))?;
            let candidate = Candidate {
                module: &module,
                offset,
                remaining: size - offset,
                limit: limits.max_container_bytes,
            };
            candidate.write(&mut file, &mut container, &mut out)?;
        }
        // Only these bytes could start a magic tag split across the next read.
        carry = end.min(OVERLAP);
        chunk.copy_within(end - carry..end, 0);
        next += read as u64;
    }
    Ok(())
}

struct Candidate<'a> {
    module: &'a str,
    offset: u64,
    remaining: u64,
    limit: u64,
}

impl Candidate<'_> {
    fn write(self, file: &mut File, bytes: &mut Vec<u8>, mut out: impl Write) -> io::Result<()> {
        let Self {
            module,
            offset,
            remaining,
            limit,
        } = self;
        let mut header = [0; HEADER_SIZE];
        let header_len = remaining.min(HEADER_SIZE as u64) as usize;
        let header = &mut header[..header_len];
        file.read_exact(header)?;
        let declared = word(header, 24).unwrap_or(0) as usize;
        let source: &[u8] = if (HEADER_SIZE as u64..=remaining).contains(&(declared as u64)) {
            if declared as u64 > limit {
                return writeln!(
                    out,
                    "# skip-container-cap module={module} offset={offset:#x} size={declared} limit={limit}"
                );
            }
            bytes.clear();
            bytes
                .try_reserve_exact(declared)
                .map_err(io::Error::other)?;
            bytes.extend_from_slice(header);
            bytes.resize(declared, 0);
            file.read_exact(&mut bytes[HEADER_SIZE..])?;
            bytes
        } else {
            // Let the parser report the truncated header or invalid size.
            header
        };
        let parsed = match if source.windows(4).any(|tag| tag == b"XDAT") {
            Container::parse_console(source)
        } else {
            Container::parse(source)
        } {
            Ok(parsed) => parsed,
            Err(error) => {
                return writeln!(
                    out,
                    "# skip-malformed module={module} offset={offset:#x} error={error}"
                );
            }
        };
        // DXC's GetVersionShaderType reads bits 31..16 of ProgramVersion.
        // https://github.com/microsoft/DirectXShaderCompiler/blob/main/include/dxc/DxilContainer/DxilContainer.h
        let kind = parsed.program_version >> 16;
        let (stage, pipeline) = match kind {
            0 => ("PS", "graphics"),
            1 => ("VS", "graphics"),
            2 => ("GS", "graphics"),
            3 => ("HS", "graphics"),
            4 => ("DS", "graphics"),
            5 => ("CS", "compute"),
            13 => ("MS", "mesh"),
            14 => ("AS", "mesh"),
            _ => {
                return writeln!(
                    out,
                    "# unknown-stage module={module} offset={offset:#x} kind={kind:#x}"
                );
            }
        };
        let hash = blake3::hash(source).to_hex();
        writeln!(
            out,
            "pipeline {module}+{offset:#x} {pipeline}\nstage {stage} {hash} -"
        )
    }
}

fn module_token(path: &Path) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let name = path.file_name().unwrap_or(path.as_os_str());
    let mut token = String::new();
    for &byte in name.as_encoded_bytes() {
        if byte.is_ascii_graphic() && !matches!(byte, b'%' | b'+') {
            token.push(char::from(byte));
        } else {
            token.push('%');
            token.push(char::from(HEX[(byte >> 4) as usize]));
            token.push(char::from(HEX[(byte & 15) as usize]));
        }
    }
    token
}
