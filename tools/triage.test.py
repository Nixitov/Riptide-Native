"""Self-tests for tools/triage.py. Run with python3 tools/triage.test.py."""

import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

_TOOLS = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location("triage", os.path.join(_TOOLS, "triage.py"))
_mod = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_mod)

CLEAN = """\
D3D12-DEVICE mode=real feature=12_0
D3D12-QUEUE created kind=0 (DIRECT)
D3D12-PSO compute object=0x1 root=0x2 bytes=100
D3D12-STREAM after close: lists=581 calls=591 draws=0 dispatches=0 copies=0
"""

NOT_IMPLEMENTED = """\
D3D12-DEVICE mode=real feature=12_0
D3D12-PSO compute object=0x1 root=0x2 bytes=100
MISSING-D3D12 Device.Unknown from game.exe+0x123 -> E_NOTIMPL
"""

REMOVAL = """\
D3D12-DEVICE mode=real feature=12_0
BEHAVIOR call #1 Device.A hr=0x0
BEHAVIOR call #2 Device.B hr=0x0
BEHAVIOR call #3 Device.C hr=0x0
BEHAVIOR call #4 Device.D hr=0x0
BEHAVIOR call #5 Device.E hr=0x0
BEHAVIOR call #6 Device.F hr=0x0
DEVICE-REMOVED first=true label=Device.G reason=0x887a0001
BEHAVIOR call #7 Device.H hr=0x0
BREAKPOINT rip=0x7ffe00001234 game.exe+0x1234
"""

MINIMAL = "a line that is not a loader event\n"

# Run 214: the real wall harness log shapes. The removal transition is the first
# removal; the later CreatePlacedResourceX miss is a consequence.
RUN_214 = """\
D3D12-DEVICE mode=real feature=12_0
D3D12-PSO graphics object=0x100 root=0x200 vs=3532 ps=3829 rtv=87 targets=1 topology=Triangle
D3D12-PSO compute object=0x300 root=0x400 cs=0x500 bytes=38248 node_mask=0 flags=0x0
SHADER-TRANSLATED original=1264 dxil=2680 stage=Cs user_data_dwords=8 root=0x1fafba8e9a0 node_mask=1 flags=0x0 blake3=40f2f9ed6d702c11
SHADER-PREPARE native console shader: native container aaaa is not in the translation pack: pipeline aaaa
DEVICE-REMOVED-TRANSITION first=true seq=1 label=Device.CreateShaderResourceView tid=21056 before=0x00000000 after=0x887a0001 (DXGI_ERROR_INVALID_CALL)
BREAKPOINT rip=0x7ff8ca862834 game_scarlett_master.exe+0xcc2834
MISSING-CALL D3D12!CreatePlacedResourceX from game_scarlett_master.exe+0x2474606 -> E_NOTIMPL
BEHAVIOR call #15 CreatePlacedResourceX hr=0xffffffff80004001 backing host CreateCommittedResource failed va=0xdb07f0000
"""

# Run 124: the terminal event is a title _com_error E_OUTOFMEMORY, not the
# earlier MISSING-D3D12 E_NOTIMPL lines. Record fields follow the logger in
# crates/riptide-loader/examples/run.rs:356-409. The frame images are the exact
# ones in the cited run-124 record; object, throw_info, and the Breakpad RIP
# are synthetic fixture addresses. The BEHAVIOR lines after BREAKPOINT are the
# dump_behavior() output, not HLE calls.
RUN_124 = """\
D3D12-DEVICE mode=real feature=12_0
D3D12-QUEUE created kind=0 (DIRECT)
D3D12-PSO graphics object=0x100 root=0x200 vs=3532 ps=3829 rtv=87 targets=1 topology=Triangle
MISSING-D3D12 Device.Unknown from game_scarlett_master.exe+0x12b981e -> E_NOTIMPL
MISSING-D3D12 Device.CreateStream from game_scarlett_master.exe+0x2479a87 -> E_NOTIMPL
MISSING-CALL D3D12!CreatePlacedResourceX from game_scarlett_master.exe+0x2474606 -> E_NOTIMPL
D3D12-PSO compute failed hr=0x8007000e root=0x2516216f9c0 cs=0xa17d7cdb90 bytes=3484 magic=[44,58,42,43] (DXBC) blake3=7f61193d2c0e5f22 node_mask=1
CPP-THROW #0 at=D3D12Core.dll+0x2fb060 magic=0x19930520 object=0x1000 throw_info=0x2000
CPP-THROW type=Some(".?AV_com_error@@") pretty=Some("_com_error") image=Some("D3D12Core.dll+0x2fb060")
CPP-THROW words=[0x1cc8007000e, 0x0, 0x2, 0x1000, 0x2000, 0x0] first_module=Some("d3d12.dll")
CPP-THROW com_error hr=0x8007000e
CPP-THROW frame 0 run.exe+0x3747
CPP-THROW frame 1 d3d12.dll+0x187b
CPP-THROW frame 2 D3D12Core.dll+0x21980
CPP-THROW frame 3 D3D12Core.dll+0x7783
CPP-THROW frame 4 D3D12Core.dll+0xd896c
CPP-THROW frame 5 run.exe+0x92f44
CPP-THROW frame 6 run.exe+0x8d70f
BREAKPOINT rip=0x7ffe00001234 0x7ffe00001234
BEHAVIOR null_descriptors=0
BEHAVIOR vtable device=0x1 heap=0x2 resource=0x3 list=0x4 queue=0x5 fence=0x6 allocator=0x7
BEHAVIOR calls=4
BEHAVIOR call #0 Device.CreateStream hr=0x0
BEHAVIOR last4 #0 Device.CreateStream hr=0x0
"""

