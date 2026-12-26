#!/usr/bin/env python3
"""Validate the release asset set and print only the paths intended for publication."""

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path
from urllib.parse import quote

LINUX_ARCHES = ("x86_64", "aarch64")


def properties(item: dict) -> dict[str, list[str]]:
    values = defaultdict(list)
    for entry in item["properties"]:
        name, value = entry["name"], entry["value"]
        if not isinstance(name, str) or not isinstance(value, str) or not value.strip():
            raise ValueError("Invalid inventory property")
        values[name].append(value)
    return values


def check_inventory(bom: dict, target: str, version: str, commit: str, pin: str) -> None:
    metadata = bom["metadata"]
    identity = properties(metadata)
    if (bom["bomFormat"] != "CycloneDX" or bom["specVersion"] != "1.6"
            or type(bom["version"]) is not int or bom["version"] != 1
            or metadata["component"] != {"type": "application", "name": "Elaris", "version": version}
            or identity["elaris:target"] != [target] or identity["elaris:commit"] != [commit]):
        raise ValueError(f"Inventory does not match release: {target}")

    registry_locks = set()
    engines = []
    ports = set()
    has_tough = has_sparkle = False
    for component in bom["components"]:
        name, resolved = component["name"], component["version"]
        if component["type"] != "library" or not all(isinstance(s, str) and s.strip() for s in (name, resolved)):
            raise ValueError(f"Invalid inventory component: {target}")
        fields = properties(component)
        source, = fields["elaris:source"]
        if source == "engine" or name == "Ladybird":
            engines.append((name, resolved, source))
        elif source.startswith("cargo:") and source != "cargo:" and fields["elaris:lock"]:
            if source == "cargo:crates.io":
                if component.get("purl") != f"pkg:cargo/{name}@{quote(resolved, safe='')}":
                    raise ValueError(f"Invalid crates.io package URL: {name}")
                registry_locks.update(fields["elaris:lock"])
                if name == "tough" and "elaris" in fields["elaris:lock"]:
                    has_tough = True
        elif source == "vcpkg":
            revision, = fields["elaris:port-version"]
            if not revision.isdecimal():
                raise ValueError(f"Invalid vcpkg port revision: {name}")
            ports.add(name)
        elif source == "framework" and name == "Sparkle":
            has_sparkle = True
        elif source != "debian-source":
            raise ValueError(f"Unexpected or incomplete inventory source for {name}: {source}")
    if engines != [("Ladybird", pin, "engine")] or registry_locks != {"elaris", "ladybird", "content-blocker"}:
        raise ValueError(f"Incomplete or stale dependency inventory: {target}")
    # Both ports are direct dependencies on all three targets, with known upstream identities.
    if not ports.intersection({"curl", "zlib"}):
        raise ValueError(f"Missing curl or zlib in native inventory: {target}")
    if target.startswith("linux-") and not has_tough:
        raise ValueError(f"Missing crates.io TUF client in Linux inventory: {target}")
    # Only public tags configure the updater. Signed test builds also use a release version.
    public_tag = os.environ.get("GITHUB_REF") == f"refs/tags/v{version}" and "-alpha." not in version
    if target == "macos-arm64" and public_tag and not has_sparkle:
        raise ValueError("Missing Sparkle framework in public macOS inventory")


def require_files(*files: Path) -> None:
    for path in files:
        if path.is_symlink() or not path.is_file() or not path.stat().st_size:
            raise ValueError(f"Missing, empty, or invalid release file: {path}")


def verify_inventories(directory: Path, version: str, *, signing_input: bool = False) -> list[Path]:
    if not re.fullmatch(r"[A-Za-z0-9._-]+", version):
        raise ValueError("Invalid release version")
    commit, pin = subprocess.check_output(
        ["git", "rev-parse", "HEAD", "HEAD:vendor/ladybird"], cwd=Path(__file__).resolve().parents[1], text=True,
    ).splitlines()
    if os.environ.get("GITHUB_SHA", commit) != commit:
        raise ValueError("Checkout does not match release commit")
    targets = {"macos-arm64": directory if signing_input else directory / "macos"}
    if not signing_input:
        targets.update({f"linux-{arch}": directory / "linux" for arch in LINUX_ARCHES})
    files = []
    for target, folder in targets.items():
        stem = f"Elaris-{version}-{target}"
        info = folder / ("BUILD-INFO.txt" if signing_input else f"{stem}.BUILD-INFO.txt")
        inventory = folder / f"{stem}.cdx.json"
        require_files(info, inventory)
        data = inventory.read_bytes()
        digest = hashlib.sha256(data).hexdigest()
        lines = info.read_text().splitlines()
        checksums = [line for line in lines if line.startswith("SBOM SHA-256:")]
        if checksums != [f"SBOM SHA-256: {digest}  {inventory.name}"]:
            raise ValueError(f"Inventory checksum mismatch: {inventory}")
        platform = "macOS arm64" if target == "macos-arm64" else f"Linux {target.removeprefix('linux-')}"
        revisions = [line for line in lines if line.startswith(("Elaris commit:", "Ladybird commit:"))]
        if (lines[0] != f"Elaris {version} ({platform})"
                or revisions != [f"Elaris commit: {commit}", f"Ladybird commit: {pin}"]):
            raise ValueError(f"Build info does not match release: {info}")
        try:
            check_inventory(json.loads(data), target, version, commit, pin)
        except (KeyError, TypeError) as error:
            raise ValueError(f"Malformed inventory: {inventory}") from error
        files.extend((info, inventory))
    return files


def release_assets(directory: Path, version: str) -> list[Path]:
    inventories = verify_inventories(directory, version)
    dmg = directory / "macos" / f"Elaris-{version}-macos-arm64.dmg"
    # Notarization and the DMG checksum are checked by the macOS verifier.
    files = [dmg, dmg.with_suffix(".dmg.sha256")]
    linux_packages = []
    suffixes = [".tar.gz", ".AppImage"]
    if not re.fullmatch(r"canary-\d{8}-[0-9a-f]{7}", version):
        suffixes.extend((".deb", ".rpm"))
    for arch in LINUX_ARCHES:
        stem = directory / "linux" / f"Elaris-{version}-linux-{arch}"
        for suffix in suffixes:
            package = stem.with_name(stem.name + suffix)
            checksum = package.with_name(package.name + ".sha256")
            linux_packages.append((package, checksum))
            files.extend((package, checksum))

    require_files(*files)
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
    return files + inventories


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("version")
    parser.add_argument("--macos-signing-input", action="store_true", help="check only the pre-signing handoff")
    args = parser.parse_args()
    try:
        if args.macos_signing_input:
            verify_inventories(args.directory, args.version, signing_input=True)
        else:
            print(*release_assets(args.directory, args.version), sep="\n")
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(f"Release asset validation failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
