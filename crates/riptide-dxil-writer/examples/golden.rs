//! Refresh the checked-in writer corpus with `cargo run -p riptide-dxil-writer --example golden -- --write`.

#[path = "../tests/common/golden.rs"]
mod corpus;

use std::{
    env, fs,
    io::{self, Write},
    path::Path,
};

use corpus::{Golden, fixtures, words};

fn main() -> io::Result<()> {
    if !env::args_os().skip(1).eq([std::ffi::OsStr::new("--write")]) {
        eprintln!("Usage: golden --write");
        std::process::exit(2);
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    fs::create_dir_all(&dir)?;
    for (name, golden) in fixtures() {
        let path = dir.join(format!("{name}.{}", golden.extension()));
        let mut out = io::BufWriter::new(fs::File::create(path)?);
        match golden {
            Golden::Bitcode(bytes) => {
                for word in words(&bytes) {
                    writeln!(out, "{word:08x}")?;
                }
            }
            Golden::Error(name) => writeln!(out, "{name}")?,
        }
        out.flush()?;
    }
    Ok(())
}
