//! Checks the real 2026-12-02 capture when `RIPTIDE_DUMP_DIR` points at it.
//!
//! The dump is title-derived and never enters the repository, so this test is
//! opt-in: set `RIPTIDE_DUMP_DIR` and run
//! `cargo test -p riptide-dump --test real_dump -- --ignored`.

use riptide_dump::{Dump, Resolved};

#[test]
#[ignore = "requires a local title-derived capture (RIPTIDE_DUMP_DIR)"]
fn the_2026_12_02_dump_matches_the_gate_report() {
    let Some(dir) = std::env::var_os("RIPTIDE_DUMP_DIR") else {
        eprintln!("skipped: set RIPTIDE_DUMP_DIR to run the capture test");
        return;
    };
    let dump = Dump::open(&dir).expect("open the capture");

    let counts = dump.pages().counts();
    assert_eq!(counts.pages, 36_025, "page lines");
    assert_eq!(counts.built, 8_712, "built lines");
    assert_eq!(counts.packed, 1_772, "packed lines");
    assert_eq!(counts.walked, 4, "walked lines");
    assert_eq!(counts.frame, 1, "frame lines");
    assert_eq!(counts.other, 0, "unexpected lines");

    for (address, arena, offset) in [
        (0x0cc7_b80100u64, 3u32, 0x103_0100u64),
        (0x0db4_fa0000, 0, 0),
        (0x0776_6df900, 0, 0x142_f900),
    ] {
        assert_eq!(
            dump.resolve(address),
            Some(Resolved { arena, offset }),
            "{address:#x}"
        );
    }

    let header = dump.header(0x0cc7_b80100).expect("header");
    assert_eq!(header.version, 6);
    assert_eq!(header.marks, 0x8002);
    assert_eq!(header.elements, 192);
    assert_eq!(header.element_offset, 0x300);
    assert_eq!(header.total_bytes(), 22_464);
}
