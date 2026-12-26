# Ladybird security maintenance

This process keeps the pinned engine current without turning routine maintenance into a fork. It applies to
`vendor/ladybird` and Elaris's small integration patches in `bridge/patches/`.

## Pin policy

Use the exact commit of the latest official Ladybird release (currently an alpha) for routine
engine updates. Open a dedicated PR so the release tag, source pin, integration patch changes,
and test results can be reviewed together. Compare with master for upcoming changes; don't
advance the pin to an arbitrary master commit. If an urgent security fix is unavailable in a
tagged release, review and document a targeted backport separately.

## Existing synchronization

The weekly **Ladybird patches** workflow runs `./elaris patches check --upstream`. It detects patches that conflict
with upstream master; it does not check advisories, audit dependency changes, or establish that an engine update is
safe. Before proposing a pin change, use `./elaris patches check --ref <commit>` for the candidate and review each
conflict or fuzzy application. `./elaris patches refresh` is only for patches that have been reviewed and still express
the intended Elaris behavior.

`./elaris engine status` reports the source pin and the local build status. Release workflows record both the Elaris
commit and exact Ladybird commit in `BUILD-INFO.txt`; keep that file with every release artifact.

## Scheduled monitoring

The [Advisory monitor](../.github/workflows/advisory-monitor.yml) runs only on `obliqueco/elaris` `main`.
The security owner should enable Actions failure notifications, check for missed runs and triage failures
privately. Use **Run workflow** on `main` for a full rerun. To reproduce from a clean `main` checkout
with Python 3.11+ and Git, run `python3 -m tools.advisory_monitor` (add `--engine-only` for the shorter check).
No engine build, submodule checkout or credentials are needed.

- **Every six hours:** compare Ladybird's [published advisories](https://github.com/LadybirdBrowser/ladybird/security/advisories)
  and official release tags with the `main` gitlink and the Ladybird commit in all three shipped `BUILD-INFO.txt`
  files. Use the most recently published versioned beta or stable Elaris release, excluding drafts and canaries.
  An untagged pin, conflicting build records or a new unmatched tag requires review. The monitor follows up to
  ten pages per GitHub feed and fails if another page remains or a link leaves the GitHub API host.
