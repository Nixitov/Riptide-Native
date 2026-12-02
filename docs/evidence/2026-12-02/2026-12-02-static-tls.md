command: CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine WINEDEBUG=-all cargo test -p riptide-loader --target x86_64-pc-windows-gnu
date: 2026-12-02
host: x86-64 Linux, Wine 11.23, Rust 1.98.1, Windows GNU target
result: The prepared DLL gets a non-zero static TLS index and the current thread receives its eight-byte template. The loader suite passed 148 tests.

# Static TLS in a prepared DLL

Refs #144 and #145. The test builds a synthetic PE32+ DLL, calls `prepare` and
`win::load`, then unloads it. The fixture has no executable code, entry point,
or TLS callbacks. It contains no title data. The reference translator
(`prepare.rs:253-282`) checked the mapped index using its linked test binary;
this test builds the image and also checks the template bytes.

`LoadLibraryExW` (`crates/riptide-loader/src/win.rs:74-82`) maps the DLL through
the OS loader. The OS writes the index and installs the per-thread template.
The test reads the index DWORD in the mapped image and checks the template in
that slot in the current thread's static TLS array, not in the image section.

`crates/riptide-loader/src/win.rs:100-104` runs the TLS redirect only if the
original image was an EXE. After redirecting TLS loads, it resets the in-image
index to zero and logs the original OS index
(`crates/riptide-loader/src/tls.rs:70-72`). The DLL test does not cover that
EXE path.

## Verification

```sh
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine WINEDEBUG=-all cargo test -p riptide-loader --target x86_64-pc-windows-gnu
```

- RED: With `--test static_tls` and only the TLS data-directory entry omitted,
  the DLL still mapped and unloaded. The test failed with `mapping left the
  static TLS index at zero` (exit 101).
- GREEN: Restoring the directory entry passed both the index and template
  assertions. The full command passed 146 unit tests, one integration test,
  and one example test.
- Wine assigned the slot and copied the bytes on this DLL load path. The test
  does not manually map the image. Native Windows behavior still needs the
  Windows CI run.
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`,
  `cargo fmt --all -- --check`, and `cargo build --locked` passed.
- #231: For the prepared EXE, `win::load` redirects TLS reads to the OS-assigned slot before clearing the image index. Zero in the image does not mean the thread has no slot. Under the command above, the final Wine run passed 162 unit tests, 3 integration tests, and 1 example test. Skipping slot capture failed `template after redirect` (exit 101) as expected. The known `resource_watch` test failed on earlier suite runs and when retried alone.
