title: N6 memory-row option checks
command: TMPDIR=/arboretum cargo test --locked --offline -p riptide-mem --example n6_memory_row
date: 2026-12-03
host: Linux x86_64; Rust 1.98.1
result: RED reproduced both failures. GREEN passed all four tests. The CLI preserved four valid rows byte-for-byte and emitted no row for 17 invalid invocations.

# N6 memory-row option checks

Refs #656 and #658. Verified the fix at `8fd05f0028f41f6ebe33e65ea182deed2caaf6ab`.
This check uses only a synthetic row. It does not measure hardware or memory use.

## Queued tests

Both runs used the installed `resource-queue` build resource. The GREEN run
also built the example binary in the same build slot.

```sh
TMPDIR=/arboretum cargo test --locked --offline -p riptide-mem --example n6_memory_row
TMPDIR=/arboretum cargo build --locked --offline -p riptide-mem --example n6_memory_row
```

- RED (`build-c3edd84f`, exit 101): 2 passed, 2 failed, 0 ignored. Both
  `rejects_missing_values_without_writing_row` and
  `rejects_duplicate_options_without_writing_row` failed with
  `--run-id must not emit a row`. Both existing Boolean tests passed.
- GREEN (`build-fcc2d673`, exit 0): 4 passed, 0 failed, 0 ignored. The example
  build also passed.

## Direct CLI check

The check compares raw stdout against the tracked N6 JSONL row, including its
newline and unavailable-measurement sentinels. It checks the normal input,
`true` instead of `false`, reversed option order with extra ignored tokens,
and `--unknown` as a text value.

```sh
TMPDIR=/arboretum python3 - <<'PY'
from pathlib import Path
import subprocess

binary = './target/debug/examples/n6_memory_row'
fixture = Path('docs/evidence/2026-12-02/2026-12-02-n6-row.md')
expected = next(line for line in fixture.read_bytes().splitlines(keepends=True)
                if line.startswith(b'{"schema_version":'))
pairs = [
    ('--run-id', 'synthetic'), ('--git-sha', 'synthetic'),
    ('--worktree-dirty', 'false'), ('--toolchain-rustc', 'synthetic'),
    ('--toolchain-cargo', 'synthetic'), ('--hardware-status-needs', 'hardware identification'),
    ('--peak-rss-needs', 'peak RSS sampler'), ('--gpu-local-needs', 'GPU usage telemetry'),
]
args = [token for pair in pairs for token in pair]

def run(arguments):
    return subprocess.run([binary, *arguments], capture_output=True)

def good(arguments, row):
    out = run(arguments)
    assert (out.returncode, out.stdout, out.stderr) == (0, row, b''), out

def bad(arguments, error):
    out = run(arguments)
    assert out.returncode != 0 and out.stdout == b'' and error.encode() in out.stderr, out

good(args, expected)
truth = args.copy()
truth[5] = 'true'
good(truth, expected.replace(b'"worktree_dirty":false', b'"worktree_dirty":true'))
reordered = [token for pair in reversed(pairs) for token in pair]
good(['--ignored', 'metadata', *reordered], expected)
nonoption = args.copy()
nonoption[1] = '--unknown'
good(nonoption, expected.replace(b'"run_id":"synthetic"', b'"run_id":"--unknown"'))
for i, (key, value) in enumerate(pairs):
    at = 2 * i + 1
    bad([*args[:at], *args[at + 1:]], f'missing value for {key}')
    bad([*args, key, value], f'duplicate option {key}')
bad([*args[:5], 'fasle', *args[6:]], 'invalid value for --worktree-dirty: expected true or false')
print('CLI passed: 4 exact JSONL comparisons against the tracked baseline and 17 named errors with zero stdout bytes.')
PY
```

All four valid invocations matched the expected bytes. All eight missing
values, all eight repeated options, and the Boolean typo returned a nonzero
exit status, named the affected option on stderr, and left stdout empty.
