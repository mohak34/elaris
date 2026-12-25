"""Separating debug symbols from a bundled Linux prefix."""

import importlib.util
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
import zlib
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "packaging/linux/strip-debug.py"
TOOLS = ("cc", "objcopy", "readelf", "addr2line", "nm")


class ReleaseWorkflow(unittest.TestCase):
    def test_strips_after_bundling_and_before_checks_and_keeps_symbols_out_of_the_release(self):
        workflow = (ROOT / ".github/workflows/release-linux.yml").read_text()
        steps = ("./elaris bundle", "packaging/linux/strip-debug.py", "Smoke test the packaged browser",
                 "Check the Linux glibc baseline", "Package Linux archives and checksums", "build-installers.sh",
                 "- name: Upload Linux debug symbols")
        positions = [workflow.index(step) for step in steps]
        self.assertEqual(positions, sorted(positions))
        upload = workflow[positions[-1]:].split("uses:")[0]
        self.assertNotIn(" id:", upload)
        # A failed smoke test or package still uploads the stripped prefix, which is little use without its symbols.
        self.assertIn("if: always() && steps.debug-symbols.outcome == 'success' && github.event_name != 'pull_request'",
                      upload)
        self.assertIn("id: debug-symbols\n", workflow[:positions[1]].rsplit("- name:", 1)[1])


