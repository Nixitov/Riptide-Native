use riptide_dxil::{Error, Module, TypedLoadLowering, lower_with};
use riptide_dxil_writer::{V, WriteError};

#[test]
fn lower_with_rejects_a_use_laid_out_before_its_definition() {
    // Hand-encoded bitcode in entry, Def, Use order:
    // entry: br i1 true, label %Def, label %Use
    // Def:   %x = add i32 7, 7; ret void
    // Use:   %y = add i32 %x, 7; ret void
    // The writer lays out entry, Use, Def, so %x comes after its use.
    let words = [
        0xdec0_4342u32,
        0x0000_0c21,
        0x0000_0015,
        0x4860_820b,
        0x0000_0011,
        0x0000_8224,
        0x0000_0004,
        0x08c4_0413,
        0x0002_54c0,
        0x7304_11cc,
        0x0000_6004,
        0x0000_2059,
        0x0000_0003,
        0x10c2_0413,
        0x3041_30c1,
        0x0038_110c,
        0x0000_2061,
        0x0000_0005,
        0x2cc3_0413,
        0x2308_2043,
        0x8c00_410c,
        0x0430_8c02,
        0x000a_3002,
        0x0000_0000,
    ];
    let bytes: Vec<u8> = words.into_iter().flat_map(u32::to_le_bytes).collect();
    let module = Module::parse(&bytes).expect("the three-block fixture parses");
    assert_eq!(
        lower_with(&module, TypedLoadLowering::Keep),
        Err(Error::Writer(WriteError::UseBeforeDefinition {
            block: 2,
            value: V::Inst(0),
        })),
    );
}
