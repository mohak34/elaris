# Release dependency inventories

Each tag and rolling canary carries one CycloneDX 1.6 JSON file per target:
`Elaris-<version>-<target>.cdx.json`, for `macos-arm64`, `linux-x86_64` and `linux-aarch64`.
All installers for one target share the same browser bundle inventory. Manual builds expose it as an Actions artifact.
For signed macOS builds, the inventory travels with the app in the one-day signing archive. The signing job
checks it against build info before signing and uploads the same file with the signed package for 14 days.
Unsigned macOS test artifacts are kept for three days.

Download the inventory and matching `BUILD-INFO.txt` into one directory. From that directory, for example:

```sh
sed -n 's/^SBOM SHA-256: //p' Elaris-*-linux-x86_64.BUILD-INFO.txt | shasum -a 256 -c -
```

Publication requires one inventory checksum, one Elaris commit and one Ladybird pin in each build record.
It checks the filename and digest, then matches the revisions, release version and target to the checkout and
workflow. Each CycloneDX 1.6 inventory must identify Elaris and Ladybird, include crates.io packages from each
of the three locks and list curl or zlib among the target ports. Linux also requires the `tough` updater client.
Public beta and stable macOS tags require the bundled Sparkle framework. The checksum is not a signature.

## Coverage

- `elaris:lock` identifies the Cargo resolutions for Elaris, Ladybird and the replacement content blocker. A crate
  can occur in several locks. These include build, test, optional and other-platform crates. A match needs a
  reachability check. Path dependencies, including locally patched crates, stay distinct from crates.io releases.
- `elaris:source=vcpkg` covers installed ports for the target triplet, including headers and static libraries.
  `elaris:port-version` records the port revision. `elaris:bundled-library` identifies shared libraries found in
  the assembled bundle. Overlay ports have `elaris:overlay=true`; they omit the default registry package URL.
- The macOS updater framework comes from its bundled plist when configured. Linux's bundled `libatomic.so.1`
  uses the distro source package recorded by packaging. Host libraries, toolchains and installer wrappers are
  outside this inventory.

The engine job preserves CMake's patched `Cargo.lock`, vcpkg status and target file lists under the verified
engine cache manifest. The cache key covers the Ladybird pin and tracked bridge files, including the blocker
lock, vendored blocker and dependency patches. The bundle job runs `python3 -m tools.release_inventory "$ENGINE_KEY"`
with `ELARIS_VERSION` set. It checks the patched lock against the pinned sources, matches port records to file
lists and fails on unknown bundled libraries. The browser lock comes from the bundle checkout so browser-only
changes can reuse a native build.
