# Developing Adze

Use the [command reference](../QUICK_REFERENCE.md) to pick a local check.
For your first grammar, follow [Build your first parser](tutorials/quickstart-10-minutes.md).

## Repository target

Development and CI run in [adze-swarm](https://github.com/EffortlessMetrics/adze-swarm).
[Public Adze](https://github.com/EffortlessMetrics/adze) hosts releases and
accepts external contributions. See [Contributing](../CONTRIBUTING.md) for
the worktree, review and landing process.

## Prerequisites

The [toolchain file](../rust-toolchain.toml) selects Rust 1.95.0, rustfmt
and Clippy. From the repository root, confirm which tools you are using.

```sh
rustc -vV
cargo -V
git status --short
just --list
```

The recipes use Bash. On Windows the [justfile](../justfile) selects Git
for Windows' Bash. Use Python 3.10 or newer for the docs
checks. Some other scripts need `jq`. The Rust starter
works without the Tree-sitter CLI. Check the dependencies of the selected
bridge or native backend before installing system libraries.

## Maintenance lanes

Choose a check for the part of Adze you changed.

| Check | What it covers |
| --- | --- |
| `just test` and `just clippy` | Library targets for `adze`, `adze-ir`, `adze-glr-core` and `adze-tablegen` |
| `just ci-supported` | Those four crates plus `adze-macro`, `adze-tool` and `adze-common` |
| `just ci-product-stable` | Selected README claims and the first-hour journey with a CLI built from the checkout |
| [Package rehearsal](release/candidate-receipt-plan-0.10.0.md) | A separate installation from prepared archives and, when selected, a starter outside the checkout |

`just ci-supported` checks the panic policy, formatting and all-target
Clippy before running tests. See the [supported script](../scripts/ci-supported.sh)
for the validator and doctest selections.

Use the [support tiers](status/SUPPORT_TIERS.md) to tell which features
have evidence. For example, the CLI starter and selected static commands
are **Stabilizing**. The CLI has its own [commands and limitations](../cli/README.md).
The [release graph](../policy/release-graph.toml) defines the package set.

Two required results protect `main` in adze-swarm. Check both
[Rust Small Result](../.github/workflows/em-ci-routed-rust.yml) and
[Product Proof Result](../.github/workflows/product-proof.yml).
A ready pull request gets admission checks. The merge queue tests the
combined change. Check which jobs ran and read the test counts before
crediting a platform. An unselected job provides no execution evidence.

## Quick commands

Use `just fmt` to check formatting. To rewrite files, run `just fmt-fix`
and review `git diff`. For changes to tests or helper code, use the
[all-target lint example](reference/verification.md#lint-and-test-the-code-that-changed).
A library-only check can miss those builds.

### Grammar development

For a standalone parser, start with the
[crate tutorial](tutorials/getting-started.md). The
[grammar crates](../grammars/README.md) in this repository are reference
implementations and integration fixtures. Build the Python fixture with
`cargo build --locked -p adze-python`.

For a new fixture, follow the [Python manifest](../grammars/python/Cargo.toml)
for the runtime and build dependencies. Register the directory in the
root [workspace members](../Cargo.toml). Test an exact typed value and a
rejected input.

The [arithmetic example](../example/README.md) is excluded from the root
workspace. Select its own manifest and lockfile.

```sh
cargo test --locked --manifest-path example/Cargo.toml
cargo run --quiet --locked --manifest-path example/Cargo.toml --example arithmetic_pure_parser -- "10 - 2 * 3"
```

The tree has a `Sub` root with `Number(10)` on the left and `Mul` on
the right. The [generated starter](../QUICK_START.md) uses addition in
place of subtraction.

## Temporary worktree cleanup

After landing, keep your test results and inspect the worktree you own.
From a different checkout of the same repository, replace the example
path with your linked worktree's path.

```sh
just worktree-list
worktree="../adze-wt-example"
scripts/cleanup-worktrees.sh status "$worktree"
git -C "$worktree" status --short --branch --ignored
```

Use Git Bash on Windows for direct shell scripts. The helper's `status`
command classifies the directory and its registration. It does not check
who owns the worktree or whether someone is still using it.

Once you have confirmed ownership and saved any work and artifacts, the
following command **removes that linked directory**.

```sh
scripts/cleanup-worktrees.sh cleanup "$worktree"
```

Cleanup refuses the current checkout, the main clone, a standalone
repository and unregistered paths. It stops for tracked changes, untracked
or ignored files (including local `target/` builds), hidden index entries
and active Git operations. Inspect `git ls-files -v` in the target for
assume-unchanged or skip-worktree paths. The helper re-reads tracked files
and refuses symlinks, custom content conversions, nested repositories,
populated submodules and private references such as `refs/worktree/keep`
and `SAVE_HEAD`. Cleanup requires Git’s files ref storage because some
private references are missing from Git’s ref listing. An empty directory
for an uninitialized fixture submodule is fine.

A branch, remote-tracking branch or tag must retain the current commit.
Git also enforces worktree locks. The worktree’s reflog, `ORIG_HEAD`,
`FETCH_HEAD` and commit message are temporary. Save any commits you still
need on a branch or tag before retrying from outside that directory.

Cleanup never prunes other registrations. If a worktree directory is
temporarily unavailable, check with its owner. Review
`git worktree prune --dry-run --verbose` before using
`just worktree-prune-stale`, which can affect the entire repository.

## Release process

Collect the [candidate receipts](release/candidate-receipt-plan-0.10.0.md)
for one immutable source. The [promotion design](release/history-preserving-promotion-procedure.md)
describes a proposed handoff. A dry run, a passing merge or a local
installation cannot establish that installation from crates.io works.

Public promotion, tagging, signing and publishing require a separate
maintainer decision tracked in [#325](https://github.com/EffortlessMetrics/adze-swarm/issues/325).
The [publish checklist](reference/PUBLISH_CHECKLIST.md) covers the
authorized release and the installation check after publication.

## Code standards

Follow the [project conventions](../CONTRIBUTING.md#code-and-architecture-conventions).
Document public APIs and the safety invariants behind unsafe code. For a
bug fix, show the failing input and assert the expected output after repair.

## Troubleshooting

- To inspect a generated parser, follow the [artifact instructions](../FAQ.md#where-are-the-generated-files)
  and locate the grammar under the crate's build output.
- If a feature disappears when switching workspaces, check the paths of
  both the runtime and its build artifacts. Keep target and build directories
  separate when [troubleshooting a stale build](reference/verification.md#local-and-hosted-builds-disagree).
- If a workspace build runs out of memory, select the package and test
  you need. Use `cargo test --locked -p adze-ir --lib -j 1` to limit
  compilation to one job for the IR library. Test threads are a separate
  setting, controlled by `-- --test-threads=1`.
