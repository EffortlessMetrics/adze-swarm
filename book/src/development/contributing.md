# Contributing

For a bug report, include the smallest grammar and input that reproduce the
problem. Show the exact command, expected value, actual result and any
diagnostic with its byte range. Include your operating system, enabled
features and the output of `rustc --version` and `cargo --version`. Remove
credentials and private input before sharing a reproduction.

## Where to start

External contributions and bug reports go to the
[public project](https://github.com/EffortlessMetrics/adze).
Read its [contributing guide](https://github.com/EffortlessMetrics/adze/blob/main/CONTRIBUTING.md)
and [code of conduct](https://github.com/EffortlessMetrics/adze/blob/main/CODE_OF_CONDUCT.md).

For work in the development checkout, use the
[development guide](https://github.com/EffortlessMetrics/adze-swarm/blob/main/CONTRIBUTING.md) and
[repository instructions](https://github.com/EffortlessMetrics/adze-swarm/blob/main/AGENTS.md). Check the current issue and
open changes first. The following commands assume that checkout and its
pinned Rust toolchain.

## Reproduce a failure

For example, if the [arithmetic demo](https://github.com/EffortlessMetrics/adze-swarm/tree/main/samples/downstream-demo)
reports a wrong error range, start at the checkout root.

```sh
cargo run --locked -p downstream-demo --quiet -- "1 + 🍋"
```

The command should exit with code 1. Look for `bytes 4..8` in the
diagnostic. The lemon occupies four UTF-8 bytes. Check the existing
[command-line tests](https://github.com/EffortlessMetrics/adze-swarm/blob/main/samples/downstream-demo/tests/demo_cli.rs)
before adding a case.

```sh
cargo test --locked -p downstream-demo --test demo_cli
```

Choose the test closest to your change. Confirm it fails for the reason
you expect, make the fix and check that the test now passes. Record the
command, features and number of tests that actually ran.

## Before opening a change

For a book edit, run `just check-book` from the checkout root. It checks
chapter links and included source snippets offline. For Rust API
documentation, `just pre-docs` also builds Rustdoc and runs examples.
See [the book check](https://github.com/EffortlessMetrics/adze-swarm/blob/main/CONTRIBUTING.md#check-the-book)
for the types of links it checks.

Use `just fmt` to check formatting. For changes to the core parser
crates, `just ci-supported` runs the combined checks. Run `just --list`
to see the other recipes. Describe any missing platform or feature
coverage when you submit the change.
