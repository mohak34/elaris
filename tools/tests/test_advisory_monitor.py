# SPDX-License-Identifier: GPL-3.0-only

import json
import unittest
from datetime import datetime, timezone
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

from tools import advisory_monitor as monitor

OLD = "a" * 40
NEW = "b" * 40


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
        self.release = {"tag_name": "v1.0.0-beta.2", "published_at": "2026-12-01", "draft": False,
                        "assets": [{"name": f"Elaris-1.0.0-beta.2-{t}.BUILD-INFO.txt"} for t in monitor.TARGETS]}
        for name, options in (("fetch", {"side_effect": self.fetch}), ("main_pin", {"return_value": NEW})):
            mock = patch.object(monitor, name, **options)
            mock.start()
            self.addCleanup(mock.stop)

    def fetch(self, url: str) -> tuple[bytes, str]:
        if "releases/download/" in url:
            self.assertIn("/v1.0.0-beta.2/Elaris-1.0.0-beta.2-", url)
            return f"Ladybird commit: {self.shipped}\n".encode(), ""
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

    def test_published_feed_follows_only_github_pagination(self) -> None:
        link = '<https://api.github.com/repositories/1/security-advisories?after=cursor>; rel="next"'
        pages = [(b"[{}]", link), (b"[{}]", "")]
        with patch.object(monitor, "fetch", side_effect=pages):
            self.assertEqual(len(monitor.github(monitor.LADYBIRD, "security-advisories?state=published")), 2)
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

    def test_cyclonedx_needs_native_cargo_and_platform_updater(self) -> None:
        components = [{"name": "tough", "version": "0.24.0", "purl": "pkg:cargo/tough@0.24.0"},
                      {"name": "curl", "version": "8.24.0#0"}]
        body = json.dumps({"bomFormat": "CycloneDX", "components": components}).encode()
        self.assertEqual(monitor.inventory(body, "linux-x86_64"),
                         {("crates.io", "tough", "0.24.0"), monitor.native("curl", "8.24.0")})
        with self.assertRaises(ValueError):
            monitor.inventory(body, "macos-arm64")
        with self.assertRaises(ValueError):
            monitor.inventory(b'{"bomFormat":"CycloneDX","components":[]}', "linux-aarch64")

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
