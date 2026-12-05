//! Function bodies: basic blocks, instructions and their resolved value IDs.
//!
//! DXIL 3.7 encodes an instruction operand as a *relative* value ID
//! (`InstID - ValID`). When the subtraction underflows the operand is a forward
//! reference and a type ID follows it; otherwise the type is implicit in the
//! referenced value. Value IDs are contiguous: module values, then the
//! function's local constants, then one ID per non-void instruction, in record
//! order.

use crate::bitcode::{Block, Error};
use crate::constants::{CONSTANTS_BLOCK, ConstantTable};
use crate::types::{TyId, TypeDef, TypeTable, record_values};

fn trace_enabled() -> bool {
    static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TRACE.get_or_init(|| std::env::var_os("RIPTIDE_DXIL_TRACE").is_some())
}

pub const FUNCTION_BLOCK: u64 = 12;

const FUNC_DECLAREBLOCKS: u64 = 1;
const FUNC_BINOP: u64 = 2;
const FUNC_CAST: u64 = 3;
const FUNC_SELECT_OLD: u64 = 5;
const FUNC_EXTRACTELT: u64 = 6;
const FUNC_CMP_OLD: u64 = 9;
const FUNC_RET: u64 = 10;
const FUNC_BR: u64 = 11;
const FUNC_SWITCH: u64 = 12;
const FUNC_UNREACHABLE: u64 = 15;
const FUNC_PHI: u64 = 16;
const FUNC_ALLOCA: u64 = 19;
const FUNC_LOAD: u64 = 20;
const FUNC_STORE_OLD: u64 = 24;
const FUNC_EXTRACTVAL: u64 = 26;
const FUNC_INSERTVAL: u64 = 27;
const FUNC_CMP2: u64 = 28;
const FUNC_VSELECT: u64 = 29;
const FUNC_CALL: u64 = 34;
const FUNC_GEP: u64 = 43;
const FUNC_STORE: u64 = 44;
const FUNC_CMPXCHG: u64 = 46;
// New-style cast instructions: the record code is the cast opcode and the
// operands are [value, to_type]. Code 34 collides with the existing FUNC_CALL
// and is intentionally not handled here.
const FUNC_TRUNC: u64 = 30;
const FUNC_ZEXT: u64 = 31;
const FUNC_SEXT: u64 = 32;
const FUNC_FPTRUNC: u64 = 33;
const FUNC_FPTOUI: u64 = 35;
const FUNC_FPTOSI: u64 = 36;
const FUNC_UITOFP: u64 = 37;
const FUNC_SITOFP: u64 = 38;

