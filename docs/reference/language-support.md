# Adze Language Support

> **Support contract:** grammar crates are advisory/reference surfaces unless
> [`SUPPORT_TIERS.md`](../status/SUPPORT_TIERS.md) explicitly promotes them.
> The stable product contract is the generated pure-Rust parser path for user
> grammars, not a bundled language-pack guarantee.

## Built-in Grammars

The following grammars are maintained within the Adze repository and serve as
reference implementations and integration fixtures:

| Language | Location | Features Demonstrated |
|----------|----------|-----------------------|
| **Python** | [`grammars/python`](../../grammars/python) | [Python 3 syntax with an indentation scanner](../../grammars/python/README.md#tested-syntax) |
| **JavaScript** | [`grammars/javascript`](../../grammars/javascript) | [Everyday JavaScript and JSX](../../grammars/javascript/README.md#tested-syntax) |
| **Go** | [`grammars/go`](../../grammars/go) | [Everyday Go, with trees compared to Go's own parser](../../grammars/go/STATUS.md#tested-syntax) |
| **Python (Simple)** | [`grammars/python-simple`](../../grammars/python-simple) | Simplified subset for testing |
| **Python (Subset)** | [`grammars/python-subset`](../../grammars/python-subset) | Conflicts for the engine tests |
| **Vector wrapper** | [`grammars/test-vec-wrapper`](../../grammars/test-vec-wrapper) | [Grammar construction check](../../grammars/test-vec-wrapper/SMOKE_STATUS.md) |

For the local contributor-facing boundary, see
[`grammars/README.md`](../../grammars/README.md).

## Importing Tree-sitter Grammars

There are two separate tools. `adze-gen generate` builds a Rust parser from a
`grammar.js` file. See [importing grammar.js](tree-sitter-compatibility.md#importing-grammarjs)
for the grammars that were compared with Tree-sitter and what differs.

The experimental [ts-bridge](../../tools/ts-bridge/README.md) extracts
parse tables from a compiled grammar. It produces JSON for inspection.
The [interop smoke checks](../status/SUPPORT_TIERS.md) are advisory.
Generating a Rust parser from your own types is a separate workflow.
For that, follow [Build your first parser](../tutorials/quickstart-10-minutes.md).

### Usage

From the repository root, try the linked JSON grammar. The bridge has its
own manifest and lockfile. The default build compiles vendored Tree-sitter
sources and needs a C compiler.

```sh
cargo run --locked --manifest-path tools/ts-bridge/Cargo.toml --features with-grammars --bin extract-json
```

The [example](../../tools/ts-bridge/src/bin/extract-json.rs) writes the
[table data](../../tools/ts-bridge/src/schema.rs) to standard output. Look for
`symbol_count`, `state_count` and `start_symbol`. This describes the grammar.
It does not parse a JSON document.

### Inspect a compiled library

The [default binary](../../tools/ts-bridge/src/main.rs) loads a native grammar
library (`.so`, `.dylib` or `.dll`). A grammar source directory won't work.
Only load libraries you trust. Their code runs in your process.

| Argument after `--` | What to supply |
| --- | --- |
| 1 | Path to a compiled library for your platform |
| 2 | A new output file. The default is `parse_table.json` and the command overwrites an existing file. |
| 3 | The exported language entry point. The default is `tree_sitter_json`. Use the symbol from your library. |

For a different language, pass all three arguments. If loading fails, check
the library path and architecture. If symbol lookup fails, verify the exact
exported name. A successful extraction alone says nothing about full parser
compatibility.

## Language Features Status

| Feature | Status | Notes |
|---------|--------|-------|
| **External Scanners** | Experimental | Python indentation scanner exists, but the scanner API is not a stable product contract. |
| **GLR (Ambiguity)** | Stabilizing | Conflict routing and ambiguity summaries have proof for documented classes; full policy is still maturing. |
| **Query System** | Stabilizing subset | Tree-sitter query compatibility is documented and proof-backed for a subset, not full parity. |
| **LSP Generation** | Experimental | The [prototype](../how-to/generate-lsp.md) writes templates for inspection. A runnable language server remains deferred. |

## Contributing New Languages

See the [Developer Guide](../DEVELOPER_GUIDE.md#quick-commands) for the
workspace registration and dependency setup. Include a test with an exact
typed value and one with a rejected input.
