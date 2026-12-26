"""Linux release packaging and publication safeguards."""

import hashlib
import json
import os
import subprocess
import tempfile
import textwrap
import unittest
from pathlib import Path
from unittest.mock import patch

from tools import release_inventory as sbom
from tools.release_assets import release_assets
from tools.elaris_cli.version import application_version

PACKAGER = Path(__file__).resolve().parents[2] / "packaging/linux/make-appimage.sh"
VERSION = application_version()


class LinuxReleaseTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.commit, cls.pin = subprocess.check_output(
            ["git", "rev-parse", "HEAD", "HEAD:vendor/ladybird"], cwd=sbom.ROOT, text=True,
        ).splitlines()

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        env = patch.dict(os.environ, GITHUB_SHA=self.commit, GITHUB_REF="refs/heads/main")
        env.start()
        self.addCleanup(env.stop)

    def write(self, name, data=b"asset"):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return path

    def stage_release(self, version=VERSION, *, sparkle=False):
        def inventory(stem, target):
            rust = []
            crates = [("serde", "1.0.230", "elaris"), ("webrtc-util", "0.17.5", "ladybird"),
                      ("memmap2", "0.9.12", "content-blocker")]
            if target.startswith("linux-"):
                crates.append(("tough", "0.24.0", "elaris"))
            for name, resolved, lock in crates:
                crate = sbom.library(name, resolved, "cargo:crates.io", purl=f"pkg:cargo/{name}@{resolved}")
                crate["properties"].append(sbom.prop("lock", lock))
                rust.append(crate)
            port = sbom.library("zlib", "1.4", "vcpkg")
            port["properties"].append(sbom.prop("port-version", "0"))
            native = [port]
            if target == "macos-arm64" and sparkle:
                native.append(sbom.library("Sparkle", "2.11.1", "framework"))
            triplet = next(key for key, value in sbom.TARGETS.items() if value == target)
            with patch.object(sbom.engine, "_output", side_effect=[self.pin, self.pin, self.commit]), \
                    patch.object(sbom, "rust_components", return_value=rust), \
                    patch.object(sbom, "native_components", return_value=native):
                bom = sbom.inventory(version, triplet, self.root, self.root)
            platform = "macOS arm64" if target == "macos-arm64" else f"Linux {target.split('-')[1]}"
            self.write(stem + ".BUILD-INFO.txt", (
                f"Elaris {version} ({platform})\nElaris commit: {self.commit}\nLadybird commit: {self.pin}\n"
                "Elaris UI: built from this commit (derived from Rune; see third_party/rune/PROVENANCE.md)\n"
            ).encode())
            self.write_inventory(self.root / (stem + ".cdx.json"), bom)

        mac = f"macos/Elaris-{version}-macos-arm64"
        inventory(mac, "macos-arm64")
        for suffix in (".dmg", ".dmg.sha256"):
            self.write(mac + suffix)
        for arch in ("x86_64", "aarch64"):
            linux = f"linux/Elaris-{version}-linux-{arch}"
            inventory(linux, f"linux-{arch}")
            for suffix in (".tar.gz", ".AppImage", ".deb", ".rpm"):
                package = self.write(linux + suffix, arch.encode())
                digest = hashlib.sha256(package.read_bytes()).hexdigest()
                self.write(linux + suffix + ".sha256", f"{digest}  {package.name}\n".encode())

    def write_inventory(self, path, bom):
        path.write_text(json.dumps(bom))
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        info = path.with_name(path.name.replace(".cdx.json", ".BUILD-INFO.txt"))
        header = info.read_text().split("SBOM SHA-256: ")[0]
        info.write_text(f"{header}SBOM SHA-256: {digest}  {path.name}\n")

    def test_both_linux_architectures_are_required(self):
        self.stage_release()
        self.write("macos/SIGNING-INFO.txt", b"internal signing marker")
        assets = release_assets(self.root, VERSION)
        self.assertEqual(len(assets), 24)
        self.assertNotIn("SIGNING-INFO.txt", {path.name for path in assets})
        arm = next(path for path in assets if path.name.endswith("-aarch64.AppImage"))
        arm.unlink()
        with self.assertRaisesRegex(ValueError, "Missing, empty, or invalid"):
            release_assets(self.root, VERSION)

    def test_missing_or_changed_inventory_blocks_publication(self):
        self.stage_release()
        inventories = [path for path in release_assets(self.root, VERSION) if path.name.endswith(".cdx.json")]
        self.assertEqual(len(inventories), 3)
        for path in inventories:
            with self.subTest(path=path):
                path.unlink()
                with self.assertRaisesRegex(ValueError, "Missing"):
                    release_assets(self.root, VERSION)
                path.write_text("changed")
                with self.assertRaisesRegex(ValueError, "Inventory checksum mismatch"):
                    release_assets(self.root, VERSION)
                self.stage_release()
        self.write_inventory(inventories[0], json.loads(inventories[-1].read_text()))
        with self.assertRaisesRegex(ValueError, "does not match release"):
            release_assets(self.root, VERSION)

    def test_matching_checksum_cannot_hide_incomplete_inventory(self):
        self.stage_release()
        path = next((self.root / "macos").glob("*.cdx.json"))
        original = path.read_text()
        for field, change in {
            "zlib only": lambda b: b.update(components=b["components"][-1:]),
            "schema": lambda b: b.update(specVersion="1.5"),
            "missing metadata": lambda b: b.pop("metadata"),
            "application": lambda b: b["metadata"]["component"].update(name="other"),
            "type": lambda b: b["metadata"]["component"].update(type="library"),
            "release version": lambda b: b["metadata"]["component"].update(version="wrong"),
            "commit": lambda b: b["metadata"]["properties"].remove(sbom.prop("commit", self.commit)),
            "engine pin": lambda b: b["components"][0].update(version="b" * 40),
            "blank version": lambda b: b["components"][-1].update(version=""),
            "vcpkg": lambda b: b["components"].pop(),
            "browser": lambda b: b["components"].pop(1),
            "engine crates": lambda b: b["components"].pop(2),
            "blocker": lambda b: b["components"].pop(3),
            "missing lock": lambda b: b["components"][1]["properties"].pop(),
            "wrong registry URL": lambda b: b["components"][1].update(purl="pkg:cargo/other@1.0"),
        }.items():
            with self.subTest(field=field):
                bom = json.loads(original)
                change(bom)
                self.write_inventory(path, bom)
                with self.assertRaises(ValueError):
                    release_assets(self.root, VERSION)

    def test_build_info_must_match_checkout(self):
        self.stage_release()
        info = next((self.root / "linux").glob("*.BUILD-INFO.txt"))
        original = info.read_text()
        for revision in (self.commit, self.pin):
            with self.subTest(revision=revision):
                info.write_text(original.replace(revision, "f" * 40))
                with self.assertRaises(ValueError):
                    release_assets(self.root, VERSION)

    def test_registry_and_native_coverage(self):
        self.stage_release()
        path = next((self.root / "linux").glob("*.cdx.json"))
        original = path.read_text()
        for case in ("paths only", "missing tough", "path tough", "unmapped port"):
            with self.subTest(case=case):
                bom = json.loads(original)
                components = bom["components"]
                if case == "unmapped port":
                    components[-1]["name"] = "unmapped"
                elif case == "missing tough":
                    bom["components"] = [c for c in components if c["name"] != "tough"]
                else:
                    for crate in components:
                        if not crate.get("purl", "").startswith("pkg:cargo/"):
                            continue
                        if case == "paths only" or crate["name"] == "tough":
                            del crate["purl"]
                            crate["properties"][0] = sbom.prop("source", "cargo:path")
                self.write_inventory(path, bom)
                with self.assertRaises(ValueError):
                    release_assets(self.root, VERSION)

    def test_duplicate_or_conflicting_build_records_are_rejected(self):
        self.stage_release()
        info = next((self.root / "macos").glob("*.BUILD-INFO.txt"))
        original = info.read_text()
        for prefix in ("Elaris commit:", "Ladybird commit:", "SBOM SHA-256:"):
            line = next(line for line in original.splitlines() if line.startswith(prefix))
            for extra in (line, f"{prefix} {'f' * 40}"):
                with self.subTest(extra=extra):
                    info.write_text(original + extra + "\n")
                    with self.assertRaises(ValueError):
                        release_assets(self.root, VERSION)

    def test_only_public_tags_require_the_sparkle_framework(self):
        for version in ("0.3.0", "1.0.0-beta.1", "1.0.0"):
            with self.subTest(version=version), patch.dict(os.environ, GITHUB_REF=f"refs/tags/v{version}"):
                self.stage_release(version)
                with self.assertRaises(ValueError):
                    release_assets(self.root, version)
                self.stage_release(version, sparkle=True)
                release_assets(self.root, version)
        with patch.dict(os.environ, GITHUB_REF="refs/tags/v1.0.0-alpha.1"):
            self.stage_release("1.0.0-alpha.1")
            release_assets(self.root, "1.0.0-alpha.1")

    def test_macos_signing_handoff_checks_the_original_inventory(self):
        self.stage_release()
        workflow = (sbom.ROOT / ".github/workflows/release.yml").read_text()
        runner = self.root / "runner"
        (runner / "signing-input").mkdir(parents=True)
        env = dict(os.environ, RUNNER_TEMP=str(runner), ELARIS_VERSION=VERSION)

        def run(step, cwd, *, check=True):
            body = workflow.split(f"      - name: {step}\n")[1].split("\n      - ", 1)[0]
            script = body.split("run: ", 1)[1].removeprefix("|\n")
            return subprocess.run(["bash", "-eo", "pipefail", "-c", textwrap.dedent(script)],
                                  cwd=cwd, env=env, capture_output=True, text=True, check=check)

        (self.root / "build/Elaris.app").mkdir(parents=True)
        (self.root / "build/signing-entitlements").mkdir()
        (self.root / "macos").rename(self.root / "dist")
        source = next((self.root / "dist").glob("*.cdx.json"))
        source.with_name(source.name.replace(".cdx.json", ".BUILD-INFO.txt")).rename(self.root / "build/BUILD-INFO.txt")
        run("Archive the app and its release entitlements for the signing job", self.root)
        archive = runner / "elaris-macos-signing-input.tar"
        archive.rename(runner / "signing-input" / archive.name)
        signing = self.root / "signing"
        signing.mkdir()
        (signing / "tools").symlink_to(sbom.ROOT / "tools")
        run("Restore the assembled app and release entitlements", signing)
        inventory = signing / "build" / source.name
        self.assertTrue(inventory.is_file(), "missing inventory in signing handoff")
        run("Prepare release metadata", signing)
        self.assertEqual(inventory.read_bytes(), source.read_bytes())
        inventory.write_text("changed")
        rejected = run("Prepare release metadata", signing, check=False)
        self.assertNotEqual(rejected.returncode, 0)
        self.assertIn("Inventory checksum mismatch", rejected.stderr)
        inventory.unlink()
        inventory.symlink_to(source)
        self.assertNotEqual(run("Prepare release metadata", signing, check=False).returncode, 0)

    def test_rejects_wrong_linux_checksum(self):
        self.stage_release()
        self.write(f"linux/Elaris-{VERSION}-linux-aarch64.AppImage", b"not the verified image")
        with self.assertRaisesRegex(ValueError, "Checksum mismatch"):
            release_assets(self.root, VERSION)

    def test_rolling_canary_does_not_publish_package_manager_assets(self):
        version = "canary-20261221-abcdef0"
        self.stage_release(version)
        files = release_assets(self.root, version)
        self.assertEqual(len(files), 16)
        self.assertFalse(any(path.suffix in (".deb", ".rpm") for path in files))

    def test_each_installer_requires_matching_bytes_for_both_architectures(self):
        for arch in ("x86_64", "aarch64"):
            for suffix in ("deb", "rpm"):
                with self.subTest(arch=arch, suffix=suffix):
                    self.stage_release()
                    package = self.root / f"linux/Elaris-{VERSION}-linux-{arch}.{suffix}"
                    package.unlink()
                    with self.assertRaisesRegex(ValueError, "Missing"):
                        release_assets(self.root, VERSION)
                    package.write_bytes(b"changed")
                    with self.assertRaisesRegex(ValueError, "Checksum mismatch"):
                        release_assets(self.root, VERSION)

    def test_packager_uses_the_native_architecture(self):
        prefix = self.root / "prefix"
        for directory in ("bin", "lib", "libexec"):
            (prefix / directory).mkdir(parents=True)
        self.write("prefix/share/applications/org.elarisbrowser.Elaris.desktop")
        self.write("prefix/share/icons/hicolor/512x512/apps/org.elarisbrowser.Elaris.png")
        fake_uname = self.write("bin/uname", b'#!/bin/sh\nprintf "%s\\n" "$TEST_MACHINE"\n')
        fake_uname.chmod(0o755)
        tool = self.write("appimagetool", b'''#!/usr/bin/env python3
import os
from pathlib import Path
import sys

header = bytearray(64)
header[:7] = b"\\x7fELF\\x02\\x01\\x01"
header[8:11] = b"AI\\x02"
header[18:20] = {"x86_64": 62, "aarch64": 183}[os.environ["ARCH"]].to_bytes(2, "little")
image = Path(sys.argv[3])
image.write_bytes(header)
image.chmod(0o755)
''')
        image = self.root / "test.AppImage"
        env = {**os.environ, "PATH": f"{fake_uname.parent}:{os.environ['PATH']}"}
        for machine in ("x86_64", "aarch64"):
            with self.subTest(machine=machine):
                executable = bytearray(64)
                executable[:7] = b"\x7fELF\x02\x01\x01"
                executable[18:20] = {"x86_64": 62, "aarch64": 183}[machine].to_bytes(2, "little")
                binary = prefix / "bin/elaris"
                binary.write_bytes(executable)
                binary.chmod(0o755)
                subprocess.run(
                    (str(PACKAGER), str(prefix), str(image), str(tool)),
                    check=True, env={**env, "TEST_MACHINE": machine},
                )
                image_header = image.read_bytes()[:20]
                self.assertEqual(image_header[8:11], b"AI\x02")
                self.assertEqual(int.from_bytes(image_header[18:20], "little"),
                                 {"x86_64": 62, "aarch64": 183}[machine])