# Run 143u: the title reaches its terminate/report int3 at RVA 0x2219650
# after the allocation query; there is no HLE E_NOTIMPL before it. The RIP is
# the synthetic host address used by the other fixtures; the title RVA and the
# last HLE line are the values recorded in the 2026-12-03 evidence note. The
# BEHAVIOR lines after BREAKPOINT are the dump_behavior() output.
RUN_143U = """\
D3D12-DEVICE mode=real feature=12_0
D3D12-QUEUE created kind=0 (DIRECT)
D3D12-PSO graphics object=0x100 root=0x200 vs=3532 ps=3829 rtv=87 targets=1 topology=Triangle
D3D12-PSO graphics object=0x300 root=0x400 vs=0x500 ps=0x600 bytes=38248
D3D12-RESOURCE request va=0x10000000 dimension=1 width=4096 height=1
D3D12-ALLOC2 size=2490368 alignment=65536 dimension=3 width=960 height=540 format=42 layout=0x102 flags=0x300004
BREAKPOINT rip=0x7ff8cb2971fb game_scarlett_master.exe+0x2219650
BEHAVIOR null_descriptors=0
BEHAVIOR vtable device=0x1 heap=0x2 resource=0x3 list=0x4 queue=0x5 fence=0x6 allocator=0x7
BEHAVIOR calls=2
BEHAVIOR call #0 Device.CreateStream hr=0x0
BEHAVIOR last4 #0 Device.CreateStream hr=0x0
"""

# A caught _com_error followed by more HLE work is not terminal.
CAUGHT_THROW = """\
D3D12-DEVICE mode=real feature=12_0
CPP-THROW #0 at=D3D12Core.dll+0x2fb060 magic=0x19930520 object=0x1000 throw_info=0x2000
CPP-THROW type=Some(".?AV_com_error@@") pretty=Some("_com_error") image=Some("D3D12Core.dll+0x2fb060")
CPP-THROW com_error hr=0x80070057
CPP-THROW frame 0 run.exe+0x3747
D3D12-ALLOC2 size=2490368 alignment=65536 dimension=3 width=960 height=540 format=42 layout=0x102 flags=0x300004
"""

# D3D12-DEVICE QueryInterface is a runtime HLE call, not a startup summary.
QUERY_INTERFACE_AFTER_THROW = """\
D3D12-DEVICE mode=real feature=12_0
CPP-THROW #0 at=D3D12Core.dll+0x2fb060 magic=0x19930520 object=0x1000 throw_info=0x2000
CPP-THROW type=Some(".?AV_com_error@@") pretty=Some("_com_error") image=Some("D3D12Core.dll+0x2fb060")
CPP-THROW com_error hr=0x80070057
CPP-THROW frame 0 run.exe+0x3747
D3D12-DEVICE QueryInterface iid=00000000-0000-0000-0000-000000000000
"""

