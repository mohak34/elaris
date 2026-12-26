# SPDX-License-Identifier: GPL-3.0-only
"""Compare public advisory feeds with main and the latest versioned Elaris release."""

from __future__ import annotations

import argparse
import hashlib
import json
import operator
import os
import re
import subprocess
import tempfile
from collections.abc import Callable
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone
from http.client import HTTPException, HTTPMessage, HTTPResponse
from pathlib import Path
from typing import TypeVar
from urllib.request import HTTPRedirectHandler, Request, build_opener

from tools.check_ui_source import tomllib
from tools.elaris_cli.patches import PATCH_DIR, PORT_PATCHES, ROOT

LADYBIRD = "LadybirdBrowser/ladybird"
ELARIS = "obliqueco/elaris"
SPARKLE = "sparkle-project/Sparkle"
SPARKLE_URL = f"https://github.com/{SPARKLE}.git"
TARGETS = {"macos-arm64": "macOS arm64", "linux-x86_64": "Linux x86_64", "linux-aarch64": "Linux aarch64"}
SHA = r"[0-9a-f]{40}"
VERSION = r"[0-9]+\.[0-9]+\.[0-9]+"
Package = tuple[str, str, str]  # Source, package name, version
T = TypeVar("T")

# OSV's GIT ecosystem uses upstream repository URLs, not vcpkg port names.
NATIVE = {
    "brotli": "google/brotli", "curl": "curl/curl", "expat": "libexpat/libexpat",
    "ffmpeg": "FFmpeg/FFmpeg", "freetype": "freetype/freetype", "harfbuzz": "harfbuzz/harfbuzz",
    "icu": "unicode-org/icu", "libavif": "AOMediaCodec/libavif", "libjpeg-turbo": "libjpeg-turbo/libjpeg-turbo",
    "libpng": "pnggroup/libpng", "libvpx": "webmproject/libvpx", "libwebp": "webmproject/libwebp",
    "nghttp2": "nghttp2/nghttp2", "openssl": "openssl/openssl", "pcre2": "PCRE2Project/pcre2",
    "pdfjs": "mozilla/pdf.js", "sparkle": SPARKLE, "spirv-tools": "KhronosGroup/SPIRV-Tools",
    "sqlite3": "sqlite/sqlite", "zlib": "madler/zlib",
}


class ReleaseRedirect(HTTPRedirectHandler):
    def redirect_request(self, req: Request, fp: HTTPResponse, code: int, msg: str,
                         headers: HTTPMessage, newurl: str) -> Request | None:
        if req.host != "github.com" or not newurl.startswith("https://release-assets.githubusercontent.com/"):
            raise ValueError("Unexpected redirect")
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def fetch(url: str, data: bytes | None = None) -> tuple[bytes, str]:
    headers = {"Content-Type": "application/json"} if data else {}
    with build_opener(ReleaseRedirect).open(Request(url, data, headers), timeout=30) as response:
        body = response.read(16_000_001)
        if len(body) > 16_000_000:
            raise ValueError("Oversized response")
        return body, response.headers.get("Link", "")


def github(repo: str, endpoint: str) -> list[dict]:
    url = f"https://api.github.com/repos/{repo}/{endpoint}"
    url += ("&" if "?" in endpoint else "?") + "per_page=100"
    rows = []
    for _ in range(10):
        body, links = fetch(url)
        page = json.loads(body)
        if not isinstance(page, list):
            raise ValueError("Missing GitHub feed")
        rows.extend(page)
        if 'rel="next"' not in links:
            return rows
        match = re.search(r'<(https://api\.github\.com/[^>]+)>; rel="next"', links)
        if not match:
            raise ValueError("Invalid pagination")
        url = match[1]
    raise ValueError("Incomplete GitHub feed")


def latest_release() -> dict:
    return max(
        (r for r in github(ELARIS, "releases") if not r["draft"]
         and re.fullmatch(rf"v{VERSION}(?:-beta\.[0-9]+)?", r["tag_name"])),
        key=lambda r: r["published_at"],
    )


def asset(release: dict, target: str, suffix: str) -> bytes:
    tag = release["tag_name"]
    name = f"Elaris-{tag[1:]}-{target}.{suffix}"
    if name not in {item["name"] for item in release["assets"]}:
        raise ValueError("Missing release inventory")
    return fetch(f"https://github.com/{ELARIS}/releases/download/{tag}/{name}")[0]


