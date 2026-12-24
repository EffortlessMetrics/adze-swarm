# Migration Guide: rust-sitter to Adze

If your project already depends on `adze`, follow the
[Adze upgrade guide](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/how-to/upgrade-a-parser.md).
Use this chapter for a Rust grammar written with `rust-sitter`.

## Save the old behavior

Run the old project's tests before changing its dependencies. Save a few
inputs with their exact Rust values, operator grouping and error locations.
Keep the old lockfile with the baseline. Use a separate checkout or commit
for the migration so you can run both versions.

A dependency rename is only part of the change. If your application also
uses Tree-sitter nodes or queries, inventory those calls and compare them
with the [supported operations](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/tree-sitter-compatibility.md).

## What changed

| In the old project | In the new project |
| --- | --- |
| Runtime dependency `rust-sitter` | `adze` |
| Build dependency `rust-sitter-tool` | `adze-tool` |
| Grammar attributes and runtime imports under `rust_sitter::` | Corresponding exports under `adze::` |
| Build tool path `rust_sitter_tool::` | `adze_tool::` |

## Step-by-step migration checklist

### 1. Update `Cargo.toml`

Use [Set up Adze from a checkout](../getting-started/installation.md)
to add the two dependencies and wire the local `pure-rust` feature to
`adze/pure-rust`. Keep your other features and dependency settings. Remove
the old dependencies once their callers have migrated. The development
checkout uses Rust 1.95.0. Verify the version in your own project.

### 2. Update `build.rs`

The build tool needs a path to the root of the grammar source. This
[working script](https://github.com/EffortlessMetrics/adze-swarm/blob/main/samples/downstream-demo/build.rs) uses `src/lib.rs`.

```rust
{{#include ../../../samples/downstream-demo/build.rs}}
```

If your module lives in another file, adjust the path. Keep any other
work your build script performs.

### 3. Rename attributes in grammar modules

Search the source and tests for `rust_sitter`. Update the grammar module,
the language root, leaf rules, extras and precedence attributes. Keep
your own grammar name and Rust types. For example, change
`#[rust_sitter::language]` to `#[adze::language]`.

Update runtime imports too. If a field uses `Spanned<T>`, replace
`use rust_sitter::Spanned;` with `use adze::Spanned;`. Check imports in
tests and examples before removing the old dependency.

Review numeric conversions while you edit. A token can match the grammar
and still be too large for its target type. For an `i32` variant, use the
fallible conversion from the [sample enum](https://github.com/EffortlessMetrics/adze-swarm/blob/main/samples/downstream-demo/src/lib.rs).

```rust
Number(#[adze::leaf(pattern = r"\d+", try_transform = |v| v.parse::<i32>())] i32),
```

The [Quick Start](../getting-started/quickstart.md#create-the-grammar)
shows the entire enum and a test for the value it returns.

### 4. Update callers

Use `grammar::parse(source)` for a typed result. Handle the list of errors
by formatting each one with `error.display_with_source(source)`. For
tooling, [parse a document](../reference/api.md) and check the outcome
before extracting values. Tree-sitter integrations need a separate check
of node kinds, fields, byte ranges and captures.

### 5. Compare results

From the migrated project's directory, run the following commands.

```sh
cargo check
cargo test --locked
```

Review the changes to `Cargo.lock`. Compare the exact values and ranges
from your baseline. Add a conversion test just beyond your numeric limit.
In the arithmetic sample, `1 + 2147483648` fails conversion to `i32`.
The error covers bytes `4..14`.

## Common migration issues and solutions

| Symptom | First check |
| --- | --- |
| Unresolved `rust_sitter` import | Check tests, examples, feature-gated modules and the build script. |
| Missing generated file | Check the grammar path, local feature wiring and build output in [Parser Generation](parser-generation.md). |
| Different operator grouping | Compare [precedence and associativity](glr-precedence-resolution.md) with the old grammar. |
| A query stopped matching | Test a single capture on a known input using the [query guide](query-patterns.md). |

See [Troubleshooting](troubleshooting.md) for setup failures. The
[earlier rename notes](https://github.com/EffortlessMetrics/adze-swarm/blob/d63e0ee6fb3b64f14867e86b0cf01a28dd4bbdd3/book/src/guide/migration.md) preserve the historical
crate list. Their version pins and build commands predate this setup.
