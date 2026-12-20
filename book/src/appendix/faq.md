# Frequently Asked Questions

## General Questions

### What is Adze?

Adze is a Rust-native parser generator and runtime. It lets you define a
grammar with Rust types and macros, generate a parser at build time, and parse
directly into typed Rust values.

### How does it differ from Tree-sitter?

Tree-sitter starts with JavaScript grammar files and exposes a syntax-tree API.
Adze starts with Rust grammar types and exposes `grammar::parse()` as the
ergonomic typed-AST path. When tooling needs tree data, `parse_document()`
returns the native parse product, and Tree-sitter-compatible output is a
selected-tree adapter over that document data.

Adze does not claim full Tree-sitter runtime, query, node-types, or imported
grammar corpus parity.

### What languages are supported?

Start with [language support](../reference/language-support.md).
The repository includes examples in Python, JavaScript and Go. Check
that the grammar covers your inputs and that it produces the values
and diagnostics your application needs.

## Technical Questions

### What is GLR parsing?

A Generalized LR parser can follow more than one possible action at a
conflict. Adze exposes the selected interpretation and can report
[ambiguity summaries](../advanced/glr-parsing.md) on a document.

### Which parser path should I use?

Use the generated pure-Rust parser path by default:

- `grammar::parse(source)` for typed Rust values;
- `grammar::parse_document(source)` for diagnostics, syntax/document facts,
  ambiguity summaries, JSON, and compatibility projections.

The [Tree-sitter adapter](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/tree-sitter-compatibility.md)
is Stabilizing for the documented selected-tree operations. Use Adze's
document API for ambiguity summaries.

### How do I handle whitespace?

Define whitespace as an "extra" token that's automatically skipped:

```rust
#[adze::extra]
struct Whitespace {
    #[adze::leaf(pattern = r"\s+")]
    _ws: (),
}
```

### Can I use external scanners?

Yes. The [experimental scanner guide](../advanced/external-scanners.md)
shows how to check the symbols allowed in each parser state.

## Performance Questions

### How fast is Adze?

It depends on the grammar and input. Try the
[performance walkthrough](../guide/performance.md) to separate parsing
from building the grammar, extracting a value and launching a process.

### Does it support incremental parsing?

Incremental parsing is experimental. The accepted contract is document-centered:
edits produce a new `AdzeDocument`, fallback to full reparse must be visible in
metadata, and changed ranges may be conservative. Adze does not currently make a
Stable claim about subtree reuse or edit-time speedups.

### What optimizations are available?

If you already keep a syntax document, try extracting the typed value
from it with `document.ast::<Expr>()` using your own root type. Compare
that with a second parse. Verify error handling as well as timing.

## Troubleshooting

### "Multiple applicable items in scope" error

Read the candidates in the compiler diagnostic. If several traits provide
the same method, qualify the call with the trait you intended. For a
generated parser, start with a module-qualified call such as
`grammar::parse(source)`. See the [API reference](../reference/api.md).

### Build fails with macro errors

Check the [Quick Start setup](../getting-started/quickstart.md#installation).
The example uses `adze` and the build dependency `adze-tool` from the same
checkout. It also shows the pure-Rust feature wiring and the `build.rs` call
that points to the file containing your grammar. A crate beside the checkout
must select Rust 1.95.0 or newer itself.

### Grammar has conflicts

First decide how the language should group the input. Set precedence or
refactor a rule if only one interpretation is correct. If the ambiguity
is intentional, check the [GLR example](../advanced/visualization.md).
The default pure-Rust feature alone does not enable `glr`.

### How do I fix precedence errors?

Use one precedence attribute per operator variant and give it an integer
literal. For example, use `#[adze::prec_left(1)]` for addition. If a
grammar builds but produces an unexpected tree, write down the grouping
you want and test the **exact** tree for both mixed and repeated operators.

### What precedence values should I use?

Higher numbers bind more tightly. In the
[arithmetic example](../guide/glr-precedence-resolution.md), multiplication
binds more tightly than addition. Associativity breaks ties, so `1 + 2 + 3`
groups as `(1 + 2) + 3` with a left-associative addition rule.

### WASM build fails

WebAssembly is Advisory. The [WASM entry in Support Tiers](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/status/SUPPORT_TIERS.md)
points to the checkout's compile check. That check does not verify browser or
runtime behavior. If you are just checking a new grammar, first confirm it
builds natively with the [Quick Start setup](../getting-started/quickstart.md#installation).

## Migration Questions

### How do I migrate from Tree-sitter?

Start with the [migration guide](../getting-started/migration.md) and
the [supported compatibility operations](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/tree-sitter-compatibility.md).
Test the queries and source ranges your integration uses.

### How do I upgrade an Adze parser?

Keep the previous parser and its tests as a baseline. Update the runtime
and build dependency together. Use separate Cargo output directories for
each version. Follow the [upgrade guide](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/how-to/upgrade-a-parser.md)
for commands and changes that affect direct users of generated metadata.

The [changelog](changelog.md) points to the current development notes.
See [known limitations](../reference/known-limitations.md) for the
support level of each API.

## Contributing

### How can I contribute?

See [Contributing](../development/contributing.md) for where to open a
change, how to reproduce an error and which checks to run.

### Where do I report bugs?

Please report issues on our [GitHub repository](https://github.com/EffortlessMetrics/adze/issues).

### How do I add a new language grammar?

1. Create a new module with your grammar
2. Add tests for the grammar
3. Submit a PR with examples
4. See [Grammar Examples](../reference/grammar-examples.md) for patterns