# Watch and descriptor samples are diagnostics, not HLE calls.
WATCH_AFTER_THROW = """\
D3D12-DEVICE mode=real feature=12_0
D3D12-ALLOC2 size=2490368 alignment=65536 dimension=3 width=960 height=540 format=42 layout=0x102 flags=0x300004
CPP-THROW #0 at=D3D12Core.dll+0x2fb060 magic=0x19930520 object=0x1000 throw_info=0x2000
CPP-THROW type=Some(".?AV_com_error@@") pretty=Some("_com_error") image=Some("D3D12Core.dll+0x2fb060")
CPP-THROW com_error hr=0x8007000e
CPP-THROW frame 0 run.exe+0x3747
RESOURCE-WATCH interval=1s watched=0 cpu_read_pages=0 cpu_write_pages=0 failures=0
DESC-INDEX-MAX watch va=0x1000 bytes=4096 logical=4096 stride=32 watched=false
"""

# BREAKPOINT rsi is the first non-BEHAVIOR line after the dump, so a later
# real BEHAVIOR call must be parsed again.
RESET_AFTER_DUMP = """\
D3D12-DEVICE mode=real feature=12_0
BREAKPOINT rip=0x7ffe00001234 0x7ffe00001234
BEHAVIOR null_descriptors=0
BEHAVIOR calls=1
BEHAVIOR call #0 Device.A hr=0x0
BREAKPOINT rsi=0x1 owner=unknown
BEHAVIOR call #9 Device.B hr=0x0
"""

# The dump's call history is a snapshot, not current HLE work.
DUMP_ONLY_NOTIMPL = """\
D3D12-DEVICE mode=real feature=12_0
BREAKPOINT rip=0x7ffe00001234 0x7ffe00001234
BEHAVIOR null_descriptors=0
BEHAVIOR calls=1
BEHAVIOR call #0 Device.A hr=0x80004001
BEHAVIOR last4 #0 Device.A hr=0x80004001
"""

# A terminal int3 after a real HLE E_NOTIMPL keeps the existing wall verdict.
WALL_THEN_TERMINATE = """\
D3D12-DEVICE mode=real feature=12_0
MISSING-D3D12 Device.CreateStream from game_scarlett_master.exe+0x2479a87 -> E_NOTIMPL
BREAKPOINT rip=0x7ff8cb2971fb game_scarlett_master.exe+0x2219650
BEHAVIOR null_descriptors=0
BEHAVIOR calls=1
BEHAVIOR call #0 Device.CreateStream hr=0x80004001
BEHAVIOR last4 #0 Device.CreateStream hr=0x80004001
"""

# The last CPP-THROW is the terminal one; the earlier caught record is not used.
MULTI_THROW = """\
D3D12-DEVICE mode=real feature=12_0
CPP-THROW #0 at=D3D12Core.dll+0x2fb060 magic=0x19930520 object=0x1000 throw_info=0x2000
CPP-THROW type=Some(".?AV_com_error@@") pretty=Some("_com_error") image=Some("D3D12Core.dll+0x2fb060")
CPP-THROW com_error hr=0x80070057
CPP-THROW frame 0 run.exe+0x3747
D3D12-ALLOC2 size=2490368 alignment=65536 dimension=3 width=960 height=540 format=42 layout=0x102 flags=0x300004
CPP-THROW #1 at=D3D12Core.dll+0x2fb060 magic=0x19930520 object=0x3000 throw_info=0x4000
CPP-THROW type=Some(".?AV_com_error@@") pretty=Some("_com_error") image=Some("D3D12Core.dll+0x2fb060")
CPP-THROW com_error hr=0x8007000e
CPP-THROW frame 0 run.exe+0x92f44
BREAKPOINT rip=0x7ffe00001234 0x7ffe00001234
BEHAVIOR null_descriptors=0
BEHAVIOR calls=2
BEHAVIOR last4 #0 Device.CreateStream hr=0x0
"""

