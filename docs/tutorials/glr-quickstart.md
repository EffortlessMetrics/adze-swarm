# GLR and `.parsetable` quickstart

The expression `1 + 2 + 3` can mean `(1 + 2) + 3` or `1 + (2 + 3)`. When the
grammar leaves the grouping open, generalized LR (GLR) parsing can follow
both choices. Adze selects one tree for the application and keeps an
ambiguity summary for tools.

## Ambiguity walkthrough

From the repository root, run the [example](../../runtime/examples/glr_ambiguity.rs)
with the generated [expression grammar](../../example/src/ambiguous_expr.rs).

```bash
cargo run --locked -p adze --features "pure-rust,glr" --example glr_ambiguity
```

Look for `span=0..9 alternatives=2` in the summary. The span covers the whole
expression. Compare the selected index with the two alternatives printed
below it. Both cover the same bytes. The selected typed AST shows how the
operators were grouped.

The grammar uses one binary expression rule for all four operators. It
leaves out the precedence and associativity annotations used in the
[first parser tutorial](./quickstart-10-minutes.md). For example, after
reading `1 + 2` in `1 + 2 * 3`, the parser can take either action.

| Action at `*` | Grouping |
|---|---|
| Shift `*` and continue building the right operand | `1 + (2 * 3)` |
| Reduce `1 + 2` to an expression first | `(1 + 2) * 3` |

If your language defines which operator binds first, encode that rule in
the grammar. GLR also handles genuine ambiguities such as a dangling
`else` or a choice between two reductions.

## Use the selected tree

Use `grammar::parse(source)` for a typed value alone. For diagnostics,
ranges or ambiguity summaries, call `parse_document()` once and extract the
typed value from that document. The walkthrough calls both entry points
to check that they agree.

This smaller example uses the same workspace dependencies. The import
refers to the generated example grammar in this checkout.

```rust
use adze::errors::ParseError;
use adze_example::ambiguous_expr::grammar::{self, Expr};

fn main() -> Result<(), Vec<ParseError>> {
    let source = "1 + 2 + 3";
    let document = grammar::parse_document(source)?;
    for diagnostic in document.diagnostics() {
        eprintln!("{}", diagnostic.display_with_source(source));
    }
    for ambiguity in document.ambiguities() {
        println!(
            "{:?} has {} alternatives",
            ambiguity.span,
            ambiguity.alternatives.len()
        );
    }
    let selected: Expr = document.ast()?;
    println!("{selected:?}");
    Ok(())
}
```

The Tree-sitter view exposes the selected tree. Use `document.ambiguities()`
for spans, alternative summaries, the selected index and the reason for
selection. Full forest export, queries over every alternative and typed
extraction from unselected alternatives are outside this API.

## Read the two diagnostics

Compare the last two inputs in the walkthrough.

| Input | What happened | Where to look |
|---|---|---|
| `1 + @` | The parser expected a number at bytes `4..5`. | `document.diagnostics()` |
| `1 + 2147483648 * 3` | The syntax is complete. The digits at bytes `4..14` exceed `i32::MAX`. | The error from `document.ast::<Expr>()` or `grammar::parse()` |

The numeric leaf uses `try_transform = |v| v.parse::<i32>()`. A failed
conversion leaves the document available for inspecting the syntax.
See [diagnostics and recovery](../reference/diagnostics-and-recovery.md)
for source ranges and rendering.

## `.parsetable` files

Generated parsers already carry the data needed to parse input. Teams that
store table data separately can use `.parsetable` artifacts for inspection,
ABI round trips and controlled tooling. Dynamic loading is advisory.

```text
Rust grammar / grammar JSON
  -> adze-tool / adze-tablegen
  -> generated parser module
  -> optional .parsetable artifact
  -> validation / ABI roundtrip proof
```

Keep the exact Adze crate versions and grammar fingerprint with each
artifact. Record how to regenerate it and which commands verified the
tablegen ABI and the generated parser.

## Verify the walkthrough

Run these tests from the repository root. The first checks the error span from
both typed entry points. The others exercise the selected tree, conflict cells
and retained alternatives.

```bash
cargo test --locked --manifest-path example/Cargo.toml --features adze/glr --test number_conversion
cargo test --locked -p adze --features "pure-rust,glr,ts-compat" --test cookbook cookbook_glr_and_ts_compat_recipes_cover_selected_tree_and_ambiguity -- --exact
cargo test --locked -p adze --features "pure-rust,glr" --test glr_conflict_matrix
cargo test --locked -p adze --features "pure-rust,glr,runtime-e2e" --test test_e2e_ambiguous_grammar_glr
```

For table-level checks, inspect the conflicts, round-trip a core parse table
and verify that compression and serialization preserve conflict cells.
The `serialization_roundtrip` target needs **both** `test-api` and
`serialization`. Check that each command runs at least one test.

```bash
cargo test --locked -p adze-glr-core --test conflict_inspection_integration
cargo test --locked -p adze-glr-core --features test-api,serialization --test serialization_roundtrip
cargo test --locked -p adze-tablegen --all-features --test conflict_abi_roundtrip
```

Contributors can run the broader [supported checks](../../CONTRIBUTING.md)
before submitting product changes.

```bash
just ci-supported
```

## Support and troubleshooting

[Support tiers](../status/SUPPORT_TIERS.md) distinguish core parse table
serialization from dynamic table loading. GLR conflict routing, generated
documents and the selected-tree Tree-sitter adapter are Stabilizing.
Query support covers a documented subset. This walkthrough measures no
performance characteristics.

If a table fails to decode, check the grammar fingerprint and regenerate
the table with the runtime's Adze version. Run the table checks above
and compare the result with the generated parser for the same input.

## Next Steps

- [Build your first parser](./quickstart-10-minutes.md)
- [Mental Model](../explanations/mental-model.md)
- [API Reference](../reference/api.md)
- [Tree-sitter Compatibility](../reference/tree-sitter-compatibility.md)
- [Support Tiers](../status/SUPPORT_TIERS.md)
