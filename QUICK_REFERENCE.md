# Adze development commands

Run these from the root of the [development checkout](https://github.com/EffortlessMetrics/adze-swarm).
For your first parser, start with the [starter tutorial](docs/tutorials/quickstart-10-minutes.md).
For setup and pull requests, see [Contributing](CONTRIBUTING.md).

## While editing

Choose the check that covers your change. Run `just --list` for all recipes.

| Task | Command | Scope |
| --- | --- | --- |
| Check formatting | `just fmt` | Workspace Rust sources and standalone test fixtures |
| Apply formatting | `just fmt-fix` | Writes files. Review `git diff` afterwards. |
| Check types quickly | `just check-fast` | Runtime, IR and GLR with the `dev-fast` profile |
| Run library tests | `just test` | Runtime, IR, GLR and table generation |
| Lint those libraries | `just clippy` | Library targets with warnings denied |
| Check documentation | `just pre-docs` | Strict Rustdoc, API examples and quickstarts |
| Try the [cookbook](docs/reference/parser-cookbook.md) | `just cookbook` | Standalone and runtime examples |

For formatting, bare `no_mangle` attributes, commented debug blocks and
Clippy in one command, run `cargo xtask lint --fast`. This runs Clippy
once on the seven supported crates with default features. Without `--fast`,
Clippy checks the workspace with all features. Both modes show the original
diagnostics and return an error on a failed Clippy run, including dependency
conflicts. For changes to tests, [lint all targets](docs/reference/verification.md#lint-and-test-the-code-that-changed).

Use `--changed-only` to check staged debug blocks, or `--since origin/main`
to select Rust files changed since the merge base. These options only narrow
the debug-block scan. A failed Git query for either scope stops the check.
With neither option, if `git ls-files` exits unsuccessfully, the checks warn
and scan the working tree for bare `no_mangle` attributes and `runtime/src`
for debug blocks. Both scans select Rust files even if Git normally treats
wildcards literally. A non-UTF-8 Rust filename stops the scan.

With `--fix`, the debug-block check repairs the working copies of the
selected files, then Cargo formats the workspace. Resolve index conflicts
before using `--changed-only`. The repair refuses symbolic links and files
under linked directories. Review and stage your changes, then recheck the
index without `--fix`.

Run `just check-dev-tools` to test the helper and these instructions.
On POSIX, `make lint-fast` runs `cargo xtask lint --fast --changed-only`.
If just reports a runtime directory error, set `JUST_TEMPDIR` to a
writable directory or use `make just-check-dev-tools`.
It checks the package preview with the real `xtask` binary, exercises Clippy
failure handling with stand-ins and tests staged changes in a disposable
Git repository. `just ci-supported` includes these checks.

For a CLI change, test the binary or integration target directly. This
[help check](docs/reference/verification.md#check-the-cli-reference)
fails if the filter selects zero tests.

```sh
python3 scripts/run-required-test.py --label "CLI command help" -- cargo test --locked -p adze-cli --test cli_test test_cli_help_for_every_command -- --exact
```

## Before a pull request

- `just ci-supported` runs the [supported checks](docs/DEVELOPER_GUIDE.md#maintenance-lanes)
  for the seven core crates. Use it when the change needs that coverage.
- `just ci-product-plan` lists the stable product checks. Run
  `just ci-product-stable` to execute them, including the checkout-built CLI journey.
- Record the command, revision, features, exit status and actual test counts.
  Follow the [verification guide](docs/reference/verification.md) if local
  and hosted results differ.

## Inspect a release candidate

```sh
just check-release-graph
just print-release-graph
just verify-local-release-install 0.10.0
```

The first two commands check the committed graph and show the crate order.
The last command runs a **dry run**. It cannot establish that the packages
install or that an installed CLI works. Follow the
[candidate receipt plan](docs/release/candidate-receipt-plan-0.10.0.md)
for the Linux and Windows runs on the same revision.

Keep tags, signing and publication out of development checks. The
[release decision](https://github.com/EffortlessMetrics/adze-swarm/issues/325)
is separate from a successful build or merge.
