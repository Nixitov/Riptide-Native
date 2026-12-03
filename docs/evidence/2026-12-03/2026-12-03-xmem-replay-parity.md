# XMem replay order parity

Date: 2026-12-03. Synthetic evidence for #395.

The checker compares raw `XMemMapPhysicalPages` records with `n=1` and one
trace page against the replay's applied one-page map transcript. It compares
`seq`, `frame`, virtual address, and trace page in file order. This synthetic
check does not claim parity with an external trace.

## Passing order

```sh
python3 tools/xmem-replay-parity.py /arboretum/xmem-parity-evidence/trace.jsonl /arboretum/xmem-parity-evidence/pass.txt
```

```text
parity: 2 applied one-page map rows
```

## Permutation with identical totals

The transcript contains the same two tuples in reverse order.

```sh
python3 tools/xmem-replay-parity.py /arboretum/xmem-parity-evidence/trace.jsonl /arboretum/xmem-parity-evidence/permutation.txt
```

```text
first divergence at row 1: expected seq=1 frame=0 VA=0x10000 trace-page=20; actual seq=2 frame=0 VA=0x20000 trace-page=30
```

The permutation command exits with status 1. The synthetic tests also check
that duplicate and missing tuples are listed by name.

## Verification

```sh
python3 tools/xmem-replay-parity.test.py
```

All three tests passed.
