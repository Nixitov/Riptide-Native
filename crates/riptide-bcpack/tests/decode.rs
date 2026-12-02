use riptide_bcpack::{TABLES_SIZE, Tables, decode};

// Uniform models, synthetic ranks, two BC7 control codes, and empty dictionaries.
// Adapted from the reference translator's `bcpack.rs:1182-1206`.
fn table_bytes() -> Vec<u8> {
    let mut bytes = Vec::new();
    for m in 0..128 {
        let group = m / 16;
        for b in 0..9 {
            let frequency = if b < group + 2 {
                1u16 << (15 - group)
            } else {
                0
            };
            bytes.extend(frequency.to_le_bytes());
        }
    }
    bytes.extend((0..=255u8).map(|v| v & 0x77));
    bytes.extend(0..64u8);
    bytes.extend(0..=255u8);
    bytes.extend((0..64u8).map(|v| (v & 7) | ((v >> 3) << 4)));
    bytes.extend(0..64u8);
    bytes.extend([0x46, 0, 0x4c, 0]); // Mode 6 and mode 4 (rotation = 1).
    bytes.resize(TABLES_SIZE, 0);
    bytes
}

fn hex(input: &str) -> Vec<u8> {
    input
        .split_ascii_whitespace()
        .flat_map(|line| {
            let (pairs, remainder) = line.as_bytes().as_chunks::<2>();
            assert!(remainder.is_empty());
            pairs
        })
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

fn check(bc: u8, packed: &str, blocks: &str) {
    let tables = Tables::parse(&table_bytes()).unwrap();
    let expected = hex(blocks);
    let mut output = vec![0xa5; expected.len()];
    decode(bc, &hex(packed), &mut output, &tables).unwrap();
    assert_eq!(output, expected);
}

const BC1: &str = "
    00000000000000000505040404040404010104100404100401020000000000000000100420181810
    04031808082004180002000000000000000000000505050501010101000000001327547171542713
    00000000000000000000";

// These streams use synthetic lane symbols packed with the uniform rANS fixture
// method in the reference translator's `bcpack.rs:1207-1267`.
#[test]
fn bc1_predicts_endpoints_and_reorders_quads() {
    // The second block predicts its endpoints from the first.
    check(1, BC1, "e20f61f09132289a 01f85f0082a91923");
}

#[test]
fn bc3_packs_alpha_before_colour() {
    check(
        3,
        "000000000000000004040504040404040101011010101004000000000004080002021444dc440010
         01010590200009180202000000111100000000000404050510040101000000000420135418102771
         00000000000000",
        "8a7d521702120000 e20f61f09132289a",
    );
}

#[test]
fn bc4_predicts_endpoints_and_indices() {
    check(
        4,
        "0000000000000000050505050404040401010101101010100201000000000000000014052068b0f8
         03030202242424240200000000000000000000000404040410101010000000002068b0f824242424
         0000000000000000",
        "8a7dd0583fd0583f 8b7e1aeb071aeb07",
    );
}

#[test]
fn bc5_packs_two_separate_channels() {
    check(
        5,
        "00000000000000000404050504040404010101011010101000000000000004080202030844dc4400
         010112099020000902020000000011110000000004040404101010100800040800dc440009900009
         110011110000",
        "7e89521702120000 847b001076120000",
    );
}

#[test]
fn bc6h_packs_one_and_two_subsets() {
    check(
        6,
        "00000000000000000404050505040404010101010104040400000101010001010202040002140000
         01010004000002020202020002050505000000000000000004040405050505041010100101010104
         080808010202020000000008000000540909090003030300111111020202020500000000000000",
        "0341020514104000 8388888888888888",
    );
    check(
        6,
        "00000000000000000404050505040404010101010104040400000101010001010202040002140000
         01010004000002020202020002050505000000000000000004040405050505041010100101010104
         080808010202020000000008000000040909090003030309111111020202020000000000000000",
        "1c41020594010208 2028449224499224",
    );
}

#[test]
fn bc7_packs_pbits_and_channel_rotation() {
    check(
        7,
        "00000000000000000404050505050504010101010101014000000001020102400202aa06007e0000
         01010100030003410202000202020241000000000000000004040405050505044004100101010104
         40010802020202010000000000000000410209030303030241051102020202050000000000000000
         00000000000000000101010101010101000000000000000000000000000000000101010000000000",
        "40d57f0000007e80 0100000000000000",
    );
    check(
        7,
        "00000000000000000404050505050504010101010101014000000000000002400202420a121a0000
         0101240c141c03410202000000000241000000000000000004040405050505044004100101010104
         4001080202020200000000000000000c410209030303030041051102020202050000000000000000
         00000000000000000101010101010101000000000000000000000000000000000101010000000000",
        "30cd159354280100 0000000000000000",
    );
}

#[test]
fn rejects_empty_truncated_and_misaligned_requests_and_names_bc2() {
    let tables = Tables::parse(&table_bytes()).unwrap();
    let packed = hex(BC1);
    let mut output = [0; 16];
    assert!(decode(1, &[], &mut output, &tables).is_err());
    assert!(decode(1, &packed[..packed.len() / 2], &mut output, &tables).is_err());
    assert!(decode(1, &packed, &mut output[..15], &tables).is_err());
    assert!(decode(1, &packed, &mut [0; 24], &tables).is_err());
    let error = decode(2, &packed, &mut output, &tables).unwrap_err();
    assert_eq!(error.0, "BC2 is not supported");
}

#[test]
fn rejects_malformed_tables() {
    let mut bytes = table_bytes();
    assert!(Tables::parse(&bytes[..bytes.len() - 1]).is_err());
    bytes[0] = 1; // Changes the sum of the first model's frequencies.
    assert!(Tables::parse(&bytes).is_err());
    let mut bytes = table_bytes();
    let first_control = 128 * 9 * 2 + 256 + 64 + 256 + 64 + 64;
    bytes[first_control] = 0x06; // Mode 6 requires one subset, not zero.
    assert!(Tables::parse(&bytes).is_err());
}

#[test]
fn rejects_invalid_bc6h_mode() {
    let tables = Tables::parse(&table_bytes()).unwrap();
    let packed = hex(
        "00000000000000000404050505040404010101010104040400000101010001010202040002140000
         01010004000002020202020002050505000000000000000004040405050505041010100101010104
         080808010202020000000008000000780909090003030308111111020202020000000000000000",
    );
    let error = decode(6, &packed, &mut [0; 16], &tables).unwrap_err();
    assert_eq!(error.0, "BC6H mode out of range");
}
