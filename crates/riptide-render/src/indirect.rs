//! Decode little-endian `ExecuteIndirect` argument records without a device.
//!
//! Only single-argument signatures are supported. The caller reads any count
//! buffer; this module does not record or submit commands.

/// Supported `D3D12_INDIRECT_ARGUMENT_TYPE` values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum ArgumentKind {
    Draw = 0,
    DrawIndexed = 1,
    Dispatch = 2,
    DispatchMesh = 10,
}

impl TryFrom<u32> for ArgumentKind {
    type Error = IndirectError;

    fn try_from(kind: u32) -> Result<Self, Self::Error> {
        // The reference translator, list.rs:2143-2149,2168-2180, uses the
        // same three group counts for console single-pass dispatch (105).
        match kind {
            0 => Ok(Self::Draw),
            1 => Ok(Self::DrawIndexed),
            2 | 105 => Ok(Self::Dispatch),
            10 => Ok(Self::DispatchMesh),
            _ => Err(IndirectError::UnsupportedKind(kind)),
        }
    }
}

/// One argument per command, with a stride in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Signature {
    pub kind: ArgumentKind,
    pub stride: u32,
}

impl Signature {
    /// Check the minimum size and four-byte alignment of the stride.
    pub fn validate(self) -> Result<(), IndirectError> {
        // The reference translator, indirect.rs:424-449.
        let minimum = match self.kind {
            ArgumentKind::Draw => 16,
            ArgumentKind::DrawIndexed => 20,
            ArgumentKind::Dispatch | ArgumentKind::DispatchMesh => 12,
        };
        if self.stride < minimum {
            return Err(IndirectError::StrideTooSmall {
                stride: self.stride,
                minimum,
            });
        }
        check_alignment(u64::from(self.stride), "stride")
    }
}

/// Fields of one D3D12 argument record. These are not FFI layouts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndirectRecord {
    Draw {
        vertex_count_per_instance: u32,
        instance_count: u32,
        start_vertex_location: u32,
        start_instance_location: u32,
    },
    DrawIndexed {
        index_count_per_instance: u32,
        instance_count: u32,
        start_index_location: u32,
        base_vertex_location: i32,
        start_instance_location: u32,
    },
    Dispatch {
        thread_group_count_x: u32,
        thread_group_count_y: u32,
        thread_group_count_z: u32,
    },
    DispatchMesh {
        thread_group_count_x: u32,
        thread_group_count_y: u32,
        thread_group_count_z: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum IndirectError {
    #[error("unsupported indirect argument kind {0}")]
    UnsupportedKind(u32),
    #[error("indirect stride {stride} is less than {minimum} bytes")]
    StrideTooSmall { stride: u32, minimum: u32 },
    #[error("indirect {what} is not four-byte aligned")]
    Misaligned { what: &'static str },
    #[error("indirect arguments need {needed} bytes, but the buffer has {have}")]
    Truncated { needed: u64, have: u64 },
    #[error("indirect argument span exceeds 32 bits or its end exceeds 64 bits")]
    Overflow,
}

/// Validate the byte span selected by an indirect request without decoding records.
///
/// `None` means the effective record count is zero and no argument bytes are needed.
pub fn checked_span(
    sig: Signature,
    args_len: usize,
    offset: u64,
    max_count: u32,
    count: Option<u32>,
    count_offset: Option<u64>,
) -> Result<Option<std::ops::Range<usize>>, IndirectError> {
    sig.validate()?;
    check_alignment(offset, "argument offset")?;
    if let Some(count_offset) = count_offset {
        check_alignment(count_offset, "count offset")?;
    }

    let records = count.unwrap_or(max_count).min(max_count);
    if records == 0 {
        return Ok(None);
    }
    // The reference translator, indirect.rs:433-449, bounds the byte span
    // to 32 bits. The buffer offset itself is a 64-bit D3D12 argument.
    let span = sig
        .stride
        .checked_mul(records)
        .ok_or(IndirectError::Overflow)?;
    let end = offset
        .checked_add(u64::from(span))
        .ok_or(IndirectError::Overflow)?;
    if end > args_len as u64 {
        return Err(IndirectError::Truncated {
            needed: end,
            have: args_len as u64,
        });
    }

    Ok(Some(offset as usize..end as usize))
}

/// Decode `min(count.unwrap_or(max_count), max_count)` records in buffer order.
///
/// `offset` is relative to `args`. The full stride, including any padding, must
/// fit for each decoded record. The total record span must fit in 32 bits.
/// `count_offset`, if given, is checked for alignment only. A zero record count
/// still requires a valid signature and aligned offsets, but reads no bytes.
pub fn decode(
    sig: Signature,
    args: &[u8],
    offset: u64,
    max_count: u32,
    count: Option<u32>,
    count_offset: Option<u64>,
) -> Result<Vec<IndirectRecord>, IndirectError> {
    let Some(range) = checked_span(sig, args.len(), offset, max_count, count, count_offset)? else {
        return Ok(Vec::new());
    };
    Ok(args[range]
        .chunks_exact(sig.stride as usize)
        .map(|record| decode_record(sig.kind, record))
        .collect())
}

fn check_alignment(value: u64, what: &'static str) -> Result<(), IndirectError> {
    if value.is_multiple_of(4) {
        Ok(())
    } else {
        Err(IndirectError::Misaligned { what })
    }
}

fn decode_record(kind: ArgumentKind, record: &[u8]) -> IndirectRecord {
    let (words, _) = record.as_chunks::<4>();
    let word = |index: usize| u32::from_le_bytes(words[index]);
    match kind {
        ArgumentKind::Draw => IndirectRecord::Draw {
            vertex_count_per_instance: word(0),
            instance_count: word(1),
            start_vertex_location: word(2),
            start_instance_location: word(3),
        },
        ArgumentKind::DrawIndexed => IndirectRecord::DrawIndexed {
            index_count_per_instance: word(0),
            instance_count: word(1),
            start_index_location: word(2),
            base_vertex_location: i32::from_le_bytes(words[3]),
            start_instance_location: word(4),
        },
        ArgumentKind::Dispatch => IndirectRecord::Dispatch {
            thread_group_count_x: word(0),
            thread_group_count_y: word(1),
            thread_group_count_z: word(2),
        },
        ArgumentKind::DispatchMesh => IndirectRecord::DispatchMesh {
            thread_group_count_x: word(0),
            thread_group_count_y: word(1),
            thread_group_count_z: word(2),
        },
    }
}

/// Record counts, not counts of instances or thread groups.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub draws: usize,
    pub dispatches: usize,
    pub mesh_dispatches: usize,
}

/// Count indexed and non-indexed draws together and mesh dispatches separately.
pub fn summarize(records: &[IndirectRecord]) -> Summary {
    let mut summary = Summary::default();
    for record in records {
        match record {
            IndirectRecord::Draw { .. } | IndirectRecord::DrawIndexed { .. } => summary.draws += 1,
            IndirectRecord::Dispatch { .. } => summary.dispatches += 1,
            IndirectRecord::DispatchMesh { .. } => summary.mesh_dispatches += 1,
        }
    }
    summary
}

#[cfg(test)]
mod tests;
