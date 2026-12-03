# N4 reference captures — layout, naming and comparison rule

Status: draft, tied to #368 and N4/N6. The manifest builder is
`tools/capture-reference.py`; `frame_compare` remains the pixel comparator.

## Capture root

Images never enter this repository. A session keeps one disposable root outside the
tree, for example `D:\captures\<build-sha>\` or `/var/tmp/riptide-captures/<build-sha>/`:

```text
<capture-root>/
  ref/<route>-<frame>-<resolution>.png
  run/<route>-<frame>-<resolution>.png
  run/<route>-<frame>-<resolution>.compare.json
  reference.json
```

The `reference.json` manifest contains paths relative to the root plus SHA-256 hashes,
byte sizes, dimensions and the comparison result. It must not contain image bytes,
base64, screenshots or title assets. A diff image stays under `run/` and is disposable.

The first routes are `menu` (idle), `loading` (first stable frame) and `route` (a fixed
camera spot). Capture three samples per route; use the first stable sample as the
reference and keep the others only as local noise evidence. Menu idle is preferred for
exact hashing because no animation or timing is involved.

## Naming and list format

`<route>-<frame>-<resolution>` is the pair id. `frame_compare` writes the same id into
its JSON when `--id` is supplied. The list is a hand-written TOML file outside the
repo; the tool rejects absolute paths and `..` components.

```toml
[[capture]]
route = "menu"
frame = "idle"
resolution = "1440p"
reference = "ref/menu-idle-1440p.png"
actual = "run/menu-idle-1440p.png"
compare = "run/menu-idle-1440p.compare.json"
capture = "translator --route menu --frame idle --wait 10"
mode = "exact"

[[capture]]
route = "loading"
frame = "stable-0"
resolution = "1440p"
reference = "ref/loading-stable-0-1440p.png"
actual = "run/loading-stable-0-1440p.png"
compare = "run/loading-stable-0-1440p.compare.json"
capture = "translator --route loading --frame stable-0 --wait 2"
mode = "psnr"
threshold_db = 35.0
```

`exact` requires equal SHA-256 and is the default for the idle menu. `psnr` passes
when `frame_compare` reports `psnr_db >= threshold_db`; the threshold is per route, not
global. If the translator is frame-unstable, the plan requires a deterministic frame
(menu idle, same input, fixed wait) or a hash-of-region plus PSNR; do not lower the
threshold to hide motion.

## Usage

```bash
python3 tools/capture-reference.py \
  --captures /var/tmp/riptide-captures/<build-sha> \
  --list /var/tmp/riptide-captures/<build-sha>/captures.toml \
  --out /var/tmp/riptide-captures/<build-sha>/reference.json
```

Exit codes: `0` all pairs pass, `1` a pair failed or is missing/malformed, `2` the
list or capture root is invalid. The tool reads `frame_compare --json` reports; it does
not decode or rewrite images. The real capture run is recorded separately after the
user's translator build is available.