/// One operand: an absolute value ID plus the type the record declared for it
/// when it was a forward reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValueRef {
    pub id: u32,
    pub declared: Option<TyId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Term {
    Ret(Option<ValueRef>),
    Br(u32),
    CondBr {
        cond: ValueRef,
        then_block: u32,
        else_block: u32,
    },
    Switch {
        cond: ValueRef,
        default: u32,
        cases: Vec<(u32, u32)>,
    },
    Unreachable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Bin {
        op: u8,
        lhs: ValueRef,
        rhs: ValueRef,
    },
    Cast {
        op: u8,
        value: ValueRef,
        to: TyId,
    },
    Cmp {
        pred: u8,
        lhs: ValueRef,
        rhs: ValueRef,
    },
    Select {
        cond: ValueRef,
        then_value: ValueRef,
        else_value: ValueRef,
    },
    ExtractElement {
        vector: ValueRef,
        index: ValueRef,
    },
    Call {
        fnty: TyId,
        callee: ValueRef,
        args: Vec<ValueRef>,
    },
    Phi(Vec<(ValueRef, u32)>),
    Gep {
        inbounds: bool,
        source: TyId,
        base: ValueRef,
        indices: Vec<ValueRef>,
    },
    Load {
        ptr: ValueRef,
        ty: TyId,
        align_log2: u32,
        volatile: bool,
    },
    Store {
        ptr: ValueRef,
        value: ValueRef,
        align_log2: u32,
        volatile: bool,
    },
    Alloca {
        ty: TyId,
        size: ValueRef,
        align_log2: u32,
    },
    Extract {
        aggregate: ValueRef,
        indices: Vec<u32>,
    },
    InsertValue {
        aggregate: ValueRef,
        value: ValueRef,
        indices: Vec<u32>,
    },
    /// `atomicrmw`: the old value at `ptr` is the instruction's result.
    AtomicRmw {
        op: u8,
        ptr: ValueRef,
        value: ValueRef,
    },
    /// `cmpxchg`: the result is `{ old value, success }`.
    CmpXchg {
        ptr: ValueRef,
        expected: ValueRef,
        new: ValueRef,
    },
    /// The record was a terminator; see the block's `Term`.
    Terminator,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inst {
    /// The instruction's value ID, or `None` when its type is void.
    pub value: Option<u32>,
    /// The instruction's result type, or `None` when void.
    pub ty: Option<TyId>,
    pub op: Op,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BasicBlock {
    pub phis: Vec<u32>,
    pub body: Vec<u32>,
    pub term: Option<Term>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FunctionBody {
    /// The function's local constants, at value IDs `value_base - defs.len()..`.
    pub constants: ConstantTable,
    /// The first instruction's value ID.
    pub value_base: u32,
    pub block_count: u32,
    pub blocks: Vec<BasicBlock>,
    pub insts: Vec<Inst>,
}

impl FunctionBody {
    /// Decodes one `FUNCTION_BLOCK`. `module_values` are the types of the
    /// module-level values by ID; `value_base` is the ID after them, which is
    /// also where this function's local constants begin.
    pub fn parse(
        block: &Block,
        module_values: &[TyId],
        value_base: u32,
        types: &mut TypeTable,
    ) -> Result<Self, Error> {
        if block.id != FUNCTION_BLOCK {
            return Err(Error::BadRecord);
        }
        let constants = match block
            .children
            .iter()
            .find(|child| child.id == CONSTANTS_BLOCK)
        {
            Some(child) => ConstantTable::parse(child)?,
            None => ConstantTable::default(),
        };
        let module_count = module_values.len() as u32;
        let base = value_base + constants.defs.len() as u32;
        if trace_enabled() {
            eprintln!(
                "body module_values={module_count} value_base={value_base} local_constants={} base={base}",
                constants.defs.len()
            );
        }
        let mut body = Self {
            value_base: base,
            constants,
            ..Self::default()
        };
        let mut cursor = Cursor {
            values: Vec::new(),
            pos: 0,
            inst_id: base,
        };
        let mut block_index = 0usize;
        let mut inst_types: Vec<TyId> = Vec::new();

        for record in &block.records {
            cursor.values = record_values(record);
            cursor.pos = 0;
            cursor.inst_id = body.value_base + inst_types.len() as u32;
            let code = record.code;
            if trace_enabled() {
                eprintln!(
                    "inst {} code={code} id={} block={} operands={:?}",
                    body.insts.len(),
                    cursor.inst_id,
                    block_index,
                    cursor.values
                );
            }
            if code == FUNC_DECLAREBLOCKS {
                let requested = cursor.next()?;
                let count =
                    usize::try_from(requested).map_err(|_| Error::CountTooLarge(requested))?;
                if count > block.records.len() {
                    return Err(Error::CountTooLarge(requested));
                }
                let count = u32::try_from(count).map_err(|_| Error::CountTooLarge(requested))?;
                body.block_count = count;
                body.blocks = vec![BasicBlock::default(); count as usize];
                continue;
            }

            let (op, term, result) = decode(
                &mut cursor,
                code,
                &body,
                module_values,
                &inst_types,
                module_count,
                types,
            )?;

            let index = body.insts.len() as u32;
            body.insts.push(Inst {
                value: None,
                ty: result,
                op,
            });

            if let Some(term) = term {
                let slot = body.blocks.get_mut(block_index).ok_or(Error::BadRecord)?;
                slot.term = Some(term);
                block_index += 1;
            } else if code == FUNC_PHI {
                body.blocks
                    .get_mut(block_index)
                    .ok_or(Error::BadRecord)?
                    .phis
                    .push(index);
            } else {
                body.blocks
                    .get_mut(block_index)
                    .ok_or(Error::BadRecord)?
                    .body
                    .push(index);
            }

            if let Some(ty) = result {
                let value = cursor.inst_id;
                body.insts[index as usize].value = Some(value);
                // Value IDs are contiguous over non-void instructions only, so
                // the type vector is indexed by ID and void instructions add
                // nothing.
                inst_types.push(ty);
                debug_assert_eq!(value, body.value_base + inst_types.len() as u32 - 1);
            }
        }

        if block_index != body.block_count as usize {
            return Err(Error::BadRecord);
        }
        Ok(body)
    }
}

fn block_target(body: &FunctionBody, block: u32) -> Result<u32, Error> {
    (block < body.block_count)
        .then_some(block)
        .ok_or(Error::BadRecord)
}

#[allow(clippy::too_many_arguments)]
fn decode(
    cursor: &mut Cursor,
    code: u64,
    body: &FunctionBody,
    module_values: &[TyId],
    inst_types: &[TyId],
    module_count: u32,
    types: &mut TypeTable,
) -> Result<(Op, Option<Term>, Option<TyId>), Error> {
    let op = match code {
        FUNC_RET => {
            let value = if cursor.remaining() == 0 {
                None
            } else {
                Some(cursor.value()?)
            };
            return Ok((Op::Terminator, Some(Term::Ret(value)), None));
        }
        FUNC_BR => {
            let then_block = block_target(body, cursor.next()? as u32)?;
            let term = if cursor.remaining() > 0 {
                let else_block = block_target(body, cursor.next()? as u32)?;
                let cond = cursor.plain()?;
                Term::CondBr {
                    cond,
                    then_block,
                    else_block,
                }
            } else {
                Term::Br(then_block)
            };
            return Ok((Op::Terminator, Some(term), None));
        }
        FUNC_UNREACHABLE => {
            return Ok((Op::Terminator, Some(Term::Unreachable), None));
        }
        FUNC_SWITCH => {
            let _cond_ty = cursor.next()? as u32;
            let cond = cursor.plain()?;
            let default = block_target(body, cursor.next()? as u32)?;
            let mut cases = Vec::new();
            while cursor.remaining() > 0 {
                let value = cursor.next()? as u32;
                let block = block_target(body, cursor.next()? as u32)?;
                cases.push((value, block));
            }
            return Ok((
                Op::Terminator,
                Some(Term::Switch {
                    cond,
                    default,
                    cases,
                }),
                None,
            ));
        }
        FUNC_BINOP => {
            let lhs = cursor.value()?;
            let rhs = cursor.plain()?;
            let op = cursor.next()? as u8;
            Op::Bin { op, lhs, rhs }
        }
        FUNC_CAST => {
            let value = cursor.value()?;
            let to = TyId(cursor.next()? as u32);
            let op = cursor.next()? as u8;
            Op::Cast { op, value, to }
        }
        // LLVM 3.7 uses code 38 for `atomicrmw`; the console's new-style cast
        // encoding reuses 38 for `SIToFP`. The operand count tells them apart:
        // a cast carries [value, to_type], an atomicrmw carries
        // [ptr, value, op, volatile, ordering, singlethread].
        FUNC_SITOFP if cursor.remaining() >= 6 => {
            let ptr = cursor.value()?;
            let value = cursor.value()?;
            let op = cursor.next()? as u8;
            let _volatile = cursor.next()?;
            let _ordering = cursor.next()?;
            let _singlethread = cursor.next()?;
            Op::AtomicRmw { op, ptr, value }
        }
        FUNC_CMPXCHG => {
            let ptr = cursor.value()?;
            let expected = cursor.value()?;
            let new = cursor.value()?;
            while cursor.remaining() > 0 {
                let _ = cursor.next()?;
            }
            Op::CmpXchg { ptr, expected, new }
        }
        FUNC_TRUNC | FUNC_ZEXT | FUNC_SEXT | FUNC_FPTRUNC | FUNC_FPTOUI | FUNC_FPTOSI
        | FUNC_UITOFP | FUNC_SITOFP => {
            let value = cursor.value()?;
            let to = TyId(cursor.next()? as u32);
            let op = match code {
                FUNC_TRUNC => 0,
                FUNC_ZEXT => 1,
                FUNC_SEXT => 2,
                FUNC_FPTOUI => 3,
                FUNC_FPTOSI => 4,
                FUNC_UITOFP => 5,
                FUNC_SITOFP => 6,
                FUNC_FPTRUNC => 7,
                _ => unreachable!("cast code checked above"),
            };
            Op::Cast { op, value, to }
        }
        FUNC_CMP2 | FUNC_CMP_OLD => {
            let lhs = cursor.value()?;
            let rhs = cursor.plain()?;
            let pred = cursor.next()? as u8;
            Op::Cmp { pred, lhs, rhs }
        }
        FUNC_VSELECT => {
            let then_value = cursor.value()?;
            let else_value = cursor.plain()?;
            let cond = cursor.value()?;
            Op::Select {
                cond,
                then_value,
                else_value,
            }
        }
        FUNC_SELECT_OLD => {
            let _ty = cursor.next()? as u32;
            let then_value = cursor.plain()?;
            let else_value = cursor.plain()?;
            let cond = cursor.plain()?;
            Op::Select {
                cond,
                then_value,
                else_value,
            }
        }
        FUNC_PHI => {
            let ty = TyId(cursor.next()? as u32);
            let mut incoming = Vec::new();
            while cursor.remaining() > 0 {
                let value = cursor.signed_value()?;
                let block = block_target(body, cursor.next()? as u32)?;
                incoming.push((value, block));
            }
            return Ok((Op::Phi(incoming), None, Some(ty)));
        }
        FUNC_ALLOCA => {
            let ty = TyId(cursor.next()? as u32);
            let _size_ty = cursor.next()? as u32;
            let size = ValueRef {
                id: cursor.next()? as u32,
                declared: None,
            };
            let align = cursor.next()? as u32;
            Op::Alloca {
                ty,
                size,
                align_log2: (align & 0x1f).saturating_sub(1),
            }
        }
        FUNC_LOAD => {
            let ptr = cursor.value()?;
            let remaining = cursor.remaining();
            let explicit = if remaining == 3 {
                Some(TyId(cursor.next()? as u32))
            } else {
                None
            };
            let align = cursor.next()? as u32;
            let volatile = cursor.next()? != 0;
            let ty = match explicit {
                Some(ty) => ty,
                None => {
                    let ptr_ty = value_type(&ptr, body, module_values, inst_types, module_count)?;
                    pointee(types, ptr_ty).ok_or(Error::BadRecord)?
                }
            };
            Op::Load {
                ptr,
                ty,
                align_log2: align.saturating_sub(1),
                volatile,
            }
        }
        FUNC_STORE => {
            let ptr = cursor.value()?;
            let value = cursor.value()?;
            let align = cursor.next()? as u32;
            let volatile = cursor.next()? != 0;
            Op::Store {
                ptr,
                value,
                align_log2: align.saturating_sub(1),
                volatile,
            }
        }
        FUNC_STORE_OLD => {
            let _ptr_ty = cursor.next()? as u32;
            let ptr = ValueRef {
                id: cursor.next()? as u32,
                declared: None,
            };
            let value = ValueRef {
                id: cursor.next()? as u32,
                declared: None,
            };
            let align = cursor.next()? as u32;
            let volatile = cursor.next()? != 0;
            Op::Store {
                ptr,
                value,
                align_log2: align.saturating_sub(1),
                volatile,
            }
        }
        FUNC_EXTRACTVAL => {
            let aggregate = cursor.value()?;
            let mut indices = Vec::new();
            while cursor.remaining() > 0 {
                indices.push(cursor.next()? as u32);
            }
            Op::Extract { aggregate, indices }
        }
        FUNC_INSERTVAL => {
            let aggregate = cursor.value()?;
            let value = cursor.value()?;
            let mut indices = Vec::new();
            while cursor.remaining() > 0 {
                indices.push(cursor.next()? as u32);
            }
            Op::InsertValue {
                aggregate,
                value,
                indices,
            }
        }
        FUNC_EXTRACTELT => {
            let _vector_ty = cursor.next()? as u32;
            let vector = cursor.value()?;
            let index = cursor.plain()?;
            Op::ExtractElement { vector, index }
        }
        FUNC_GEP => {
            let inbounds = cursor.next()? != 0;
            let source = TyId(cursor.next()? as u32);
            let base = cursor.value()?;
            let mut indices = Vec::new();
            while cursor.remaining() > 0 {
                indices.push(cursor.plain()?);
            }
            Op::Gep {
                inbounds,
                source,
                base,
                indices,
            }
        }
        FUNC_CALL => {
            let _attrs = cursor.next()? as u32;
            let cc = cursor.next()? as u32;
            let explicit = if cc >> 15 & 1 != 0 {
                Some(TyId(cursor.next()? as u32))
            } else {
                None
            };
            let callee = cursor.value()?;
            let fnty = match explicit {
                Some(ty) => ty,
                None => {
                    let ptr_ty =
                        value_type(&callee, body, module_values, inst_types, module_count)?;
                    pointee(types, ptr_ty).ok_or(Error::BadRecord)?
                }
            };
            let params = match types.get(fnty) {
                Some(TypeDef::Function { params, .. }) => params.len(),
                _ => return Err(Error::BadRecord),
            };
            let mut args = Vec::with_capacity(params);
            for _ in 0..params {
                args.push(cursor.plain()?);
            }
            while cursor.remaining() > 0 {
                args.push(cursor.value()?);
            }
            let ret = match types.get(fnty) {
                Some(TypeDef::Function { ret, .. }) => *ret,
                _ => return Err(Error::BadRecord),
            };
            if matches!(types.get(ret), Some(TypeDef::Void)) {
                return Ok((Op::Call { fnty, callee, args }, None, None));
            }
            Op::Call { fnty, callee, args }
        }
        other => return Err(Error::UnknownInstruction(other)),
    };

    let result = result_type(&op, body, module_values, inst_types, module_count, types)?;
    Ok((op, None, result))
}

fn result_type(
    op: &Op,
    body: &FunctionBody,
    module_values: &[TyId],
    inst_types: &[TyId],
    module_count: u32,
    types: &mut TypeTable,
) -> Result<Option<TyId>, Error> {
    let ty = match op {
        Op::Bin { lhs, .. } => value_type(lhs, body, module_values, inst_types, module_count)?,
        Op::Cast { to, .. } => *to,
        Op::Cmp { .. } => types.integer(1).ok_or(Error::BadRecord)?,
        Op::Select { then_value, .. } => {
            value_type(then_value, body, module_values, inst_types, module_count)?
        }
        Op::ExtractElement { vector, .. } => {
            let vector_ty = value_type(vector, body, module_values, inst_types, module_count)?;
            match types.get(vector_ty) {
                Some(TypeDef::Vector(_, element)) => *element,
                _ => return Err(Error::BadRecord),
            }
        }
        Op::Call { fnty, .. } => match types.get(*fnty) {
            Some(TypeDef::Function { ret, .. }) => *ret,
            _ => return Err(Error::BadRecord),
        },
        Op::Phi(_) => return Err(Error::BadRecord),
        Op::Gep {
            source, indices, ..
        } => {
            let mut current = *source;
            for (position, index) in indices.iter().enumerate() {
                if position == 0 {
                    // The first index walks the pointer itself.
                    continue;
                }
                current = match types.get(current) {
                    Some(TypeDef::Array(_, element)) | Some(TypeDef::Vector(_, element)) => {
                        *element
                    }
                    Some(TypeDef::Pointer(element, _)) => *element,
                    // A struct's field index is a constant this reader does not
                    // resolve here; the type table stays on the aggregate.
                    _ => current,
                };
                let _ = index;
            }
            types.intern(TypeDef::Pointer(current, 0))
        }
        Op::AtomicRmw { ptr, .. } => {
            let ptr_ty = value_type(ptr, body, module_values, inst_types, module_count)?;
            pointee(types, ptr_ty).ok_or(Error::BadRecord)?
        }
        Op::CmpXchg { ptr, .. } => {
            let ptr_ty = value_type(ptr, body, module_values, inst_types, module_count)?;
            let value_ty = pointee(types, ptr_ty).ok_or(Error::BadRecord)?;
            let i1 = types.integer(1).ok_or(Error::BadRecord)?;
            types.intern(TypeDef::Struct {
                name: None,
                fields: vec![value_ty, i1],
            })
        }
        Op::Load { ty, .. } => *ty,
        Op::Store { .. } | Op::Terminator => return Ok(None),
        Op::Alloca { ty, .. } => types.intern(TypeDef::Pointer(*ty, 0)),
        Op::InsertValue { aggregate, .. } => {
            value_type(aggregate, body, module_values, inst_types, module_count)?
        }
        Op::Extract { aggregate, indices } => {
            let mut current = value_type(aggregate, body, module_values, inst_types, module_count)?;
            for &index in indices {
                current = match types.get(current) {
                    Some(TypeDef::Struct { fields, .. }) => {
                        *fields.get(index as usize).ok_or(Error::BadRecord)?
                    }
                    Some(TypeDef::Array(_, element)) | Some(TypeDef::Vector(_, element)) => {
                        *element
                    }
                    _ => return Err(Error::BadRecord),
                };
            }
            current
        }
    };
    Ok(Some(ty))
}

fn value_type(
    value: &ValueRef,
    body: &FunctionBody,
    module_values: &[TyId],
    inst_types: &[TyId],
    module_count: u32,
) -> Result<TyId, Error> {
    if let Some(declared) = value.declared {
        return Ok(declared);
    }
    if value.id < module_count {
        return module_values
            .get(value.id as usize)
            .copied()
            .ok_or(Error::BadRecord);
    }
    if value.id < body.value_base {
        return body
            .constants
            .defs
            .get((value.id - module_count) as usize)
            .map(|constant| TyId(constant.ty))
            .ok_or(Error::BadRecord);
    }
    inst_types
        .get((value.id - body.value_base) as usize)
        .copied()
        .ok_or(Error::BadRecord)
}

fn pointee(types: &TypeTable, ty: TyId) -> Option<TyId> {
    match types.get(ty) {
        Some(TypeDef::Pointer(pointee, _)) => Some(*pointee),
        _ => None,
    }
}

struct Cursor {
    values: Vec<u64>,
    pos: usize,
    inst_id: u32,
}

impl Cursor {
    fn remaining(&self) -> usize {
        self.values.len().saturating_sub(self.pos)
    }

    fn next(&mut self) -> Result<u64, Error> {
        let value = *self.values.get(self.pos).ok_or(Error::BadRecord)?;
        self.pos += 1;
        Ok(value)
    }

    /// A value operand: relative, with a declared type when it is a forward
    /// reference.
    fn value(&mut self) -> Result<ValueRef, Error> {
        let delta = self.next()? as u32;
        let id = self.inst_id.wrapping_sub(delta);
        if id >= self.inst_id {
            let declared = TyId(self.next()? as u32);
            Ok(ValueRef {
                id,
                declared: Some(declared),
            })
        } else {
            Ok(ValueRef { id, declared: None })
        }
    }

    /// A value operand whose type is implicit (`pushValue`).
    fn plain(&mut self) -> Result<ValueRef, Error> {
        let delta = self.next()? as u32;
        Ok(ValueRef {
            id: self.inst_id.wrapping_sub(delta),
            declared: None,
        })
    }

    /// A phi incoming value: signed VBR, so a forward reference is negative.
    fn signed_value(&mut self) -> Result<ValueRef, Error> {
        let delta = crate::constants::decode_sign_rotated(self.next()?);
        let id = i64::from(self.inst_id) - delta;
        Ok(ValueRef {
            id: id as u32,
            declared: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bitcode::{Operand, Record};

    fn record(code: u64, operands: Vec<Operand>) -> Record {
        Record { code, operands }
    }

    fn value(value: u64) -> Operand {
        Operand::Value(value)
    }

    /// 0 void, 1 void(), 2 i32, 3 i1, 4 i32*, 5 i1*
    fn types() -> TypeTable {
        let block = Block {
            id: 17,
            records: vec![
                record(1, vec![value(6)]),
                record(2, vec![]),
                record(21, vec![value(0), value(0)]),
                record(7, vec![value(32)]),
                record(7, vec![value(1)]),
                record(8, vec![value(2)]),
                record(8, vec![value(3)]),
            ],
            children: Vec::new(),
        };
        TypeTable::parse(&block).expect("types")
    }

    #[test]
    fn decodes_a_void_call_with_an_explicit_function_type() {
        // Module value 0 is the function; its body starts at ID 1.
        let module_values = vec![TyId(1)];
        let block = Block {
            id: FUNCTION_BLOCK,
            records: vec![
                record(FUNC_DECLAREBLOCKS, vec![value(1)]),
                // attrs 0, cc with explicit function type, fnty 1, callee
                // delta 1 (back to value 0).
                record(
                    FUNC_CALL,
                    vec![value(0), value(1 << 15), value(1), value(1)],
                ),
                record(FUNC_RET, vec![]),
            ],
            children: Vec::new(),
        };
        let mut table = types();
        let body = FunctionBody::parse(&block, &module_values, 1, &mut table).expect("body");
        assert_eq!(body.value_base, 1);
        assert_eq!(body.block_count, 1);
        assert_eq!(body.insts.len(), 2);
        assert_eq!(body.insts[0].value, None, "a void call takes no value ID");
        match &body.insts[0].op {
            Op::Call {
                fnty, callee, args, ..
            } => {
                assert_eq!(*fnty, TyId(1));
                assert_eq!(callee.id, 0);
                assert!(args.is_empty());
            }
            other => panic!("expected call, got {other:?}"),
        }
        assert_eq!(body.blocks[0].body, vec![0]);
        assert_eq!(body.blocks[0].term, Some(Term::Ret(None)));
    }

    #[test]
    fn decodes_a_new_style_sitofp_cast() {
        // Code 38 (SIToFP) carries [value, to_type]; the cast opcode is the
        // record code, not a trailing operand. The instruction is at value ID
        // 1 so the operand is a backward reference (no declared type).
        let module_values = vec![TyId(1)];
        let block = Block {
            id: FUNCTION_BLOCK,
            records: vec![
                record(FUNC_DECLAREBLOCKS, vec![value(1)]),
                record(FUNC_SITOFP, vec![value(1), value(2)]),
                record(FUNC_RET, vec![]),
            ],
            children: Vec::new(),
        };
        let mut table = types();
        let body = FunctionBody::parse(&block, &module_values, 1, &mut table).expect("body");
        match &body.insts[0].op {
            Op::Cast { op, value, to } => {
                assert_eq!(*op, 6, "SIToFP maps to cast opcode 6");
                assert_eq!(value.id, 0);
                assert_eq!(*to, TyId(2));
            }
            other => panic!("expected sitofp, got {other:?}"),
        }
        assert_eq!(body.insts[0].value, Some(1));
    }

    #[test]
    fn decodes_a_forward_reference_with_its_type() {
        // The first BINOP's lhs is a forward reference (delta 0): the next
        // operand is its type.
        let module_values = Vec::new();
        let block = Block {
            id: FUNCTION_BLOCK,
            records: vec![
                record(FUNC_DECLAREBLOCKS, vec![value(1)]),
                record(FUNC_BINOP, vec![value(0), value(2), value(0), value(0)]),
                record(FUNC_BINOP, vec![value(1), value(1), value(0)]),
                record(FUNC_RET, vec![]),
            ],
            children: Vec::new(),
        };
        let mut table = types();
        let body = FunctionBody::parse(&block, &module_values, 0, &mut table).expect("body");
        let Op::Bin { lhs, op, .. } = &body.insts[0].op else {
            panic!("expected binop");
        };
        assert_eq!(*op, 0);
        assert_eq!(lhs.id, 0);
        assert_eq!(lhs.declared, Some(TyId(2)));
        assert_eq!(body.insts[0].value, Some(0));
        assert_eq!(body.insts[1].value, Some(1));
    }

    #[test]
    fn decodes_phi_with_a_negative_signed_value() {
        // Phi at ID 0; -1 encodes as 3 and names the forward value ID 1.
        let module_values = Vec::new();
        let block = Block {
            id: FUNCTION_BLOCK,
            records: vec![
                record(FUNC_DECLAREBLOCKS, vec![value(1)]),
                record(FUNC_PHI, vec![value(2), value(3), value(0)]),
                record(FUNC_RET, vec![]),
            ],
            children: Vec::new(),
        };
        let mut table = types();
        let body = FunctionBody::parse(&block, &module_values, 0, &mut table).expect("body");
        let Op::Phi(incoming) = &body.insts[0].op else {
            panic!("expected phi");
        };
        assert_eq!(body.insts[0].ty, Some(TyId(2)));
        assert_eq!(incoming.len(), 1);
        assert_eq!(incoming[0].0.id, 1);
        assert_eq!(incoming[0].1, 0);
        assert_eq!(body.blocks[0].phis, vec![0]);
    }

    #[test]
    fn decodes_insert_value_with_literal_indices() {
        // Values 3 and 4 are the module's aggregate and element; the body
        // starts at ID 5.
        let module_values = [TyId(2), TyId(2), TyId(2), TyId(6), TyId(6)];
        let block = Block {
            id: FUNCTION_BLOCK,
            records: vec![
                record(FUNC_DECLAREBLOCKS, vec![value(1)]),
                // aggregate delta 1 (value 4), value delta 2 (value 3), index 0
                record(FUNC_INSERTVAL, vec![value(1), value(2), value(0)]),
                record(FUNC_RET, vec![]),
            ],
            children: Vec::new(),
        };
        let mut table = types();
        let body = FunctionBody::parse(&block, &module_values, 5, &mut table).expect("body");
        let Op::InsertValue {
            aggregate,
            value,
            indices,
        } = &body.insts[0].op
        else {
            panic!("expected insertvalue");
        };
        assert_eq!(aggregate.id, 4);
        assert_eq!(value.id, 3);
        assert_eq!(indices, &[0]);
        assert_eq!(body.insts[0].value, Some(5));
        assert_eq!(body.insts[0].ty, Some(TyId(6)));
    }

    #[test]
    fn rejects_out_of_range_branch_and_phi_targets() {
        for (code, operands) in [
            (FUNC_BR, vec![value(1)]),
            (FUNC_PHI, vec![value(2), value(0), value(1)]),
        ] {
            let block = Block {
                id: FUNCTION_BLOCK,
                records: vec![
                    record(FUNC_DECLAREBLOCKS, vec![value(1)]),
                    record(code, operands),
                ],
                children: Vec::new(),
            };
            let mut table = types();
            assert_eq!(
                FunctionBody::parse(&block, &[], 0, &mut table),
                Err(Error::BadRecord)
            );
        }
    }

    #[test]
    fn rejects_an_oversized_block_count_without_allocating() {
        let block = Block {
            id: FUNCTION_BLOCK,
            records: vec![record(FUNC_DECLAREBLOCKS, vec![value(u32::MAX as u64)])],
            children: Vec::new(),
        };
        let mut table = types();
        assert_eq!(
            FunctionBody::parse(&block, &[], 0, &mut table),
            Err(Error::CountTooLarge(u32::MAX as u64))
        );
    }

    #[test]
    fn rejects_an_unknown_instruction() {
        let block = Block {
            id: FUNCTION_BLOCK,
            records: vec![record(99, vec![])],
            children: Vec::new(),
        };
        let mut table = types();
        assert_eq!(
            FunctionBody::parse(&block, &[], 0, &mut table),
            Err(Error::UnknownInstruction(99))
        );
    }
}
