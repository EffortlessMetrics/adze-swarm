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

Use `just clippy` for a failing exit status on library warnings. The older
`cargo lint --fast` helper can print a passing summary after Clippy fails.
For changes to tests, [lint all targets](docs/reference/verification.md#lint-and-test-the-code-that-changed).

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
