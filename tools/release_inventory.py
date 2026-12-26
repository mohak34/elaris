"""Write a CycloneDX inventory after a release bundle and print its BUILD-INFO checksum."""

from __future__ import annotations

import hashlib
import json
import os
import plistlib
import re
import sys
import tempfile
from pathlib import Path
from urllib.parse import quote

from tools import notices
from tools.check_ui_source import tomllib
from tools.elaris_cli import patches, release_engine as engine
from tools.elaris_cli.common import ENGINE, ROOT, vcpkg_triplet
from tools.elaris_cli.packaging import LINUX_ATOMIC_RUNTIME

TARGETS = {
    "arm64-osx-dynamic": "macos-arm64",
    "x64-linux-dynamic": "linux-x86_64",
    "arm64-linux-dynamic": "linux-aarch64",
}
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"


def prop(name: str, value: str) -> dict:
    return {"name": f"elaris:{name}", "value": value}


def library(name: str, version: str, source: str, **fields) -> dict:
    if not name.strip() or not version.strip():
        raise ValueError(f"Missing package name or version in {source}")
    return {"type": "library", "name": name, "version": version, "properties": [prop("source", source)], **fields}


def rust_components(inputs: Path) -> list[dict]:
    # CMake redirects Cargo to a staged lock. Never fall back to Ladybird's unpatched checkout on a cache hit.
    staged = inputs / "Cargo.lock"
    patch = patches.PATCH_DIR / "rust-dependencies.patch"
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        if patches._stage(patch, None, root) or patches._apply(patch, root, dry_run=False).returncode:
            raise ValueError("Cannot verify the Ladybird Rust dependency patch")
        if staged.read_bytes() != (root / "Cargo.lock").read_bytes():
            raise ValueError("Stale Ladybird Cargo.lock in engine cache")

    crates = {}
    for label, path, required in (
        ("elaris", ROOT / "Cargo.lock", "elaris"),
        ("ladybird", staged, "libweb_rust"),
        ("content-blocker", ROOT / "bridge/content-blocker/Cargo.lock", "elaris_fetch_rust"),
    ):
        packages = tomllib.loads(path.read_text())["package"]
        if not any(p["name"] == required and "source" not in p for p in packages):
            raise ValueError(f"Missing {required} in {path}")
        for package in packages:
            name, version = package["name"], package["version"]
            source = package.get("source", "path")
            if name == "elaris" and source == "path":
                continue  # The release version is recorded on the application itself.
            identity = name, version, source
            if identity not in crates:
                component = library(name, version, "cargo:" + ("crates.io" if source == CRATES_IO else source))
                if source == CRATES_IO:
                    component["purl"] = f"pkg:cargo/{name}@{quote(version, safe='')}"
                crates[identity] = component
            crates[identity]["properties"].append(prop("lock", label))
    return list(crates.values())


