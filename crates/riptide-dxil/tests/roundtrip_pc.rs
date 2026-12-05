//! Re-emission regression for the PC (LLVM 3.7) encoding: `atomicrmw` is
//! instruction code 38 there, while the console's new-style cast encoding
//! reuses 38 for `SIToFP`. The reader dispatches on the operand count.
//!
//! The fixture is not in the repository. Run with:
//!
//! ```text
//! RIPTIDE_PSO526_DXIL=<container> RIPTIDE_DXC=<dxc.exe> \
//!   cargo test -p riptide-dxil --test roundtrip_pc -- --ignored --nocapture
//! ```

use std::env;
use std::process::Command;

#[test]
#[ignore = "requires RIPTIDE_PSO526_DXIL and dxc"]
fn reemitted_module_parses_in_dxc_and_rereads() {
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

    let module = riptide_dxil::Module::parse(&part[24..]).unwrap();
    let reemitted =
        riptide_dxil::lower_with(&module, riptide_dxil::TypedLoadLowering::Keep).unwrap();
    let again = riptide_dxil::Module::parse(&reemitted).unwrap();
    assert_eq!(again.values.len(), 17);
    assert_eq!(again.functions.len(), 16);

    let mut new_part = Vec::with_capacity(24 + reemitted.len());
    new_part.extend_from_slice(&part[0..4]);
    new_part.extend((((24 + reemitted.len()) / 4) as u32).to_le_bytes());
    new_part.extend(b"DXIL");
    new_part.extend_from_slice(&part[12..20]);
    new_part.extend((reemitted.len() as u32).to_le_bytes());
    new_part.extend(&reemitted);

    let container = rebuild(&bytes, &new_part);
    let out = env::temp_dir().join("riptide-526-roundtrip.dxil");
    std::fs::write(&out, &container).unwrap();

    let dxc = env::var("RIPTIDE_DXC").unwrap_or_else(|_| "dxc".to_owned());
    let status = Command::new(dxc)
        .arg("-dumpbin")
        .arg(&out)
        .status()
        .expect("run dxc");
    assert!(status.success(), "dxc rejected the re-emitted module");
}

fn rebuild(original: &[u8], new_dxil_data: &[u8]) -> Vec<u8> {
    let count = u32::from_le_bytes(original[28..32].try_into().unwrap()) as usize;
    let offsets: Vec<usize> = (0..count)
        .map(|i| u32::from_le_bytes(original[32 + i * 4..36 + i * 4].try_into().unwrap()) as usize)
        .collect();
    let mut parts: Vec<Vec<u8>> = Vec::with_capacity(count);
    for (i, &offset) in offsets.iter().enumerate() {
        let end = offsets.get(i + 1).copied().unwrap_or(original.len());
        let fourcc = &original[offset..offset + 4];
        if fourcc == b"DXIL" {
            let mut part = Vec::with_capacity(8 + new_dxil_data.len());
            part.extend_from_slice(b"DXIL");
            part.extend((new_dxil_data.len() as u32).to_le_bytes());
            part.extend_from_slice(new_dxil_data);
            parts.push(part);
        } else {
            parts.push(original[offset..end].to_vec());
        }
    }
    let header_len = 32 + 4 * parts.len();
    let total = header_len + parts.iter().map(Vec::len).sum::<usize>();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"DXBC");
    out.extend_from_slice(&[0; 16]);
    out.extend_from_slice(&original[20..24]);
    out.extend((total as u32).to_le_bytes());
    out.extend((parts.len() as u32).to_le_bytes());
    let mut offset = header_len;
    for part in &parts {
        out.extend((offset as u32).to_le_bytes());
        offset += part.len();
    }
    for part in &parts {
        out.extend_from_slice(part);
    }
    let digest = hash(&out[20..]);
    out[4..20].copy_from_slice(&digest);
    out
}