WATCH_LOG = """\
D3D12-RESOURCE request va=0x10000000 dimension=1 width=182452224 height=1
RESOURCE-WATCH deferred va=0x10000000 guarded=0 requested=182452224 (retry on the next mapping)
RESOURCE-WATCH pending va=0x10000000 bytes=182452224 (pages are not committed yet; armed on XMemMapPhysicalPages)
D3D12-RESOURCE request va=0x20000000 dimension=1 width=4096 height=1
D3D12-RESOURCE request va=0x30000000 dimension=1 width=4096 height=1
RESOURCE-WATCH pending va=0x30000000 bytes=4096 (pages are not committed yet; armed on XMemMapPhysicalPages)
RESOURCE-WATCH armed va=0x30000000 requested=4096 guarded=4096 bytes=4096 protect=0x4 (first touch per page; no re-arm yet)
RESOURCE-WATCH interval=1s watched=1 cpu_read_pages=0 cpu_write_pages=0 read_bytes=0 write_bytes=0 tail_read_pages=0 tail_write_pages=0 uploads=0 upload_bytes=0 copybacks=0 copyback_bytes=0 copyback_reason=no-read-observed maps=0 gpu_writes=0 failures=0 page=4096 first_touch=per-page
RESOURCE-WATCH armed va=0x40000000 requested=10485760 guarded=10485760 bytes=10485760 protect=0x4 (first touch per page; no re-arm yet)
DESC-INDEX-MAX watch va=0x40000000 bytes=10485760 logical=39845888 stride=32 watched=true
RESOURCE-WATCH interval=1s watched=2 cpu_read_pages=0 cpu_write_pages=2560 read_bytes=0 write_bytes=10485760 tail_read_pages=0 tail_write_pages=0 uploads=0 upload_bytes=0 copybacks=0 copyback_bytes=0 copyback_reason=no-read-observed maps=0 gpu_writes=0 failures=0 page=4096 first_touch=per-page
RESOURCE-WATCH released va=0x30000000 bytes=4096 read_pages=0 write_pages=0 failures=0
"""


class WatchCliTest(unittest.TestCase):
    def run_triage(self, log, *options):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "evidence.log"
            path.write_text(log, encoding="utf-8")
            return subprocess.run(
                [sys.executable, os.path.join(_TOOLS, "triage.py"), str(path), "--resource-watch", *options],
                capture_output=True,
                text=True,
                check=False,
            )

    def test_reports_each_state_and_keeps_descriptor_counts_aggregate(self):
        result = self.run_triage(WATCH_LOG, "--json")
        self.assertEqual(result.returncode, 0, result.stderr)
        watch = json.loads(result.stdout)
        self.assertEqual(
            watch["ranges"],
            [
                {"va": "0x10000000", "bytes": 182452224, "state": "pending-only"},
                {"va": "0x20000000", "bytes": 4096, "state": "absent"},
                {"va": "0x30000000", "bytes": 4096, "state": "armed-with-observed-zero"},
                {"va": "0x40000000", "bytes": 10485760, "state": "unknown"},
            ],
        )
        self.assertEqual([row["cpu_write_pages"] for row in watch["aggregates"]], [0, 2560])
        self.assertEqual([row["watched"] for row in watch["aggregates"]], [1, 2])

    def test_armed_zero_requires_a_later_complete_observation(self):
        arm = "RESOURCE-WATCH armed va=0x1000 requested=4096 guarded=4096 bytes=4096 protect=0x4\n"
        zero = "RESOURCE-WATCH frame=1 watched=1 cpu_read_pages=0 cpu_write_pages=0 failures=0\n"
        cases = (
            (arm + zero, "armed-with-observed-zero"),
            (zero.replace("watched=1", "watched=0") + arm, "unknown"),
            (arm + "RESOURCE-WATCH frame=1 watched=1 copybacks=0\n", "unknown"),
            (arm + zero.replace("watched=1", "watched=2"), "unknown"),
            (arm + zero.replace("failures=0", "failures=1"), "unknown"),
            (arm + zero + arm.replace("va=0x1000", "va=0x2000") + zero.replace(
                "watched=1 cpu_read_pages=0 cpu_write_pages=0",
                "watched=2 cpu_read_pages=0 cpu_write_pages=1",
            ), "unknown"),
        )
        for log, state in cases:
            with self.subTest(log=log):
                result = self.run_triage(log)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn(f"va=0x1000 bytes=4096: {state}", result.stdout)

    def test_missing_range_is_absent_but_attempt_without_status_is_unknown(self):
        result = self.run_triage(MINIMAL)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("resource watches: absent", result.stdout)
        result = self.run_triage("RESOURCE-WATCH probe va=0x1000 VirtualQuery failed\n")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("va=0x1000 bytes=unknown: unknown", result.stdout)
        result = self.run_triage("RESOURCE-WATCH interval=1s watched=0 cpu_write_pages=1\n")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("unmatched watch counts: unknown", result.stdout)

    def test_malformed_watch_records_fail_with_line_number(self):
        cases = (
            "RESOURCE-WATCH pending va=not-hex bytes=4096\n",
            "RESOURCE-WATCH armed va=0x1000 requested=4096 guarded=0 bytes=4096\n",
            "RESOURCE-WATCH interval=1s watched=1 cpu_read_pages=bogus\n",
            "RESOURCE-WATCH frame=oops watched=0\n",
        )
        for record in cases:
            with self.subTest(record=record):
                result = self.run_triage(MINIMAL + record)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("triage: line 2:", result.stderr)
                self.assertEqual(result.stdout, "")


