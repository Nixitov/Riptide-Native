#!/usr/bin/env python3
"""Fail when the Python tool constant tables drift from the Rust sources.

The Python tables stay the input under test: this file imports
tools/measurement-log.py and tools/memory-report.py instead of carrying a
third copy of the values. The Rust side is parsed from the source at run time.
"""

import ast
import importlib.util
from pathlib import Path
import re
import sys


ROOT = Path(__file__).resolve().parents[1]
MEASUREMENT_LOG = ROOT / "tools/measurement-log.py"
MEMORY_REPORT = ROOT / "tools/memory-report.py"
PRESENT_STATS = ROOT / "crates/riptide-render/src/present_stats.rs"
BUDGET = ROOT / "crates/riptide-mem/src/budget.rs"
ADDRESS = ROOT / "crates/riptide-mem/src/address.rs"

U64_MAX = (1 << 64) - 1
_TOOLS = {}


class DriftError(Exception):
    """A source could not be read or parsed for a constant group."""


class Check:
    __slots__ = ("label", "python_value", "rust_value", "python_ref", "rust_ref")

    def __init__(self, label, python_value, rust_value, python_ref, rust_ref):
        self.label = label
        self.python_value = python_value
        self.rust_value = rust_value
        self.python_ref = python_ref
        self.rust_ref = rust_ref


def _display(path):
    try:
        return path.relative_to(ROOT).as_posix()
    except ValueError:
        return str(path)


def _read(path):
    try:
        return path.read_text(encoding="utf-8")
    except OSError as exc:
        raise DriftError(f"cannot read {_display(path)}: {exc}") from exc


def _line_of(text, offset):
    return text.count("\n", 0, offset) + 1


def _constant_ref(path, name):
    text = _read(path)
    match = re.search(rf"^{re.escape(name)}\s*=", text, re.M)
    if match is None:
        raise DriftError(f"{_display(path)}: cannot find {name}")
    return f"{_display(path)}:{_line_of(text, match.start())}"


def _load_tool(path):
    if path in _TOOLS:
        return _TOOLS[path]
    name = "schema_drift_" + re.sub(r"\W", "_", path.stem)
    spec = importlib.util.spec_from_file_location(name, path)
    if spec is None or spec.loader is None:
        raise DriftError(f"cannot load {_display(path)}")
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    try:
        spec.loader.exec_module(module)
    except Exception as exc:
        raise DriftError(f"cannot load {_display(path)}: {exc}") from exc
    _TOOLS[path] = module
    return module


def _eval_rust_int(expression, constants):
    """Evaluate the integer subset used by the Rust const tables."""
    text = expression.strip()
    text = re.sub(r"(?<=\d)_(?=\d)", "", text)
    text = re.sub(r"(?<=\d)_(?:u64|usize)\b", "", text)
    text = re.sub(r"\bu64::MAX\b", str(U64_MAX), text)
    try:
        tree = ast.parse(text, mode="eval")
    except SyntaxError as exc:
        raise DriftError(f"cannot parse Rust integer expression {expression.strip()!r}") from exc

    operators = {
        ast.Add: lambda a, b: a + b,
        ast.Sub: lambda a, b: a - b,
        ast.Mult: lambda a, b: a * b,
        ast.Div: lambda a, b: a // b,
        ast.FloorDiv: lambda a, b: a // b,
        ast.Mod: lambda a, b: a % b,
        ast.LShift: lambda a, b: a << b,
        ast.RShift: lambda a, b: a >> b,
        ast.BitOr: lambda a, b: a | b,
        ast.BitAnd: lambda a, b: a & b,
    }

    def evaluate(node):
        if isinstance(node, ast.Expression):
            return evaluate(node.body)
        if isinstance(node, ast.Constant) and type(node.value) is int:
            return node.value
        if isinstance(node, ast.Name):
            if node.id in constants:
                return constants[node.id]
            raise DriftError(f"unknown Rust constant {node.id!r}")
        if isinstance(node, ast.UnaryOp) and isinstance(node.op, (ast.UAdd, ast.USub)):
            value = evaluate(node.operand)
            return value if isinstance(node.op, ast.UAdd) else -value
        if isinstance(node, ast.BinOp) and type(node.op) in operators:
            try:
                return operators[type(node.op)](evaluate(node.left), evaluate(node.right))
            except (ZeroDivisionError, ValueError) as exc:
                raise DriftError(f"cannot evaluate Rust integer expression {expression.strip()!r}") from exc
        raise DriftError(f"unsupported Rust integer expression {expression.strip()!r}")

    return evaluate(tree)


