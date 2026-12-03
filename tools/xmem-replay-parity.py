#!/usr/bin/env python3
"""Check applied one-page or scatter replay maps against a raw XMem JSONL trace."""

import argparse
import json
import sys
from collections import Counter
from itertools import zip_longest


SCATTER_FUNCTIONS = (
    "XMemMapPhysicalPagesScatter",
    "XMemScatterEmbeddedGPUMemory",
    "XMemSetDescriptorUpdateScatterInfo",
)
SCATTER_HEADER = "applied scatter map transcript (seq frame [VA trace-page]...):"
MAX_UNSIGNED = (1 << 64) - 1


def number(value):
    if isinstance(value, str):
        value = int(value, 16 if value.lower().startswith("0x") else 10)
    if type(value) is int and 0 <= value <= MAX_UNSIGNED:
        return value
    raise ValueError(f"invalid unsigned number: {value!r}")


def trace_rows(source):
    rows = []
    for line_number, line in enumerate(source, 1):
        if not line.strip():
            continue
        seq_context = None
        try:
            record = json.loads(line)
            if not isinstance(record, dict) or record.get("fn") != "XMemMapPhysicalPages":
                continue
            if "seq" in record:
                seq_context = record["seq"]
            count = number(record["n"])
            if count != 1:
                continue
            if "pages" not in record:
                raise ValueError("missing pages array")
            pages = record["pages"]
            if pages is None:
                continue
            if not isinstance(pages, list):
                raise ValueError("pages must be an array or null")
            if len(pages) != 1:
                raise ValueError("n=1 requires exactly one page")
            rows.append((number(record["seq"]), number(record["frame"]),
                         number(record["address"]), number(pages[0])))
        except (KeyError, TypeError, ValueError) as error:
            location = f"trace line {line_number}"
            if seq_context is not None:
                location += f": seq={seq_context}"
            raise ValueError(f"{location}: {error}") from error
    return rows


def transcript_rows(source):
    rows = []
    in_transcript = False
    for line_number, line in enumerate(source, 1):
        text = line.strip()
        if text.startswith("applied one-page map transcript"):
            in_transcript = True
            continue
        if not in_transcript or not text:
            continue
        if text == SCATTER_HEADER:
            break
        fields = text.split()
        if len(fields) != 4:
            raise ValueError(f"transcript line {line_number}: expected seq frame VA trace-page")
        try:
            rows.append(tuple(number(field) for field in fields))
        except ValueError as error:
            raise ValueError(f"transcript line {line_number}: {error}") from error
    if not in_transcript:
        raise ValueError("transcript is missing the applied one-page map section")
    return rows


def describe(row):
    seq, frame, address, page = row
    return f"seq={seq} frame={frame} VA=0x{address:x} trace-page={page}"


def check(expected, actual, output):
    if expected == actual:
        print(f"parity: {len(expected)} applied one-page map rows", file=output)
        return True
    divergence = next(
        (index, left, right)
        for index, (left, right) in enumerate(zip(expected, actual))
        if left != right
    ) if any(left != right for left, right in zip(expected, actual)) else None
    if divergence:
        index, left, right = divergence
        print(f"first divergence at row {index + 1}: expected {describe(left)}; "
              f"actual {describe(right)}", file=output)
    elif len(expected) > len(actual):
        print(f"first divergence at row {len(actual) + 1}: expected "
              f"{describe(expected[len(actual)])}; actual <missing>", file=output)
    else:
        print(f"first divergence at row {len(expected) + 1}: expected <end>; "
              f"actual {describe(actual[len(expected)])}", file=output)

    expected_counts, actual_counts = Counter(expected), Counter(actual)
    for row, count in expected_counts.items():
        absent = count - actual_counts[row]
        if absent > 0:
            print(f"missing ({absent}): {describe(row)}", file=output)
    for row, count in actual_counts.items():
        surplus = count - expected_counts[row]
        if surplus > 0:
            print(f"extra ({surplus}): {describe(row)}", file=output)
    return False