/// The container hash D3D12 checks: MD5 whose last block carries the bit
/// count first and `2 × bytes + 1` last instead of standard padding.
fn hash(data: &[u8]) -> [u8; 16] {
    let len = data.len();
    let left = len % 64;
    let mut tail = Vec::with_capacity(128);
    if left < 56 {
        tail.extend(((len as u32) << 3).to_le_bytes());
        tail.extend(&data[len - left..]);
        tail.push(0x80);
        tail.resize(60, 0);
    } else {
        tail.extend(&data[len - left..]);
        tail.push(0x80);
        tail.resize(64, 0);
        tail.extend(((len as u32) << 3).to_le_bytes());
        tail.resize(124, 0);
    }
    tail.extend(((len as u32) << 1 | 1).to_le_bytes());
    let mut state = [0x6745_2301u32, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    for block in data[..len - left].chunks(64).chain(tail.chunks(64)) {
        let mut full = [0u8; 64];
        full[..block.len()].copy_from_slice(block);
        md5_block(&mut state, &full);
    }
    let mut out = [0u8; 16];
    for (i, s) in state.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&s.to_le_bytes());
    }
    out
}

fn md5_block(state: &mut [u32; 4], block: &[u8]) {
    const S: [u32; 16] = [7, 12, 17, 22, 5, 9, 14, 20, 4, 11, 16, 23, 6, 10, 15, 21];
    const K: [u32; 64] = [
        0xd76a_a478,
        0xe8c7_b756,
        0x2420_70db,
        0xc1bd_ceee,
        0xf57c_0faf,
        0x4787_c62a,
        0xa830_4613,
        0xfd46_9501,
        0x6980_98d8,
        0x8b44_f7af,
        0xffff_5bb1,
        0x895c_d7be,
        0x6b90_1122,
        0xfd98_7193,
        0xa679_438e,
        0x49b4_0821,
        0xf61e_2562,
        0xc040_b340,
        0x265e_5a51,
        0xe9b6_c7aa,
        0xd62f_105d,
        0x0244_1453,
        0xd8a1_e681,
        0xe7d3_fbc8,
        0x21e1_cde6,
        0xc337_07d6,
        0xf4d5_0d87,
        0x455a_14ed,
        0xa9e3_e905,
        0xfcef_a3f8,
        0x676f_02d9,
        0x8d2a_4c8a,
        0xfffa_3942,
        0x8771_f681,
        0x6d9d_6122,
        0xfde5_380c,
        0xa4be_ea44,
        0x4bde_cfa9,
        0xf6bb_4b60,
        0xbebf_bc70,
        0x289b_7ec6,
        0xeaa1_27fa,
        0xd4ef_3085,
        0x0488_1d05,
        0xd9d4_d039,
        0xe6db_99e5,
        0x1fa2_7cf8,
        0xc4ac_5665,
        0xf429_2244,
        0x432a_ff97,
        0xab94_23a7,
        0xfc93_a039,
        0x655b_59c3,
        0x8f0c_cc92,
        0xffef_f47d,
        0x8584_5dd1,
        0x6fa8_7e4f,
        0xfe2c_e6e0,
        0xa301_4314,
        0x4e08_11a1,
        0xf753_7e82,
        0xbd3a_f235,
        0x2ad7_d2bb,
        0xeb86_d391,
    ];
    let mut m = [0u32; 16];
    for (i, chunk) in block.chunks(4).enumerate() {
        m[i] = u32::from_le_bytes(chunk.try_into().unwrap());
    }
    let (mut a, mut b, mut c, mut d) = (state[0], state[1], state[2], state[3]);
    for i in 0..64 {
        let (f, g) = if i < 16 {
            ((b & c) | (!b & d), i)
        } else if i < 32 {
            ((d & b) | (!d & c), (5 * i + 1) % 16)
        } else if i < 48 {
            (b ^ c ^ d, (3 * i + 5) % 16)
        } else {
            (c ^ (b | !d), (7 * i) % 16)
        };
        let f = f.wrapping_add(a).wrapping_add(K[i]).wrapping_add(m[g]);
        let s = S[(i / 16) * 4 + i % 4];
        (a, d, c, b) = (d, c, b, b.wrapping_add(f.rotate_left(s)));
    }
    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
}
