command: python tools/slot-scan.py --all --top 40 <title.exe> && python tools/slot-scan.test.py
date: 2026-12-04
host: Windows 11; Python 3.14.5; pefile 2024.8.26; capstone 5.0.9; no GPU; no title launch; title read outside the repository
result: `--all` ranks 160 console slot candidates, joins 66 loader vtable entries, keeps the three anchors at 57/86/142, and reports 5342 ambiguous displacements without guessing a slot.
title: Console slot call-site scan (#750, claim #784)

# Console slot call-site scan (#750, claim #784)

`tools/slot-scan.py` now scans every indirect-call displacement and treats a
displacement as a console slot candidate only when it is 8-aligned and inside
the 160-slot console vtable range. Each candidate is joined to the loader
vtables: implemented, named missing, or not in table. The device and list
tables take precedence when several objects share a slot number. The three
anchors `0x1c8=57`, `0x2b0=86` and `0x470=142` are always shown, even when
their rank is below the top 40.

Slot 0 is included: a zero-displacement call such as `call [rax]` is the
QueryInterface slot. Stack-frame and RIP-relative operands, negative
displacements, indexed operands, and non-8-aligned displacements are reported
as ambiguous and never assigned a slot. This is the stop condition: the scanner
does not guess the object behind a register.

## Command

```text
python tools/slot-scan.py --all --top 40 <title.exe>
```

The title path is a runtime argument outside the repository. No title bytes or
title sections are written here; this note records only aggregate counts and
the caller RVAs listed below.

## Output summary

```text
functions: 299257; text: 99.9 MB
loader: 66 vtable slots joined from crates/riptide-loader/src/hle/d3d12_xs.rs
anchors: 0x1c8=57, 0x2b0=86, 0x470=142
console slots: 160 candidates; slot status: implemented=57 named missing=9 not in table=94
ambiguous: 5342 displacements (not an 8-aligned console slot, or a stack/RIP/indexed operand; no slot guessed)
```

The anchor rows are:

| rank | slot | displacement | call sites | loader status | loader table | method | first caller RVA |
| ---: | ---: | ---: | ---: | --- | --- | --- | --- |
| 54 | 57 | 0x1c8 | 186 | named missing | device | CreateGraphicsPipelineStateX | 0x877f8 |
| 104 | 86 | 0x2b0 | 37 | implemented | device | CreateStream | 0x2b8131 |
| 31 | 142 | 0x470 | 438 | implemented | list | OMSetSampleMaskX | 0xd0d9 |

The five largest call-site counts are slot 0 `0x0` (11,736, device
`device_query`), slot 1 `0x8` (9,534, device `device_add_ref`), slot 2 `0x10`
(6,500, device `device_release`), slot 10 `0x50` (4,219, list `list_reset`), and
slot 3 `0x18` (3,830, not in table).

All three loader statuses occur in the table: implemented (slot 8 `0x40`,
device `create_command_queue`), named missing (slot 12 `0x60`, device
`Device.CreateCommandList`), and not in table (slot 3 `0x18`). The ambiguous
count includes stack and RIP operands such as `[rsp + 0xf0]` and non-slot
offsets such as `0x81`; they are reported with their top caller RVAs but never
assigned a slot.

## Loader join

The join parses the vtable constructors in
`crates/riptide-loader/src/hle/d3d12_xs.rs`, resolves local and `pc::*`
constants, and reads the loader's own `missing_device!` and `missing_list!`
labels. A handler with `note_missing` and no success marker is named missing; a
handler that forwards to the host or returns a status path is implemented; an
unassigned slot with no name is not in table. The Rust body scan ignores
lifetimes such as `&'static str`, so a lifetime is not mistaken for a char
literal and the body is still classified. The loader source is read-only and is
not modified.

## Tests

```text
$ python tools/slot-scan.test.py
.........
----------------------------------------------------------------------
Ran 9 tests in 1.042s

OK
```

The synthetic PE fixture carries slot calls for `0x0`, `0x40`, `0x1c8`,
`0x2b0`, `0x470` and `0x318`, plus stack and RIP calls that must stay
ambiguous. A small loader fixture supplies two implemented slots, two
named-missing slots (one through `missing_list!`) and one not-in-table slot. The
anchor test asks for top 2 and still finds rows 57, 86 and 142. A separate
fixture puts a call at `0x14` and asserts that it is reported as ambiguous, not
guessed and not shown as slot 2. A `--table`-only test checks the same table
without `--all`. The parser test puts a lifetime inside a handler body and
asserts that the handler is still named missing.

`python tools/slot-scan.test.py` is the acceptance test. The remaining
`tools/*.test.py` loop has three unrelated Windows-only path failures
(`capture-reference.test.py`, `tls-boundary-check.test.py`, and
`visual-regressions.test.py`) that reproduce on this host and are outside this
slice; Linux CI runs the same loop.