@dataclass
class Build:
    version: str
    commit: str
    pin: str
    records: dict[str, str]


def shipped_build(release: dict) -> Build:
    version = release["tag_name"][1:]
    revisions = set()
    records = {}
    for target, platform in TARGETS.items():
        info = asset(release, target, "BUILD-INFO.txt").decode()
        if info.splitlines()[0] != f"Elaris {version} ({platform})":
            raise ValueError("Unexpected build identity")
        commit, = re.findall(rf"^Elaris commit: ({SHA})$", info, re.M)
        pin, = re.findall(rf"^Ladybird commit: ({SHA})$", info, re.M)
        revisions.add((commit, pin))
        records[target] = info
    (commit, pin), = revisions
    return Build(version, commit, pin, records)


def main_pin() -> str:
    tree = subprocess.check_output(["git", "ls-tree", "HEAD", "vendor/ladybird"], cwd=ROOT, text=True)
    pin, = re.findall(rf"^160000 commit ({SHA})\tvendor/ladybird$", tree)
    return pin


def engine_versions() -> dict[str, str]:
    releases = {r["tag_name"] for r in github(LADYBIRD, "releases") if not r["draft"]}
    tags = {t["commit"]["sha"]: t["name"] for t in github(LADYBIRD, "tags")
            if re.fullmatch(VERSION, t["name"]) and re.fullmatch(SHA, t["commit"]["sha"])}
    if not tags or max(tags.values(), key=numeric) not in releases or not releases.issubset(tags.values()):
        raise ValueError("Tags and releases disagree")
    return {sha: tag for sha, tag in tags.items() if tag in releases}


def numeric(version: str) -> tuple[int, ...]:
    return tuple(map(int, version.split(".")))


def affected(version: str, expression: str) -> bool | None:
    """Only decide simple, fully numeric GitHub ranges; commit prose needs review."""
    comparisons = {"<": operator.lt, "<=": operator.le, ">": operator.gt, ">=": operator.ge, "=": operator.eq}
    matches = []
    for part in expression.split(","):
        match = re.fullmatch(rf"(<=|>=|<|>|=)?\s*({VERSION})", part.strip())
        if not match:
            return None
        matches.append(comparisons[match[1] or "="](numeric(version), numeric(match[2])))
    return all(matches)


def advisories(repo: str) -> list[dict]:
    rows = github(repo, "security-advisories?state=published")
    if not rows:
        raise ValueError("Empty published feed")
    return [row for row in rows if not row["withdrawn_at"]]


def signals(rows: list[dict], version: str) -> tuple[set[str], int, int]:
    if not re.fullmatch(VERSION, version):
        raise ValueError("Unknown release version")
    result = set()
    uncertain = older = 0
    since = datetime.now(timezone.utc) - timedelta(days=7)
    for row in rows:
        recent = max(datetime.fromisoformat(row[key].replace("Z", "+00:00"))
                     for key in ("published_at", "updated_at")) >= since
        ranges = [v["vulnerable_version_range"] for v in row["vulnerabilities"]] or [""]
        for expression in ranges:
            match = affected(version, expression or "")
            if match is None:
                if recent:
                    uncertain += 1
                else:
                    older += 1
            if match:
                identifier = row["ghsa_id"]
                if not isinstance(identifier, str) or not identifier:
                    raise ValueError("Missing advisory ID")
                result.add(identifier)
    return result, uncertain, older


def patched(repo: str, revision: str, path: str, patch: Path) -> str:
    """Apply just the manifest hunks to disposable copies. Never check out or build upstream."""
    if not re.fullmatch(SHA, revision):
        raise ValueError("Invalid revision")
    body, _ = fetch(f"https://raw.githubusercontent.com/{repo}/{revision}/{path}")
    with tempfile.TemporaryDirectory() as tmp:
        file = Path(tmp) / path.removeprefix("ports/")
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(body)
        relative = file.relative_to(tmp).as_posix()
        subprocess.run(["git", "apply", f"--include={relative}", str(patch)], cwd=tmp,
                       check=True, capture_output=True)
        if file.read_bytes() == body:
            raise ValueError("Missing manifest patch")
        return file.read_text()


def vendored_crates() -> dict[str, str]:
    """Map path dependencies to their upstream crates.io names for both inventory sources."""
    patches = tomllib.loads((ROOT / "Cargo.toml").read_text())["patch"]["crates-io"]
    return {name: name for name in patches} | {"adblock": "adblock", "rune-tiny-skia-path": "tiny-skia-path"}


