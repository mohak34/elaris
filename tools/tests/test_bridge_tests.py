import re
import unittest
from pathlib import Path
from unittest.mock import patch

from tools.elaris_cli import bridge_tests
from tools.elaris_cli import release_engine as native

ROOT = Path(__file__).resolve().parents[2]
BRIDGE = ROOT / "bridge"


def includes(path: Path) -> list[str]:
    return re.findall(r'^\s*#\s*include\s+[<"]([^>"]+)[>"]', path.read_text(), re.MULTILINE)


class BridgeTestInputs(unittest.TestCase):
    def test_only_rebuilt_or_freshly_read_files_leave_the_runtime_key(self):
        for name in ("smoke.cpp", "download_smoke.cpp", "download_smoke/http_fixture.inc", "extension/popup.js",
                     "smoke.html", "sample.pdf", "session_tls.py"):
            self.assertTrue(native.TEST_ONLY.fullmatch(f"bridge/tests/{name}"), name)
        for name in ("tests/private_session.h", "tests/dev_options.h", "tests/engine_features.cpp",
                     "tests/picture_in_picture.cpp", "tests/passkey_prompter.cpp", "tests/snapshot.cpp",
                     "tests/resize_macos.mm", "tests/new_test.cpp", "src/bridge.cpp", "CMakeLists.txt"):
            self.assertIsNone(native.TEST_ONLY.fullmatch(f"bridge/{name}"), name)

    def test_native_sources_never_include_a_file_outside_the_key(self):
        rebuilt = set(bridge_tests.SOURCES.values()) | set((BRIDGE / "tests/download_smoke").iterdir())
        for path in BRIDGE.rglob("*"):
            if path.suffix not in {".c", ".cpp", ".h", ".inc", ".mm"} or path in rebuilt:
                continue
            for include in includes(path):
                target = (path.parent / include).resolve()
                if target.is_file() and target.is_relative_to(BRIDGE):
                    name = target.relative_to(ROOT).as_posix()
                    self.assertIsNone(native.TEST_ONLY.fullmatch(name), f"{path.name} includes {name}")

    def test_rebuilt_tests_need_no_ladybird_headers(self):
        # A restored runtime has no patched or generated Ladybird headers.
        for path in (*bridge_tests.SOURCES.values(), *(BRIDGE / "tests/download_smoke").iterdir()):
            for include in includes(path):
                local = (path.parent / include).is_file() or (BRIDGE / "include" / include).is_file()
                self.assertTrue(local or re.fullmatch(r"[a-z0-9_]+|(?:[a-z]+/)*[a-z0-9_]+\.h", include),
                                f"{path.name} includes {include}")

    def test_extension_folder_matches_the_files_cmake_packs(self):
        packed = re.search(r"set\(extension_files ([^)]+)\)", (BRIDGE / "CMakeLists.txt").read_text())[1].split()
        self.assertEqual(sorted(packed), sorted(path.name for path in (BRIDGE / "tests/extension").iterdir()))

    def test_command_keeps_the_full_builds_flags_and_links_the_restored_probes(self):
        source = bridge_tests.SOURCES["elaris_ladybird_smoke"]
        database = [
            {"file": "/other.cpp", "command": "c++ -o other.o -c /other.cpp"},
            {"file": str(source), "command": f"ccache clang++ -Werror -std=c++23 -o smoke.o -c {source}"},
        ]
        for platform, suffix in (("linux", "so"), ("darwin", "dylib")):
            with patch.object(bridge_tests.sys, "platform", platform), \
                 patch.object(bridge_tests, "vcpkg_triplet", return_value="triplet"):
                command = bridge_tests.build_command("elaris_ladybird_smoke", database)
            self.assertEqual(command[:4], ["ccache", "clang++", "-Werror", "-std=c++23"])
            self.assertNotIn("-c", command)
            self.assertEqual(command[command.index("-o") + 1],
                             str(bridge_tests.CPP_BUILD_DIR / "bin/elaris_ladybird_smoke"))
            self.assertIn(str(bridge_tests.CPP_BUILD_DIR / f"probes/libelaris_session_probes.{suffix}"), command)
            self.assertEqual(any("rpath-link" in part for part in command), platform == "linux")

    def test_workflows_rebuild_tests_on_a_hit_and_never_cache_them(self):
        action = (ROOT / ".github/actions/bridge-runtime/action.yml").read_text()
        paths = action.split("RUNTIME_PATHS: |\n")[1].split("      run: |")[0].split()
        self.assertEqual([path for path in paths if "/bin" in path], [
            "build/cpp-ladybird/bin/Ladybird.app", "build/cpp-ladybird/bin/elaris_ladybird_engine_features",
        ])
        self.assertFalse([path for path in paths if path.endswith(".xpi")])
        # Pull requests may only read what main saved.
        self.assertRegex(action, r"event_name == 'push' && github\.ref == 'refs/heads/main'\n      uses: actions/cache@")
        self.assertRegex(action, r"event_name == 'pull_request'\n      uses: actions/cache/restore@")
        for name in ("linux", "macos"):
            workflow = (ROOT / f".github/workflows/ladybird-bridge-{name}.yml").read_text()
            build = workflow.index("tools.elaris_cli.bridge_tests")
            step = workflow[workflow.rindex("- name:", 0, build):build]
            self.assertIn("if: steps.runtime.outputs.hit == 'true'", step)
            self.assertLess(build, workflow.index("run: ctest" if name == "macos" else "ctest --test-dir"))


if __name__ == "__main__":
    unittest.main()
