#!/usr/bin/env python3
"""Validate the release asset set and print only the paths intended for publication."""

import argparse
import hashlib
import json
import os
import re
import sys
from pathlib import Path

LINUX_ARCHES = ("x86_64", "aarch64")


def release_assets(directory: Path, version: str) -> list[Path]:
    if not re.fullmatch(r"[A-Za-z0-9._-]+", version):
        raise ValueError("Invalid release version")

    dmg = directory / "macos" / f"Elaris-{version}-macos-arm64.dmg"
    # Notarization and the DMG checksum are checked by the macOS verifier.
    files = [dmg, dmg.with_suffix(".dmg.sha256")]
    targets = {"macos-arm64": dmg.with_suffix("")}
    linux_packages = []
    suffixes = [".tar.gz", ".AppImage"]
    if not re.fullmatch(r"canary-\d{8}-[0-9a-f]{7}", version):
        suffixes.extend((".deb", ".rpm"))
    for arch in LINUX_ARCHES:
        stem = directory / "linux" / f"Elaris-{version}-linux-{arch}"
        targets[f"linux-{arch}"] = stem
        for suffix in suffixes:
            package = stem.with_name(stem.name + suffix)
            checksum = package.with_name(package.name + ".sha256")
            linux_packages.append((package, checksum))
            files.extend((package, checksum))

    for stem in targets.values():
        files.extend(stem.with_name(stem.name + suffix) for suffix in (".BUILD-INFO.txt", ".cdx.json"))
    for path in files:
        if path.is_symlink() or not path.is_file() or not path.stat().st_size:
            raise ValueError(f"Missing, empty, or invalid release file: {path}")

    for target, stem in targets.items():
        info = stem.with_name(stem.name + ".BUILD-INFO.txt")
        inventory = stem.with_name(stem.name + ".cdx.json")
        data = inventory.read_bytes()
        digest = hashlib.sha256(data).hexdigest()
        if f"SBOM SHA-256: {digest}  {inventory.name}" not in info.read_text().splitlines():
            raise ValueError(f"Inventory checksum mismatch: {inventory}")
        bom = json.loads(data)
        metadata = bom.get("metadata", {})
        properties = metadata.get("properties", [])
        commit = os.environ.get("GITHUB_SHA")
        if (bom.get("bomFormat") != "CycloneDX" or not bom.get("components")
                or metadata.get("component", {}).get("version") != version
                or {"name": "elaris:target", "value": target} not in properties
                or (commit and {"name": "elaris:commit", "value": commit} not in properties)):
            raise ValueError(f"Inventory does not match release: {inventory}")

    for package, checksum in linux_packages:
        digest, separator, filename = checksum.read_text().rstrip("\n").partition("  ")
        if not separator or filename != package.name or not re.fullmatch(r"[0-9a-f]{64}", digest):
            raise ValueError(f"Invalid checksum file: {checksum}")
        actual = hashlib.sha256()
        with package.open("rb") as stream:
            for block in iter(lambda: stream.read(1024 * 1024), b""):
                actual.update(block)
        if actual.hexdigest() != digest:
            raise ValueError(f"Checksum mismatch: {package}")
    return files


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("version")
    args = parser.parse_args()
    try:
        print(*release_assets(args.directory, args.version), sep="\n")
    except (OSError, ValueError) as error:
        print(f"Release asset validation failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
