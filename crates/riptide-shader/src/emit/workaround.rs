//! Narrow #526 workaround: materialize a raw-load value through a volatile
//! private slot before the LDS atomic that consumes it.
//!
//! NVIDIA's compiler returns `E_OUTOFMEMORY` for the direct dependency from a
//! `rawBufferLoad` through `sub` into an `atomicrmw` on LDS. A volatile private
//! store/reload breaks the dependency without changing the value. The pass only
//! fires when the atomic's operand traces to a raw load; the load's own form and
//! every other load stay as emitted.

use std::collections::HashMap;

use riptide_dxil::{
    ConstKind, FunctionBody, Inst, Module, Op, Term, TypeDef, TypedLoadLowering, ValueRef,
    lower_with,
};

/// Re-emit `bitcode` with the private volatile hop, or `None` when the pattern
/// is absent (the bitcode is returned unchanged).
pub(crate) fn dependency_hop(bitcode: &[u8]) -> Option<Vec<u8>> {
    let mut module = Module::parse(bitcode).ok()?;
    let body_index = module
        .functions
        .iter()
        .position(|function| function.body.is_some())?;
    let atomic = {
        let body = module.functions[body_index].body.as_ref()?;
        let defs = defs(body);
        let atomic = body
            .insts
            .iter()
            .enumerate()
            .filter(|(_, inst)| matches!(inst.op, Op::AtomicRmw { .. }))
            .map(|(index, _)| index)
            .next_back()?;
        let value = match &body.insts[atomic].op {
            Op::AtomicRmw { value, .. } => *value,
            _ => return None,
        };
        if !from_raw_load(&module, body, &defs, value) {
            return None;
        }
        atomic
    };

    let i32_ty = module.types.intern(TypeDef::Integer(32));
    let base = module.constants_base();
    let one = module
        .constants
        .defs
        .iter()
        .enumerate()
        .find_map(|(offset, c)| {
            (c.ty == i32_ty.0 && matches!(c.kind, ConstKind::Integer(1)))
                .then_some(base + offset as u32)
        })?;
    let (block, position) = {
        let body = module.functions[body_index].body.as_ref()?;
        body.blocks.iter().enumerate().find_map(|(b, block)| {
            block
                .body
                .iter()
                .position(|&index| index as usize == atomic)
                .map(|p| (b, p))
        })?
    };
    let predecessor = {
        let body = module.functions[body_index].body.as_ref()?;
        body.blocks
            .iter()
            .position(|candidate| match &candidate.term {
                Some(Term::Br(target)) => *target as usize == block,
                Some(Term::CondBr {
                    then_block,
                    else_block,
                    ..
                }) => *then_block as usize == block || *else_block as usize == block,
                _ => false,
            })
            .unwrap_or(block)
    };

    let body = module.functions[body_index].body.as_mut()?;
    let value = match &body.insts[atomic].op {
        Op::AtomicRmw { value, .. } => *value,
        _ => return None,
    };
    let next = body
        .insts
        .iter()
        .filter_map(|inst| inst.value)
        .max()
        .unwrap_or(0)
        + 1;
    let alloca_value = next;
    let load_value = next + 1;
    let ptr = ValueRef {
        id: alloca_value,
        declared: None,
    };
    let alloca = body.insts.len() as u32;
    let store = alloca + 1;
    let load = alloca + 2;
    body.insts.push(Inst {
        value: Some(alloca_value),
        ty: None,
        op: Op::Alloca {
            ty: i32_ty,
            size: ValueRef {
                id: one,
                declared: None,
            },
            align_log2: 2,
        },
    });
    body.insts.push(Inst {
        value: None,
        ty: None,
        op: Op::Store {
            ptr,
            value,
            align_log2: 2,
            volatile: true,
        },
    });
    body.insts.push(Inst {
        value: Some(load_value),
        ty: Some(i32_ty),
        op: Op::Load {
            ptr,
            ty: i32_ty,
            align_log2: 2,
            volatile: true,
        },
    });
    body.blocks[0].body.insert(0, alloca);
    body.blocks[predecessor].body.push(store);
    body.blocks[block].body.insert(position, load);
    if let Op::AtomicRmw { value, .. } = &mut body.insts[atomic].op {
        *value = ValueRef {
            id: load_value,
            declared: None,
        };
    }
    lower_with(&module, TypedLoadLowering::Keep).ok()
}

fn defs(body: &FunctionBody) -> HashMap<u32, usize> {
    body.insts
        .iter()
        .enumerate()
        .filter_map(|(index, inst)| inst.value.map(|value| (value, index)))
        .collect()
}

fn from_raw_load(
    module: &Module,
    body: &FunctionBody,
    defs: &HashMap<u32, usize>,
    value: ValueRef,
) -> bool {
    let mut id = value.id;
    for _ in 0..6 {
        let Some(&index) = defs.get(&id) else {
            return false;
        };
        match &body.insts[index].op {
            Op::Cast { value, .. } => id = value.id,
            Op::Bin { rhs, .. } => id = rhs.id,
            Op::Extract { aggregate, .. } => {
                let Some(&load) = defs.get(&aggregate.id) else {
                    return false;
                };
                let Op::Call { callee, .. } = &body.insts[load].op else {
                    return false;
                };
                return matches!(
                    call_name(module, callee.id),
                    Some("dx.op.rawBufferLoad.f32" | "dx.op.rawBufferLoad.i32")
                );
            }
            _ => return false,
        }
    }
    false
}

fn call_name(module: &Module, id: u32) -> Option<&str> {
    match module.values.get(id as usize)?.kind {
        riptide_dxil::module::ValueKind::Function(index) => {
            Some(module.functions.get(index as usize)?.name.as_str())
        }
        _ => None,
    }
}
