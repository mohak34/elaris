"""Resolved release inputs and bundle-specific CycloneDX components."""

import os
import plistlib
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from tools import release_inventory as sbom


class ReleaseInventoryTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.inputs = self.root / "inputs"
        self.inputs.mkdir()
        self.engine = self.root / "vendor/ladybird"
        (self.engine / "Meta/CMake/vcpkg/overlay-ports/ffmpeg").mkdir(parents=True)
        self.bundle = self.root / "app"
        (self.bundle / "lib").mkdir(parents=True)
        (self.bundle / "lib/libelaris_ladybird.so").touch()
        for mocked in (patch.multiple(sbom, ROOT=self.root, ENGINE=self.engine),
                       patch.multiple(sbom.patches, ENGINE=self.engine, PATCH_DIR=self.root),
                       patch.object(sbom.engine, "_output", return_value="a" * 40)):
            mocked.start()
            self.addCleanup(mocked.stop)

    def port(self, triplet, name="zlib", version="1.3", filename="libz.so.1"):
        with (self.inputs / "status").open("a") as status:
            status.write(f"Package: {name}\nArchitecture: {triplet}\nVersion: {version}\n"
                         "Port-Version: 2\nStatus: install ok installed\n\n")
        listing = self.inputs / f"{name}_{version}_{triplet}.list"
        listing.write_text(f"{triplet}/lib/{filename}\n")
        (self.bundle / "lib" / filename).touch()
        return listing

    def test_three_locks_keep_local_patches_distinct_and_reject_unpatched_engine(self):
        crate = '[[package]]\nname = "example"\nversion = "1.0+build"\n'
        registry = crate + f'source = "{sbom.CRATES_IO}"\n'
        (self.root / "Cargo.lock").write_text('[[package]]\nname = "elaris"\nversion = "1"\n' + registry)
        blocker = self.root / "bridge/content-blocker/Cargo.lock"
        blocker.parent.mkdir(parents=True)
        blocker.write_text('[[package]]\nname = "elaris_fetch_rust"\nversion = "1"\n' + crate)
        original = '[[package]]\nname = "libweb_rust"\nversion = "1"\n' + registry
        (self.engine / "Cargo.lock").write_text(original)
        (self.root / "rust-dependencies.patch").write_text(
            '--- a/Cargo.lock\n+++ b/Cargo.lock\n@@ -3 +3 @@\n-version = "1"\n+version = "2"\n')
        staged = self.inputs / "Cargo.lock"
        staged.write_text(original.replace('"1"', '"2"'))
        self.port("arm64-linux-dynamic")
        bom = sbom.inventory("canary-20261221-abcdef0", "arm64-linux-dynamic", self.inputs, self.bundle)
        self.assertEqual(bom["bomFormat"], "CycloneDX")
        self.assertIn(sbom.prop("target", "linux-aarch64"), bom["metadata"]["properties"])
        crates = [item for item in bom["components"] if item["name"] == "example"]
        self.assertEqual(len(crates), 2)
        self.assertEqual(crates[0]["purl"], "pkg:cargo/example@1.0%2Bbuild")
        self.assertIn(sbom.prop("lock", "ladybird"), crates[0]["properties"])
        self.assertNotIn("purl", crates[1])
        self.assertIn(sbom.prop("lock", "content-blocker"), crates[1]["properties"])
        staged.write_text(original)
        with self.assertRaisesRegex(ValueError, "Stale Ladybird"):
            sbom.rust_components(self.inputs)

    def test_resolved_port_revisions_overlays_and_unowned_libraries(self):
        target = "x64-linux-dynamic"
        listing = self.port(target)
        self.port(target, "ffmpeg", "9.1", "libavcodec-ladybird.so.63")
        with (self.inputs / "status").open("a") as status:
            status.write(f"Package: zlib\nFeature: tools\nArchitecture: {target}\nStatus: install ok installed\n\n"
                         "Package: host-only\nArchitecture: x64-linux\nStatus: install ok installed\n")
        components = sbom.native_components(self.inputs, target, self.bundle)
        self.assertEqual([item["name"] for item in components], ["ffmpeg", "zlib"])
        self.assertNotIn("purl", components[0])
        self.assertEqual(components[1]["purl"], f"pkg:vcpkg/zlib@1.3?port_version=2&triplet={target}")
        self.assertIn(sbom.prop("bundled-library", "libz.so.1"), components[1]["properties"])
        (self.bundle / "lib/unknown.so").touch()
        with self.assertRaisesRegex(ValueError, "unknown.so"):
            sbom.native_components(self.inputs, target, self.bundle)
        listing.rename(self.inputs / f"zlib_1.2_{target}.list")
        with self.assertRaisesRegex(ValueError, "Stale vcpkg"):
            sbom.native_components(self.inputs, target, self.bundle)

    def test_sparkle_comes_from_the_configured_framework(self):
        target = "arm64-osx-dynamic"
        self.port(target, filename="libz.dylib")
        with patch.dict(os.environ, {"ELARIS_SPARKLE_SDK": "sdk"}):
            with self.assertRaisesRegex(ValueError, "Sparkle framework"):
                sbom.native_components(self.inputs, target, self.bundle)
            info = self.bundle / "Frameworks/Sparkle.framework/Resources/Info.plist"
            info.parent.mkdir(parents=True)
            info.write_bytes(plistlib.dumps({"CFBundleShortVersionString": "2.11.1"}))
            sparkle = sbom.native_components(self.inputs, target, self.bundle)[-1]
            self.assertEqual(sparkle["purl"], "pkg:github/sparkle-project/sparkle@2.11.1")

    def test_bundled_atomic_runtime_requires_its_package_record(self):
        target = "x64-linux-dynamic"
        self.port(target)
        (self.bundle / "lib/libatomic.so.1").touch()
        with self.assertRaises(FileNotFoundError):
            sbom.native_components(self.inputs, target, self.bundle)
        record = self.bundle / "share/licenses/libatomic/source-package.txt"
        record.parent.mkdir(parents=True)
        record.write_text("gcc-14 14.2.0-1ubuntu1\n")
        runtime = sbom.native_components(self.inputs, target, self.bundle)[-1]
        self.assertEqual((runtime["name"], runtime["version"]), ("gcc-14", "14.2.0-1ubuntu1"))
