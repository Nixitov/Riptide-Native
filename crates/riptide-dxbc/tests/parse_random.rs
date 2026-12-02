//! Deterministic parser checks for random bytes and edits of the DXC fixtures.

use std::panic::{UnwindSafe, catch_unwind};

use riptide_dxbc::{Container, ErrorKind, ParseError, psv0::Psv0};

const SEED: u64 = 0x6b7d_2f4a_dbc0_2140;
const MAX_LEN: usize = 4096;
const FIXTURES: [(&str, &[u8]); 3] = [
    ("cs_6_0", include_bytes!("fixtures/cs_6_0.dxbc")),
    ("ps_6_0", include_bytes!("fixtures/ps_6_0.dxbc")),
    ("vs_6_0", include_bytes!("fixtures/vs_6_0.dxbc")),
];

struct Lcg(u64);

impl Lcg {
    fn byte(&mut self) -> u8 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 56) as u8
    }
}

fn put_word(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn preview(bytes: &[u8]) -> String {
    let prefix = &bytes[..bytes.len().min(32)];
    format!("{prefix:02x?} ({} bytes)", bytes.len())
}

fn completes<T>(
    operation: &str,
    case: usize,
    input: &[u8],
    run: impl FnOnce() -> T + UnwindSafe,
) -> T {
    catch_unwind(run).unwrap_or_else(|_| {
        panic!(
            "{operation} panicked: seed={SEED:#018x} case={case} input={}",
            preview(input)
        )
    })
}

fn check_case(case: usize, bytes: &[u8], fixture: Option<&str>) {
    let Ok(container) = completes("Container::parse", case, bytes, || Container::parse(bytes))
    else {
        return;
    };
    if let Some(profile) = fixture {
        let encoded = completes("Container::to_bytes", case, bytes, || container.to_bytes());
        assert!(
            encoded == bytes,
            "{profile} DXBC round trip changed bytes: seed={SEED:#018x} case={case} input={}",
            preview(bytes)
        );
    }
    for part in container.parts.iter().filter(|p| p.fourcc == *b"PSV0") {
        let payload = bytes.get(part.data_range.clone()).unwrap_or_else(|| {
            panic!(
                "PSV0 range {:?} out of bounds: seed={SEED:#018x} case={case} input={}",
                part.data_range,
                preview(bytes)
            )
        });
        if let Ok(psv0) = completes("Psv0::parse", case, payload, || Psv0::parse(payload)) {
            let encoded = completes("Psv0::to_bytes", case, payload, || psv0.to_bytes());
            assert!(
                encoded == payload,
                "PSV0 round trip changed bytes: seed={SEED:#018x} case={case} input={}",
                preview(payload)
            );
        }
    }
}

#[test]
fn generated_inputs_return_normally_and_fixture_edits_round_trip() {
    let mut rng = Lcg(SEED);
    let mut case = 0;
    let mut check = |bytes: &[u8], fixture| {
        check_case(case, bytes, fixture);
        case += 1;
    };
    for len in 0..=MAX_LEN {
        let mut bytes: Vec<_> = (0..len).map(|_| rng.byte()).collect();
        check(&bytes, None);
        // Exercise the part table checks as well as the magic check.
        if len >= 32 && len.is_multiple_of(4) {
            bytes[..4].copy_from_slice(b"DXBC");
            put_word(&mut bytes, 24, len as u32);
            check(&bytes, None);
        }
    }

    for (profile, fixture) in FIXTURES {
        let mut edited = fixture.to_vec();
        for (at, &original) in fixture.iter().enumerate() {
            edited[at] ^= 1 << (rng.byte() >> 5);
            check(&edited, Some(profile));
            edited[at] = original;
        }
        for end in 0..fixture.len() {
            check(&fixture[..end], Some(profile));
        }
        for len in [
            fixture.len() + 1,
            fixture.len() + 4,
            fixture.len() + 64,
            MAX_LEN,
        ] {
            edited.truncate(fixture.len());
            edited.resize_with(len, || rng.byte());
            // Make the suffix part of the container. Bytes beyond the declared
            // size are intentionally ignored by parse and to_bytes.
            put_word(&mut edited, 24, len as u32);
            check(&edited, Some(profile));
        }
    }
}

#[test]
fn rejects_maximum_part_count_in_a_header_only_input() {
    let mut bytes = [0; 32];
    bytes[..4].copy_from_slice(b"DXBC");
    put_word(&mut bytes, 24, 32);
    // The u32 field cannot encode 2^32. Use its largest encodable value.
    put_word(&mut bytes, 28, u32::MAX);
    assert_eq!(
        Container::parse(&bytes).unwrap_err(),
        ParseError {
            kind: ErrorKind::PartCount,
            offset: 28,
        },
    );
}

#[test]
fn rejects_maximum_part_size_without_a_payload() {
    let mut bytes = [0; 44];
    bytes[..4].copy_from_slice(b"DXBC");
    put_word(&mut bytes, 24, 44);
    put_word(&mut bytes, 28, 1);
    put_word(&mut bytes, 32, 36);
    bytes[36..40].copy_from_slice(b"DXIL");
    put_word(&mut bytes, 40, u32::MAX);
    assert_eq!(
        Container::parse(&bytes).unwrap_err(),
        ParseError {
            kind: ErrorKind::PartSize,
            offset: 40,
        },
    );
}
