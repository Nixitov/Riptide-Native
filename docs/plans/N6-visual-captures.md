# N6 visual captures — plan, naming and report contract

Status: draft, tied to #249. The list format is `docs/visual-regressions.toml`;
the checker is `tools/visual-regressions.py`; the pair comparison is
`frame_compare`; the report consumer is `tools/capture-report.py`.

## Capture root

Images never enter this repository. A run keeps a capture root outside the tree
(for example `D:\captures\<build-sha>\`). The paths in the TOML list are
**relative to that root**, and `tools/visual-regressions.py --captures ROOT`
checks that both files exist there.

The planned layout is:

```text
<capture-root>/
  <build-sha>/                  # one directory per pushed build
    ref/<id>.png                # the reference image named by `expected`
    run/<id>.png                # the captured image named by `actual`
    run/<id>.compare.json       # one frame_compare --json report per pair
```

The `expected`/`actual` fields in the list remain authoritative; the layout is
a convention, not a second source of paths. A pair is identified by the list
`id`; the report file is `<id>.compare.json` and its JSON may also carry `id`.

## Plan

`tools/visual-regressions.py --plan` prints the ordered capture checklist from
the list: `id`, resolution label, expected path and actual path. `--plan --json`
emits the same list as JSON. The default resolution label is `1440p` (the N6
internal target); `--resolution` overrides the label only.

Current empty list:

```text
pairs: 0
```

## Compare report

`frame_compare` keeps its one-line text output and exit codes. With
`--json OUT` it also writes this report:

```text
{id?: string, width, height, exact, psnr_db, differing_pixels,
 bbox: [x0,y0,x1,y1] | null, threshold_db, pass}
```

The JSON report preserves the full precision of the finite `psnr_db` and
`threshold_db` values used to decide `pass`. The text form still rounds finite
PSNR to six decimal places. `psnr_db` is `null` for an exact match (the text form
prints `inf`). `pass` matches the process exit code. If you omit `--id`, the
report consumer uses the `<id>` filename stem.

`tools/capture-report.py --dir DIR` reads every `*.compare.json`, validates its
shape and id against the list, and prints:

```text
compared: N
exact: N
within threshold: N
over threshold: N
missing: N
```

It exits 1 for a malformed/duplicate/unknown report, a missing pair or any pair
over threshold. Images are never read by the report tool; only the JSON is.

## Why

#170 established the list and checker; #233 added the pair comparison and PNG
diff. #249 is the missing workflow between them: what to capture, where the
pair lives, and the machine-readable result the list can point at. The list is
the contract; the capture root is disposable evidence.
