from __future__ import annotations

import io
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

from tools import check_sandbox as sandbox

HELPERS = {2: "ladybird-render", 3: "ladybird-net", 4: "ladybird-gpu", 5: "ladybird-image"}
BASELINE = b"NoNewPrivs:\t1\nSeccomp:\t2\nSeccomp_filters:\t1\n"
FILTERED = b"Name:\tprivate page\nNoNewPrivs:\t1\nSeccomp:\t2\nSeccomp_filters:\t2\n"


class SandboxReport(unittest.TestCase):
    def snapshot(self, platform: str, paths: dict[int, Path], expected: int) -> str:
        # Another browser, its helper and a forked broker must not be sampled.
        rows = b"1 0\n90 0\n91 90\n92 2\n" + b"".join(f"{pid} 1\n".encode() for pid in paths if pid != 1)
        output = io.StringIO()
        with (
            patch.object(sandbox.sys, "platform", platform),
            patch.object(sandbox.subprocess, "check_output", return_value=rows),
            patch.object(sandbox, "executable", side_effect=paths.__getitem__),
            redirect_stdout(output),
        ):
            result = sandbox.report(1)
        text = output.getvalue()
        self.assertEqual(result, expected, text)
        self.assertNotIn("private", text)
        return text

    def linux(self, statuses: dict[int, bytes], expected: int, extra: str | None = None) -> str:
        directory = Path("/private/libexec")
        paths = {pid: directory / name for pid, name in HELPERS.items()}
        paths[1] = Path("/private/bin/elaris")
        if extra:
            paths[6] = directory / extra

        def read(path: Path) -> bytes:
            pid = int(path.parent.name)
            return statuses.get(pid, BASELINE if pid == 1 else FILTERED)

        with patch.object(Path, "read_bytes", read):
            return self.snapshot("linux", paths, expected)

    def test_linux_requires_additional_filter(self) -> None:
        text = self.linux({}, 0)
        self.assertIn("OBSERVED WebContent: NoNewPrivs=1 Seccomp=2 Seccomp_filters=2", text)
        self.assertIn("NOT SEEN AudioServer", text)
        for status in (BASELINE, b"NoNewPrivs: 1\nSeccomp: 2\n", b"Seccomp: private\n"):
            self.assertIn("UNKNOWN WebContent", self.linux({2: status}, 2))

    def test_one_failed_instance_overrides_observed_and_unknown(self) -> None:
        for status in (b"NoNewPrivs: 0\n", b"Seccomp: 0\n"):
            text = self.linux({3: b"", 6: status}, 1, "ladybird-render")
            self.assertIn("OBSERVED WebContent", text)
            self.assertIn("FAIL WebContent", text)

    def test_exceptions_are_platform_specific(self) -> None:
        self.assertIn("FAIL CameraServer", self.linux({6: b"Seccomp: 0"}, 1, "ladybird-camera"))
        directory = Path("/private/Elaris.app/Contents/MacOS")
        paths = {1: directory / "elaris", **{pid: directory / name for pid, name in HELPERS.items()}}
        paths.update({6: directory / "ladybird-camera", 7: directory / "ladybird-reaper"})
        with patch.object(sandbox.ctypes, "CDLL") as lib:
            check = lib.return_value.sandbox_check
            for parent, result, code in ((0, 1, 0), (0, 0, 1), (0, -1, 2), (1, 1, 2)):
                check.side_effect = [parent, result, 1, 1, 1, 0, 0]
                text = self.snapshot("darwin", paths, code)
                self.assertIn("EXCEPTION CameraServer: Seatbelt=0", text)
                self.assertIn("EXCEPTION ProcessReaper: Seatbelt=0", text)
                check.assert_any_call(2, None, 0)
            check.side_effect = OSError("private path")
            self.assertIn("UNKNOWN WebContent: unavailable", self.snapshot("darwin", paths, 2))

    def test_incomplete_and_mismatched_installations(self) -> None:
        app = Path("/private/bin/elaris")
        paths = {1: app, 2: Path("/private/libexec/ladybird-render"), 3: Path("/other/libexec/ladybird-net")}
        with patch.object(Path, "read_bytes", side_effect=[BASELINE, FILTERED]):
            text = self.snapshot("linux", paths, 2)
            self.assertIn("PARTIAL", text)
            self.assertIn("NOT SEEN RequestServer (required)", text)
        with patch.object(Path, "read_bytes", side_effect=PermissionError("private path")):
            self.assertIn("UNKNOWN WebContent: unavailable", self.snapshot("linux", paths, 2))
        self.assertIn("UNKNOWN", self.snapshot("linux", {1: Path("/private/another-app")}, 2))
