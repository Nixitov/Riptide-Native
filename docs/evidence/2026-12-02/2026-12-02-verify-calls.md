# Verifier call sites (#271, claim #275)

```sh
cargo run --locked -q -p riptide-verify -- --calls crates/riptide-dxbc/tests/fixtures/cs_6_0.dxbc
cargo test --locked -p riptide-verify --test verify reports_console_calls_and_unused_declarations -- --nocapture
```

`--calls` adds a section after the standard verifier report. It counts direct
calls to function declarations, not to functions defined in the module.

## DXC compute fixture

The DXIL part of `cs_6_0.dxbc` defines `main` and has no function declarations.
Its call report is empty:

```text
calls:
  (none)
```

The vertex fixture calls `dx.op.loadInput.f32` and `dx.op.storeOutput.f32` four
times each. The pixel fixture calls `dx.op.storeOutput.f32` four times. The
writer's `validate_control` module has no declarations.

## Synthetic writer module

The test builds a module and puts it in a checked DXBC container. Its body
calls the fake `xbox.TestOp` declaration twice and does not call `unused`.
The test compares the binary's output with and without `--calls`.

```text
calls:
  xbox.TestOp [console]: 2 calls
    (i32, i32, i32) x2
  unused: 0 calls
```

The API test first failed to compile because the call report API did not
exist. The synthetic CLI test first failed with usage exit code 2 because the
flag did not exist. Both passed after the change. No title data or GPU was
used.