- **Daily:** also check [OSV](https://osv.dev/) (including RustSec) against the root, patched Ladybird and
  content-blocker Cargo locks, the Linux `tough` client and Python TUF publication pins. Check the Sparkle SDK
  against its published GitHub advisories and query OSV by upstream repository and version for
  [mapped native ports](../tools/advisory_monitor.py), including patched vcpkg overrides and overlays.
  Compare with each platform's `.cdx.json` release inventory. Only public package coordinates and advisory
  IDs go to OSV. The job never uploads files, posts issues or changes a release.

Before counting shipped packages, the monitor checks each CycloneDX 1.6 inventory's filename and SHA-256
against the matching `BUILD-INFO.txt`, then checks the target, Elaris identity, tag version, commit and Ladybird
revision. The checks establish consistency with the build records. Missing or mismatched inventories fail the run and are
excluded from the comparison. Legacy releases still get the build-record check; their dependency coverage
remains **incomplete**. Vendored Cargo path dependencies use the same upstream crate names and versions in
both scans. Check any upstream match against the local patches before deciding whether it applies.

For a native overlay port, a version match alone cannot establish applicability. Compare the port's pinned
Git `REF` and applied patches with the public upstream fix commits. Record the evidence before dismissing a
match; keep it open for review if the comparison is inconclusive.

The public summary reports counts and coverage gaps. For private triage run
`python3 -m tools.advisory_monitor --details` outside CI to see matching identifiers and package versions.
Keep that output private. A shipped signal absent on `main` suggests a fix **pending release**. Verify the
change and its inclusion in a published artifact before closing the record.

Tag drift, unavailable feeds and advisory matches require review and fail the job. An ambiguous GitHub range
published or edited within seven days also fails the check, while numeric matches remain visible. Review older
ambiguous ranges, unmapped ports and backports by hand. OSV's repository and tag coverage varies.

The exception is a verified [RustSec unmaintained notice](https://github.com/RustSec/advisory-db/blob/main/CONTRIBUTING.md#unmaintained-advisories).
The monitor counts it separately as nonblocking maintenance only when the OSV record matches the crate and
all affected entries explicitly say `unmaintained`. Other matches, mixed records and failed lookups still
require review. Trace transitive dependencies through every parent and check which optional features each
platform ships. Assess security advisories and soundness reports separately, even for the same crate.

## Review cadence and records

- Review the monitor, supported release branch and any privately coordinated notices at least weekly, alongside the
  patch workflow. Review new upstream security fixes and changes touching WebContent IPC, process sandboxes, TLS,
  permissions, storage, local files, cookies, credentials, `vcpkg.json`, and `Cargo.lock`.
- Once a month, compare the current pin with upstream master and the latest supported release branch. Record the
  candidate hashes, advisory or fix identifiers, dependency changes, patch applicability, affected Elaris releases,
  validation results, and the decision to update or defer in the Elaris security issue or release record.
- Map an upstream fix to Elaris builds by comparing the Ladybird hash in each artifact's `BUILD-INFO.txt` with the
  upstream fix commit and its affected range. Record all affected Elaris release tags and the first fixed Elaris tag.
- Keep embargoed details in private issue tracking until the upstream disclosure date. Public release notes should
  identify the fixed versions and affected versions without disclosing an unpatched exploit.

## Priority and response

- **Critical:** sandbox escape, remote code execution, same-origin or cross-site isolation bypass, or unauthorized
  access to local files, credentials, cookies, permissions, or profile data. Stop promoting affected builds, start a
  private triage immediately, and prepare an emergency fixed release as soon as a validated patch is available.
- **High:** a reliable denial of service or a boundary flaw with a constrained impact. Triage within one working day
  and schedule a fix for the next patch release; escalate if it affects private data or the browser's privileged
  processes.
- **Other security fixes:** include the fix in the next monthly engine review and record why deferring it is safe.

If the fix is not yet in upstream, carry the smallest reviewed patch in Elaris's integration layer or ask upstream to
land it. Do not claim that a pin bump fixes an issue unless the relevant behavior and regression coverage were reviewed.

## Update and validation

For each candidate pin:

1. Review the exact upstream commits and dependency manifests since the current pin. Check the Ladybird security policy
   and affected release branch, then identify Elaris artifacts that contain the affected revision.
2. Run `./elaris patches check --ref <commit>`. Resolve and review conflicts; do not silently drop an Elaris patch.
3. Update the submodule pin in its own focused change. Run the locked Rust format, check, Clippy and test commands,
   the bridge's C++ formatting and warning-as-error build, and targeted headless engine security tests. Rebuild the
   engine only when the pin or native engine inputs changed.
4. Record the tested Elaris commit, engine hash, platform, test commands, remaining limitations, and patch decision in
   the public-beta gate register. The release artifact's `BUILD-INFO.txt` must identify the same engine hash.

## Emergency browser releases

For a critical issue, cut a patch version from `main` through the [Release workflow](release.md). Verify the
fixed Ladybird revision in every `BUILD-INFO.txt`, run the targeted security suite and packaging smoke tests,
and complete the platform signing and publication checks. Name affected and fixed versions in the release notes
and ask users to update.

Follow [automatic update publication](update-publication.md) to verify the signed Sparkle appcast for macOS
and TUF metadata for Linux AppImages on the applicable beta and stable channels. Check that each feed offers the
intended artifact. For manual installs and recovery, use the [versioned release and verification steps](release.md#manual-updates-and-security-releases).
The security owner reviews coverage before each beta candidate and after an upstream advisory.
