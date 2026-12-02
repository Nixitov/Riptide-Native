//! Minimal RSS comparison between `serialize()` and `write_to(sink())`.
//! Run under `/usr/bin/time -v` with `--mode serialize` or `--mode write-to`.

use std::io;

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_default();

    let mut space = riptide_mem::AddressSpace::new();
    // Map two pages so the directory is not entirely holes.
    let limit: u64 = 1 << 37;
    space.reserve(0..riptide_mem::PAGE_SIZE).unwrap();
    space.commit(0..riptide_mem::PAGE_SIZE).unwrap();
    space
        .reserve(limit - riptide_mem::PAGE_SIZE..limit)
        .unwrap();
    space.commit(limit - riptide_mem::PAGE_SIZE..limit).unwrap();

    let directory = riptide_mem::Directory::build(&mut space).unwrap();

    match mode.as_str() {
        "write-to" => {
            directory.write_to(&mut io::sink()).unwrap();
        }
        _ => {
            let _ = directory.serialize();
        }
    }

    // Print a marker so the caller can verify correct execution.
    println!(
        "ok mode={}",
        if mode.is_empty() { "serialize" } else { &mode }
    );
}
