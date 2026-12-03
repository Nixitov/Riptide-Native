command: python3 tools/capture-reference.test.py && python3 tools/capture-reference.py --captures /tmp/riptide-reference-368 --list /tmp/riptide-reference-368/captures.toml --out /tmp/riptide-reference-368/reference.json
date: 2026-12-03
host: WSL/Linux; Python 3 stdlib; synthetic 1x1 PNGs; no translator, no title, no GPU
result: 7 self-tests pass; synthetic manifest has 2 captures, 1 passed, 1 failed. Exact menu pair is `pass=true`, hash c47dd946...; loading pair is `pass=false`, PSNR 30.00 dB below the route threshold 35.00 dB.

# Reference capture manifest with synthetic images (#368)

Synthetic root, outside the repo:

```text
/tmp/riptide-reference-368/
  ref/menu-idle-1440p.png
  run/menu-idle-1440p.png
  run/menu-idle-1440p.compare.json
  ref/loading-stable-0-1440p.png
  run/loading-stable-0-1440p.png
  run/loading-stable-0-1440p.compare.json
  captures.toml
  reference.json
```

Command and output:

```text
python3 tools/capture-reference.py --captures /tmp/riptide-reference-368 \
  --list /tmp/riptide-reference-368/captures.toml \
  --out /tmp/riptide-reference-368/reference.json
captures: 2; passed: 1; failed: 1
exit: 1
```

Manifest excerpt (the full file only contains paths, SHA-256, byte sizes, dimensions and
compare fields; no image bytes):

```json
{
  "schema": 1,
  "captures": [
    {
      "route": "menu",
      "frame": "idle",
      "resolution": "1440p",
      "rule": {"mode": "exact", "threshold_db": null},
      "reference": {"sha256": "c47dd9465c00e9a0c8b85e9ea58d3034a0d23b9cf926113602f3460752a4eb96", "bytes": 69},
      "actual": {"sha256": "c47dd9465c00e9a0c8b85e9ea58d3034a0d23b9cf926113602f3460752a4eb96", "bytes": 69},
      "pass": true,
      "reason": "exact hash"
    },
    {
      "route": "loading",
      "frame": "stable-0",
      "rule": {"mode": "psnr", "threshold_db": 35.0},
      "reference": {"sha256": "c47dd9465c00e9a0c8b85e9ea58d3034a0d23b9cf926113602f3460752a4eb96", "bytes": 69},
      "actual": {"sha256": "b1ff9c8ea3a780bad09b346c423d2d0e46815926879b18e841d928376a946640", "bytes": 69},
      "pass": false,
      "reason": "PSNR 30.00 dB < 35.00 dB"
    }
  ],
  "summary": {"captures": 2, "passed": 1, "failed": 1, "errors": 0}
}
```

Mismatch is reported per route, not as a global threshold. Missing files, malformed
compare JSON, absolute paths and `..` paths are named errors. The real translator
capture still requires the user's install; no title or capture image entered this tree.