class AnalysisTest(unittest.TestCase):
    def test_clean_run(self):
        report = _mod.analyse(CLEAN.splitlines())
        self.assertEqual(report["verdict"], "clean-stop")
        self.assertEqual(report["run"]["pso_objects"], 1)
        self.assertEqual(report["run"]["stream"]["lists"], 581)

    def test_not_implemented_wall(self):
        report = _mod.analyse(NOT_IMPLEMENTED.splitlines())
        self.assertEqual(report["verdict"], "E_NOTIMPL wall")
        text = _mod.render_text(report)
        self.assertIn("first removal: not present", text)
        self.assertIn("exception: not present", text)

    def test_removal_then_assert(self):
        report = _mod.analyse(REMOVAL.splitlines())
        self.assertEqual(report["verdict"], "assert-after-removal")
        self.assertEqual(report["first_removal"]["label"], "Device.G")
        self.assertEqual(len(report["first_removal"]["calls_before"]), 5)
        self.assertEqual(report["exception"]["module"], "game.exe")
        self.assertEqual(report["exception"]["offset"], "0x1234")
        self.assertEqual(report["last_calls"][-1]["call"], 7)

    def test_removal_transition_outranks_a_later_create_placed_miss(self):
        report = _mod.analyse(RUN_214.splitlines())
        self.assertEqual(report["verdict"], "assert-after-removal")
        self.assertEqual(report["first_removal"]["label"], "Device.CreateShaderResourceView")
        self.assertEqual(report["first_removal"]["kind"], "transition")
        self.assertIsNotNone(report["downstream"])
        self.assertIn("CreatePlacedResourceX", report["downstream"]["call"])
        text = _mod.render_text(report)
        self.assertIn("downstream", text)
        self.assertNotIn("verdict: E_NOTIMPL wall", text)

    def test_removal_transition_is_still_first_without_a_breakpoint(self):
        log = "\n".join(
            line for line in RUN_214.splitlines() if not line.startswith("BREAKPOINT")
        )
        report = _mod.analyse(log.splitlines())
        self.assertEqual(report["verdict"], "device-removed")
        self.assertIn("CreatePlacedResourceX", report["downstream"]["call"])
        self.assertIn("verdict: device-removed", _mod.render_text(report))

    def test_run_124_cpp_throw_outranks_an_earlier_notimpl_wall(self):
        report = _mod.analyse(RUN_124.splitlines())
        self.assertNotEqual(report["verdict"], "E_NOTIMPL wall")
        self.assertIn("CPP-THROW com_error hr=0x8007000e", report["verdict"])
        self.assertIn("D3D12-PSO compute failed hr=0x8007000e", report["verdict"])
        terminal = report["cpp_throw"]["terminal"]
        self.assertEqual(terminal["kind"], "com_error")
        self.assertEqual(terminal["payload"], {"kind": "com_error", "hr": "0x8007000e"})
        self.assertEqual(terminal["throw"]["type"], ".?AV_com_error@@")
        self.assertEqual(terminal["throw"]["image"], "D3D12Core.dll+0x2fb060")
        self.assertEqual(terminal["throw"]["frames"][0], {"index": 0, "image": "run.exe+0x3747"})
        self.assertEqual(len(terminal["throw"]["frames"]), 7)
        self.assertEqual(
            terminal["last_hle"]["text"],
            "D3D12-PSO compute failed hr=0x8007000e root=0x2516216f9c0 "
            "cs=0xa17d7cdb90 bytes=3484 magic=[44,58,42,43] (DXBC) "
            "blake3=7f61193d2c0e5f22 node_mask=1",
        )
        self.assertEqual(terminal["terminate"]["rip"], "0x7ffe00001234")
        self.assertEqual(terminal["terminate"]["module"], "0x7ffe00001234")
        self.assertEqual(terminal["terminate"]["offset"], "")
        text = _mod.render_text(report)
        self.assertIn(
            "cpp-throw: type=.?AV_com_error@@ image=D3D12Core.dll+0x2fb060 frames=7",
            text,
        )
        self.assertIn("last HLE: D3D12-PSO compute failed hr=0x8007000e", text)
        self.assertIn(
            "verdict: CPP-THROW com_error hr=0x8007000e after "
            "D3D12-PSO compute failed hr=0x8007000e",
            text,
        )
        self.assertIn("missing calls:", text)
        self.assertIn("exception: rip=0x7ffe00001234 0x7ffe00001234", text)
        self.assertIn("terminate: int3 rip=0x7ffe00001234 0x7ffe00001234", text)

    def test_run_143u_terminate_int3_names_the_last_hle(self):
        report = _mod.analyse(RUN_143U.splitlines())
        self.assertNotEqual(report["verdict"], "unknown")
        self.assertIn("CPP-THROW terminate", report["verdict"])
        self.assertIn("game_scarlett_master.exe+0x2219650", report["verdict"])
        self.assertIn("D3D12-ALLOC2 size=2490368", report["verdict"])
        terminal = report["cpp_throw"]["terminal"]
        self.assertEqual(terminal["kind"], "terminate")
        self.assertIsNone(terminal["throw"])
        self.assertEqual(terminal["terminate"]["offset"], "0x2219650")
        self.assertEqual(
            terminal["last_hle"]["text"],
            "D3D12-ALLOC2 size=2490368 alignment=65536 dimension=3 "
            "width=960 height=540 format=42 layout=0x102 flags=0x300004",
        )
        text = _mod.render_text(report)
        self.assertIn(
            "terminate: int3 rip=0x7ff8cb2971fb game_scarlett_master.exe+0x2219650",
            text,
        )
        self.assertIn(
            "verdict: CPP-THROW terminate at=game_scarlett_master.exe+0x2219650 "
            "rip=0x7ff8cb2971fb after D3D12-ALLOC2 size=2490368",
            text,
        )
        self.assertNotIn("last HLE: BEHAVIOR", text)

    def test_a_caught_throw_before_later_hle_is_not_terminal(self):
        report = _mod.analyse(CAUGHT_THROW.splitlines())
        self.assertIsNone(report["cpp_throw"]["terminal"])
        self.assertNotIn("CPP-THROW", report["verdict"])

    def test_terminal_int3_after_an_hle_notimpl_keeps_the_wall(self):
        report = _mod.analyse(WALL_THEN_TERMINATE.splitlines())
        self.assertEqual(report["verdict"], "E_NOTIMPL wall")
        text = _mod.render_text(report)
        self.assertIn("verdict: E_NOTIMPL wall", text)
        self.assertNotIn("cpp-throw: not present", text)

    def test_last_cpp_throw_and_breakpoint_are_the_terminal_pair(self):
        report = _mod.analyse(MULTI_THROW.splitlines())
        terminal = report["cpp_throw"]["terminal"]
        self.assertEqual(terminal["throw"]["index"], 1)
        self.assertEqual(terminal["payload"], {"kind": "com_error", "hr": "0x8007000e"})
        self.assertEqual(terminal["terminate"]["rip"], "0x7ffe00001234")
        self.assertEqual(
            terminal["last_hle"]["text"],
            "D3D12-ALLOC2 size=2490368 alignment=65536 dimension=3 "
            "width=960 height=540 format=42 layout=0x102 flags=0x300004",
        )
        self.assertIn("CPP-THROW com_error hr=0x8007000e", report["verdict"])

    def test_a_caught_throw_before_device_query_interface_is_not_terminal(self):
        report = _mod.analyse(QUERY_INTERFACE_AFTER_THROW.splitlines())
        self.assertIsNone(report["cpp_throw"]["terminal"])
        self.assertNotIn("CPP-THROW", report["verdict"])

    def test_watch_diagnostics_after_a_terminal_throw_do_not_hide_it(self):
        report = _mod.analyse(WATCH_AFTER_THROW.splitlines())
        terminal = report["cpp_throw"]["terminal"]
        self.assertEqual(terminal["kind"], "com_error")
        self.assertEqual(terminal["payload"]["hr"], "0x8007000e")
        self.assertNotIn("RESOURCE-WATCH", terminal["last_hle"]["text"])
        self.assertNotIn("DESC-", terminal["last_hle"]["text"])

    def test_a_real_behavior_call_after_the_dump_resets_it(self):
        report = _mod.analyse(RESET_AFTER_DUMP.splitlines())
        self.assertIsNone(report["cpp_throw"]["terminal"])
        self.assertEqual(report["last_calls"][-1]["method"], "Device.B")

    def test_a_dump_only_notimpl_does_not_create_a_wall(self):
        report = _mod.analyse(DUMP_ONLY_NOTIMPL.splitlines())
        self.assertEqual(report["nonzero_hresults"], [])
        self.assertEqual(report["last_calls"], [])
        self.assertIn("CPP-THROW terminate", report["verdict"])

    def test_absent_sections_are_not_invented(self):
        report = _mod.analyse(MINIMAL.splitlines())
        self.assertEqual(report["verdict"], "unknown")
        text = _mod.render_text(report)
        self.assertIn("run: not present", text)
        self.assertIn("first removal: not present", text)
        self.assertIn("last calls: not present", text)
        self.assertIn("exception: not present", text)

    def test_nonzero_hresults_deduplicate(self):
        report = _mod.analyse(
            """\
BEHAVIOR call #1 Device.A hr=0x80004001
BEHAVIOR call #2 Device.A hr=0x80004001
BEHAVIOR call #3 Device.B hr=0x80070057
""".splitlines()
        )
        self.assertEqual(
            report["nonzero_hresults"],
            [
                {"method": "Device.A", "hr": "0x80004001", "count": 2},
                {"method": "Device.B", "hr": "0x80070057", "count": 1},
            ],
        )

    def test_missing_call_is_a_wall_and_names_the_symbol(self):
        report = _mod.analyse(
            """\
D3D12-DEVICE mode=real feature=12_0
D3D12-PSO compute object=0x1000 root=0x2000 bytes=38248
MISSING-CALL xg_xs.dll!XGSuggestSwizzleMode from game_scarlett_master.exe+0x4eccca7 -> 0x80004001
MISSING-CALL xg_xs.dll!XGCreateTextureComputer from game_scarlett_master.exe+0x16f7146 -> 0x80004001
EXCEPTION first code=0xc0000005 rip=0x7ff8cb2971fb game_scarlett_master.exe+0x16f71fb info0=0x0 info1=0x500000040
""".splitlines()
        )
        self.assertEqual(report["verdict"], "E_NOTIMPL wall")
        self.assertEqual(len(report["missing_calls"]), 2)
        text = _mod.render_text(report)
        self.assertIn("missing calls:", text)
        self.assertIn("xg_xs.dll!XGSuggestSwizzleMode", text)

    def test_non_notimpl_missing_call_is_still_a_wall(self):
        report = _mod.analyse(
            "MISSING-CALL d3d12.dll!Device.Foo from game.exe+0x10 -> 0x80070057\n".splitlines()
        )
        self.assertEqual(report["verdict"], "MISSING-CALL wall")
        self.assertIn("d3d12.dll!Device.Foo", _mod.render_text(report))

    def test_bare_hex_breakpoint_is_kept(self):
        report = _mod.analyse(
            """\
D3D12-DEVICE mode=real feature=12_0
DEVICE-REMOVED first=true label=Device.CreateConstantBufferView reason=0x887a0001 (DXGI_ERROR_INVALID_CALL)
BREAKPOINT rip=0x7ffe00001234 0x7ffe00001234
""".splitlines()
        )
        self.assertEqual(report["verdict"], "assert-after-removal")
        self.assertEqual(report["exception"]["module"], "0x7ffe00001234")
        self.assertEqual(report["exception"]["offset"], "")
        self.assertIn("exception: rip=0x7ffe00001234 0x7ffe00001234", _mod.render_text(report))

    def test_json_is_serialisable(self):
        report = _mod.analyse(REMOVAL.splitlines())
        encoded = json.loads(json.dumps(report))
        self.assertEqual(encoded["verdict"], "assert-after-removal")
        self.assertEqual(encoded["last_calls"][-1]["call"], 7)
        self.assertIn("nonzero_hresults", encoded)
        self.assertNotIn("ignored_hresults", encoded)


if __name__ == "__main__":
    unittest.main()
