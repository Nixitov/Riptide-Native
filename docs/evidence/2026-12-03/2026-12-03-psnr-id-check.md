# PSNR report id check for #437

Follow-up to the merged frame-compare chain (#309/#314). The check compares a tagged PSNR report id with the route-frame-resolution capture id. This detects swapped ids, not stale files with a matching id.

## Verification

Command:

```sh
TMPDIR=/arboretum python3 tools/capture-reference.test.py
```

Output:

```text
..............
----------------------------------------------------------------------
Ran 14 tests in 0.043s

OK
```

Synthetic mismatch command:

```sh
TMPDIR=/arboretum python3 tools/capture-reference.py --captures /arboretum/psnr-id-check --list /arboretum/psnr-id-check/list.toml --out /arboretum/psnr-id-check/out.json
```

Output (exit 1):

```text
capture[0] (menu/idle): /arboretum/psnr-id-check/run/a.json: PSNR report id mismatch: expected 'menu-idle-1440p', actual 'swapped-target'
```
