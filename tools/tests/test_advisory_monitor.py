# SPDX-License-Identifier: GPL-3.0-only

import hashlib
import io
import json
import os
import sys
import unittest
from contextlib import redirect_stderr, redirect_stdout
from datetime import datetime, timezone
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

from tools import advisory_monitor as monitor

OLD = "a" * 40
NEW = "b" * 40
COMMIT = "c" * 40
NOTICE = "RUSTSEC-0000-0000"


def component(name: str, version: str, source: str) -> dict:
    return {"type": "library", "name": name, "version": version,
            "properties": [{"name": "elaris:source", "value": source}]}


def inventory(target: str) -> dict:
    components = [
        component("Ladybird", NEW, "engine"),
        dict(component("tough", "0.24.0", "cargo:crates.io"), purl="pkg:cargo/tough@0.24.0"),
        component("curl", "8.24.0", "vcpkg"),
        component("adblock", "1.0.0", "cargo:path"),
        component("naga", "1.0.0", "cargo:path"),
        component("wgpu-hal", "1.0.0", "cargo:path"),
        component("elaris-core", "1.0.0", "cargo:path"),
    ]
    if target == "macos-arm64":
        components.append(component("Sparkle", "2.11.1", "framework"))
    return {
        "bomFormat": "CycloneDX", "specVersion": "1.6", "version": 1,
        "metadata": {
            "component": {"type": "application", "name": "Elaris", "version": "1.0.0-beta.2"},
            "properties": [{"name": "elaris:target", "value": target}, {"name": "elaris:commit", "value": COMMIT}],
        },
        "components": components,
    }


def advisory(expression: str) -> dict:
    now = datetime.now(timezone.utc).isoformat()
    return {
        "ghsa_id": "private fixture detail", "withdrawn_at": None, "updated_at": now, "published_at": now,
        "vulnerabilities": [{"vulnerable_version_range": expression}],
    }