def native_components(inputs: Path, triplet: str, bundle: Path) -> list[dict]:
    ports = {}
    for paragraph in (inputs / "status").read_text().split("\n\n"):
        fields = dict(re.findall(r"^([\w-]+): (.*)$", paragraph, re.MULTILINE))
        if "Feature" in fields or fields.get("Architecture") != triplet:
            continue
        if fields.get("Status") == "install ok installed":
            name = fields["Package"]
            revision = fields.get("Port-Version", "0")
            if name in ports or not revision.isdecimal():
                raise ValueError(f"Invalid installed vcpkg record for {name}")
            ports[name] = fields["Version"], revision

    bundled = {path.name for path in (bundle / "lib").iterdir() if path.is_file()}
    if not any(name.startswith(notices.ELARIS_LIBRARIES) for name in bundled):
        raise ValueError("Missing bundled Elaris bridge")
    other = {name for name in bundled if not name.startswith(notices.LADYBIRD_PREFIXES + notices.ELARIS_LIBRARIES)}
    components = []
    overlays = {path.stem for path in patches.PORT_PATCHES}
    overlays.update(path.name for path in (ENGINE / "Meta/CMake/vcpkg/overlay-ports").iterdir())
    for name, listed_version, files in notices.vcpkg_listings(inputs, triplet):
        if name not in ports:
            raise ValueError(f"Missing or duplicate vcpkg record for {name}")
        version, revision = ports.pop(name)
        if listed_version not in (version, f"{version}#{revision}"):
            raise ValueError(f"Stale vcpkg listing for {name}")
        component = library(name, version, "vcpkg")
        component["properties"].append(prop("port-version", revision))
        if name in overlays:
            component["properties"].append(prop("overlay", "true"))
        else:
            component["purl"] = f"pkg:vcpkg/{name}@{quote(version, safe='')}?port_version={revision}&triplet={triplet}"
        for filename in sorted(files & bundled):
            component["properties"].append(prop("bundled-library", filename))
            other.discard(filename)
        components.append(component)
    if ports or not components:
        raise ValueError(f"Incomplete vcpkg listings for {triplet}: {sorted(ports)}")
    if LINUX_ATOMIC_RUNTIME in other:
        source, version = (bundle / "share/licenses/libatomic/source-package.txt").read_text().split()
        runtime = library(source, version, "debian-source")
        runtime["properties"].append(prop("bundled-library", LINUX_ATOMIC_RUNTIME))
        components.append(runtime)
        other.remove(LINUX_ATOMIC_RUNTIME)
    if other:
        raise ValueError(f"Unaccounted bundle libraries: {sorted(other)}")
    if triplet == "arm64-osx-dynamic":
        framework = bundle / "Frameworks/Sparkle.framework"
        if framework.exists() != bool(os.environ.get("ELARIS_SPARKLE_SDK")):
            raise ValueError("Sparkle framework does not match bundle configuration")
        if framework.exists():
            info = plistlib.loads((framework / "Resources/Info.plist").read_bytes())
            version = info["CFBundleShortVersionString"]
            components.append(library("Sparkle", version, "framework",
                                      purl=f"pkg:github/sparkle-project/sparkle@{version}"))
    return components


def inventory(version: str, triplet: str, inputs: Path, bundle: Path) -> dict:
    pin = engine._output("git", "rev-parse", "HEAD:vendor/ladybird")
    if engine._output("git", "rev-parse", "HEAD", cwd=ENGINE) != pin:
        raise ValueError("Ladybird checkout does not match release pin")
    components = [library("Ladybird", pin, "engine", purl=f"pkg:github/ladybirdbrowser/ladybird@{pin}")]
    components.extend(rust_components(inputs))
    components.extend(native_components(inputs, triplet, bundle))
    return {
        "bomFormat": "CycloneDX", "specVersion": "1.6", "version": 1,
        "metadata": {
            "component": {"type": "application", "name": "Elaris", "version": version},
            "properties": [prop("target", TARGETS[triplet]), prop("commit", engine._output("git", "rev-parse", "HEAD")),
                           prop("coverage", "Cargo lockfiles and installed target ports; may include unused packages")],
        },
        "components": components,
    }


def main() -> None:
    version = os.environ["ELARIS_VERSION"]
    triplet = vcpkg_triplet()
    if triplet not in TARGETS or not re.fullmatch(r"[A-Za-z0-9._-]+", version):
        raise ValueError("Unsupported release target or version")
    engine.validate(sys.argv[1])
    bundle = ROOT / "build" / ("Elaris.app/Contents" if sys.platform == "darwin" else "linux/Elaris")
    bom = inventory(version, triplet, engine.CACHE / "dependencies", bundle)
    path = ROOT / "dist" / f"Elaris-{version}-{TARGETS[triplet]}.cdx.json"
    path.parent.mkdir(exist_ok=True)
    path.write_text(json.dumps(bom, indent=2) + "\n")
    print(f"SBOM SHA-256: {hashlib.sha256(path.read_bytes()).hexdigest()}  {path.name}")


if __name__ == "__main__":
    main()
