use std::{cell::OnceCell, cmp::Reverse, collections::BTreeMap};

use riptide_dxil::{FunctionBody, Module, Op, TyId, TypeDef, ValueRef, module::ValueKind};

use crate::{Diagnostic, Report, verify_module};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallClass {
    DxOp,
    Xbox,
    Other,
}

#[derive(Debug, PartialEq, Eq)]
pub struct CallSite {
    pub symbol: String,
    pub class: CallClass,
    pub count: usize,
    pub arguments: Vec<ArgumentShape>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ArgumentShape {
    /// Type names in operand order. `type#<id>` refers to a module type-table
    /// entry. `?` marks an operand whose type cannot be resolved.
    pub types: Vec<String>,
    pub count: usize,
}

/// Check a complete DXBC container and report direct calls to its function
/// declarations, including unused declarations. Order by descending count,
/// then by symbol. Argument shapes are ordered lexicographically.
/// Invalid containers return the same diagnostics as [`crate::verify`].
pub fn calls(bytes: &[u8]) -> Result<Vec<CallSite>, Vec<Diagnostic>> {
    verify_with_calls(bytes).map(|(_, sites)| sites)
}

/// Return the verification report and call sites from the same module parse.
pub fn verify_with_calls(bytes: &[u8]) -> Result<(Report, Vec<CallSite>), Vec<Diagnostic>> {
    let (report, module) = verify_module(bytes)?;
    Ok((report, collect(&module)))
}

fn collect(module: &Module) -> Vec<CallSite> {
    let mut counts: Vec<BTreeMap<Vec<String>, usize>> =
        vec![BTreeMap::new(); module.functions.len()];
    for body in module.functions.iter().filter_map(|f| f.body.as_ref()) {
        let inst_types = OnceCell::new();
        for inst in &body.insts {
            let Op::Call { fnty, callee, args } = &inst.op else {
                continue;
            };
            let Some(value) = module.values.get(callee.id as usize) else {
                continue;
            };
            let ValueKind::Function(index) = value.kind else {
                continue;
            };
            let index = index as usize;
            if !module.functions[index].declaration {
                continue;
            }
            // The call type provides the fixed types. Only the trailing
            // operands of a variadic call need value-type lookup.
            let Some(TypeDef::Function { params, .. }) = module.types.get(*fnty) else {
                continue;
            };
            let types = args
                .iter()
                .enumerate()
                .map(|(i, arg)| {
                    params
                        .get(i)
                        .copied()
                        .or_else(|| operand_type(module, body, &inst_types, *arg))
                        .map_or_else(|| "?".into(), |ty| type_name(module, ty, 0))
                })
                .collect();
            *counts[index].entry(types).or_default() += 1;
        }
    }

    let mut sites: Vec<_> = module
        .functions
        .iter()
        .zip(counts)
        .filter(|(f, _)| f.declaration)
        .map(|(f, shapes)| CallSite {
            symbol: f.name.clone(),
            class: if f.name.starts_with("dx.op.") {
                CallClass::DxOp
            } else if f.name.starts_with("xbox.") {
                CallClass::Xbox
            } else {
                CallClass::Other
            },
            count: shapes.values().sum(),
            arguments: shapes
                .into_iter()
                .map(|(types, count)| ArgumentShape { types, count })
                .collect(),
        })
        .collect();
    sites.sort_by(|a, b| (Reverse(a.count), &a.symbol).cmp(&(Reverse(b.count), &b.symbol)));
    sites
}

fn operand_type(
    module: &Module,
    body: &FunctionBody,
    inst_types: &OnceCell<Vec<TyId>>,
    value: ValueRef,
) -> Option<TyId> {
    value.declared.or_else(|| {
        if value.id >= body.value_base {
            inst_types
                .get_or_init(|| body.insts.iter().filter_map(|inst| inst.ty).collect())
                .get((value.id - body.value_base) as usize)
                .copied()
        } else {
            module.value_type(value.id).or_else(|| {
                let base = body.value_base as usize - body.constants.defs.len();
                body.constants
                    .defs
                    .get((value.id as usize).checked_sub(base)?)
                    .map(|constant| TyId(constant.ty))
            })
        }
    })
}

fn type_name(module: &Module, ty: TyId, depth: u8) -> String {
    // A type table can contain cycles, even outside a named structure.
    if depth == 16 {
        return format!("type#{}", ty.0);
    }
    let nested = |ty| type_name(module, ty, depth + 1);
    match module.types.get(ty) {
        Some(TypeDef::Void) => "void".into(),
        Some(TypeDef::Float) => "float".into(),
        Some(TypeDef::Double) => "double".into(),
        Some(TypeDef::Half) => "half".into(),
        Some(TypeDef::Integer(bits)) => format!("i{bits}"),
        Some(TypeDef::Pointer(to, 0)) => format!("{}*", nested(*to)),
        Some(TypeDef::Pointer(to, space)) => format!("{} addrspace({space})*", nested(*to)),
        Some(TypeDef::Array(n, of)) => format!("[{n} x {}]", nested(*of)),
        Some(TypeDef::Vector(n, of)) => format!("<{n} x {}>", nested(*of)),
        Some(
            TypeDef::Struct {
                name: Some(name), ..
            }
            | TypeDef::Opaque(name),
        ) => format!("%{name}"),
        Some(TypeDef::Label) => "label".into(),
        Some(TypeDef::Metadata) => "metadata".into(),
        Some(TypeDef::X86Fp80) => "x86_fp80".into(),
        Some(TypeDef::Fp128) => "fp128".into(),
        Some(TypeDef::PpcFp128) => "ppc_fp128".into(),
        Some(TypeDef::Mmx) => "x86_mmx".into(),
        _ => format!("type#{}", ty.0),
    }
}
