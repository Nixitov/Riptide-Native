use riptide_dxbc::Container;

const SHADERS: [(&str, &[u8]); 3] = [
    ("cs_6_0", include_bytes!("fixtures/cs_6_0.dxbc")),
    ("vs_6_0", include_bytes!("fixtures/vs_6_0.dxbc")),
    ("ps_6_0", include_bytes!("fixtures/ps_6_0.dxbc")),
];

#[test]
fn matches_dxc_on_compute_vertex_and_pixel_shaders() {
    for (profile, bytes) in SHADERS {
        let parsed = Container::parse(bytes).unwrap();
        assert_eq!(parsed.verify_checksum(), Ok(()), "{profile}");
        assert_eq!(parsed.to_bytes(), bytes, "{profile}");
    }
}

#[test]
fn reports_a_bad_checksum_without_rejecting_parse() {
    let mut bytes = SHADERS[0].1.to_vec();
    bytes[4] ^= 1;
    let parsed = Container::parse(&bytes).unwrap();
    let error = parsed.verify_checksum().unwrap_err();
    assert_eq!(error.stored, bytes[4..20]);
    assert_eq!(error.computed, SHADERS[0].1[4..20]);
    assert_eq!(parsed.to_bytes(), bytes);
}

#[test]
fn replacing_a_dxc_program_with_itself_keeps_every_byte() {
    let (_, bytes) = SHADERS[0];
    let parsed = Container::parse(bytes).unwrap();
    let program = parsed.parts.iter().find(|p| p.fourcc == *b"DXIL").unwrap();
    let repacked = parsed
        .replace_part(*b"DXIL", &bytes[program.data_range.clone()])
        .unwrap();
    assert_eq!(Container::parse(&repacked).unwrap().to_bytes(), bytes);
}
