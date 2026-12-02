//! Validate an indirect call and forward it to a host command list.
//!
//! The adapter resolves handles and owns resource lifetimes, resource states,
//! and command list and pipeline compatibility. This module does not submit work.

use crate::indirect::{ArgumentKind, IndirectError, IndirectRecord, Signature, decode};

/// An opaque buffer identifier assigned by the host adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferHandle(pub u64);

/// An opaque command signature identifier assigned by the host adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignatureHandle(pub u64);

/// A host buffer and its size in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferView {
    pub handle: BufferHandle,
    pub size_bytes: u64,
}

/// A host command signature and its matching single-argument layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandSignature {
    pub handle: SignatureHandle,
    pub signature: Signature,
}

impl CommandSignature {
    /// Convert a raw argument kind. The stride is checked before execution.
    pub fn from_raw(
        handle: SignatureHandle,
        kind: u32,
        stride: u32,
    ) -> Result<Self, IndirectExecError> {
        Ok(Self {
            handle,
            signature: Signature {
                kind: ArgumentKind::try_from(kind)?,
                stride,
            },
        })
    }
}

/// The information needed to validate a host call; offsets are in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndirectCall {
    pub signature: CommandSignature,
    pub max_count: u32,
    pub argument_buffer: BufferView,
    pub argument_offset: u64,
    pub count_buffer: Option<(BufferView, u64)>,
}

/// Host list interface in `ID3D12GraphicsCommandList::ExecuteIndirect` order.
pub trait IndirectList {
    fn execute_indirect(
        &mut self,
        sig: SignatureHandle,
        max_count: u32,
        args: BufferHandle,
        args_offset: u64,
        count: Option<(BufferHandle, u64)>,
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum IndirectExecError {
    #[error("unsupported indirect argument kind {0}")]
    UnsupportedKind(u32),
    #[error("indirect stride {stride} is less than {minimum} bytes")]
    StrideTooSmall { stride: u32, minimum: u32 },
    #[error("indirect {which} is not four-byte aligned")]
    Misaligned { which: &'static str },
    #[error("indirect {which} ends at byte {needed}, but only {have} bytes are available")]
    Truncated {
        which: &'static str,
        needed: u64,
        have: u64,
    },
    #[error("indirect count {count} exceeds the maximum of {max}")]
    CountAboveMax { count: u32, max: u32 },
    #[error("supply a count value if and only if the call has a count buffer")]
    CountValueMismatch,
    #[error("indirect range end exceeds 64 bits or the decoded span exceeds 32 bits")]
    Overflow,
}

impl From<IndirectError> for IndirectExecError {
    fn from(error: IndirectError) -> Self {
        match error {
            IndirectError::UnsupportedKind(kind) => Self::UnsupportedKind(kind),
            IndirectError::StrideTooSmall { stride, minimum } => {
                Self::StrideTooSmall { stride, minimum }
            }
            IndirectError::Misaligned { what } => Self::Misaligned { which: what },
            IndirectError::Truncated { needed, have } => Self::Truncated {
                which: "argument bytes",
                needed,
                have,
            },
            IndirectError::Overflow => Self::Overflow,
        }
    }
}

/// Check the signature, offsets, and buffer ranges, then forward the exact call.
///
/// D3D12 uses `max_count` commands without a count buffer, or the smaller of
/// `max_count` and the buffer's count. The argument buffer must fit `max_count`
/// records in either case. A `max_count` of zero is valid and is passed to the
/// host: it executes no commands, but the metadata checks still apply.
pub fn execute_indirect(
    list: &mut impl IndirectList,
    call: IndirectCall,
) -> Result<(), IndirectExecError> {
    validate(call)?;
    forward(list, call);
    Ok(())
}

/// Strictly check a CPU snapshot before forwarding, and return its decoded records.
///
/// `args_bytes` starts at byte zero of the argument buffer and must cover each
/// decoded record, including stride padding. Supply `count_value` from the
/// count buffer at its given offset, or `None` if there is no count buffer.
/// Unlike D3D12, this check rejects a snapshot count above `max_count`. The
/// decoder limits the snapshot record span to 32 bits. This function does not
/// read GPU memory or change the count or handles passed to the host.
pub fn execute_indirect_with_contents(
    list: &mut impl IndirectList,
    call: IndirectCall,
    args_bytes: &[u8],
    count_value: Option<u32>,
) -> Result<Vec<IndirectRecord>, IndirectExecError> {
    validate(call)?;
    if call.count_buffer.is_some() != count_value.is_some() {
        return Err(IndirectExecError::CountValueMismatch);
    }
    if let Some(count) = count_value
        && count > call.max_count
    {
        return Err(IndirectExecError::CountAboveMax {
            count,
            max: call.max_count,
        });
    }
    let records = decode(
        call.signature.signature,
        args_bytes,
        call.argument_offset,
        call.max_count,
        count_value,
        call.count_buffer.map(|(_, offset)| offset),
    )?;
    forward(list, call);
    Ok(records)
}

fn forward(list: &mut impl IndirectList, call: IndirectCall) {
    list.execute_indirect(
        call.signature.handle,
        call.max_count,
        call.argument_buffer.handle,
        call.argument_offset,
        call.count_buffer
            .map(|(buffer, offset)| (buffer.handle, offset)),
    );
}

fn validate(call: IndirectCall) -> Result<(), IndirectExecError> {
    let signature = call.signature.signature;
    signature.validate()?;
    check_alignment(call.argument_offset, "argument offset")?;
    // Both factors are u32, so their product fits in u64.
    let span = u64::from(signature.stride) * u64::from(call.max_count);
    check_range(
        call.argument_buffer,
        call.argument_offset,
        span,
        "argument buffer",
    )?;
    if let Some((buffer, offset)) = call.count_buffer {
        check_alignment(offset, "count offset")?;
        check_range(buffer, offset, 4, "count buffer")?;
    }
    Ok(())
}

fn check_alignment(offset: u64, which: &'static str) -> Result<(), IndirectExecError> {
    if !offset.is_multiple_of(4) {
        return Err(IndirectExecError::Misaligned { which });
    }
    Ok(())
}

fn check_range(
    buffer: BufferView,
    offset: u64,
    span: u64,
    which: &'static str,
) -> Result<(), IndirectExecError> {
    let needed = offset
        .checked_add(span)
        .ok_or(IndirectExecError::Overflow)?;
    let have = buffer.size_bytes;
    if needed > have {
        return Err(IndirectExecError::Truncated {
            which,
            needed,
            have,
        });
    }
    Ok(())
}
