//! Minimal IR value replacement for offline bisects.
//!
//! Drops the calls named in `names` (and the `extractvalue`s of their results)
//! while keeping SSA and types: a dropped result is replaced by an existing
//! constant of the same type, so no value IDs are renumbered. A dropped result
//! that escapes to a surviving instruction is an error, not a silent change.

use std::collections::{HashMap, HashSet};

use crate::Error;
use crate::constants::ConstKind;
use crate::function::{FunctionBody, Op, Term, ValueRef};
use crate::module::{Module, ValueKind};
use crate::types::TypeDef;

/// Drop the calls to `names` and the extracts of their results.
pub fn drop_calls(module: &mut Module, names: &[&str]) -> Result<usize, Error> {
    drop_calls_window(module, names, 0, None)
}

/// Drop only the `limit` calls (or all when `None`) after skipping `skip`
/// matching calls, in instruction order. The extracts of a dropped call's
/// result go with it.
pub fn drop_calls_window(
    module: &mut Module,
    names: &[&str],
    skip: usize,
    limit: Option<usize>,
) -> Result<usize, Error> {
    let float_ty = module.types.intern(TypeDef::Float);
    let base = module.constants_base();
    // Any float value of the right type: a constant keeps the value table
    // unrenumbered and the writer maps it to `f32`/`undef`.
    let fallback = module
        .constants
        .defs
        .iter()
        .position(|constant| {
            constant.ty == float_ty.0
                && matches!(
                    constant.kind,
                    ConstKind::Float(_) | ConstKind::Null | ConstKind::Undef
                )
        })
        .map(|index| base + index as u32);

    let bodies: Vec<usize> = module
        .functions
        .iter()
        .enumerate()
        .filter(|(_, function)| function.body.is_some())
        .map(|(index, _)| index)
        .collect();
    if bodies.len() != 1 {
        return Err(Error::Unsupported(
            "the drop pass handles exactly one function body".into(),
        ));
    }
    let body_index = bodies[0];

    let names: HashSet<&str> = names.iter().copied().collect();
    let (selected, call_results, replace) = {
        let body = module.functions[body_index]
            .body
            .as_ref()
            .expect("body checked above");
        let mut selected: HashSet<u32> = HashSet::new();
        let mut call_results: HashMap<u32, u32> = HashMap::new();
        let mut matched = 0usize;
        for (index, inst) in body.insts.iter().enumerate() {
            let Op::Call { callee, .. } = &inst.op else {
                continue;
            };
            let Some(name) = call_name(module, callee.id) else {
                continue;
            };
            if !names.contains(name) {
                continue;
            }
            if matched < skip {
                matched += 1;
                continue;
            }
            if let Some(limit) = limit
                && matched >= skip + limit
            {
                break;
            }
            matched += 1;
            selected.insert(index as u32);
            if let Some(value) = inst.value {
                call_results.insert(value, index as u32);
            }
        }
        for (index, inst) in body.insts.iter().enumerate() {
            if let Op::Extract { aggregate, .. } = &inst.op
                && call_results.contains_key(&aggregate.id)
            {
                selected.insert(index as u32);
            }
        }
        let mut replace: HashMap<u32, u32> = HashMap::new();
        for &index in &selected {
            let inst = &body.insts[index as usize];
            let (Some(value), Some(ty)) = (inst.value, inst.ty) else {
                continue;
            };
            if matches!(module.types.get(ty), Some(TypeDef::Float)) {
                let replacement = fallback.ok_or_else(|| {
                    Error::Unsupported("the drop pass needs a float constant".into())
                })?;
                replace.insert(value, replacement);
            }
        }
        (selected, call_results, replace)
    };
    if selected.is_empty() {
        return Ok(0);
    }

    let body = module.functions[body_index]
        .body
        .as_mut()
        .expect("body checked above");
    for block in &mut body.blocks {
        block.body.retain(|index| !selected.contains(index));
    }
    for inst in &mut body.insts {
        rewrite_op(&mut inst.op, &replace);
    }
    for block in &mut body.blocks {
        if let Some(term) = &mut block.term {
            rewrite_term(term, &replace);
        }
    }

    // A dropped result with no float replacement must be fully consumed by the
    // selected extracts; any surviving use would be a dangling value.
    for &value in call_results.keys() {
        if replace.contains_key(&value) {
            continue;
        }
        if uses(body, value) {
            return Err(Error::Unsupported(format!(
                "the dropped result {value} escapes the selected group"
            )));
        }
    }
    Ok(selected.len())
}

fn call_name(module: &Module, id: u32) -> Option<&str> {
    match module.values.get(id as usize)?.kind {
        ValueKind::Function(index) => Some(&module.functions.get(index as usize)?.name),
        _ => None,
    }
}

