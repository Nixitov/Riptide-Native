use riptide_dxil::module::MODULE_BLOCK;
use riptide_dxil::{Module as ReadModule, Operand, Record};
use riptide_dxil_writer::{Module, Target, Term};

const FUNCTION_BLOCK: u64 = 12;

fn new_module() -> Module {
    let mut module = Module::default();
    let void = module.void();
    let main_ty = module.func_ty(void, vec![]);
    module.function("main", main_ty, None, true);
    module
}

#[test]
fn target_strings_round_trip_through_the_reader() {
    let mut module = new_module();
    let entry = module.new_block();
    module.terminate(entry, Term::Ret);

    let cases = [
        (
            Target::host(),
            "dxil-ms-dx",
            "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64",
        ),
        // This pair comes from the reader's synthetic target test.
        (
            Target::new("dxil-ms-xb2", "e-m:e-p:32:32"),
            "dxil-ms-xb2",
            "e-m:e-p:32:32",
        ),
    ];
    for (target, triple, layout) in cases {
        let bytes = module.write(target);
        assert!(
            bytes.starts_with(b"BC\xC0\xDE\x21\x0C"),
            "{triple}: unexpected bitcode prefix"
        );
        let decoded = ReadModule::parse(&bytes).expect("reader parses the full module");
        assert_eq!(decoded.root.id, MODULE_BLOCK);
        assert_eq!(
            decoded.root.records.first(),
            Some(&Record {
                code: 1, // MODULE_CODE_VERSION
                operands: vec![Operand::Value(1)],
            })
        );
        assert_eq!(decoded.triple, triple);
        assert_eq!(decoded.data_layout, layout);
        let child_ids: Vec<_> = decoded.root.children.iter().map(|block| block.id).collect();
        // Attribute groups, attributes, types, constants, metadata, metadata
        // kinds, value symbols, and the function body.
        assert_eq!(child_ids, [10, 9, 17, 11, 15, 15, 14, FUNCTION_BLOCK]);
    }
}

#[test]
fn insertvalue_writes_relative_operands_and_literal_indices() {
    let mut module = new_module();
    let i32_ty = module.int(32);
    let array_ty = module.array(2, i32_ty);
    let aggregate_ty = module.named_struct("synthetic.result", vec![i32_ty, array_ty]);
    let undef = module.undef(aggregate_ty);
    let constant = module.i32(42);
    let (entry, join) = (module.new_block(), module.new_block());
    module.terminate(entry, Term::Br(join));
    let aggregate = module.phi(join, aggregate_ty);
    let value = module.phi(join, i32_ty);
    module.set_phi(aggregate, vec![(undef, entry)]);
    module.set_phi(value, vec![(constant, entry)]);

    let inserted = module.insert_value(join, aggregate, value, vec![1, 0]);
    assert_eq!(module.type_of(inserted), aggregate_ty);
    let inserted = module.insert_value(join, inserted, constant, vec![0]);
    module.extract(join, inserted, 0);
    module.terminate(join, Term::Ret);

    let bytes = module.write(Target::host());
    let decoded = ReadModule::parse(&bytes).expect("reader parses the full module");
    let function = decoded
        .root
        .children
        .iter()
        .find(|block| block.id == FUNCTION_BLOCK)
        .expect("function block in writer output");
    let codes: Vec<_> = function.records.iter().map(|record| record.code).collect();
    assert_eq!(codes, [1, 11, 16, 16, 27, 27, 26, 10]);
    // Value IDs: main=0, undef=1, constant=2, aggregate phi=3, value phi=4,
    // first insert=5, second insert=6, extract=7.
    assert_eq!(
        function.records[4].operands,
        [2, 1, 1, 0].map(Operand::Value)
    );
    assert_eq!(function.records[5].operands, [1, 4, 0].map(Operand::Value));
    assert_eq!(function.records[6].operands, [1, 0].map(Operand::Value));
}
