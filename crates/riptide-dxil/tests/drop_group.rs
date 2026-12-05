//! The drop pass must preserve SSA and types, round-trip through the writer,
//! and leave none of the selected calls behind.
//!
//! The fixture is not in the repository. Run with:
//!
//! ```text
//! RIPTIDE_PSO526_DXIL=<container> \
//!   cargo test -p riptide-dxil --test drop_group -- --ignored --nocapture
//! ```

use std::env;

use riptide_dxil::{Module, TypedLoadLowering, drop_calls, drop_calls_window, lower_with};

const GROUP: &[&str] = &[
    "dx.op.rawBufferLoad.f32",
    "dx.op.rawBufferLoad.i32",
    "dx.op.bufferLoad.f32",
    "dx.op.rawBufferStore.i32",
    "dx.op.bufferStore.f32",
    "dx.op.tertiary.f32",
    "dx.op.unary.f32",
    "dx.op.binary.f32",
];

#[test]
#[ignore = "requires RIPTIDE_PSO526_DXIL"]
fn drop_group_roundtrips_and_removes_the_calls() {
    let Ok(path) = env::var("RIPTIDE_PSO526_DXIL") else {
        eprintln!("skip: RIPTIDE_PSO526_DXIL is not set");
        return;
    };
    let bytes = std::fs::read(&path).unwrap();
    let count = u32::from_le_bytes(bytes[28..32].try_into().unwrap()) as usize;
    let offsets: Vec<usize> = (0..count)
        .map(|i| u32::from_le_bytes(bytes[32 + i * 4..36 + i * 4].try_into().unwrap()) as usize)
        .collect();
    let dxil = (0..count)
        .find(|&i| &bytes[offsets[i]..offsets[i] + 4] == b"DXIL")
        .expect("DXIL part");
    let end = offsets.get(dxil + 1).copied().unwrap_or(bytes.len());
    let part = &bytes[offsets[dxil] + 8..end];
    assert_eq!(&part[8..12], b"DXIL");

    let baseline = count_calls(
        &Module::parse(&part[24..]).unwrap(),
        "dx.op.rawBufferLoad.f32",
    );
    let mut module = Module::parse(&part[24..]).unwrap();
    let dropped = drop_calls(&mut module, GROUP).unwrap();
    assert!(dropped > 0, "the group did not match");
    let reemitted = lower_with(&module, TypedLoadLowering::Keep).unwrap();
    let again = Module::parse(&reemitted).unwrap();

    assert_no_group_calls(&again, GROUP);

    // The window drops exactly one raw load and its single extract: the
    // 11th load is the one that flips the NVIDIA OOM.
    let mut windowed = Module::parse(&part[24..]).unwrap();
    let dropped =
        drop_calls_window(&mut windowed, &["dx.op.rawBufferLoad.f32"], 10, Some(1)).unwrap();
    assert_eq!(dropped, 2, "one load and one extract");
    let reemitted = lower_with(&windowed, TypedLoadLowering::Keep).unwrap();
    let again = Module::parse(&reemitted).unwrap();
    eprintln!("baseline rawBufferLoad.f32 = {baseline}");
    assert_eq!(count_calls(&again, "dx.op.rawBufferLoad.f32"), baseline - 1);
}

fn count_calls(module: &Module, wanted: &str) -> usize {
    module
        .functions
        .iter()
        .filter_map(|function| function.body.as_ref())
        .flat_map(|body| body.insts.iter())
        .filter(|inst| {
            let riptide_dxil::Op::Call { callee, .. } = &inst.op else {
                return false;
            };
            matches!(
                module.values.get(callee.id as usize).map(|value| &value.kind),
                Some(riptide_dxil::module::ValueKind::Function(index))
                    if module.functions[*index as usize].name == wanted
            )
        })
        .count()
}

fn assert_no_group_calls(module: &Module, group: &[&str]) {
    for function in &module.functions {
        let Some(body) = &function.body else {
            continue;
        };
        for inst in &body.insts {
            if let riptide_dxil::Op::Call { callee, .. } = &inst.op {
                let name = match module.values.get(callee.id as usize) {
                    Some(value) => match value.kind {
                        riptide_dxil::module::ValueKind::Function(index) => {
                            module.functions[index as usize].name.as_str()
                        }
                        _ => continue,
                    },
                    None => continue,
                };
                assert!(
                    !group.contains(&name),
                    "the dropped call {name} survived the pass"
                );
            }
        }
    }
}
