//! Compare two raw RGBA8 files. Exit 0 for a match, 1 for a difference below
//! the threshold (or any difference without a threshold), and 2 on error.

use std::io;

fn main() {
    let code = riptide_render::compare::cli::run_cli(
        std::env::args_os().skip(1),
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
    );
    std::process::exit(code);
}
