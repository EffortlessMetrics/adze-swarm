# Adze LSP generator prototype

Use this development tool to inspect language server templates generated
from an Adze grammar. The generator runs from this checkout. The
[package policy](../policy/package-boundary.toml) classifies it as
development-only. The [deferred server work](https://github.com/EffortlessMetrics/adze-swarm/issues/794)
includes standalone compilation, dependency resolution and editor requests.

## Start with the calculator

The [walkthrough](../docs/how-to/generate-lsp.md) shows how to build an
arithmetic grammar, find Cargo's `grammar.ir.json` and inspect the four
output files. Run the generator's help and checks from the repository root.

```sh
cargo run --locked -p adze-lsp-generator --bin adze-lsp-gen -- generate --help
cargo test --locked -p adze-lsp-generator --all-targets
```

The tests exercise grammar loading, configuration, template contents,
CLI messages and file creation. They do not run a generated server.

## Try the JavaScript example

This example uses the bundled [JavaScript fixture](../grammars/javascript/README.md).
It passes the serialized grammar to `LspBuilder`, enables the three
templates and writes the result to a fresh directory. Run in Bash with
Cargo's default native build layout.

```bash
(
  set -eu
  work=$(mktemp -d)
  ADZE_EMIT_ARTIFACTS=true cargo build --locked -p adze-javascript \
    --target-dir "$work/build"

  cargo run --locked -p adze-lsp-generator --example javascript-lsp -- \
    "$work"/build/debug/build/adze-javascript-*/out/grammar_javascript/grammar.ir.json \
    "$work/files"
  ls "$work/files"
)
```

The example prints the output directory. Inspect `Cargo.toml`,
`server.rs`, `handlers.rs` and `main.rs` there. The output uses assumed
relative paths to the runtime and grammar. Capability templates also
contain JSON fragments that cannot compile as Rust expressions. Treat
`--completion`, `--hover` and `--diagnostics` on the generator CLI as
template choices.

## Use the Rust API

- [`LspBuilder`](src/lib.rs) reads a serialized `adze_ir::Grammar` from
  `grammar_path`. The [JavaScript example](examples/javascript-lsp.rs)
  shows the complete call.
- [`LspGenerator`](src/lib.rs) takes an in-memory `adze_ir::Grammar`.
  Its `generate` method writes directly to the selected directory. Use
  a fresh directory to avoid replacing earlier work.
- [`LspConfig`](src/config.rs) contains settings for the templates. It
  has no grammar path, so `from-config` alone cannot generate files.
- [Feature templates](src/features.rs) supply capability declarations
  and handler snippets to the [code generator](src/codegen.rs).

## License

MIT OR Apache-2.0.