def cargo(text: str, required: str | None = None) -> set[Package]:
    vendored = vendored_crates()
    packages = set()
    for item in tomllib.loads(text)["package"]:
        name, version = item["name"], item["version"]
        if item.get("source"):
            packages.add(("crates.io", name, version))
        elif name in vendored:
            packages.add(("cargo:path", vendored[name], version))
    if not packages or (required and not any(p[1] == required for p in packages)):
        raise ValueError("Incomplete lockfile")
    return packages


def native(name: str, version: str) -> Package:
    return "GIT", f"https://github.com/{NATIVE[name]}.git", version.split("#")[0]


def native_packages(pin: str) -> set[Package]:
    patch = PATCH_DIR / "native-dependencies.patch"
    manifest = json.loads(patched(LADYBIRD, pin, "vcpkg.json", patch))
    versions = {p["name"]: p["version"] for p in manifest["overrides"]}
    overlay = "Meta/CMake/vcpkg/overlay-ports/libvpx/vcpkg.json"
    versions["libvpx"] = json.loads(patched(LADYBIRD, pin, overlay, patch))["version"]
    for port in PORT_PATCHES:
        path = f"ports/{port.stem}/vcpkg.json"
        data = patched("microsoft/vcpkg", manifest["builtin-baseline"], path, port)
        versions[port.stem] = json.loads(data)["version"]
    sparkle, = re.findall(r'^VERSION = "([^"]+)"$', (ROOT / "packaging/macos/sparkle.py").read_text(), re.M)
    if versions["sparkle"].split("#")[0] != sparkle:
        raise ValueError("Conflicting SDK versions")
    return {native(name, versions[name]) for name in NATIVE}


def tuf_packages() -> set[Package]:
    workflow = (ROOT / ".github/workflows/update-publication.yml").read_text()
    pins = re.findall(r"\b(tuf|securesystemslib)(?:\[crypto\])?==([0-9.]+)", workflow)
    if {name for name, _ in pins} != {"tuf", "securesystemslib"}:
        raise ValueError("Unknown publisher pins")
    return {("PyPI", name, version) for name, version in pins}


def property_value(item: dict, name: str) -> str:
    value, = [p["value"] for p in item["properties"] if p["name"] == f"elaris:{name}"]
    return value


def inventory(body: bytes, target: str, build: Build) -> set[Package]:
    filename = f"Elaris-{build.version}-{target}.cdx.json"
    checksum, = [line for line in build.records[target].splitlines() if line.startswith("SBOM SHA-256:")]
    if checksum != f"SBOM SHA-256: {hashlib.sha256(body).hexdigest()}  {filename}":
        raise ValueError("Inventory checksum mismatch")
    bom = json.loads(body)
    metadata = bom["metadata"]
    app = metadata["component"]
    if (bom["bomFormat"] != "CycloneDX" or bom["specVersion"] != "1.6"
            or app["type"] != "application" or app["name"] != "Elaris" or app["version"] != build.version
            or property_value(metadata, "target") != target or property_value(metadata, "commit") != build.commit):
        raise ValueError("Inventory does not match this build")
    vendored = vendored_crates()
    engines = []
    packages = set()
    for item in bom["components"]:
        name, version = item["name"], item["version"]
        if not isinstance(name, str) or not name or not isinstance(version, str) or not version:
            raise ValueError("Incomplete component")
        source = property_value(item, "source")
        if name == "Ladybird" or source == "engine":
            engines.append((item["type"], name, version, source))
        elif source == "cargo:crates.io":
            packages.add(("crates.io", name, version))
        elif source == "cargo:path" and name in vendored:
            packages.add(("cargo:path", vendored[name], version))
        elif source == "framework" and name == "Sparkle" and target == "macos-arm64":
            packages.add(native("sparkle", version))
        elif source == "vcpkg" and name in NATIVE and name != "sparkle":
            packages.add(native(name, version))
    if engines != [("library", "Ladybird", build.pin, "engine")]:
        raise ValueError("Unknown Ladybird build")
    crates = {name for eco, name, _ in packages if eco == "crates.io"}
    ports = {name for eco, name, _ in packages if eco == "GIT"}
    if not crates or not ports - {SPARKLE_URL}:
        raise ValueError("Missing Cargo or native inventory")
    if target == "macos-arm64" and len([p for p in packages if p[1] == SPARKLE_URL]) != 1:
        raise ValueError("Unknown Sparkle version")
    if target.startswith("linux-") and "tough" not in crates:
        raise ValueError("Missing TUF client")
    return packages