def _array_values(source, name):
    match = re.search(
        rf"\bconst\s+{re.escape(name)}\s*:\s*\[\s*u64\s*;\s*(?P<len>[0-9]+)\s*\]"
        rf"\s*=\s*\[(?P<body>[^\]]*)\]\s*;",
        source,
    )
    if match is None:
        raise DriftError(f"cannot find const {name} in {_display(PRESENT_STATS)}")
    values = [
        _eval_rust_int(item, {})
        for item in match.group("body").split(",")
        if item.strip()
    ]
    declared = int(match.group("len"))
    if declared != len(values):
        raise DriftError(f"{name} declares {declared} values but lists {len(values)}")
    return values, match.start()


def _u64_constants(source, path):
    pattern = re.compile(r"\bpub const\s+([A-Z][A-Z0-9_]*)\s*:\s*u64\s*=\s*([^;]+);")
    pending = [(m.group(1), m.group(2), m.start()) for m in pattern.finditer(source)]
    constants = {}
    offsets = {}
    while pending:
        rest = []
        for name, expression, offset in pending:
            try:
                constants[name] = _eval_rust_int(expression, constants)
            except DriftError:
                rest.append((name, expression, offset))
            else:
                offsets[name] = offset
        if len(rest) == len(pending):
            name, expression, _ = rest[0]
            raise DriftError(f"{_display(path)}: cannot evaluate {name} = {expression.strip()}")
        pending = rest
    return constants, offsets


def _function_body(source, name, path):
    signature = re.search(rf"\bpub const fn\s+{re.escape(name)}\s*\(\)\s*->\s*Self\s*", source)
    if signature is None:
        raise DriftError(f"cannot find {name} in {_display(path)}")
    start = source.find("{", signature.end())
    if start < 0:
        raise DriftError(f"cannot find the body of {name} in {_display(path)}")
    depth = 0
    for offset in range(start, len(source)):
        if source[offset] == "{":
            depth += 1
        elif source[offset] == "}":
            depth -= 1
            if depth == 0:
                return source[start + 1:offset], start + 1, signature.start()
    raise DriftError(f"unbalanced body for {name} in {_display(path)}")


def _budget_fields(source, name, constants):
    body, body_start, function_offset = _function_body(source, name, BUDGET)
    fields = {}
    offsets = {}
    for match in re.finditer(r"\b([a-z_][a-z0-9_]*)\s*:\s*([^,\n]+),", body):
        field = match.group(1)
        if field == "profile":
            continue
        fields[field] = _eval_rust_int(match.group(2), constants)
        offsets[field] = body_start + match.start(2)
    if not fields:
        raise DriftError(f"cannot find budget fields in {name}")
    return fields, offsets, function_offset


def _histogram_checks():
    tool = _load_tool(MEASUREMENT_LOG)
    source = _read(PRESENT_STATS)
    rust_values, offset = _array_values(source, "HISTOGRAM_EDGES_NS")
    python_values = tuple(tool.HISTOGRAM_EDGES_NS)
    python_ref = _constant_ref(MEASUREMENT_LOG, "HISTOGRAM_EDGES_NS")
    rust_ref = f"{_display(PRESENT_STATS)}:{_line_of(source, offset)}"
    checks = []
    if len(python_values) != len(rust_values):
        checks.append(Check("length", len(python_values), len(rust_values), python_ref, rust_ref))
    for index, (python_value, rust_value) in enumerate(zip(python_values, rust_values)):
        checks.append(Check(
            f"HISTOGRAM_EDGES_NS[{index}]",
            python_value,
            rust_value,
            python_ref,
            rust_ref,
        ))
    return checks


