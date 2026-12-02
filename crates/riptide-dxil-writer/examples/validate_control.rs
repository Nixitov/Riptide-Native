//! Write a synthetic compute module for a local DXIL validator check.

use std::process::ExitCode;

use riptide_dxil_writer::{Md, Module, Target, Term};

fn i32_metadata(module: &mut Module, n: u32) -> Md {
    let constant = module.i32(n);
    module.md_value(constant)
}

fn control_bitcode() -> Vec<u8> {
    let mut module = Module::default();
    let void = module.void();
    let main_ty = module.func_ty(void, vec![]);
    module.ptr(main_ty); // The entry-point metadata references a function pointer.
    let main = module.function("main", main_ty, None, true);
    let block = module.new_block();
    module.terminate(block, Term::Ret);

    let one = Some(i32_metadata(&mut module, 1));
    let zero = Some(i32_metadata(&mut module, 0));
    let version = module.md_node(vec![one, zero]);
    module.named_md("dx.version", vec![version]);
    module.named_md("dx.valver", vec![version]);

    let cs = module.md_str("cs");
    let six = i32_metadata(&mut module, 6);
    let model = module.md_node(vec![Some(cs), Some(six), zero]);
    module.named_md("dx.shaderModel", vec![model]);

    let threads = module.md_node(vec![one, one, one]);
    let num_threads_tag = i32_metadata(&mut module, 4);
    let properties = module.md_node(vec![Some(num_threads_tag), Some(threads)]);
    let function = module.md_value(main);
    let name = module.md_str("main");
    let entry = module.md_node(vec![
        Some(function),
        Some(name),
        None,
        None,
        Some(properties),
    ]);
    module.named_md("dx.entryPoints", vec![entry]);
    module.write(Target::host())
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let Some(path) = args.next().filter(|_| args.next().is_none()) else {
        eprintln!("Usage: validate_control <out>");
        return ExitCode::from(2);
    };
    if let Err(error) = std::fs::write(&path, control_bitcode()) {
        eprintln!("Cannot write {}: {error}", path.to_string_lossy());
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use riptide_dxil::{ConstKind, MdDef, Module, Term, TyId, TypeDef};

    #[test]
    fn control_has_compute_entry_point_metadata() {
        let module = Module::parse(&super::control_bitcode()).expect("valid writer bitcode");
        assert_eq!(module.triple, "dxil-ms-dx");
        assert_eq!(module.functions.len(), 1);
        let main = &module.functions[0];
        assert_eq!(main.name, "main");
        let body = main.body.as_ref().expect("main body");
        assert_eq!(body.blocks.len(), 1);
        assert_eq!(body.blocks[0].term, Some(Term::Ret(None)));

        let named = |name: &str| {
            let (_, ids) = module
                .metadata
                .named
                .iter()
                .find(|(key, _)| key == name)
                .expect("named metadata");
            assert_eq!(ids.len(), 1, "{name}");
            ids[0]
        };
        let md = |id: u32| &module.metadata.defs[id as usize];
        let node = |id: u32| match md(id) {
            MdDef::Node(operands) => operands.as_slice(),
            other => panic!("expected a metadata node, got {other:?}"),
        };
        let integer = |id: Option<u32>| {
            let MdDef::Value { ty, value } = *md(id.expect("integer operand")) else {
                panic!("expected an integer operand");
            };
            assert_eq!(module.types.get(TyId(ty)), Some(&TypeDef::Integer(32)));
            match &module.constants.defs[(value - module.constants_base()) as usize].kind {
                ConstKind::Integer(n) => *n,
                other => panic!("expected an integer constant, got {other:?}"),
            }
        };

        assert_eq!(module.metadata.named.len(), 4);
        for name in ["dx.version", "dx.valver"] {
            assert_eq!(
                node(named(name))
                    .iter()
                    .copied()
                    .map(integer)
                    .collect::<Vec<_>>(),
                [1, 0],
            );
        }
        let &[Some(stage), major, minor] = node(named("dx.shaderModel")) else {
            panic!("expected a shader model");
        };
        assert_eq!(md(stage), &MdDef::String("cs".into()));
        assert_eq!([major, minor].map(integer), [6, 0]);
        let &[Some(function), Some(name), None, None, Some(properties)] =
            node(named("dx.entryPoints"))
        else {
            panic!("expected an entry point without signatures or resources");
        };
        assert!(matches!(md(function), MdDef::Value { value: 0, .. }));
        assert_eq!(md(name), &MdDef::String("main".into()));
        let &[tag, Some(threads)] = node(properties) else {
            panic!("expected one compute property");
        };
        assert_eq!(integer(tag), 4); // NumThreads.
        assert_eq!(
            node(threads)
                .iter()
                .copied()
                .map(integer)
                .collect::<Vec<_>>(),
            [1, 1, 1],
        );
    }
}