@unittest.skipUnless(
    sys.platform.startswith("linux") and all(shutil.which(tool) for tool in TOOLS), "requires Linux binary tools",
)
class StripDebug(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="elaris strip fixture ")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.prefix, self.symbols = self.root / "Elaris", self.root / "symbols/Elaris"
        for directory in ("bin", "lib", "share"):
            (self.prefix / directory).mkdir(parents=True)
        (self.root / "answer.c").write_text("int answer(void) {\n    return 42;\n}\n")
        (self.root / "main.c").write_text("int answer(void);\nint main(void) { return answer() - 42; }\n")
        self.library, self.binary = self.prefix / "lib/libanswer.so.1", self.prefix / "bin/elaris"
        self.compile("-shared", "-fPIC", "-Wl,--build-id=sha1", "-Wl,-soname,libanswer.so.1", "answer.c", self.library)
        # Without a build ID, only the debug link can match the symbols.
        self.compile("-Wl,--build-id=none", "-Wl,-rpath,$ORIGIN/../lib", "main.c", self.library, self.binary)
        if shutil.which("patchelf"):
            # As the bundle does. A longer path makes patchelf move sections, which stripping then has to cope with.
            subprocess.run(["patchelf", "--set-rpath", "$ORIGIN/../lib:$ORIGIN/" + "x" * 200, self.binary], check=True)
        # objcopy leaves an existing debug link alone and still succeeds, so a stale one must not survive.
        stale = self.root / "stale.debug"
        stale.write_text("other symbols\n")
        subprocess.run(["objcopy", f"--add-gnu-debuglink={stale}", self.binary], check=True)
        stale.unlink()
        (self.prefix / "share/notes.txt").write_text("not a binary\n")

    def compile(self, *arguments):
        *arguments, output = arguments
        subprocess.run(["cc", "-g", *map(str, arguments), "-o", output], cwd=self.root, check=True)

    def strip(self, **environment):
        return subprocess.run([sys.executable, SCRIPT, self.prefix, self.symbols], check=False, capture_output=True,
                              text=True, env={**os.environ, **environment})

    def output(self, *command):
        return subprocess.check_output([str(part) for part in command], text=True)

    def snapshot(self):
        return {path: path.read_bytes() for path in self.prefix.rglob("*") if path.is_file()}

    def test_binaries_still_run_and_their_symbols_match(self):
        original = self.root / "built-library"
        os.link(self.library, original)
        (self.prefix / "lib/libanswer.so").symlink_to("libanswer.so.1")
        self.binary.chmod(0o750)
        before = self.snapshot()
        built = original.read_bytes()

        result = self.strip()

        self.assertEqual(result.returncode, 0, result.stderr)
        subprocess.run([self.binary], check=True)
        self.assertEqual(self.binary.stat().st_mode & 0o777, 0o750)
        self.assertEqual(original.read_bytes(), built)
        self.assertTrue((self.prefix / "lib/libanswer.so").is_symlink())
        notes = self.prefix / "share/notes.txt"
        self.assertEqual(notes.read_bytes(), before[notes])
        self.assertEqual({path.name for path in self.root.iterdir()},
                         {"Elaris", "symbols", "answer.c", "main.c", "built-library"})
        for path in (self.library, self.binary):
            with self.subTest(path=path.name):
                self.assertLess(path.stat().st_size, len(before[path]))
                self.assertNotIn(".debug_", self.output("readelf", "-SW", path))
                debug = self.symbols / path.relative_to(self.prefix).with_name(f"{path.name}.debug")
                link = self.root / "link"
                subprocess.run(["objcopy", "-O", "binary", "--only-section=.gnu_debuglink",
                                "--set-section-flags", ".gnu_debuglink=alloc", path, link], check=True)
                data = link.read_bytes()
                link.unlink()
                self.assertEqual(data[:data.index(b"\0")].decode(), debug.name)
                self.assertEqual(int.from_bytes(data[-4:], sys.byteorder), zlib.crc32(debug.read_bytes()))
        # The function name survives in the shipped library, and its address finds the source line by build ID.
        address = next(line.split()[0] for line in self.output("nm", self.library).splitlines()
                       if line.endswith(" T answer"))
        build_id = self.output("readelf", "-n", self.library).split("Build ID: ")[1].split()[0]
        indexed = self.symbols / f".build-id/{build_id[:2]}/{build_id[2:]}.debug"
        # Compilers differ on which line a function starts at, so the unstripped original decides.
        source_line = self.output("addr2line", "-e", original, address)
        self.assertRegex(source_line, r"/answer\.c:[1-9]")
        self.assertEqual(self.output("addr2line", "-e", indexed, address), source_line)

    def test_a_second_run_keeps_the_binaries_and_the_only_copy_of_the_symbols(self):
        self.assertEqual(self.strip().returncode, 0)
        before = self.snapshot()
        self.assertIn("symbols already exist", self.strip().stderr)
        self.symbols = self.root / "other"
        result = self.strip()
        self.assertEqual(result.returncode, 1)
        self.assertIn("already stripped", result.stderr)
        self.assertFalse(self.symbols.exists())
        self.assertEqual(self.snapshot(), before)

    def test_refuses_to_put_symbols_in_the_shipped_prefix(self):
        before = self.snapshot()
        self.symbols = self.prefix / "share/symbols"
        result = self.strip()
        self.assertEqual(result.returncode, 1)
        self.assertIn("must be outside the prefix", result.stderr)
        self.assertEqual(self.snapshot(), before)

    def test_failure_or_a_changed_binary_leaves_the_prefix_as_it_was(self):
        tools = self.root / "tools"
        tools.mkdir()
        fake = tools / "objcopy"
        real = shutil.which("objcopy")
        before = self.snapshot()
        strip_library = 'case "$*" in *--strip-debug*libanswer*)'
        for body, message in (
            (f'{strip_library} exit 1;; esac\nexec "{real}" "$@"', "returned non-zero"),
            (f'{strip_library} set -- --remove-section=.eh_frame "$@";; esac\nexec "{real}" "$@"', "changed more than debug information"),
            (f'{strip_library} set -- --change-start=1 "$@";; esac\nexec "{real}" "$@"', "changed more than debug information"),
        ):
            with self.subTest(message=message):
                fake.write_text(f"#!/bin/sh\n{body}\n")
                fake.chmod(0o755)
                result = self.strip(PATH=f"{tools}:{os.environ['PATH']}")
                self.assertEqual(result.returncode, 1)
                self.assertIn(message, result.stderr)
                self.assertEqual(self.snapshot(), before)
                self.assertFalse(self.symbols.exists())
                self.assertFalse(list(self.root.rglob(".elaris-strip-*")))

    def load_script(self):
        spec = importlib.util.spec_from_file_location("strip_debug", SCRIPT)
        script = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(script)
        return script

    def test_symbols_someone_else_creates_meanwhile_are_kept(self):
        before = self.snapshot()
        existing = self.symbols / "bin/existing"
        run = subprocess.run

        def create_then_run(*arguments, **options):
            existing.parent.mkdir(parents=True, exist_ok=True)
            existing.write_text("not ours\n")
            return run(*arguments, **options)

        with mock.patch("subprocess.run", create_then_run), self.assertRaises(OSError):
            self.load_script().strip_prefix(self.prefix, self.symbols)
        self.assertEqual([path for path in self.symbols.rglob("*") if path.is_file()], [existing])
        self.assertEqual(existing.read_text(), "not ours\n")
        self.assertEqual(self.snapshot(), before)
        self.assertFalse(list(self.root.rglob(".elaris-*")))

    def test_a_failed_replacement_is_rolled_back(self):
        script = self.load_script()
        linked = self.root / "built-library"
        os.link(self.library, linked)
        before = self.snapshot()
        inodes = {path: path.stat().st_ino for path in before}
        replace = os.replace
        failing = set()

        def fail(source, target):
            # The binary is replaced before the library, so a failing library leaves work to undo.
            if (Path(source).relative_to(self.root).parts[0].rsplit("-", 1)[0], target) in failing:
                raise PermissionError(f"cannot write {target}")
            replace(source, target)

        def strip():
            with mock.patch("os.replace", fail):
                script.strip_prefix(self.prefix, self.symbols)

        failing.add((".elaris-strip", self.library))
        with self.assertRaisesRegex(PermissionError, "cannot write"):
            strip()
        self.assertEqual(self.snapshot(), before)
        self.assertEqual({path: path.stat().st_ino for path in before}, inodes)
        self.assertFalse(self.symbols.exists())
        self.assertFalse(list(self.root.rglob(".elaris-*")))

        failing.add((".elaris-originals", self.binary))
        with self.assertRaisesRegex(OSError, "could not restore bin/elaris, originals kept in"):
            strip()
        [originals] = self.root.rglob(".elaris-*")
        self.assertEqual((originals / "bin/elaris").read_bytes(), before[self.binary])
        self.assertEqual(self.library.read_bytes(), before[self.library])
        self.assertFalse(self.symbols.exists())

        # Undo by hand as the message says, then a retry succeeds.
        replace(originals / "bin/elaris", self.binary)
        shutil.rmtree(originals)
        failing.clear()
        strip()
        self.assertEqual(linked.read_bytes(), before[self.library])
        self.assertLess(self.library.stat().st_size, len(before[self.library]))
        self.assertFalse(list(self.root.rglob(".elaris-*")))


if __name__ == "__main__":
    unittest.main()
