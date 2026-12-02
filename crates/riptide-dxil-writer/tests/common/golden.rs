use riptide_dxil::{Module as ReadModule, TypedLoadLowering, lower_with};
use riptide_dxil_writer::{Attr, Md, Module, Target, Term, V, WriteError};

pub enum Golden {
    Bitcode(Vec<u8>),
    Error(&'static str),
}

impl Golden {
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Bitcode(_) => "hex",
            Self::Error(_) => "err",
        }
    }
}

pub fn words(bytes: &[u8]) -> impl Iterator<Item = u32> {
    assert_eq!(bytes.len() % 4, 0, "bitcode must contain whole words");
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(u32::from_le_bytes)
}

pub fn fixtures() -> [(&'static str, Golden); 9] {
    [
        ("empty_main", bitcode(new_main().0)),
        ("buffer_load", bitcode(load_call(false))),
        ("named_metadata", bitcode(named_metadata())),
        ("string_constant", bitcode(string_constant())),
        ("integer_constant", bitcode(integer_constant())),
        ("renamed_console_symbol", renamed_console_symbol()),
        ("empty_function", error(empty_function())),
        ("call_target_not_function", error(bad_call(false))),
        ("callee_type_not_function", error(bad_call(true))),
    ]
}

fn bitcode(module: Module) -> Golden {
    Golden::Bitcode(module.try_write(Target::host()).expect("write the module"))
}

fn error(error: WriteError) -> Golden {
    Golden::Error(match error {
        WriteError::EmptyFunction { .. } => "EmptyFunction",
        WriteError::UseBeforeDefinition { .. } => "UseBeforeDefinition",
        WriteError::CallTargetNotFunction => "CallTargetNotFunction",
        WriteError::CalleeTypeNotFunction { .. } => "CalleeTypeNotFunction",
    })
}

fn main_function(module: &mut Module) -> (V, riptide_dxil_writer::Ty) {
    let void = module.void();
    let ty = module.func_ty(void, vec![]);
    (module.function("main", ty, None, true), ty)
}

fn new_main() -> (Module, usize) {
    let mut module = Module::default();
    main_function(&mut module);
    let block = module.new_block();
    module.terminate(block, Term::Ret);
    (module, block)
}

fn load_call(console: bool) -> Module {
    let (mut module, block) = new_main();
    let i32_ty = module.int(32);
    let i8_ty = module.int(8);
    let ptr = module.ptr(i8_ty);
    let handle = module.named_struct("dx.types.Handle", vec![ptr]);
    let result = module.named_struct("dx.types.ResRet.i32", vec![i32_ty; 5]);
    let ty = module.func_ty(result, vec![i32_ty, handle, i32_ty, i32_ty]);
    let (name, opcode, offset) = if console {
        ("xbox.TypedLoad.i32", 138, 65)
    } else {
        ("dx.op.bufferLoad.i32", 68, 0)
    };
    let callee = module.function(name, ty, Some(Attr::ReadOnly), false);
    let opcode = module.i32(opcode);
    let handle = module.undef(handle);
    let index = module.i32(2);
    let offset = module.i32(offset);
    module.call(block, callee, vec![opcode, handle, index, offset]);
    module
}

fn renamed_console_symbol() -> Golden {
    // The writer has no rename API. Lowering replaces the console symbol
    // with a host rawBufferLoad declaration and re-emits it through the writer.
    let source = load_call(true).write(Target::host());
    let source = ReadModule::parse(&source).expect("parse the console input");
    Golden::Bitcode(lower_with(&source, TypedLoadLowering::Lower).expect("lower the console load"))
}

fn integer_metadata(module: &mut Module, value: u32) -> Md {
    let value = module.i32(value);
    module.md_value(value)
}

fn named_metadata() -> Module {
    // A complete CS 6.0 shader, with the same entry point as validate_control.
    let mut module = Module::default();
    let (main, ty) = main_function(&mut module);
    module.ptr(ty);
    let block = module.new_block();
    module.terminate(block, Term::Ret);

    let one = Some(integer_metadata(&mut module, 1));
    let zero = Some(integer_metadata(&mut module, 0));
    let version = module.md_node(vec![one, zero]);
    module.named_md("dx.version", vec![version]);
    module.named_md("dx.valver", vec![version]);

    let stage = module.md_str("cs");
    let major = integer_metadata(&mut module, 6);
    let model = module.md_node(vec![Some(stage), Some(major), zero]);
    module.named_md("dx.shaderModel", vec![model]);

    let threads = module.md_node(vec![one; 3]);
    let tag = integer_metadata(&mut module, 4); // NumThreads.
    let properties = module.md_node(vec![Some(tag), Some(threads)]);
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
    module
}

fn string_constant() -> Module {
    // The writer models a string constant as an aggregate of i8 constants.
    let (mut module, _) = new_main();
    let i8_ty = module.int(8);
    let ty = module.array(3, i8_ty);
    let chars = (*b"hi\0").map(|byte| module.i8(byte));
    let value = module.aggregate(ty, &chars);
    module.constant_global("message", value);
    module
}

fn integer_constant() -> Module {
    let (mut module, _) = new_main();
    let i32_ty = module.int(32);
    module.int_const(i32_ty, -129);
    module
}

fn empty_function() -> WriteError {
    let mut module = Module::default();
    main_function(&mut module);
    module.try_write(Target::host()).unwrap_err()
}

fn bad_call(function: bool) -> WriteError {
    let (mut module, block) = new_main();
    let callee = if function {
        let i32_ty = module.int(32);
        module.function("bad", i32_ty, None, false)
    } else {
        module.i32(42)
    };
    module.try_call(block, callee, vec![]).unwrap_err()
}
