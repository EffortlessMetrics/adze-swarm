# Publish Checklist

How to publish the Adze release surface to crates.io.

Current release/publish authorization and the post-publish crates.io install
receipt are tracked in
[`adze-swarm#325`](https://github.com/EffortlessMetrics/adze-swarm/issues/325).
That issue is a tracker, not authorization by itself.

## Versions in the guides

The README, the crate page, the Rustdoc front page and the first tutorials name
the released version in their `[dependencies]`. Change those lines in the commit
that changes the package versions. The CLI test
`first_pages_start_from_the_released_packages` fails until they match. crates.io
shows the README that was packaged, so a mistake there stays until the next
release.

## Publish Order

Crates **must** be published in dependency order. The source of truth for
membership and order is the committed release graph:

```text
policy/release-graph.toml
```

Regenerate and verify it from the ledger-published set:

```bash
cargo run -q -p xtask -- generate-release-graph
cargo run -q -p xtask -- check-release-graph
```

Shell helpers and derived artifacts read that graph; they do not define their
own lists:

| Role | Command / path |
|------|----------------|
| Print ordered crate names | `cargo run -q -p xtask -- print-release-graph` |
| Shell reader | `scripts/release-graph-crates.sh` |
| Derived one-name-per-line list | `scripts/release-crates.txt` (generated; do not hand-edit) |
| Publishability metadata check | `just check-publishable` (`scripts/check-publish.sh`) |
| Release surface validation | `RELEASE_SURFACE_MODE=fixed ./scripts/validate-release-surface.sh` |

The 0.9 microcrate-to-SRP transition is complete. Temporary
`owner-module-migration-target` packages are not allowed in the release surface;
the release gate must pass before publishing.

```bash
cargo run -q -p xtask -- check-package-boundary --release-gate
cargo run -q -p xtask -- check-release-graph
PACKAGE_BOUNDARY_RELEASE_GATE=1 ./scripts/validate-release-surface.sh
```

Durable support crates that remain standalone are recorded by
`docs/adr/ADZE-ADR-0005-durable-published-support-crates.md` and are included
in the release graph while core crates depend on them:

- `adze-bdd-governance-core`
- `adze-common-type-ops-core`
- `adze-linecol-core`
- `adze-parsetable-metadata`

To inspect the current ledger-selected publish order:

```bash
cargo run -q -p xtask -- print-release-graph
```

Do not maintain a separate hand-written crate list in documentation or scripts.
The graph above is the complete release surface: the 12 crates of 0.10.0 and
`adze-engine`, which is not published yet.

## Check archives before publication

From a clean source checkout, package the whole release graph and build
every crate from its archive. This uploads nothing and works before the
versions are on crates.io, because Cargo resolves each crate's siblings
from the archives it just built.

```bash
./scripts/dry-run-publish.sh
```

To check a single crate, verify it against the local versions
of its unpublished dependencies. For example, run these checks for the
grammar IR and GLR core. The helper passes `--allow-dirty`, so first
check that `git status --short` prints nothing.

```bash
./scripts/package-local-release.sh adze-ir --locked
./scripts/package-local-release.sh adze-glr-core --locked
```

Look for Cargo to verify each packaged crate and finish successfully.
`--list` only inventories files. `--no-verify` skips the archive build.
Local patches cannot establish that the dependencies are available on
crates.io.

Check documentation links from the package root. For example, run
`cargo package --locked --list -p adze-tablegen` and look for `README.md`,
`MIGRATING.md`, `LICENSE-APACHE` and `LICENSE-MIT`. After packaging, open
the README in the unpacked crate. A link to `../../LICENSE-MIT` can work
in a checkout and point outside the archive. Link to the copy in the
package instead.

If Cargo reports a lockfile collision between an extracted package and
the checkout, check the development dependencies. The IR integration
tests use GLR core, and GLR core's integration tests use tablegen. Both
test suites live outside their crate archives. Keep those two test-only
dependencies as local paths without versions so Cargo omits them from
the packaged manifests. Keep version requirements on the production
dependencies from tablegen to GLR core and from GLR core to IR.

## Pre-publish verification

For a local candidate, [check the install receipt](verification.md#check-an-install-receipt)
before using it as evidence. A successful harness exit can accompany an
unqualified receipt. Follow the current repository and publication authority.

Once per release candidate, also start
[Local Release Receipt](../../.github/workflows/local-release-receipt.yml) with
`platform` set to `macos` and the candidate's full SHA. The job installs the
command line, takes a new project from init to parse and runs C and C++
scanners on a Mac. It writes no receipt. Don't start it for ordinary changes:
a macOS minute counts as ten Linux minutes.

Publishing happens from public `EffortlessMetrics/adze`, not from
`EffortlessMetrics/adze-swarm`. Before any tag or publish command, first
confirm that public `adze/main` has received the selected `adze-swarm` release
candidate through an explicit public promotion PR. If the trees differ, stop
and run the public promotion plan before continuing. Run this comparison from
the `adze-swarm` preflight checkout with `origin` pointing at
`EffortlessMetrics/adze-swarm` and `public` pointing at
`EffortlessMetrics/adze`. Set `C` to the full SHA of the selected candidate.
Swarm `main` moves on after the freeze, so compare with the candidate itself:

```bash
git fetch origin --prune
git fetch public --prune
git diff --quiet "${C:?Set the candidate commit}" public/main
```

Treat a non-empty diff as a release blocker, not as a reason to publish from
`adze-swarm` or to move release secrets there.

```bash
# Run after committing the manifests and lockfile. The metadata check runs
# cargo package --locked --list and rejects uncommitted package files.
just check-publishable

# Validate the release surface and the microcrate-to-SRP release gate
cargo run -q -p xtask -- check-release-graph
./scripts/check-release-consumers.sh
PACKAGE_BOUNDARY_RELEASE_GATE=1 ./scripts/validate-release-surface.sh

# Repeat for each crate once its dependencies are on crates.io
cargo package --locked -p adze-tablegen
```

## Per-crate checklist

For each crate, before running `cargo publish`:

- [ ] Version matches the selected release
- [ ] Path dependencies included in the published manifest have the correct versions
- [ ] `cargo package -p <crate>` succeeds (no `--allow-dirty`)
- [ ] The packaged README is accurate and its relative links work in the unpacked crate
- [ ] LICENSE-MIT and LICENSE-APACHE are present
- [ ] `description` is meaningful (not a placeholder)
- [ ] The SPDX expression offers the same choice as the workspace (`Apache-2.0 OR MIT`)
- [ ] `repository` points to the correct GitHub URL
- [ ] Explicit `publish = true` or a registry list that includes `"crates-io"`
- [ ] `include` directive lists all needed files
- [ ] No secrets or large binaries in the package (`cargo package --list`)

## Publishing a release

Prepare version edits for the crates, their published dependencies and
`Cargo.lock` in the candidate commit with `./scripts/update-versions.sh X.Y.Z`. If any file changes, qualify
the new commit. Promote that candidate through the public promotion PR.
Only continue from a clean checkout of the matching public
`EffortlessMetrics/adze` main after explicit release authorization.

Run the checks on that commit. Stop on any failure or unexpected working tree
change.

```bash
git status --short
./scripts/check-publish.sh
cargo run -q --locked -p xtask -- check-release-graph
./scripts/check-release-consumers.sh
STRICT_PUBLISH_SURFACE=1 PACKAGE_BOUNDARY_RELEASE_GATE=1 ./scripts/validate-release-surface.sh
```

The release helper publishes in graph order, then creates and pushes the
single release tag. It rejects an existing tag, a version that differs from
the manifests and a checkout that is not the clean tip of public `adze` main.
It also stops before uploading if GitHub or crates.io cannot be read. If a
publish fails partway, run it again from the same commit. It skips the crates
that commit already published. If the fix needs a source change, release a
new version. Leave tag creation to the
helper. If publishing manually, follow the verified graph order, wait for
each dependency to appear on crates.io and tag only after every publish
succeeds.

```bash
# Authorized release on public adze only. Use the selected manifest version.
STRICT_PUBLISH_SURFACE=1 ./scripts/release.sh X.Y.Z

# Verify once the published CLI is visible on crates.io.
cargo run -q -p xtask -- verify-crates-io-install adze-cli --bin adze --version X.Y.Z --locked
```

The crates.io install verifier is the post-publish receipt for any user-facing
`cargo install adze-cli` quickstart claim. Before publishing, inspect the command
plan without touching crates.io. The verifier checks package metadata with the
explicit `crates-io` registry and also installs with `--registry crates-io` so
the receipt cannot be satisfied by the local workspace package or another
configured default registry:

```bash
cargo run -q -p xtask -- verify-crates-io-install adze-cli --bin adze --version X.Y.Z --locked --dry-run
```

Do not treat the dry run as registry proof. It only confirms the post-publish
receipt command shape.

## Troubleshooting

### "no matching package named X found"

Check the dependency name, version and registry. In offline mode, check
whether the required index entry is cached. If the missing crate is part
of this release, use the [local archive check](#check-archives-before-publication)
until its version is available on crates.io.

### "failed to verify package tarball"

Read the underlying Cargo error. For a missing file, check the crate's
`include` list with `cargo package --list -p <crate>`. For a lockfile
collision, compare the two source paths and check the
[test-only dependencies](#check-archives-before-publication).

### Version mismatch

For every workspace path dependency carried into the published manifest,
match its version to the selected crate. For example, the production
dependency on `adze-ir` in `adze-glr-core` uses `version = "0.10.0"` for
the 0.10.0 release. Leave checkout-only test dependencies path-only.
