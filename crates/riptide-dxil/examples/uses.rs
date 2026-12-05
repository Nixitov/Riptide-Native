//! Prints the uses of the typed-load results, to pin the lowering's shape.
//!
//! ```text
//! cargo run -p riptide-dxil --example uses -- <in.bitcode>
//! ```

use std::{env, process::ExitCode};

use riptide_dxil::{Module, Op, ValueRef};

fn operands(op: &Op) -> Vec<ValueRef> {
    match op {
        Op::Bin { lhs, rhs, .. } => vec![*lhs, *rhs],
        Op::Cast { value, .. } => vec![*value],
        Op::Cmp { lhs, rhs, .. } => vec![*lhs, *rhs],
        Op::Select {
            cond,
            then_value,
            else_value,
        } => vec![*cond, *then_value, *else_value],
        Op::ExtractElement { vector, index } => vec![*vector, *index],
        Op::Call { callee, args, .. } => {
            let mut out = vec![*callee];
            out.extend(args.iter().copied());
            out
        }
        Op::Phi(incoming) => incoming.iter().map(|(value, _)| *value).collect(),
        Op::Gep { base, indices, .. } => {
            let mut out = vec![*base];
            out.extend(indices.iter().copied());
            out
        }
        Op::Load { ptr, .. } => vec![*ptr],
        Op::Store { ptr, value, .. } => vec![*ptr, *value],
        Op::Alloca { size, .. } => vec![*size],
        Op::Extract { aggregate, .. } => vec![*aggregate],
        Op::InsertValue {
            aggregate, value, ..
        } => vec![*aggregate, *value],
        Op::AtomicRmw { ptr, value, .. } => vec![*ptr, *value],
        Op::CmpXchg { ptr, expected, new } => vec![*ptr, *expected, *new],
        Op::Terminator => Vec::new(),
    }
}

fn main() -> ExitCode {
    let Some(path) = env::args().nth(1) else {
        eprintln!("usage: uses <in.bitcode>");
        return ExitCode::FAILURE;
    };
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("read {path}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let module = match Module::parse(&bytes) {
        Ok(module) => module,
        Err(error) => {
            eprintln!("parse {path}: {error}");
            return ExitCode::FAILURE;
        }
    };
    for function in module.functions.iter().filter(|f| f.body.is_some()) {
        let body = function.body.as_ref().unwrap();
        let typed: Vec<u32> = body
            .insts
            .iter()
            .filter(|inst| match &inst.op {
                Op::Call { callee, .. } => matches!(
                    module.values.get(callee.id as usize),
                    Some(riptide_dxil::module::Value {
                        kind: riptide_dxil::module::ValueKind::Function(f),
                        ..
                    }) if module.functions[*f as usize].name.contains("TypedLoad")
                ),
                _ => false,
            })
            .filter_map(|inst| inst.value)
            .collect();
        println!("typed-load results: {typed:?}");
        for index in [
            0usize, 1, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 96, 97, 98, 99, 100,
        ] {
            if let Some(inst) = body.insts.get(index) {
                println!(
                    "  first inst{index} value={:?} ty={:?} op={:?}",
                    inst.value, inst.ty, inst.op
                );
            }
        }
        let mut tracked = typed.clone();
        let mut shown: Vec<usize> = Vec::new();
        loop {
            let mut changed = false;
            for use_index in 0..body.insts.len() {
                let inst = &body.insts[use_index];
                if shown.contains(&use_index) {
                    continue;
                }
                let hits: Vec<u32> = operands(&inst.op)
                    .iter()
                    .map(|operand| operand.id)
                    .filter(|id| tracked.contains(id))
                    .collect();
                if hits.is_empty() {
                    continue;
                }
                println!(
                    "  inst{use_index} value={:?} ty={:?} hits={hits:?} op={:?}",
                    inst.value, inst.ty, inst.op
                );
                shown.push(use_index);
                if let Some(value) = inst.value
                    && !tracked.contains(&value)
                {
                    tracked.push(value);
                }
                changed = true;
            }
            if !changed {
                break;
            }
        }
    }
    ExitCode::SUCCESS
}
