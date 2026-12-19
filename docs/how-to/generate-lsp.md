# Inspect the LSP generator prototype

The `adze-lsp-gen` program writes four files that illustrate how an Adze
grammar could feed a Language Server Protocol (LSP) implementation. A
successful run means the program wrote the files. Building a standalone
server and connecting an editor remain [deferred work](https://github.com/EffortlessMetrics/adze-swarm/issues/794).

For an editor that needs parse results now, start with
[syntax documents and diagnostics](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/diagnostics-and-recovery.md).
`grammar::parse_document(source)` exposes a selected tree and diagnostics.
Convert Adze's UTF-8 byte offsets to the position encoding negotiated with
the editor before sending LSP ranges.

## Generate files from the calculator

Run the following in Bash from the checkout root with Cargo's default
native build layout. It uses a fresh temporary directory. Reusing an
output directory can overwrite files with the same names.

```bash
(
  set -eu
  work=$(mktemp -d)
  ADZE_EMIT_ARTIFACTS=true cargo build --locked -p downstream-demo \
    --target-dir "$work/build"

  cargo run --locked -p adze-lsp-generator --bin adze-lsp-gen -- generate \
    --name calc \
    --grammar "$work"/build/debug/build/downstream-demo-*/out/grammar_downstream_arithmetic/grammar.ir.json \
    --output "$work/files" \
    --all-features
  ls "$work/files"
)
```

The first command builds the
[arithmetic sample](https://github.com/EffortlessMetrics/adze-swarm/blob/main/samples/downstream-demo/src/lib.rs)
and writes the grammar's intermediate representation (IR). The wildcard
matches Cargo's build ID. The sample contains two grammars, so the command
selects `grammar_downstream_arithmetic` explicitly.

The second command reads `grammar.ir.json`, a serialized `adze_ir::Grammar`.
A Rust source file, Tree-sitter's `grammar.json` and `NODE_TYPES.json` have
different formats. Use the IR from the same checkout as the generator.

## Inspect the output

Open the directory printed by the generator.

| File | What to inspect |
| --- | --- |
| `Cargo.toml` | The generated package and its assumed relative paths to the runtime and grammar crates. |
| `main.rs` | The process entry point and logging setup. |
| `server.rs` | The proposed capabilities and document notification handlers. |
| `handlers.rs` | The requested completion, hover and diagnostic templates. |

The server templates have known gaps. The manifest expects sibling
directories. With all templates enabled, `server.rs` contains JSON values
in Rust capability declarations. Advertising completion or hover does
not establish that requests reach a handler. The printed output is
useful for source inspection. It does not demonstrate working diagnostics,
highlighting, navigation or editor integration.

## Troubleshoot a run

- **Unexpected argument `--name`.** Include `generate` before the options.
- **Failed to parse grammar.** Check the file name and rebuild with
  `ADZE_EMIT_ARTIFACTS=true`. If Cargo uses a custom build directory,
  locate `grammar_downstream_arithmetic/grammar.ir.json` under the
  build script's output directory and pass that path to `--grammar`.
- **Missing grammar path in `from-config`.** The current `LspConfig` has
  no grammar input. Use `generate` with the explicit IR path.
- **Only one template is of interest.** Replace `--all-features` with
  `--completion`, `--hover` or `--diagnostics`. These options select
  template content.

See the [generator README](https://github.com/EffortlessMetrics/adze-swarm/blob/main/lsp-generator/README.md)
for a JavaScript fixture and the prototype's own checks.