def _budget_checks():
    tool = _load_tool(MEMORY_REPORT)
    source = _read(BUDGET)
    rust_constants, _ = _u64_constants(_read(ADDRESS), ADDRESS)
    resources = tuple(tool.RESOURCES)
    python_ref = _constant_ref(MEMORY_REPORT, "PROFILE_CAPS")
    checks = []
    for function, profile in (("default_profile", "Default"), ("low_memory", "LowMemory")):
        fields, field_offsets, function_offset = _budget_fields(source, function, rust_constants)
        rust_names = tuple(fields)
        function_ref = f"{_display(BUDGET)}:{_line_of(source, function_offset)}"
        if resources != rust_names:
            checks.append(Check(
                f"{profile} resource order",
                resources,
                rust_names,
                python_ref,
                function_ref,
            ))
        caps = tool.PROFILE_CAPS.get(profile)
        if caps is None:
            checks.append(Check(f"{profile} caps", "missing", "present", python_ref, function_ref))
            continue
        caps = tuple(caps)
        if len(caps) != len(rust_names):
            checks.append(Check(
                f"{profile} resource count",
                len(caps),
                len(rust_names),
                python_ref,
                function_ref,
            ))
        for index, name in enumerate(resources):
            python_value = caps[index] if index < len(caps) else "missing"
            rust_ref = (
                f"{_display(BUDGET)}:{_line_of(source, field_offsets[name])}"
                if name in field_offsets else function_ref
            )
            checks.append(Check(
                f"{profile}.{name}",
                python_value,
                fields.get(name, "missing"),
                python_ref,
                rust_ref,
            ))
    return checks


def _address_checks():
    tool = _load_tool(MEMORY_REPORT)
    source = _read(ADDRESS)
    constants, offsets = _u64_constants(source, ADDRESS)
    if "MAX_PAGE_INDEX" not in constants:
        raise DriftError(f"{_display(ADDRESS)}: cannot find MAX_PAGE_INDEX")
    python_ref = _constant_ref(MEMORY_REPORT, "DIRECTORY_ENTRIES")
    rust_ref = f"{_display(ADDRESS)}:{_line_of(source, offsets['MAX_PAGE_INDEX'])}"
    return [Check(
        "DIRECTORY_ENTRIES vs MAX_PAGE_INDEX",
        tool.DIRECTORY_ENTRIES,
        constants["MAX_PAGE_INDEX"],
        python_ref,
        rust_ref,
    )]


def _refs(checks):
    seen = []
    for check in checks:
        for ref in (check.python_ref, check.rust_ref):
            if ref not in seen:
                seen.append(ref)
    return seen


def main():
    groups = (
        ("present-stats histogram edges", _histogram_checks),
        ("memory budget caps", _budget_checks),
        ("memory address constants", _address_checks),
    )
    passed = 0
    failed = 0
    for name, build in groups:
        try:
            checks = build()
        except DriftError as exc:
            failed += 1
            print(f"FAIL {name}: {exc}")
            continue
        mismatches = [
            check for check in checks
            if check.python_value != check.rust_value
        ]
        if not mismatches:
            passed += 1
            print(f"PASS {name}: {len(checks)} value(s) match ({', '.join(_refs(checks))})")
            continue
        failed += 1
        for check in mismatches:
            print(
                f"FAIL {name}: {check.label}: "
                f"{check.python_ref}={check.python_value} != "
                f"{check.rust_ref}={check.rust_value}"
            )
    print(f"schema-drift: {passed + failed} constant group(s): {passed} passed, {failed} failed")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
