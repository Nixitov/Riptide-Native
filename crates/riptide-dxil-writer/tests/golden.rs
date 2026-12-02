#[path = "common/golden.rs"]
mod corpus;

use std::{fs, path::Path};

use corpus::{Golden, fixtures, words};

#[test]
fn writer_goldens() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    for (name, golden) in fixtures() {
        let path = dir.join(format!("{name}.{}", golden.extension()));
        let expected =
            fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        match golden {
            Golden::Bitcode(actual) => {
                let expected: Vec<u32> = expected
                    .lines()
                    .enumerate()
                    .map(|(offset, word)| {
                        u32::from_str_radix(word, 16)
                            .unwrap_or_else(|error| panic!("{name}: word offset {offset}: {error}"))
                    })
                    .collect();
                let actual: Vec<u32> = words(&actual).collect();
                let show = |word: Option<&u32>| {
                    word.map_or_else(|| "<end of file>".into(), |word| format!("0x{word:08x}"))
                };
                for offset in 0..expected.len().max(actual.len()) {
                    let (want, got) = (expected.get(offset), actual.get(offset));
                    assert!(
                        want == got,
                        "{name}: word offset {offset}: expected {}, actual {}",
                        show(want),
                        show(got)
                    );
                }
                let bytes: Vec<u8> = expected.into_iter().flat_map(u32::to_le_bytes).collect();
                riptide_dxil::Module::parse(&bytes)
                    .unwrap_or_else(|error| panic!("{name}: reader rejected the golden: {error}"));
            }
            Golden::Error(actual) => assert_eq!(expected, format!("{actual}\n"), "{name}"),
        }
    }
}