def scatter_trace_calls(source):
    calls = []
    for line_number, line in enumerate(source, 1):
        if not line.strip():
            continue
        try:
            record = json.loads(line)
            if not isinstance(record, dict) or record.get("fn") not in SCATTER_FUNCTIONS:
                continue
            seq, frame, count = (number(record[key]) for key in ("seq", "frame", "n"))
            addresses = record.get("addresses", record.get("address"))
            pages = record["pages"]
            if not isinstance(addresses, list) or len(addresses) != count:
                raise ValueError(f"scatter seq={seq}: n must match the address array length")
            if pages is None:
                pages = [0] * count
            if not isinstance(pages, list) or len(pages) != count:
                raise ValueError(f"scatter seq={seq}: n must match the page array length")
            entries = [(number(address), 0 if page is None else number(page))
                       for address, page in zip(addresses, pages)]
            calls.append((seq, frame, entries))
        except (KeyError, TypeError, ValueError) as error:
            raise ValueError(f"trace line {line_number}: {error}") from error
    return calls


def scatter_transcript_calls(source):
    calls = []
    in_transcript = False
    for line_number, line in enumerate(source, 1):
        text = line.strip()
        if text == SCATTER_HEADER:
            in_transcript = True
            continue
        if not in_transcript or not text:
            continue
        fields = text.split()
        if len(fields) < 2 or len(fields) % 2:
            raise ValueError(f"transcript line {line_number}: expected seq frame [VA trace-page]...")
        try:
            seq, frame, *pairs = map(number, fields)
            calls.append((seq, frame, list(zip(pairs[::2], pairs[1::2]))))
        except ValueError as error:
            raise ValueError(f"transcript line {line_number}: {error}") from error
    if not in_transcript:
        raise ValueError("transcript is missing the applied scatter map section")
    return calls


def describe_scatter_counts(calls):
    boot = sum(frame == 0 for _, frame, _ in calls)
    nonzero = sum(page != 0 for _, _, entries in calls for _, page in entries)
    zero = sum(len(entries) for _, _, entries in calls) - nonzero
    return (f"{len(calls)} scatter calls ({boot} boot, {len(calls) - boot} world); "
            f"{nonzero} non-zero entries, {zero} zero/unmap entries")


def describe_scatter_call(call):
    seq, frame, _ = call
    return f"seq={seq} frame={frame}"


def describe_scatter_entry(entry, absent):
    if entry is None:
        return absent
    address, page = entry
    return f"VA=0x{address:x} trace-page={page}"


def check_scatter(expected, actual, output):
    print(f"trace: {describe_scatter_counts(expected)}", file=output)
    print(f"replay: {describe_scatter_counts(actual)}", file=output)
    if expected == actual:
        print(f"parity: {len(expected)} applied scatter calls", file=output)
        return True
    for call_index, (left, right) in enumerate(zip_longest(expected, actual), 1):
        if left == right:
            continue
        call = f"scatter call {call_index}"
        left_id = describe_scatter_call(left) if left is not None else "<end>"
        right_id = describe_scatter_call(right) if right is not None else "<missing>"
        if left_id != right_id:
            print(f"{call}: expected {left_id}; actual {right_id}", file=output)
        left_entries = left[2] if left is not None else ()
        right_entries = right[2] if right is not None else ()
        entries = zip_longest(left_entries, right_entries)
        for entry_index, (left_entry, right_entry) in enumerate(entries, 1):
            if left_entry != right_entry:
                where = left_id if left is not None else right_id
                print(f"{call} ({where}), entry {entry_index}: "
                      f"expected {describe_scatter_entry(left_entry, '<end>')}; "
                      f"actual {describe_scatter_entry(right_entry, '<missing>')}", file=output)
                break
    return False


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trace", help="raw XMem JSONL trace")
    parser.add_argument("transcript", help="one-page replay --transcript output, or a scatter transcript")
    parser.add_argument("--scatter", action="store_true",
                        help="check the applied scatter map transcript instead")
    args = parser.parse_args()
    try:
        if args.scatter:
            with open(args.trace, encoding="utf-8") as source:
                expected = scatter_trace_calls(source)
            with open(args.transcript, encoding="utf-8") as source:
                actual = scatter_transcript_calls(source)
            return 0 if check_scatter(expected, actual, sys.stdout) else 1
        with open(args.trace, encoding="utf-8") as source:
            expected = trace_rows(source)
        with open(args.transcript, encoding="utf-8") as source:
            actual = transcript_rows(source)
        return 0 if check(expected, actual, sys.stdout) else 1
    except (OSError, ValueError) as error:
        parser.exit(2, f"{error}\n")


if __name__ == "__main__":
    sys.exit(main())
