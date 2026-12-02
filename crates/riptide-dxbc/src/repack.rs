//! Replace part payloads while preserving the rest of the container.

use std::fmt;

use crate::{
    CHECKSUM_END, Container, ErrorKind, HEADER_SIZE, PART_HEADER_SIZE, ParseError, checksum, word,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReplaceError {
    UnknownPart([u8; 4]),
    InvalidOutput(ParseError),
}

impl fmt::Display for ReplaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownPart(fourcc) => {
                write!(f, "unknown DXBC part {:?}", String::from_utf8_lossy(fourcc))
            }
            Self::InvalidOutput(error) => write!(f, "cannot repack DXBC: {error}"),
        }
    }
}

impl std::error::Error for ReplaceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidOutput(error) => Some(error),
            _ => None,
        }
    }
}

impl From<ParseError> for ReplaceError {
    fn from(error: ParseError) -> Self {
        Self::InvalidOutput(error)
    }
}

impl Container {
    /// Replace the payload of the first matching part in table order.
    ///
    /// Rebuild offsets and sizes in the original layout and write a fresh DXC
    /// retail checksum. This does not verify the input checksum or update the
    /// contents of any other part. For DXIL, pass the full program payload
    /// (program header and bitcode), not bare bitcode.
    pub fn replace_part(
        &self,
        fourcc: [u8; 4],
        replacement: &[u8],
    ) -> Result<Vec<u8>, ReplaceError> {
        let original = &self.bytes;
        let count = word(original, 28)? as usize;
        let table = HEADER_SIZE..HEADER_SIZE + count * 4;
        let offsets = original[table.clone()].as_chunks::<4>().0;
        // Read the verified layout from the original, not the public metadata.
        let starts = || {
            offsets
                .iter()
                .map(|offset| u32::from_le_bytes(*offset) as usize)
        };
        let start = starts()
            .find(|&start| original[start..start + 4] == fourcc)
            .ok_or(ReplaceError::UnknownPart(fourcc))?;
        let data = start + PART_HEADER_SIZE;
        let old_len = word(original, start + 4)? as usize;
        let size = (original.len() - old_len)
            .checked_add(replacement.len())
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| ErrorKind::ContainerSize.at(24))?;

        let mut out = Vec::new();
        out.try_reserve_exact(size as usize)
            .map_err(|_| ErrorKind::Capacity.at(24))?;
        out.extend_from_slice(&original[..data]);
        out.extend_from_slice(replacement);
        out.extend_from_slice(&original[data + old_len..]);
        out[24..28].copy_from_slice(&size.to_le_bytes());
        out[start + 4..data].copy_from_slice(&(replacement.len() as u32).to_le_bytes());
        for (field, old_start) in out[table].as_chunks_mut::<4>().0.iter_mut().zip(starts()) {
            if old_start > start {
                *field = ((old_start - old_len + replacement.len()) as u32).to_le_bytes();
            }
        }
        // A DXIL replacement must still be a valid program payload.
        if fourcc == *b"DXIL" {
            Self::parse(&out)?;
        }
        let digest = checksum::retail(&out[CHECKSUM_END..]);
        out[4..CHECKSUM_END].copy_from_slice(&digest);
        Ok(out)
    }
}