class MonitorTests(unittest.TestCase):
    def setUp(self) -> None:
        self.feed = [advisory(">= 2026.8.0, <= 2026.9.0")]
        self.shipped = OLD
        self.boms = {}
        self.checksum = None
        self.release = {"tag_name": "v1.0.0-beta.2", "published_at": "2026-12-01", "draft": False,
                        "assets": [{"name": f"Elaris-1.0.0-beta.2-{t}.BUILD-INFO.txt"} for t in monitor.TARGETS]}
        for name, options in (("fetch", {"side_effect": self.fetch}), ("main_pin", {"return_value": NEW})):
            mock = patch.object(monitor, name, **options)
            mock.start()
            self.addCleanup(mock.stop)

    def fetch(self, url: str) -> tuple[bytes, str]:
        if "releases/download/" in url:
            self.assertIn("/v1.0.0-beta.2/Elaris-1.0.0-beta.2-", url)
            target, = [t for t in monitor.TARGETS if t in url]
            platform = "macOS arm64" if target == "macos-arm64" else target.replace("linux-", "Linux ")
            info = f"Elaris 1.0.0-beta.2 ({platform})\nElaris commit: {COMMIT}\nLadybird commit: {self.shipped}\n"
            if target in self.boms:
                data = json.dumps(self.boms[target]).encode()
                if url.endswith(".cdx.json"):
                    return data, ""
                digest = self.checksum or hashlib.sha256(data).hexdigest()
                info += f"SBOM SHA-256: {digest}  Elaris-1.0.0-beta.2-{target}.cdx.json\n"
            return info.encode(), ""
        if "security-advisories?state=published" in url:
            return json.dumps(self.feed).encode(), ""
        if monitor.ELARIS in url:
            return json.dumps([dict(self.release, tag_name="canary"), dict(self.release, draft=True),
                               self.release]).encode(), ""
        tags = {"2026.9.0": OLD, "2026.10.0": NEW}
        if "/tags?" in url:
            return json.dumps([{"name": name, "commit": {"sha": sha}} for name, sha in tags.items()]).encode(), ""
        self.assertIn("/releases?", url)
        return json.dumps([{"tag_name": tag, "draft": False} for tag in tags]).encode(), ""

    def test_shipped_signal_persists_until_release(self) -> None:
        report = monitor.monitor(engine_only=True)
        self.assertTrue(report.failed)
        summary = "\n".join(report.lines)
        self.assertIn("advisories, latest shipped: 1", summary)
        self.assertIn("advisories, main: 0", summary)
        self.assertIn("tag drift, latest shipped: 1", summary)
        self.assertIn("pending release", summary)
        self.assertNotIn("private fixture detail", summary)
        self.shipped = NEW
        self.assertFalse(monitor.monitor(engine_only=True).failed)

    def test_unmapped_commit_or_missing_build_record_never_implies_fixed(self) -> None:
        for pin in ("c" * 40, NEW):
            self.shipped = pin
            report = monitor.monitor(engine_only=True)
            self.assertTrue(report.failed)
            self.assertNotIn("pending release", "\n".join(report.lines))
            self.release["assets"].pop()

    def test_missing_or_opaque_feed_requires_review(self) -> None:
        self.shipped = NEW
        for self.feed in ([], [advisory("through commit 1234567")], [{}]):
            self.assertTrue(monitor.monitor(engine_only=True).failed)

    def test_uncertain_range_keeps_confirmed_matches_and_pending_release(self) -> None:
        self.feed.append(advisory("through commit 1234567"))
        report = monitor.monitor(engine_only=True)
        summary = "\n".join(report.lines)
        self.assertTrue(report.failed)
        self.assertIn("uncertain", summary)
        self.assertIn("advisories, latest shipped: 1", summary)
        self.assertIn("pending release", summary)

    def test_published_feed_follows_only_github_pagination(self) -> None:
        link = '<https://api.github.com/repositories/1/security-advisories?after=cursor>; rel="next"'
        pages = [(b"[{}]", link), (b"[{}]", "")]
        for endpoint in ("security-advisories?state=published", "releases", "tags"):
            with patch.object(monitor, "fetch", side_effect=pages):
                self.assertEqual(len(monitor.github(monitor.LADYBIRD, endpoint)), 2)
        with patch.object(monitor, "fetch", return_value=(b"[{}]", link.replace("api.github.com", "example.org"))):
            with self.assertRaises(ValueError):
                monitor.github(monitor.LADYBIRD, "security-advisories?state=published")

    def test_legacy_release_still_checks_main_without_claiming_shipped_coverage(self) -> None:
        self.shipped = NEW
        with (patch.object(monitor, "patched", return_value='[[package]]\nname="engine"\nversion="1"\nsource="registry"'),
              patch.object(monitor, "native_packages", return_value={monitor.native("sparkle", "2.0.0")}),
              patch.object(monitor, "osv", return_value={}) as query):
            report = monitor.monitor(engine_only=False)
        self.assertTrue(report.failed)
        self.assertEqual(3, sum("inventory: incomplete" in line for line in report.lines))
        packages = {name for _, name, _ in query.call_args.args[0]}
        self.assertTrue({"tough", "engine", "adblock", "tuf", "securesystemslib", monitor.SPARKLE_URL} <= packages)

    def supply_inventories(self) -> None:
        self.shipped = NEW
        for target in monitor.TARGETS:
            self.release["assets"].append({"name": f"Elaris-1.0.0-beta.2-{target}.cdx.json"})
            self.boms[target] = inventory(target)
        for mock in (
            patch.object(monitor, "patched", return_value='[[package]]\nname="engine"\nversion="1"\nsource="registry"'),
            patch.object(monitor, "native_packages", return_value={monitor.native("sparkle", "2.11.1")}),
        ):
            mock.start()
            self.addCleanup(mock.stop)

    def test_shipped_inventory_must_match_build_record_and_release(self) -> None:
        self.supply_inventories()
        target = "linux-x86_64"
        with patch.object(monitor, "osv", return_value={}):
            self.assertFalse(monitor.monitor(False).failed)
            for case in ("target", "commit", "app", "version", "spec", "engine", "metadata", "checksum", "updater"):
                with self.subTest(case=case):
                    bom = inventory(target)
                    self.boms[target] = bom
                    self.checksum = None
                    if case == "target":
                        self.boms[target] = inventory("linux-aarch64")
                    elif case == "commit":
                        bom["metadata"]["properties"][1]["value"] = OLD
                    elif case == "app":
                        bom["metadata"]["component"]["name"] = "Other"
                    elif case == "version":
                        bom["metadata"]["component"]["version"] = "0.9.0"
                    elif case == "spec":
                        bom["specVersion"] = "1.5"
                    elif case == "engine":
                        bom["components"][0]["version"] = OLD
                    elif case == "metadata":
                        del bom["metadata"]
                    elif case == "checksum":
                        self.checksum = "0" * 64
                    else:
                        del bom["components"][1]
                    self.assertTrue(monitor.monitor(False).failed)

    def test_shipped_path_crates_are_marked_as_upstream_matches(self) -> None:
        self.supply_inventories()
        path = ("cargo:path", "adblock", "1.0.0")
        with patch.object(monitor, "osv", return_value={path: {"GHSA-example"}}) as query:
            report = monitor.monitor(False)
        self.assertIn("upstream matches for vendored crates: 1", "\n".join(report.lines))
        self.assertIn("OSV, latest shipped: 1 signal", "\n".join(report.lines))
        packages = query.call_args.args[0]
        for name in ("adblock", "naga", "wgpu-hal"):
            self.assertIn(("cargo:path", name, "1.0.0"), packages)
        self.assertFalse(any(p[1] == "elaris-core" for p in packages))
        with patch.object(monitor, "fetch", return_value=(b'{"results":[{}]}', "")) as request:
            monitor.osv({path})
        self.assertEqual(json.loads(request.call_args.args[1])["queries"][0]["package"],
                         {"name": "adblock", "ecosystem": "crates.io"})

    def test_renamed_fork_keeps_its_origin_alongside_the_registry_copy(self) -> None:
        lock = ('[[package]]\nname="rune-tiny-skia-path"\nversion="0.11.4"\n'
                '[[package]]\nname="tiny-skia-path"\nversion="0.11.4"\nsource="registry"\n')
        self.supply_inventories()
        target = "linux-x86_64"
        self.boms[target]["components"].extend([
            component("rune-tiny-skia-path", "0.11.4", "cargo:path"),
            component("tiny-skia-path", "0.11.4", "cargo:crates.io"),
        ])
        build = monitor.shipped_build(self.release)
        shipped = monitor.inventory(json.dumps(self.boms[target]).encode(), target, build)
        expected = {("cargo:path", "tiny-skia-path", "0.11.4"), ("crates.io", "tiny-skia-path", "0.11.4")}
        for scope, packages in (("main", monitor.cargo(lock)), ("shipped", shipped)):
            with self.subTest(scope=scope):
                self.assertEqual({p for p in packages if p[1].endswith("tiny-skia-path")}, expected)

    def test_identifiers_are_local_only(self) -> None:
        self.feed[0]["ghsa_id"] = "GHSA-test-1234"
        output = io.StringIO()
        with redirect_stdout(output):
            report = monitor.monitor(True)
            self.assertNotIn("GHSA-test-1234", output.getvalue() + "\n".join(report.lines))
            monitor.monitor(True, details=True)
            self.assertIn("GHSA-test-1234", output.getvalue())
        with (patch.dict(os.environ, GITHUB_ACTIONS="true"), patch.object(sys, "argv", ["monitor", "--details"]),
              redirect_stderr(io.StringIO()), self.assertRaises(SystemExit)):
            monitor.main()

    def test_only_verified_unmaintained_records_are_nonblocking(self) -> None:
        self.supply_inventories()
        package = ("crates.io", "tough", "0.24.0")
        entry = {"package": {"name": "tough", "ecosystem": "crates.io"},
                 "database_specific": {"informational": "unmaintained"}}
        detail = {"id": NOTICE, "affected": [entry]}
        unavailable = False

        def fetch(url: str) -> tuple[bytes, str]:
            if url == f"https://api.osv.dev/v1/vulns/{NOTICE}":
                if unavailable:
                    raise OSError("fixture")
                return json.dumps(detail).encode(), ""
            return self.fetch(url)

        with patch.object(monitor, "fetch", side_effect=fetch), patch.object(monitor, "osv") as query:
            query.return_value = {package: {NOTICE}}
            report = monitor.monitor(False)
            self.assertFalse(report.failed)
            self.assertIn("maintenance notices: 1", "\n".join(report.lines))
            query.return_value = {package: {NOTICE, "GHSA-other"}}
            self.assertTrue(monitor.monitor(False).failed)
            query.return_value = {package: {NOTICE}}
            for affected in ([], [dict(entry, package={"name": "other"})], [entry, dict(entry, database_specific={})]):
                detail["affected"] = affected
                self.assertTrue(monitor.monitor(False).failed)
            unavailable = True
            detail["affected"] = [entry]
            report = monitor.monitor(False)
            self.assertTrue(report.failed)
            self.assertIn("RustSec details: incomplete", "\n".join(report.lines))
            self.assertIn("OSV, latest shipped: 1 signal", "\n".join(report.lines))

    def test_patch_changes_only_the_temporary_lockfile(self) -> None:
        lock = b'[[package]]\nname = "example"\nversion = "1"\nsource = "registry"\n'
        with TemporaryDirectory() as tmp, patch.object(monitor, "fetch", return_value=(lock, "")):
            path = Path(tmp) / "dependencies.patch"
            path.write_text('--- a/Cargo.lock\n+++ b/Cargo.lock\n@@ -2,3 +2,3 @@\n name = "example"\n'
                            '-version = "1"\n+version = "2"\n source = "registry"\n')
            text = monitor.patched(monitor.LADYBIRD, NEW, "Cargo.lock", path)
            self.assertEqual(monitor.cargo(text), {("crates.io", "example", "2")})

    def test_osv_requires_one_complete_result_per_package(self) -> None:
        packages = {("crates.io", "example", "1")}
        for results in ([], [{"next_page_token": "more"}], [{"error": "unavailable"}], [{"vulns": None}]):
            with patch.object(monitor, "fetch", return_value=(json.dumps({"results": results}).encode(), "")):
                with self.assertRaises(ValueError):
                    monitor.osv(packages)
        with patch.object(monitor, "fetch", return_value=(b'{"results":[{"vulns":[{"id":"RUSTSEC-test"}]}]}', "")):
            self.assertEqual(monitor.osv(packages), {("crates.io", "example", "1"): {"RUSTSEC-test"}})
