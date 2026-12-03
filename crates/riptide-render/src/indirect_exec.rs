//! Validate one `ExecuteIndirect` request and hand it to a host trait.
//!
//! The argument records are decoded only to prove the request is well formed; a real
//! host list reads the count/arguments from the buffers. A fake list captures the exact
//! call for tests. Nothing here submits, records or touches a device.

use crate::indirect::{IndirectError, IndirectRecord, Signature, checked_span, decode};

/// A byte range inside a host buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Buffer<'a> {
    pub bytes: &'a [u8],
    /// Byte offset of the first argument/count inside `bytes`.
    pub offset: u64,
}

/// The validated request passed to a host list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndirectCall<'a> {
    pub signature: Signature,
    /// The D3D12 `MaxCommandCount`.
    pub max_count: u32,
    pub arguments: Buffer<'a>,
    /// The count after the normal-path clamp, if a count buffer is present.
    pub count: Option<u32>,
    pub count_buffer: Option<Buffer<'a>>,
}

/// A host list that can execute an indirect call. The call is already validated.
pub trait HostList {
    type Error: std::error::Error;

    fn execute_indirect(&mut self, call: &IndirectCall<'_>) -> Result<(), Self::Error>;
}

/// Why an indirect request was not handed to the host.
#[derive(Debug, thiserror::Error)]
pub enum ExecuteError<E: std::error::Error> {
    #[error(transparent)]
    Indirect(#[from] IndirectError),
    #[error("MaxCommandCount must be greater than zero")]
    MaxCountZero,
    #[error("argument offset {offset} is past the {have}-byte buffer")]
    ArgumentOffsetPastEnd { offset: u64, have: usize },
    #[error("count buffer offset {offset} is not four-byte aligned")]
    CountMisaligned { offset: u64 },
    #[error("count buffer needs four bytes at offset {offset}, but has {have}")]
    CountTruncated { offset: u64, have: usize },
    #[error("count {count} exceeds MaxCommandCount {max}")]
    CountAboveMax { count: u32, max: u32 },
    #[error("CPU count {contents} does not match the count buffer value {buffer}")]
    CountValueMismatch { buffer: u32, contents: u32 },
    #[error("CPU count {contents} needs a count buffer; without one MaxCommandCount executes")]
    CountValueWithoutBuffer { contents: u32 },
    #[error("host ExecuteIndirect failed: {0}")]
    Host(#[source] E),
}

/// Validate the signature, offsets, buffers and count, then call `host` once.
///
/// A missing count buffer uses `max_count` as the command count. A count buffer is read
/// little-endian and clamped to `max_count`, matching D3D12. The argument records are
/// decoded to prove the required span fits; any failure makes no host call.
pub fn execute_indirect<H: HostList>(
    host: &mut H,
    signature: Signature,
    max_count: u32,
    arguments: Buffer<'_>,
    count_buffer: Option<Buffer<'_>>,
) -> Result<(), ExecuteError<H::Error>> {
    if max_count == 0 {
        return Err(ExecuteError::MaxCountZero);
    }
    if arguments.offset > arguments.bytes.len() as u64 {
        return Err(ExecuteError::ArgumentOffsetPastEnd {
            offset: arguments.offset,
            have: arguments.bytes.len(),
        });
    }

    let (count, count_buffer) = match count_buffer {
        Some(buffer) => {
            let count = read_count::<H::Error>(buffer)?;
            // D3D12 clamps the count to MaxCommandCount; keep that on the normal path.
            (Some(count.min(max_count)), Some(buffer))
        }
        None => (None, None),
    };

    // Decode before the host call: this validates the stride, offsets, count-buffer
    // alignment and the argument span. The records themselves are not used here.
    let _ = decode(
        signature,
        arguments.bytes,
        arguments.offset,
        max_count,
        count,
        count_buffer.map(|buffer| buffer.offset),
    )?;

    host.execute_indirect(&IndirectCall {
        signature,
        max_count,
        arguments,
        count,
        count_buffer,
    })
    .map_err(ExecuteError::Host)
}

/// Strict opt-in path for callers that hold the CPU contents.
///
/// `args_bytes` is decoded at `call.arguments.offset`; the returned records are the
/// commands the count selects. `count_value` defaults to `max_count`; a value above
/// `max_count` is a named error and makes no host call. On success the same host call
/// as [`execute_indirect`] is made with the count carried in the call. The normal path
/// still clamps, matching D3D12.
pub fn execute_indirect_with_contents<H: HostList>(
    host: &mut H,
    call: IndirectCall<'_>,
    args_bytes: &[u8],
    count_value: Option<u32>,
) -> Result<Vec<IndirectRecord>, ExecuteError<H::Error>> {
    if call.max_count == 0 {
        return Err(ExecuteError::MaxCountZero);
    }
    if call.arguments.offset > call.arguments.bytes.len() as u64 {
        return Err(ExecuteError::ArgumentOffsetPastEnd {
            offset: call.arguments.offset,
            have: call.arguments.bytes.len(),
        });
    }
    if call.arguments.offset > args_bytes.len() as u64 {
        return Err(ExecuteError::ArgumentOffsetPastEnd {
            offset: call.arguments.offset,
            have: args_bytes.len(),
        });
    }
    let buffer_count = call
        .count_buffer
        .map(|buffer| read_count::<H::Error>(buffer))
        .transpose()?;
    let count = match (count_value, buffer_count) {
        (Some(contents), Some(buffer)) if contents != buffer => {
            return Err(ExecuteError::CountValueMismatch { buffer, contents });
        }
        (Some(contents), Some(_)) => contents,
        (None, Some(buffer)) => buffer,
        (Some(contents), None) if contents == call.max_count => contents,
        (Some(contents), None) => return Err(ExecuteError::CountValueWithoutBuffer { contents }),
        (None, None) => call.max_count,
    };
    if count > call.max_count {
        return Err(ExecuteError::CountAboveMax {
            count,
            max: call.max_count,
        });
    }
    let records = decode(
        call.signature,
        args_bytes,
        call.arguments.offset,
        call.max_count,
        Some(count),
        call.count_buffer.map(|buffer| buffer.offset),
    )?;
    // The host reads the argument buffer, not the CPU snapshot. Validate the
    // same selected range against that buffer before forwarding the call.
    let _ = checked_span(
        call.signature,
        call.arguments.bytes.len(),
        call.arguments.offset,
        call.max_count,
        Some(count),
        call.count_buffer.map(|buffer| buffer.offset),
    )?;
    let call = IndirectCall {
        count: call.count_buffer.map(|_| count),
        ..call
    };
    host.execute_indirect(&call).map_err(ExecuteError::Host)?;
    Ok(records)
}

fn read_count<E: std::error::Error>(buffer: Buffer<'_>) -> Result<u32, ExecuteError<E>> {
    if !buffer.offset.is_multiple_of(4) {
        return Err(ExecuteError::CountMisaligned {
            offset: buffer.offset,
        });
    }
    let end = buffer
        .offset
        .checked_add(4)
        .filter(|&end| end <= buffer.bytes.len() as u64)
        .ok_or(ExecuteError::CountTruncated {
            offset: buffer.offset,
            have: buffer.bytes.len(),
        })?;
    Ok(u32::from_le_bytes(
        buffer.bytes[buffer.offset as usize..end as usize]
            .try_into()
            .expect("the four-byte count range was checked"),
    ))
}
