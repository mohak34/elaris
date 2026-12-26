# Release dependency inventories

Each tag and rolling canary carries one CycloneDX 1.6 JSON file per target:
`Elaris-<version>-<target>.cdx.json`, for `macos-arm64`, `linux-x86_64` and `linux-aarch64`.
All installers for one target share the same browser bundle inventory. Manual builds expose it as an Actions artifact.

Download the inventory and matching `BUILD-INFO.txt` into one directory. From that directory, for example:

```sh
grep '^SBOM SHA-256: ' Elaris-*-linux-x86_64.BUILD-INFO.txt | sed 's/^SBOM SHA-256: //' | shasum -a 256 -c -
```

Publication checks each filename and digest against build info, then compares the Elaris commit, Ladybird pin,
release version and target with the release checkout and workflow. Each CycloneDX 1.6 inventory must identify
Elaris as the application and include Ladybird, all three Cargo resolutions and target vcpkg ports. Public beta
and stable macOS tags also require the bundled Sparkle framework. The checksum is not a signature.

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