fn uses(body: &FunctionBody, value: u32) -> bool {
    fn op_uses(op: &Op, value: u32) -> bool {
        let mut hit = false;
        visit_op(op, &mut |r| hit |= r.id == value);
        hit
    }
    let body_uses = body
        .blocks
        .iter()
        .flat_map(|block| block.body.iter())
        .any(|&index| op_uses(&body.insts[index as usize].op, value));
    body_uses
        || body.blocks.iter().any(|block| {
            let mut hit = false;
            for &phi in &block.phis {
                visit_op(&body.insts[phi as usize].op, &mut |r| hit |= r.id == value);
            }
            if let Some(term) = &block.term {
                let mut term_hit = false;
                visit_term(term, &mut |r| term_hit |= r.id == value);
                hit |= term_hit;
            }
            hit
        })
}

fn visit_op(op: &Op, f: &mut impl FnMut(&ValueRef)) {
    match op {
        Op::Bin { lhs, rhs, .. } => {
            f(lhs);
            f(rhs);
        }
        Op::Cast { value, .. } => f(value),
        Op::Cmp { lhs, rhs, .. } => {
            f(lhs);
            f(rhs);
        }
        Op::Select {
            cond,
            then_value,
            else_value,
        } => {
            f(cond);
            f(then_value);
            f(else_value);
        }
        Op::ExtractElement { vector, index } => {
            f(vector);
            f(index);
        }
        Op::Call { callee, args, .. } => {
            f(callee);
            for arg in args {
                f(arg);
            }
        }
        Op::Phi(incoming) => {
            for (value, _) in incoming {
                f(value);
            }
        }
        Op::Gep { base, indices, .. } => {
            f(base);
            for index in indices {
                f(index);
            }
        }
        Op::Load { ptr, .. } => f(ptr),
        Op::Store { ptr, value, .. } => {
            f(ptr);
            f(value);
        }
        Op::Alloca { size, .. } => f(size),
        Op::Extract { aggregate, .. } => f(aggregate),
        Op::InsertValue {
            aggregate, value, ..
        } => {
            f(aggregate);
            f(value);
        }
        Op::AtomicRmw { ptr, value, .. } => {
            f(ptr);
            f(value);
        }
        Op::CmpXchg { ptr, expected, new } => {
            f(ptr);
            f(expected);
            f(new);
        }
        Op::Terminator => {}
    }
}

fn visit_term(term: &Term, f: &mut impl FnMut(&ValueRef)) {
    match term {
        Term::Ret(Some(value)) => f(value),
        Term::Ret(None) | Term::Br(_) | Term::Unreachable => {}
        Term::CondBr { cond, .. } => f(cond),
        Term::Switch { cond, .. } => f(cond),
    }
}

fn rewrite_op(op: &mut Op, replace: &HashMap<u32, u32>) {
    visit_op_mut(op, &mut |value| {
        if let Some(&new) = replace.get(&value.id) {
            value.id = new;
            value.declared = None;
        }
    });
}

fn rewrite_term(term: &mut Term, replace: &HashMap<u32, u32>) {
    match term {
        Term::Ret(Some(value)) => rewrite_value(value, replace),
        Term::CondBr { cond, .. } | Term::Switch { cond, .. } => {
            rewrite_value(cond, replace);
        }
        Term::Ret(None) | Term::Br(_) | Term::Unreachable => {}
    }
}

fn rewrite_value(value: &mut ValueRef, replace: &HashMap<u32, u32>) {
    if let Some(&new) = replace.get(&value.id) {
        value.id = new;
        value.declared = None;
    }
}

fn visit_op_mut(op: &mut Op, f: &mut impl FnMut(&mut ValueRef)) {
    match op {
        Op::Bin { lhs, rhs, .. } => {
            f(lhs);
            f(rhs);
        }
        Op::Cast { value, .. } => f(value),
        Op::Cmp { lhs, rhs, .. } => {
            f(lhs);
            f(rhs);
        }
        Op::Select {
            cond,
            then_value,
            else_value,
        } => {
            f(cond);
            f(then_value);
            f(else_value);
        }
        Op::ExtractElement { vector, index } => {
            f(vector);
            f(index);
        }
        Op::Call { callee, args, .. } => {
            f(callee);
            for arg in args {
                f(arg);
            }
        }
        Op::Phi(incoming) => {
            for (value, _) in incoming {
                f(value);
            }
        }
        Op::Gep { base, indices, .. } => {
            f(base);
            for index in indices {
                f(index);
            }
        }
        Op::Load { ptr, .. } => f(ptr),
        Op::Store { ptr, value, .. } => {
            f(ptr);
            f(value);
        }
        Op::Alloca { size, .. } => f(size),
        Op::Extract { aggregate, .. } => f(aggregate),
        Op::InsertValue {
            aggregate, value, ..
        } => {
            f(aggregate);
            f(value);
        }
        Op::AtomicRmw { ptr, value, .. } => {
            f(ptr);
            f(value);
        }
        Op::CmpXchg { ptr, expected, new } => {
            f(ptr);
            f(expected);
            f(new);
        }
        Op::Terminator => {}
    }
}
