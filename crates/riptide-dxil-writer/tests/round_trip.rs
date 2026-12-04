use riptide_dxil::module::MODULE_BLOCK;
use riptide_dxil::{Module as ReadModule, Op, Operand, Record, Term as ReadTerm};
use riptide_dxil_writer::{Bin, Module, Target, Term};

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

#[test]
fn phi_omits_the_incoming_value_from_a_pruned_predecessor() {
    let mut module = new_module();
    let i32_ty = module.int(32);
    let output = module.global("output", i32_ty, 0);
    let one = module.i32(1);
    let two = module.i32(2);
    let cond = module.bool(true);
    let entry = module.new_block();
    let dead = module.new_block();
    let side = module.new_block();
    let join = module.new_block();

    module.terminate(entry, Term::CondBr(cond, join, side));
    let dead_value = module.bin(dead, Bin::Add, one, two);
    module.terminate(dead, Term::Br(join));
    module.terminate(side, Term::Br(join));
    let phi = module.phi(join, i32_ty);
    module.set_phi(phi, vec![(two, side), (dead_value, dead), (one, entry)]);
    module.store(join, output, phi);
    module.terminate(join, Term::Ret);

    let bytes = module.write(Target::host());
    assert_eq!(bytes, module.write(Target::host()));
    let decoded = ReadModule::parse(&bytes).expect("reader parses the full module");
    let body = decoded.functions[0].body.as_ref().expect("main has a body");
    assert_eq!(body.block_count, 3);
    let [phi] = body.blocks[2].phis.as_slice() else {
        panic!("expected one phi in the join block");
    };
    let Op::Phi(incoming) = &body.insts[*phi as usize].op else {
        panic!("expected a phi instruction");
    };
    let pairs: Vec<_> = incoming
        .iter()
        .map(|(value, block)| (value.id, *block))
        .collect();
    // The value IDs are output=0, main=1, one=2, two=3, cond=4.
    // The emitted block order is entry, side, join.
    assert_eq!(pairs, [(3, 1), (2, 0)]);
}

#[test]
fn gep_types_the_indexed_element_not_the_source() {
    let mut module = new_module();
    let i32_ty = module.int(32);
    let array = module.array(2, i32_ty);
    let element_ptr = module.ptr(i32_ty);
    let global = module.global("g", array, 0);
    let zero = module.i32(0);
    let one = module.i32(1);
    let entry = module.new_block();
    let element = module.gep(entry, array, global, vec![zero, one]);
    assert_eq!(module.type_of(element), element_ptr);
    let value = module.load(entry, element);
    assert_eq!(module.type_of(value), i32_ty);
    module.terminate(entry, Term::Ret);

    let bytes = module.write(Target::host());
    let decoded = ReadModule::parse(&bytes).expect("reader parses the full module");
    let body = decoded.functions[0].body.as_ref().expect("main body");
    let load = body
        .insts
        .iter()
        .find(|inst| matches!(inst.op, Op::Load { .. }))
        .expect("load");
    assert_eq!(
        decoded.types.get(load.ty.expect("load type")),
        Some(&riptide_dxil::TypeDef::Integer(32))
    );
}

#[test]
fn switch_alloca_and_gep_round_trip_through_the_reader() {
    let mut module = new_module();
    let i32_ty = module.int(32);
    let three = module.i32(3);
    let one = module.i32(1);
    let zero = module.i32(0);
    let (entry, join, exit) = (module.new_block(), module.new_block(), module.new_block());
    module.terminate(
        entry,
        Term::Switch {
            cond: three,
            default: join,
            cases: vec![(one, exit)],
        },
    );
    let slot = module.alloca(join, i32_ty, one);
    let element = module.gep(join, i32_ty, slot, vec![zero]);
    module.store(join, element, one);
    module.terminate(join, Term::Br(exit));
    module.terminate(exit, Term::Ret);

    let bytes = module.write(Target::host());
    let decoded = ReadModule::parse(&bytes).expect("reader parses the full module");
    let body = decoded.functions[0].body.as_ref().expect("main has a body");
    assert_eq!(body.block_count, 3);
    assert_eq!(body.blocks.len(), 3);
    let alloca = body
        .insts
        .iter()
        .find(|inst| matches!(inst.op, Op::Alloca { .. }))
        .expect("alloca");
    assert!(alloca.value.is_some());
    assert!(matches!(alloca.op, Op::Alloca { align_log2: 2, .. }));
    assert!(
        body.insts
            .iter()
            .any(|inst| matches!(inst.op, Op::Gep { .. }))
    );
    assert!(
        body.insts
            .iter()
            .any(|inst| matches!(inst.op, Op::Store { .. }))
    );
    assert!(matches!(body.blocks[0].term, Some(ReadTerm::Switch { .. })));
}
