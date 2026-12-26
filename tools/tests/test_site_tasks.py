# SPDX-License-Identifier: GPL-3.0-only

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import site_tasks

# Exercise the real process and HTTP boundaries without a display or a browser build.
CLIENT = """
import json, os, signal, sys
from contextlib import closing
from http.client import HTTPConnection
from pathlib import Path
from urllib.parse import urlsplit

url = urlsplit(sys.argv[-1])
if sys.argv[1] == "--profile-path":
    root = profile = Path(sys.argv[2])
    status = "fail"
else:
    root = Path(os.environ["ELARIS_DATA_DIR"])
    profile = Path(os.environ["ELARIS_LADYBIRD_PROFILE_DIR"])
    assert profile == root / "profile"
    status = "pass"
assert root.is_absolute() and root.is_dir()
assert "--test-mode" not in sys.argv
if url.scheme == "https":
    assert not list(root.iterdir())
    sys.exit(0)
assert url.hostname == "127.0.0.1"
settings = json.loads((profile / "config/Settings.json").read_text())
assert settings["backgroundNetworking"]["enabled"] is False
assert settings["contentBlockers"]["enabled"] is False
if root != profile:
    config = (root / "config.toml").read_text()
    assert "[content_blocking]\\nenabled = false" in config
    assert "[updates]\\nautomatic_checks = false\\nautomatic_downloads = false" in config
origin = "http://" + url.netloc

def request(method: str, path: str, source: str = origin) -> tuple[int, bytes]:
    with closing(HTTPConnection(url.netloc, timeout=3)) as connection:
        connection.request(method, path, headers={"Origin": source})
        response = connection.getresponse()
        return response.status, response.read()

assert b"data:video/mp4;base64,AAAA" in request("GET", "/")[1]
assert request("GET", "/article")[0] == 200
assert request("GET", "/search?q=red+%26+blue")[0] == 200
assert request("GET", "/search?q=wrong")[0] == 404
assert request("POST", "/playback/pass", "https://other.invalid")[0] == 400
Path(sys.argv[0]).with_suffix(".profile").write_text(str(root))
assert request("POST", "/navigation/" + status)[0] == 204
if status == "pass":
    assert request("POST", "/search/pass")[0] == 204
    signal.alarm(5)
    signal.pause()
"""


class SiteTasksTest(unittest.TestCase):
    def test_partial_reports_survive_timeout_and_early_exit(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            clients = [Path(directory) / name for name in ("elaris", "ladybird")]
            for client in clients:
                client.write_text(f"#!{sys.executable}\n{CLIENT}")
                client.chmod(0o700)
                with site_tasks.launch(client.name, client, "https://example.invalid/") as process:
                    self.assertEqual(process.wait(timeout=3), 0)
            result = subprocess.run(
                [sys.executable, site_tasks.__file__, *clients, "--timeout", "2"],
                check=False,
                capture_output=True,
                text=True,
                timeout=12,
            )
            self.assertEqual(result.returncode, 1, result.stderr)
            rows = json.loads(result.stdout)["tasks"]
            self.assertEqual(rows["navigation"], {"elaris": "pass", "ladybird": "fail"})
            self.assertEqual(rows["search"], {"elaris": "pass", "ladybird": "inconclusive"})
            self.assertEqual(rows["playback"], {"elaris": "timeout", "ladybird": "inconclusive"})
            profiles = [Path(client.with_suffix(".profile").read_text()) for client in clients]
            self.assertNotEqual(*profiles)
            for profile in profiles:
                self.assertFalse(profile.exists())