def osv(packages: set[Package]) -> dict[Package, set[str]]:
    ordered = sorted(packages)
    hits = {}
    for offset in range(0, len(ordered), 500):
        batch = ordered[offset:offset + 500]
        for eco, name, version in batch:
            if not re.fullmatch(r"[a-zA-Z0-9.+_-]{1,128}", version):
                raise ValueError("Invalid version")
            if eco != "GIT" and not re.fullmatch(r"[a-zA-Z0-9_-]{1,128}", name):
                raise ValueError("Invalid package")
        queries = [{"package": {"ecosystem": "crates.io" if eco == "cargo:path" else eco, "name": name},
                    "version": version}
                   for eco, name, version in batch]
        body, _ = fetch("https://api.osv.dev/v1/querybatch", json.dumps({"queries": queries}).encode())
        results = json.loads(body)["results"]
        if len(results) != len(batch):
            raise ValueError("Partial OSV response")
        for package, result in zip(batch, results):
            if result.get("next_page_token") or result.keys() - {"vulns", "next_page_token"}:
                raise ValueError("Incomplete OSV query")
            vulns = result.get("vulns", [])
            if not isinstance(vulns, list):
                raise ValueError("Invalid OSV result")
            if vulns:
                ids = {v["id"] for v in vulns}
                if not all(isinstance(identifier, str) and identifier for identifier in ids):
                    raise ValueError("Missing OSV ID")
                hits[package] = ids
    return hits


def unmaintained(identifier: str) -> set[str]:
    """Only downgrade a RustSec record if every entry explicitly describes unmaintained crates."""
    body, _ = fetch(f"https://api.osv.dev/v1/vulns/{identifier}")
    detail = json.loads(body)
    if detail["id"] != identifier or detail.get("withdrawn") or not detail["affected"]:
        raise ValueError("Unverified advisory")
    names = set()
    for entry in detail["affected"]:
        if (entry["package"]["ecosystem"] != "crates.io"
                or entry.get("database_specific", {}).get("informational") != "unmaintained"):
            return set()
        names.add(entry["package"]["name"])
    return names


class Report:
    """Only fixed labels and counts reach public logs, including when parsing fails."""

    def __init__(self, details: bool = False) -> None:
        self.lines: list[str] = []
        self.details = details
        self.failed = False

    def check(self, label: str, read: Callable[[], T]) -> T | None:
        try:
            return read()
        except (OSError, HTTPException, subprocess.SubprocessError, ValueError, TypeError, LookupError,
                AttributeError, RecursionError, OverflowError):
            self.lines.append(f"- {label}: incomplete or uncertain")
            self.failed = True
            return None

    def compare(self, label: str, matches: dict[str, set[str]], *, complete: bool = True) -> None:
        for scope, found in matches.items():
            self.lines.append(f"- {label}, {scope}: {len(found)} signal{'s' if len(found) != 1 else ''}")
            self.failed |= bool(found)
        if complete and "main" in matches and matches.get("latest shipped", set()) - matches["main"]:
            self.lines.append(f"- {label}: shipped signal absent on main; verify possible fix pending release")

    def github_signals(self, repo: str, versions: dict[str, str]) -> None:
        rows = self.check(f"{repo} advisories", lambda: advisories(repo))
        if rows is None:
            return
        matches = {}
        uncertain = older = 0
        for scope, version in versions.items():
            found = self.check(f"{repo} range, {scope}", lambda: signals(rows, version))
            if found is not None:
                matches[scope], uncertain, older = found
                if self.details:
                    for identifier in sorted(matches[scope]):
                        if re.fullmatch(r"GHSA-[a-z0-9-]+", identifier):
                            print(repo, scope, identifier)
        if uncertain:
            self.lines.append(f"- {repo}: {uncertain} recent ranges uncertain")
            self.failed = True
        if older:
            self.lines.append(f"- {repo}: older ranges for manual review: {older}")
        self.compare(f"{repo} advisories", matches)

    def osv_signals(self, scopes: dict[str, set[Package]], hits: dict[Package, set[str]], complete: bool) -> None:
        rustsec = {i for p, ids in hits.items() if p[0] in ("crates.io", "cargo:path")
                   for i in ids if re.fullmatch(r"RUSTSEC-[0-9]{4}-[0-9]{4,}", i)}
        notices = {i: self.check("RustSec details", lambda: unmaintained(i)) or set() for i in sorted(rustsec)}
        matches = {}
        for scope, packages in scopes.items():
            if not packages:
                continue
            blocking, maintenance, patched = set(), set(), set()
            for package in sorted(packages & hits.keys()):
                source, name, version = package
                for identifier in sorted(hits[package]):
                    notice = source in ("crates.io", "cargo:path") and name in notices.get(identifier, set())
                    (maintenance if notice else blocking).add(identifier)
                    if source == "cargo:path":
                        patched.add(identifier)
                    if self.details and re.fullmatch(r"[a-zA-Z0-9._-]{1,128}", identifier):
                        print(scope, source, name, version, identifier, "maintenance" if notice else "review")
            self.lines.append(f"- OSV, {scope}: {len(packages)} package versions checked; "
                              f"maintenance notices: {len(maintenance)}; upstream matches for vendored crates: {len(patched)}")
            matches[scope] = blocking
        self.compare("OSV", matches, complete=complete)


