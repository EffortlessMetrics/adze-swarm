# Parser Generation

A generated parser takes two inputs at different times. During the build,
Adze reads the Rust types that describe your grammar. When the program
runs, you pass text to the generated functions.

## Build-time generation

Follow the [installation steps](../getting-started/installation.md)
to add the runtime, build tool and local `pure-rust` feature. A library
that keeps its grammar in `src/lib.rs` can use this build script.

```rust
{{#include ../../../samples/downstream-demo/build.rs}}
```

When Cargo runs the build script, `adze_tool::build_parsers` reads the
source, finds grammar modules and generates the parser files. When Rust
compiles a module with `#[adze::grammar]`, the macro includes the generated
file and supplies the code that constructs your Rust values.

A module's Rust name and its grammar name can differ. For example, in
the [arithmetic application](https://github.com/EffortlessMetrics/adze-swarm/blob/main/samples/downstream-demo/src/lib.rs),
`grammar` is the module you call and `downstream_arithmetic` is the name
used in the generated file paths.

## Generated artifacts

Try the sample from the checkout root in a POSIX shell. In PowerShell,
set `$env:ADZE_EMIT_ARTIFACTS = 'true'` in a fresh session, then run
the `cargo` part of the command.

```sh
ADZE_EMIT_ARTIFACTS=true cargo build --locked -vv -p downstream-demo
```

Find the `OUT_DIR` for `downstream-demo` in the build output. Open the
`grammar_downstream_arithmetic` directory inside it.

| File | Why open it |
| --- | --- |
| `parser_downstream_arithmetic.rs` | See the Rust module that the compiler includes on every build. |
| `grammar.ir.json` | Inspect rules and symbols after lowering. |
| `NODE_TYPES.json` | Check the generated node kinds. |

The last two files are optional debug artifacts. Their names are
case-sensitive. If Cargo reports `Fresh` and omits the output, repeat
the build with [new target and build directories](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/how-to/upgrade-a-parser.md#1-save-a-working-baseline).
Make changes in the grammar source. Regeneration can overwrite files
in `OUT_DIR`.

## Runtime surfaces

From the checkout, run the sample both ways.

```sh
cargo run --locked -p downstream-demo --quiet -- "4 + 5 * 6"
cargo run --locked -p downstream-demo --quiet -- --document "4 + 5 * 6"
```

Both report the same typed value. The second command also shows the
selected root, byte range and number of diagnostics. In the
[application](https://github.com/EffortlessMetrics/adze-swarm/blob/main/samples/downstream-demo/src/main.rs), trace the
call to `grammar::parse_document`, the outcome check and the extraction
with `document.ast::<Expr>()`.

## GLR generation

Precedence can resolve a conflict when the table is built. For a grammar
that retains a conflict, [GLR parsing](../advanced/glr-parsing.md)
also depends on runtime features and lexer capabilities. The presence
of a generated file by itself cannot tell you which engine ran.

## Debugging generation

| Symptom | What to inspect |
| --- | --- |
| The macro cannot find a generated file. | Check the path passed to `build_parsers`, the grammar name and the first build-script error. |
| A grammar edit seems to do nothing. | Check the module path, the build script's `rerun-if-changed` output and the selected Cargo directories. Try an input accepted only by the edited grammar. |
| A valid-looking token fails. | Check the leaf pattern and conversion separately. See [error recovery](error-recovery.md). |
| The result has the wrong grouping. | Check the operator levels in [precedence](glr-precedence-resolution.md) and [visualize the conflicts](../advanced/visualization.md). |
| Building takes too long. | [Time the first build and an edit separately](performance.md#time-a-grammar-edit). |

## Run a focused check

```sh
cargo test --locked -p downstream-demo --test demo_cli
```

The [application tests](https://github.com/EffortlessMetrics/adze-swarm/blob/main/samples/downstream-demo/tests/demo_cli.rs)
check both output modes, exit codes and byte positions. Try changing the
expression to `1 + @`. Both modes should report the offending byte range
`4..5` and return code 1.

## Next steps

- [Choose the API your application needs](../reference/api.md).
- [Trace the stages of a build](architecture.md).
- [Check current limitations](../reference/known-limitations.md).
