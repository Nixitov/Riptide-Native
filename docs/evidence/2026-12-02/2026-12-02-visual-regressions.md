command: python3 tools/visual-regressions.py
date: 2026-12-02
host: linux, Python 3.14.10 (local); ubuntu-latest Python 3.12 in CI
result: empty list passes; all six error kinds are named; 30/30 unit tests pass.

## Format

`docs/visual-regressions.toml` is a TOML file (Python 3.11+ `tomllib`) with zero or
more `[[regression]]` tables.  Each table has these fields:

| field    | type   | required | constraint |
|----------|--------|----------|------------|
| id       | string | yes      | unique across the file |
| title    | string | yes      | one-line description |
| owner    | string | yes      | non-empty GitHub handle or team |
| status   | string | yes      | one of `open`, `fixed`, `wontfix` |
| expected | string | yes      | path relative to the capture root; no `..`, not absolute |
| actual   | string | yes      | same rules as `expected` |
| notes    | string | no       | free-form context |

Images are never stored in the repository.  Paths are relative to the capture root
the caller supplies with `--captures`; path safety is checked even without `--captures`.

## Sample run — empty list (committed state)

```
$ python3 tools/visual-regressions.py
regressions: 0

by status:

by owner:
```

exit 0.

## Sample run — three-entry list (pass)

```
$ python3 tools/visual-regressions.py --list /tmp/sample.toml
regressions: 3

by status:
  fixed: 1
  open: 1
  wontfix: 1

by owner:
  alice: 1
  quaternion: 2
```

exit 0.

## Error kinds — all six named

Validation reports every error before exiting 1.

```
$ python3 tools/visual-regressions.py --list /tmp/bad.toml
['shadow-acne'] duplicate id; first seen at entry #1
['missing-owner'] owner is empty
['bad-status'] unknown status 'pending'; expected one of: fixed, open, wontfix
['absolute-path'] expected: absolute path not allowed: '/screenshots/ref.png'
['absolute-path'] actual: '..' not allowed in path: '../outside/actual.png'
[entry #6] missing required field: 'id'
```

exit 1.

Error kinds:

1. **duplicate id** — two entries share the same `id` value.
2. **missing or empty owner** — `owner` is absent or contains only whitespace.
3. **unknown status** — `status` is not one of `open`, `fixed`, `wontfix`.
4. **missing required field** — any of `id`, `title`, `owner`, `status`, `expected`, `actual` is absent.
5. **absolute path** — `expected` or `actual` is an absolute path.
6. **`..` in path** — `expected` or `actual` contains a `..` component (checked on Windows separators too).

## Error kind — missing image (with --captures)

```
$ python3 tools/visual-regressions.py --list /tmp/sample.toml --captures /path/to/captures
['sky-banding'] expected: file not found under captures root: 'ref/sky-ref.png'
['sky-banding'] actual: file not found under captures root: 'run/sky-actual.png'
```

exit 1.

## Self-test

```
$ TMPDIR=/arboretum python3 tools/visual-regressions.test.py -v 2>&1 | tail -3
----------------------------------------------------------------------
Ran 30 tests in 0.001s

OK
```

## CI change

Two steps added to the Linux job in `.github/workflows/ci.yml`, after
`Self-test xmem trace converter`:

```yaml
- name: Self-test visual-regression checker
  run: python3 tools/visual-regressions.test.py

- name: Check the visual-regression list
  run: python3 tools/visual-regressions.py
```

The first step runs the 30 unit tests; the second validates the committed
`docs/visual-regressions.toml` (currently empty, always passes).
Both steps run on ubuntu-latest (Python 3.12, which ships `tomllib`).
