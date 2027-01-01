# Adze Roadmap

When syntax changes, the parser and the Rust types that consume its output
need to stay in sync. Adze lets you put grammar rules on those types and
generate a parser at build time. The current goal is to make that path easy to
start, easy to diagnose, and repeatable from packaged artifacts.

## What Works Now

Version 0.10.0 is [on crates.io](https://crates.io/crates/adze). The generated
pure-Rust parser is the default path. Start with the
[starter](docs/tutorials/quickstart-10-minutes.md#create-the-project)
on Rust 1.95.0 or newer. Use `grammar::parse()` for typed Rust values and
`grammar::parse_document()` for tooling that needs diagnostics or a selected
syntax tree.

[Support Tiers](docs/status/SUPPORT_TIERS.md) records what is tested and where
the limits are. The generated pure-Rust and typed extraction paths are Stable
within their documented scope. Documents, structured errors, GLR conflict
routing, and the selected-tree and query subsets are Stabilizing. Incremental
parsing is Experimental. WASM has an Advisory compile check; it does not
establish browser behavior or support for every crate.

Earlier milestones introduced the pure-Rust runtime, precedence handling,
and GLR conflict routing. See the [changelog](CHANGELOG.md) for that history.
Table size and generation cost depend on the grammar. Use the
[performance evidence](docs/status/PERFORMANCE.md) for measured workloads
rather than assuming a fixed compression ratio.

## Next Release

The changelog lists finished work under
[Unreleased](CHANGELOG.md#unreleased). Next steps are to keep the first parser
easy to install and diagnose, to expand the tested grammars and malformed-input
cases, and to state clearly which document, query and projection behavior is
covered. The [product acceptance matrix](docs/product/ACCEPTANCE_MATRIX.md)
describes these workflows and their proof. The 0.10.0 install from crates.io was
checked on Linux. Windows and macOS installs still need that check.

## Later

Measure parser and IDE workflows before making stronger performance or
incremental-reuse claims. Expand platform and editor support where repeatable
tests justify it. The support tiers, not a milestone label, define when an API
or platform is ready to rely on.
