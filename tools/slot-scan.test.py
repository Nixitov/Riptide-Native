"""Offline CLI test for slot-scan.py."""

import importlib.util
import struct
import tempfile
import unittest
from pathlib import Path

from pe_test_fixture import run_tool, write_pe_fixture


def load_slot_scan():
    path = Path(__file__).resolve().with_name("slot-scan.py")
    spec = importlib.util.spec_from_file_location("slot_scan", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def write_multi_slot_fixture(directory: Path) -> Path:
    """Add four console-slot calls to the shared synthetic PE fixture."""
    fixture = write_pe_fixture(directory)
    image = bytearray(fixture.read_bytes())
    text_offset = 0x400
    image[text_offset + 0x1B:text_offset + 0x60] = b"\xcc" * (0x60 - 0x1B)
    for offset, displacement in ((0x20, 0x40), (0x30, 0x2B0), (0x40, 0x470), (0x50, 0x318)):
        image[text_offset + offset:text_offset + offset + 6] = (
            b"\xff\x90" + struct.pack("<I", displacement)
        )
    # Extend the single RUNTIME_FUNCTION over the new calls.
    image[0x604:0x608] = struct.pack("<I", 0x2080)
    fixture.write_bytes(image)
    return fixture


def write_zero_slot_fixture(directory: Path) -> Path:
    """Add slot 0 plus stack and RIP calls that must stay ambiguous."""
    fixture = write_pe_fixture(directory)
    image = bytearray(fixture.read_bytes())
    text_offset = 0x400
    image[text_offset + 0x1B:text_offset + 0x50] = b"\xcc" * (0x50 - 0x1B)
    image[text_offset + 0x20:text_offset + 0x22] = b"\xff\x10"
    image[text_offset + 0x28:text_offset + 0x2B] = b"\xff\x55\x10"
    image[text_offset + 0x30:text_offset + 0x36] = b"\xff\x15\x00\x00\x00\x00"
    image[0x604:0x608] = struct.pack("<I", 0x2040)
    fixture.write_bytes(image)
    return fixture


def write_loader_fixture(directory: Path) -> Path:
    loader = directory / "d3d12_xs.rs"
    loader.write_text(
        """
missing_device!(create_stream, "Device.CreateStream");

/// Console device slot 57 (`0x1c8`): `CreateGraphicsPipelineStateX`.
fn create_graphics_pipeline_state_x() -> i32 {
    note_missing_hr("Device.CreateGraphicsPipelineStateX", E_NOTIMPL);
    E_NOTIMPL
}

fn create_queue() -> i32 {
    S_OK
}

fn list_ignored_state() -> i32 {
    S_OK
}

fn device_vtable() -> &'static DeviceVTable {
    let mut table = [0; 160];
    table[8] = create_queue as *const () as usize;
    table[57] = create_graphics_pipeline_state_x as *const () as usize;
    table[86] = create_stream as *const () as usize;
    table[142] = list_ignored_state as *const () as usize;
    DeviceVTable(table)
}
""",
        encoding="utf-8",
    )
    return loader


class SlotScanTest(unittest.TestCase):
    def test_counts_the_selected_console_slot_and_names_the_caller(self):
        with tempfile.TemporaryDirectory() as directory:
            fixture = write_pe_fixture(Path(directory))
            report = run_tool("slot-scan.py", "--exe", fixture, "--slot", "0x1c8", "--top", "5")

        self.assertIn("functions: 1; text: 0.0 MB", report)
        self.assertIn("      1  [0x1c8]", report)
        self.assertIn(
            "  [0x1c8]     1 static sites  callers=['0x200b']",
            report,
        )

    def test_a_slot_with_no_sites_reports_zero(self):
        with tempfile.TemporaryDirectory() as directory:
            fixture = write_pe_fixture(Path(directory))
            report = run_tool("slot-scan.py", "--exe", fixture, "--slot", "0x2b0", "--top", "5")

        self.assertIn("  [0x2b0]     0 static sites  callers=[]", report)

    def test_all_table_joins_loader_status_and_keeps_the_anchors(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            fixture = write_multi_slot_fixture(root)
            loader = write_loader_fixture(root)
            report = run_tool(
                "slot-scan.py",
                "--all",
                "--table",
                "--top",
                "2",
                "--loader",
                loader,
                fixture,
            )

        self.assertIn("anchors: 0x1c8=57, 0x2b0=86, 0x470=142", report)
        self.assertIn("| 8 | 0x40 | 1 | implemented | device | create_queue |", report)
        self.assertIn(
            "| 57 | 0x1c8 | 1 | named missing | device | CreateGraphicsPipelineStateX | 0x200b |",
            report,
        )
        self.assertIn(
            "| 86 | 0x2b0 | 1 | named missing | device | Device.CreateStream |",
            report,
        )
        self.assertIn(
            "| 142 | 0x470 | 1 | implemented | device | list_ignored_state |",
            report,
        )
        self.assertIn(
            "slot status: implemented=2 named missing=2 not in table=1", report
        )

    def test_all_without_table_rank_prints_the_markdown_table(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            fixture = write_multi_slot_fixture(root)
            loader = write_loader_fixture(root)
            report = run_tool(
                "slot-scan.py", "--all", "--top", "5", "--loader", loader, str(fixture)
            )

        self.assertIn(
            "| rank | slot | displacement | call sites | loader status | loader table | method | top caller RVAs |",
            report,
        )
        self.assertIn("| 99 | 0x318 | 1 | not in table | - | - |", report)

    def test_a_displacement_that_is_not_a_slot_is_reported_not_guessed(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            fixture = write_pe_fixture(root)
            image = bytearray(fixture.read_bytes())
            image[0x400 + 0x1B:0x400 + 0x30] = b"\xcc" * (0x30 - 0x1B)
            image[0x400 + 0x20:0x400 + 0x26] = b"\xff\x90\x14\x00\x00\x00"
            image[0x604:0x608] = struct.pack("<I", 0x2040)
            fixture.write_bytes(image)
            loader = write_loader_fixture(root)
            report = run_tool(
                "slot-scan.py", "--all", "--top", "5", "--loader", loader, fixture
            )

        self.assertIn("ambiguous: 1 displacements", report)
        self.assertIn("0x14", report)
        self.assertNotIn("| 2 | 0x10 |", report)

    def test_table_flag_alone_emits_the_ranked_table(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            fixture = write_multi_slot_fixture(root)
            loader = write_loader_fixture(root)
            report = run_tool(
                "slot-scan.py", "--table", "--top", "3", "--loader", loader, fixture
            )

        self.assertIn("| rank | slot | displacement | call sites |", report)
        self.assertIn("| 57 | 0x1c8 | 1 | named missing |", report)
        self.assertIn("| 142 | 0x470 | 1 | implemented |", report)

    def test_slot_zero_is_counted_and_stack_or_rip_calls_stay_ambiguous(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            fixture = write_zero_slot_fixture(root)
            loader = root / "loader.rs"
            loader.write_text(
                """
fn device_query() -> i32 {
    S_OK
}

fn device_vtable() -> &'static DeviceVTable {
    let mut table = [0; 160];
    table[0] = device_query as *const () as usize;
    DeviceVTable(table)
}
""",
                encoding="utf-8",
            )
            report = run_tool(
                "slot-scan.py", "--all", "--top", "5", "--loader", loader, fixture
            )

        self.assertIn(
            "| 0 | 0x0 | 1 | implemented | device | device_query | 0x2020 |",
            report,
        )
        self.assertIn("ambiguous: 2 displacements", report)
        self.assertIn("[rbp + 0x10]", report)
        self.assertIn("rip", report)

    def test_call_operand_rejects_absolute_negative_and_indexed_memory(self):
        scan = load_slot_scan()

        self.assertEqual(scan.call_operand("qword ptr [rax]"), ("rax", 0))
        self.assertEqual(scan.call_operand("qword ptr [rax + 0x8]"), ("rax + 0x8", 8))
        self.assertIsNone(scan.call_operand("qword ptr [0x1234]")[1])
        self.assertIsNone(scan.call_operand("qword ptr [rax + rcx*8 + 0x10]")[1])
        self.assertEqual(scan.call_operand("qword ptr [rax - 0x8]"), ("rax - 0x8", -8))

    def test_loader_parser_reads_missing_list_macros_and_lifetimes(self):
        with tempfile.TemporaryDirectory() as directory:
            loader = Path(directory) / "loader.rs"
            loader.write_text(
                """
missing_list!(list_end_query, "List.EndQuery");

fn lifetime_stub() -> i32 {
    let name: &'static str = "x";
    note_missing(name);
    E_NOTIMPL
}

fn device_query() -> i32 {
    S_OK
}

fn device_vtable() -> &'static DeviceVTable {
    let mut table = [0; 160];
    table[0] = device_query as *const () as usize;
    table[77] = lifetime_stub as *const () as usize;
    DeviceVTable(table)
}

fn list_vtable() -> &'static ListVTable {
    let mut table = [0; 160];
    table[29] = list_end_query as *const () as usize;
    ListVTable(table)
}
""",
                encoding="utf-8",
            )
            rows = load_slot_scan().loader_slots(loader)

        self.assertEqual(rows[0]["status"], "implemented")
        self.assertEqual(rows[29]["status"], "named missing")
        self.assertEqual(rows[29]["method"], "List.EndQuery")
        self.assertEqual(rows[77]["status"], "named missing")


if __name__ == "__main__":
    unittest.main()
