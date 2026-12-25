"""Builds the current C++ bridge tests against a restored runtime, without a configured CMake tree.

CI runs this after `.github/actions/bridge-runtime` restores a tested runtime. The files it rebuilds or that the tests
read from the checkout are exactly the ones `release_engine.TEST_ONLY` leaves out of the runtime's key, so extend both
together. Any other changed file under `bridge/` misses the cache and takes the full `./elaris engine build`.
"""

import argparse
import json
import shlex
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from . import cpp
from .common import CPP_BUILD_DIR, ROOT, VCPKG_INSTALLED, vcpkg_triplet

TESTS = ROOT / "bridge" / "tests"
SOURCES = {
    "elaris_ladybird_smoke": TESTS / "smoke.cpp",
    "elaris_ladybird_download_smoke": TESTS / "download_smoke.cpp",
}


def build_command(target: str, database: list[dict]) -> list[str]:
    """The full build's own compiler and flags for this test, linking in the same step."""
    source = SOURCES[target]
    entry = next(entry for entry in database if Path(entry["file"]) == source)
    command = shlex.split(entry["command"])
    command.remove("-c")
    command[command.index("-o") + 1] = str(CPP_BUILD_DIR / "bin" / target)
    suffix = "dylib" if sys.platform == "darwin" else "so"
    libraries = [CPP_BUILD_DIR / "lib", VCPKG_INSTALLED / str(vcpkg_triplet()) / "lib"]
    command.append(str(CPP_BUILD_DIR / "probes" / f"libelaris_session_probes.{suffix}"))
    command += [f"-Wl,-rpath,{path}" for path in (CPP_BUILD_DIR / "probes", *libraries)]
    if sys.platform != "darwin":
        command += [f"-Wl,-rpath-link,{path}" for path in libraries]
    return command


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--tidy", action="store_true", help="run clang-tidy on the rebuilt tests instead")
    if parser.parse_args().tidy:
        cpp.tidy_sources(list(SOURCES.values()))
        return
    database = json.loads((CPP_BUILD_DIR / "compile_commands.json").read_text())
    (CPP_BUILD_DIR / "bin").mkdir(exist_ok=True)
    commands = [build_command(target, database) for target in SOURCES]
    if sys.platform == "darwin":
        # Only the macOS workflow runs the engine feature test, which installs this extension.
        files = sorted(path.name for path in (TESTS / "extension").iterdir())
        commands.append(["cmake", "-E", "chdir", str(TESTS / "extension"),
                         "cmake", "-E", "tar", "cf", str(CPP_BUILD_DIR / "elaris-fixture.xpi"), "--format=zip", *files])
    with ThreadPoolExecutor() as pool:
        results = list(pool.map(lambda command: subprocess.run(command, cwd=CPP_BUILD_DIR, check=False), commands))
    if any(result.returncode for result in results):
        raise SystemExit("elaris: the bridge tests did not build against the restored runtime")


if __name__ == "__main__":
    main()
