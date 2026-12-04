"""Self-tests for tools/run-wall.py. Run with python3 tools/run-wall.test.py."""

import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

TOOL = Path(__file__).resolve().with_name("run-wall.py")


class RunWallTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def _invoke(self, out, command, *options, wall_timeout="10", timeout=30):
        argv = [
            sys.executable,
            str(TOOL),
            "--timeout",
            wall_timeout,
            "--out",
            str(out),
            *options,
            "--",
            *command,
        ]
        return subprocess.run(argv, capture_output=True, text=True, timeout=timeout)

    def _script(self, code):
        return [sys.executable, "-c", code]

    def _report(self, out):
        return (out / "wall-report.md").read_text(encoding="utf-8")

    def _wall_line(self, report, label):
        lines = [line for line in report.splitlines() if line.startswith(f"- {label}: ")]
        self.assertEqual(len(lines), 1, report)
        return lines[0]

    def test_last_missing_call_names_the_wall(self):
        out = self.root / "missing-call"
        log = (
            "D3D12-DEVICE mode=real feature=12_0\n"
            "MISSING-CALL D3D12!CreatePipelineState from game.exe+0x100 -> E_NOTIMPL\n"
            "MISSING-CALL D3D12!SetPipelineState from game.exe+0x200 -> E_NOTIMPL\n"
            "note: the MISSING-CALL above is not an event\n"
        )
        result = self._invoke(
            out, self._script("import sys; sys.stderr.write(" + repr(log) + ")")
        )

        self.assertEqual(result.returncode, 0, result.stderr)
        report = self._report(out)
        wall = self._wall_line(report, "last MISSING-CALL")
        self.assertIn("D3D12!SetPipelineState", wall)
        self.assertNotIn("CreatePipelineState", wall)
        self.assertIn("verdict: E_NOTIMPL wall", report)

    def test_last_breakpoint(self):
        out = self.root / "breakpoint"
        log = (
            "D3D12-DEVICE mode=real feature=12_0\n"
            "BREAKPOINT rip=0x7ffe00001234 game.exe+0x1234\n"
            "BREAKPOINT rip=0x7ffe00005678 game.exe+0x5678\n"
        )
        result = self._invoke(
            out, self._script("import sys; sys.stderr.write(" + repr(log) + ")")
        )

        self.assertEqual(result.returncode, 0, result.stderr)
        report = self._report(out)
        breakpoint = self._wall_line(report, "last BREAKPOINT")
        self.assertIn("0x7ffe00005678", breakpoint)
        self.assertNotIn("0x7ffe00001234", breakpoint)

    def test_first_device_removed(self):
        out = self.root / "removal"
        log = (
            "D3D12-DEVICE mode=real feature=12_0\n"
            "note: the first DEVICE-REMOVED is not this line\n"
            "DEVICE-REMOVED first=true label=Device.G reason=0x887a0001\n"
            "DEVICE-REMOVED first=false label=Device.H reason=0x887a0001\n"
        )
        result = self._invoke(
            out, self._script("import sys; sys.stderr.write(" + repr(log) + ")")
        )

        self.assertEqual(result.returncode, 0, result.stderr)
        report = self._report(out)
        removal = self._wall_line(report, "first DEVICE-REMOVED")
        self.assertIn("label=Device.G", removal)
        self.assertNotIn("label=Device.H", removal)

    def test_counters_and_separate_streams(self):
        out = self.root / "counters"
        cwd = self.root / "work"
        cwd.mkdir()
        stdout = (
            "Game State: Game Init, Frame 0\n"
            "SetPipelineState=57\n"
            "SetPipelineState=58\n"
        )
        stderr = (
            "D3D12-PRESENT image 3\n"
            "counters pso=102 removed=1 presents=9 draws=245 translated=12 "
            "native_refused=2\n"
            "later counters pso=102 removed=0 presents=9 draws=245 translated=12 "
            "native_refused=2\n"
        )
        code = (
            "import sys; "
            "sys.stdout.write(" + repr(stdout) + "); sys.stdout.flush(); "
            "sys.stderr.write(" + repr(stderr) + "); "
            "sys.exit(3)"
        )
        result = self._invoke(out, self._script(code), "--cwd", str(cwd))

        self.assertEqual(result.returncode, 3, result.stderr)
        report = self._report(out)
        for counter in (
            "- pso=102",
            "- removed=1",
            "- presents=9",
            "- draws=245",
            "- translated=12",
            "- native_refused=2",
            "- SetPipelineState=58",
        ):
            self.assertIn(counter, report)
        self.assertIn(
            "- Game State: 1 line(s), last: Game State: Game Init, Frame 0", report
        )
        self.assertIn("- D3D12-PRESENT image: 1 line(s), last: D3D12-PRESENT image 3", report)
        self.assertIn("- result: exit 3", report)
        self.assertIn(f"- cwd: `{cwd.resolve()}`", report)

        self.assertEqual(
            (out / "stdout.log").read_text(encoding="utf-8").splitlines(),
            stdout.splitlines(),
        )
        self.assertEqual(
            (out / "stderr.log").read_text(encoding="utf-8").splitlines(),
            stderr.splitlines(),
        )
        combined = (out / "combined.log").read_text(encoding="utf-8").splitlines()
        for line in stdout.splitlines() + stderr.splitlines():
            self.assertIn(line, combined)

    def test_run_214_real_log_shapes_are_not_absent(self):
        out = self.root / "run-214"
        crash = out / "cache" / "temp" / "run-20261203-134430-15216.crash.log"
        log = (
            "D3D12-DEVICE mode=real feature=12_0\n"
            "D3D12-PSO graphics object=0x100 root=0x200 vs=3532 ps=3829 rtv=87 "
            "targets=1 topology=Triangle\n"
            "D3D12-PSO compute object=0x300 root=0x400 cs=0x500 bytes=38248 "
            "node_mask=0 flags=0x0 extensions=0 extended=0x0\n"
            "SHADER-TRANSLATED original=1264 dxil=2680 stage=Cs user_data_dwords=8 "
            "root=0x1fafba8e9a0 node_mask=1 flags=0x0 blake3=40f2f9ed6d702c11\n"
            "SHADER-PREPARE native console shader: native container aaaa is not in "
            "the translation pack: pipeline aaaa\n"
            "SHADER-PREPARE native console shader: native container bbbb is not in "
            "the translation pack: pipeline bbbb\n"
            "SHADER-PREPARE native console shader: native container aaaa is not in "
            "the translation pack: pipeline aaaa\n"
            "D3D12-LIST Dispatch without a bound host pipeline (SetPipelineState "
            "missing) from=game_scarlett_master.exe+0x1236d2 -> E_NOTIMPL\n"
            "D3D12-STREAM after close: lists=1 lists_per_frame=n/a (no frame marker "
            "yet) frames=0 calls=3 draws=0 skipped_views=0 skipped_draws=0 "
            "dispatches=0 copies=0\n"
            "D3D12-PRESENT image tid=23736 width=3840 height=2160 bytes=33177600 "
            "nonzero=0 equal=true psnr_db=inf hash=0x7f2c361deb0f2325 "
            "plane_hash=0x7f2c361deb0f2325\n"
            "D3D12-PRESENT accepted presents=22 (see the image line above; 0 draws "
            "is still not a frame)\n"
            "DEVICE-REMOVED-TRANSITION first=true seq=1 "
            "label=Device.CreateShaderResourceView tid=21056 before=0x00000000 "
            "after=0x887a0001 (DXGI_ERROR_INVALID_CALL)\n"
            "DEVICE-REMOVED first=true label=Device.CreateCommittedResource.before "
            "tid=21056 reason=0x887a0001 (DXGI_ERROR_INVALID_CALL)\n"
            "BREAKPOINT rip=0x7ff8ca862834 game_scarlett_master.exe+0xcc2834\n"
            "BEHAVIOR call #15 CreatePlacedResourceX hr=0xffffffff80004001 backing "
            "host CreateCommittedResource failed va=0xdb07f0000\n"
        )
        crash_log = "Game State: Game Init [T:167319557]\nFrame: 0\n"
        code = (
            "import pathlib, sys; "
            "sys.stderr.write(" + repr(log) + "); sys.stderr.flush(); "
            "path = pathlib.Path(sys.argv[1]); "
            "path.parent.mkdir(parents=True, exist_ok=True); "
            "path.write_text(" + repr(crash_log) + ")"
        )
        result = self._invoke(
            out, [sys.executable, "-c", code, str(crash)]
        )

        self.assertEqual(result.returncode, 0, result.stderr)
        report = self._report(out)
        for counter in (
            "- pso=2",
            "- removed=1",
            "- presents=22",
            "- draws=0",
            "- translated=1",
            "- native_refused=2",
            "- SetPipelineState=0",
        ):
            self.assertIn(counter, report)
        self.assertIn(
            "- Game State: 1 line(s), last: Game State: Game Init [T:167319557]",
            report,
        )
        self.assertIn(
            "- D3D12-PRESENT image: 1 line(s), last: D3D12-PRESENT image tid=23736",
            report,
        )
        self.assertIn("verdict: assert-after-removal", report)
        self.assertIn("downstream", report)
        self.assertIn("CreatePlacedResourceX", report)

    def test_timeout_kills_and_is_reported(self):
        out = self.root / "timeout"
        started = time.monotonic()
        result = self._invoke(
            out, self._script("import time; time.sleep(30)"), wall_timeout="0.5"
        )
        elapsed = time.monotonic() - started

        self.assertEqual(result.returncode, 124, result.stderr)
        self.assertLess(elapsed, 10)
        report = self._report(out)
        self.assertIn("- result: timed out after 0.5s (killed)", report)

    def test_missing_executable_fails_by_name(self):
        out = self.root / "missing-executable"
        name = "riptide-no-such-command-9c1f"
        result = self._invoke(out, [name])

        self.assertEqual(result.returncode, 127, result.stderr)
        self.assertIn(name, result.stderr)
        report = self._report(out)
        self.assertIn(f"executable not found: {name}", report)

    def test_empty_log_fails_closed_by_name(self):
        out = self.root / "empty"
        cwd = self.root / "empty-cwd"
        cwd.mkdir()
        result = self._invoke(out, self._script("pass"), "--cwd", str(cwd))

        self.assertNotEqual(result.returncode, 0, result.stderr)
        self.assertIn("empty capture", result.stdout + result.stderr)
        report = self._report(out)
        self.assertIn("- log: empty", report)
        self.assertIn("- result: exit 0; empty capture", report)
        self.assertIn("- pso=absent", report)
        self.assertIn("- last MISSING-CALL: absent", report)
        self.assertIn("- last BREAKPOINT: absent", report)
        self.assertIn("- first DEVICE-REMOVED: absent", report)
        self.assertIn("verdict: unknown", report)
        self.assertIn(f"- cwd: `{cwd.resolve()}`", report)

    def test_empty_log_is_allowed_with_explicit_flag(self):
        out = self.root / "empty-allowed"
        cwd = self.root / "empty-allowed-cwd"
        cwd.mkdir()
        result = self._invoke(
            out, self._script("pass"), "--cwd", str(cwd), "--allow-empty"
        )

        self.assertEqual(result.returncode, 0, result.stderr)
        report = self._report(out)
        self.assertIn("- log: empty", report)
        self.assertIn("- result: exit 0", report)
        self.assertIn("- pso=absent", report)
        self.assertIn("verdict: unknown", report)
        self.assertIn(f"- cwd: `{cwd.resolve()}`", report)

    def test_require_markers_fails_closed_without_a_marker(self):
        out = self.root / "require-markers-missing"
        result = self._invoke(
            out,
            self._script("import sys; sys.stderr.write('plain probe line\\n')"),
            "--require-markers",
        )

        self.assertNotEqual(result.returncode, 0, result.stderr)
        self.assertIn("required marker missing", result.stdout + result.stderr)
        report = self._report(out)
        self.assertIn("- result: exit 0; required marker missing", report)

    def test_require_markers_accepts_a_present_marker(self):
        out = self.root / "require-markers-present"
        result = self._invoke(
            out,
            self._script("import sys; sys.stderr.write('D3D12-PRESENT image 1\\n')"),
            "--require-markers",
        )

        self.assertEqual(result.returncode, 0, result.stderr)
        report = self._report(out)
        self.assertIn("- D3D12-PRESENT image: 1 line(s)", report)

    def test_repeat_reports_settings_label_and_presents_distribution(self):
        out = self.root / "repeat"
        cwd = self.root / "work"
        cwd.mkdir()
        log = (
            "Game State: Game Init, Frame 0\n"
            "DEVICE-REMOVED first=true label=Device.G reason=0x1\n"
            "DEVICE-REMOVED first=false label=Device.H reason=0x1\n"
            "counters presents=9\n"
        )
        result = self._invoke(
            out,
            self._script(
                "from pathlib import Path; import sys; print(Path.cwd()); "
                "sys.stderr.write(" + repr(log) + ")"
            ),
            "--repeat", "5",
            "--cwd", str(cwd / ".." / cwd.name),
            wall_timeout="7.25",
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        report = self._report(out)
        self.assertIn("5/5 with a first DEVICE-REMOVED-TRANSITION label", report)
        self.assertIn("- presents=9: 5/5 run(s)", report)
        self.assertIn("- invalid captures: 0/5", report)
        for number in range(1, 6):
            self.assertIn(f"- run {number}: Device.G", report)
            stdout = (out / f"run-{number:02d}" / "stdout.log").read_text(encoding="utf-8")
            self.assertEqual(Path(stdout.rstrip("\n")), cwd.resolve())
        for line in (f"- cwd: `{cwd.resolve()}`", "- per-run timeout: 7.25s"):
            with self.subTest(line=line):
                self.assertIn(line, report.splitlines())

    def test_repeat_reports_missing_transition_for_every_run(self):
        out = self.root / "repeat-variant"
        log = "D3D12-PRESENT image 1\ncounters presents=0\n"
        result = self._invoke(
            out, self._script("import sys; sys.stderr.write(" + repr(log) + ")"),
            "--repeat", "5",
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        report = self._report(out)
        self.assertIn("0/5 with a first DEVICE-REMOVED-TRANSITION label", report)
        self.assertIn("- presents=0: 5/5 run(s)", report)
        for number in range(1, 6):
            self.assertIn(f"- run {number}: no transition observed", report)

    def test_repeat_empty_captures_fail_with_invalid_count(self):
        out = self.root / "repeat-empty"
        result = self._invoke(out, self._script("pass"), "--repeat", "3")

        self.assertNotEqual(result.returncode, 0, result.stderr)
        self.assertIn("invalid captures: 3/3", result.stdout + result.stderr)
        report = self._report(out)
        self.assertIn("- invalid captures: 3/3", report)
        for number in range(1, 4):
            self.assertIn(f"- run {number}: invalid capture", report)

    def test_repeat_empty_captures_are_allowed_with_explicit_flag(self):
        out = self.root / "repeat-empty-allowed"
        result = self._invoke(
            out, self._script("pass"), "--repeat", "3", "--allow-empty"
        )

        self.assertEqual(result.returncode, 0, result.stderr)
        report = self._report(out)
        self.assertIn("- invalid captures: 3/3", report)

    def test_repeat_without_a_marker_fails_by_name(self):
        out = self.root / "repeat-no-marker"
        log = "counters presents=0\n"
        result = self._invoke(
            out,
            self._script("import sys; sys.stderr.write(" + repr(log) + ")"),
            "--repeat", "3",
        )

        self.assertNotEqual(result.returncode, 0, result.stderr)
        self.assertIn("no marker", result.stdout + result.stderr)
        report = self._report(out)
        self.assertIn("- invalid captures: 0/3", report)
        for number in range(1, 4):
            self.assertIn(f"- run {number}: no marker observed", report)

    def test_repeat_without_a_marker_is_allowed_with_explicit_flag(self):
        out = self.root / "repeat-no-marker-allowed"
        log = "counters presents=0\n"
        result = self._invoke(
            out,
            self._script("import sys; sys.stderr.write(" + repr(log) + ")"),
            "--repeat", "3",
            "--allow-empty",
        )

        self.assertEqual(result.returncode, 0, result.stderr)
        report = self._report(out)
        self.assertIn("- invalid captures: 0/3", report)

    def test_repeat_child_failure_fails_with_invalid_count(self):
        out = self.root / "repeat-child-failure"
        log = "Game State: Game Init, Frame 0\n"
        code = "import sys; sys.stderr.write(" + repr(log) + "); sys.exit(2)"
        result = self._invoke(out, self._script(code), "--repeat", "2")

        self.assertNotEqual(result.returncode, 0, result.stderr)
        self.assertIn("invalid captures: 2/2", result.stdout + result.stderr)
        report = self._report(out)
        self.assertIn("- invalid captures: 2/2", report)


if __name__ == "__main__":
    unittest.main()