def dependencies(report: Report, pin: str | None, release: dict | None, build: Build | None) -> None:
    check = report.check
    root = check("Root lock", lambda: cargo((ROOT / "Cargo.lock").read_text(), "tough"))
    blocker_lock = ROOT / "bridge/content-blocker/Cargo.lock"
    blocker = check("Content blocker lock", lambda: cargo(blocker_lock.read_text(), "adblock"))
    engine = ports = None
    if pin:
        patch = PATCH_DIR / "rust-dependencies.patch"
        engine = check("Patched engine lock", lambda: cargo(patched(LADYBIRD, pin, "Cargo.lock", patch)))
        ports = check("Native dependencies", lambda: native_packages(pin))
    publisher = check("TUF publisher", tuf_packages)
    sources = (root, engine, blocker, ports, publisher)
    main = set().union(*(s for s in sources if s))
    shipped: set[Package] = set()
    if release and build:
        for target in TARGETS:
            packages = check(f"Shipped {target} inventory",
                             lambda: inventory(asset(release, target, "cdx.json"), target, build))
            shipped.update(packages or set())

    scopes = {"main": main, "latest shipped": shipped}
    sparkle = {scope: version for scope, packages in scopes.items() for _, name, version in packages
               if name == SPARKLE_URL}
    report.github_signals(SPARKLE, sparkle)
    hits = check("OSV (including RustSec)", lambda: osv(main | shipped))
    if hits is not None:
        report.osv_signals(scopes, hits, complete=all(sources))


def monitor(engine_only: bool, details: bool = False) -> Report:
    report = Report(details)
    check = report.check
    release = check("Latest Elaris release", latest_release)
    pin = check("Main pin", main_pin)
    build = check("Shipped build records", lambda: shipped_build(release)) if release else None
    tags = check("Ladybird tags and releases", engine_versions)
    versions = {}
    if tags:
        latest = max(tags.values(), key=numeric)
        for scope, commit in (("main", pin), ("latest shipped", build.pin if build else None)):
            if commit:
                version = check(f"Official tag, {scope}", lambda: tags[commit])
                if version:
                    versions[scope] = version
        report.compare("Ladybird tag drift", {s: {"behind"} if v != latest else set() for s, v in versions.items()})
    report.github_signals(LADYBIRD, versions)
    if not engine_only:
        dependencies(report, pin, release, build)
    return report


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine-only", action="store_true")
    parser.add_argument("--details", action="store_true", help="Print identifiers for private local triage")
    args = parser.parse_args()
    if args.details and any(key in os.environ for key in ("CI", "GITHUB_ACTIONS", "GITHUB_STEP_SUMMARY")):
        parser.error("Detailed output is available only outside CI")
    report = monitor(args.engine_only, args.details)
    summary = "\n".join(["## Advisory monitoring", *report.lines,
                         "Review signals and coverage gaps privately. See docs/ladybird-security-maintenance.md."])
    print(summary)
    if path := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(path, "a") as file:
            print(summary, file=file)
    return int(report.failed)


if __name__ == "__main__":
    raise SystemExit(main())
