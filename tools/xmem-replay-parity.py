#!/usr/bin/env python3
"""Check applied one-page replay maps against a raw XMem JSONL trace."""

import argparse
import json
import sys
from collections import Counter


def number(value):
    if isinstance(value, str):
        return int(value, 16 if value.lower().startswith("0x") else 10)
    if type(value) is int and value >= 0:
        return value
    raise ValueError(f"invalid unsigned number: {value!r}")


def trace_rows(source):
    rows = []
    for line_number, line in enumerate(source, 1):
        if not line.strip():
            continue
        try:
            record = json.loads(line)
            if not isinstance(record, dict) or record.get("fn") != "XMemMapPhysicalPages":
                continue
            pages = record.get("pages")
            if number(record["n"]) != 1 or not isinstance(pages, list) or len(pages) != 1:
                continue
            rows.append((number(record["seq"]), number(record["frame"]),
                         number(record["address"]), number(pages[0])))
        except (KeyError, TypeError, ValueError) as error:
            raise ValueError(f"trace line {line_number}: {error}") from error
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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trace", help="raw XMem JSONL trace")
    parser.add_argument("transcript", help="replay --transcript output")
    args = parser.parse_args()
    try:
        with open(args.trace, encoding="utf-8") as source:
            expected = trace_rows(source)
        with open(args.transcript, encoding="utf-8") as source:
            actual = transcript_rows(source)
        return 0 if check(expected, actual, sys.stdout) else 1
    except (OSError, ValueError) as error:
        parser.exit(2, f"{error}\n")


if __name__ == "__main__":
    sys.exit(main())
