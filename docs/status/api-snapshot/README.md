# Public API snapshots (`adze`, #1072)

Each file records the documented public API of `adze` for one Cargo feature
profile. The tool runs rustdoc on the runtime library with a locked dependency
graph. It uses the host platform of the pinned nightly, independently of the
workspace's stable toolchain.

## Check a profile

From a checkout with Rustup, install the compiler recorded by the baselines
and compare one profile without rewriting its file.

```bash
rustup toolchain install nightly-2026-11-12 --profile minimal
cargo xtask api-snapshot --profile default --check
```

Use `--output` to experiment with a separate file. The first command writes
the candidate. The second extracts again and compares with that candidate.

```bash
cargo xtask api-snapshot --profile native-glr --output target/api-review/native-glr.json
cargo xtask api-snapshot --profile native-glr --output target/api-review/native-glr.json --check
```

Each invocation uses its own output directory under Cargo's target directory
and reuses the configured build cache. Cargo's JSON messages identify the
runtime artifact, including when `CARGO_TARGET_DIR` points outside the checkout.
Another profile's `target/doc/adze.json` cannot supply a result.

A failed extraction, missing runtime artifact or fewer than 20 item lines
stops the command before it writes a baseline. Check mode exits nonzero
for a difference in crate, profile, feature selection, extractor identity,
rustdoc format or item lines. Review the reported additions and removals.
Cargo's resolved runtime features must match the profile, including
defaults and implicit dependencies. Review intentional changes in
[`Profile::resolved_features`](../../../xtask/src/api_snapshot.rs) alongside
the manifest. Changing the pinned compiler requires a review of all six
profiles.

## Profiles

| Profile | Cargo selection | Baseline |
|---|---|---|
| `default` | (manifest default = `pure-rust`) | `adze-default.json` |
| `native-glr` | `--features glr` | `adze-native-glr.json` |
| `serialization` | `--features serialization` | `adze-serialization.json` |
| `ts-compat` | `--features ts-compat` | `adze-ts-compat.json` |
| `tree-sitter-c2rust` | `--no-default-features --features tree-sitter-c2rust` | `adze-tree-sitter-c2rust.json` |
| `tree-sitter-standard` | `--no-default-features --features tree-sitter-standard` | `adze-tree-sitter-standard.json` |

An all-features run is not a substitute for these per-profile snapshots.

## Resolved blocker: `tree-sitter-standard`

The profile previously failed closed (no snapshot written) at `29dd540f` with
`error[E0432]: unresolved import tree_sitter` at `runtime/src/lib.rs:261`,
because the crate root re-export named `tree_sitter` while the manifest renames
the dependency. `runtime/src/lib.rs` now aliases
`tree_sitter_runtime_standard as tree_sitter`, so the sixth profile extracts.

Receipt (generated at `955319ce`, re-verified at the rebased `09569d90`):

```text
cargo xtask api-snapshot --profile tree-sitter-standard
api-snapshot: wrote docs/status/api-snapshot/adze-tree-sitter-standard.json
  (profile tree-sitter-standard, 515 items)                     exit 0
cargo xtask api-snapshot --profile tree-sitter-standard --check
api-snapshot: profile tree-sitter-standard matches ... (515 items)  exit 0
cargo check -p adze --no-default-features --features tree-sitter-standard
    Finished `dev` profile ...                                     exit 0
```

Extractor: `cargo xtask api-snapshot (rustdoc-json); rustc
1.102.0-nightly (3ef0c22cd 2026-11-11)`, rustdoc `format_version` 61.
Snapshot profile coverage is now complete: `default`, `native-glr`,
`serialization`, `ts-compat`, `tree-sitter-standard`, `tree-sitter-c2rust`.

## Scope limit: `#[doc(hidden)]` is not in these snapshots

`cargo rustdoc --output-format json` omits `#[doc(hidden)]` items unless
`--document-hidden-items` is also passed, and the extractor does not pass it.
Reachable-but-hidden macro glue is therefore **not** in any baseline; the
extracted denominator is the documented reachable surface. See
`docs/status/API_SURFACE_0.10.0.md` for the measured gap (24 `doc(hidden)`
attributes across the release crates, 21 of them in `adze-glr-core`) and the
open decision about widening extraction.

## Intentional changes

Review intentional API changes against the affected consumers. Regenerate
each affected profile in the same PR and note the change in
[`API_STABILITY.md`](../API_STABILITY.md). For example, after reviewing a
change to the default profile, run these commands.

```bash
cargo xtask api-snapshot --profile default
cargo xtask api-snapshot --profile default --check
```

Recording a visible item does not promote it to Stable.

## Witness (deliberate change)

Validated on this branch: adding
`pub fn api_snapshot_witness() {}` to `runtime/src/lib.rs` makes
`cargo xtask api-snapshot --profile default --check` exit 1 with
`+ function adze::api_snapshot_witness ...`; removing it makes the
same command pass again.
