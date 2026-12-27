# GLR And .parsetable Quickstart

> **Doc status:** GLR conflict routing is Stabilizing. `.parsetable`
> serialization and tablegen ABI proof are support-tiered, but dynamic
> table-loading APIs are not the ordinary user entry point. This page is an
> advanced orientation note, not a Stable production API contract.

Run the `glr_ambiguity` example commands on this page from the repository root.
The example uses workspace grammar dependencies.

Call `grammar::parse(source)` for the selected typed value. If a tool also
needs diagnostics or alternative parses, call `grammar::parse_document(source)`
and inspect `document.diagnostics()` and `document.ambiguities()`. The
typed value, syntax nodes and compatibility views all come from the same
selected tree. The [walkthrough](#ambiguity-walkthrough) shows both paths.

## When GLR Matters

GLR is useful when a grammar has real ambiguity or when conflict cells must be
preserved instead of rejected as ordinary LR conflicts. Typical examples are:

- expression grammars with multiple associativity or precedence sites;
- dangling-else style shift/reduce conflicts;
- grammars with reduce/reduce conflict cells;
- language subsets where the selected tree must be deterministic but ambiguity
  should remain visible to native tooling.

The selected tree is deterministic for the proven generated-parser slices.
Native Adze APIs expose ambiguity summaries separately. Tree-sitter-compatible
views expose the selected tree only.

## The Supported User Ladder

| Need | Start here | Support posture |
|---|---|---|
| Typed Rust values | `grammar::parse(source)` | Stable front door |
| Diagnostics, ranges, ambiguity, JSON, compatibility views | `grammar::parse_document(source)` | Experimental/Stabilizing by surface |
| Tree-sitter-shaped selected-tree traversal | `adze::ts_compat::Tree::from_document(...)` | Stabilizing selected-tree subset |
| Serialized parse table ABI proof | tablegen/parsetable tests | Stabilizing proof surface |
| Dynamic `.parsetable` loading in an application | implementation-specific integration | Advisory |

See [Support Tiers](../status/SUPPORT_TIERS.md) before treating any GLR,
document, Tree-sitter compatibility, query, JSON, CLI, or `.parsetable` behavior
as stable.

## Minimal Generated GLR Shape

The [walkthrough grammar](../../example/src/ambiguous_expr.rs) deliberately
omits precedence and associativity. In `1 + 2 * 3`, the parser can shift `*`
to build `1 + (2 * 3)` or reduce `1 + 2` first to build `(1 + 2) * 3`.
To make `*` bind more tightly than `+`, see the
[grammar with explicit precedence](../../example/src/fielded_precedence_typed_cst_contract.rs).

```rust
#[adze::grammar("ambiguous_expr")]
pub mod grammar {
    #[adze::language]
    #[derive(PartialEq, Eq, Debug, Clone)]
    pub enum Expr {
        Binary(
            Box<Expr>,
            #[adze::leaf(pattern = r"[-+*/]")] String,
            Box<Expr>,
        ),

        Number(#[adze::leaf(pattern = r"\d+", try_transform = |v| v.parse::<i32>())] i32),
    }

    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _whitespace: (),
    }
}
```

Enable the `glr` feature on the `adze` runtime alongside the default
`pure-rust` feature for this test. The example command below enables both.
With only the defaults, this input produces a typed value but the list of
ambiguity summaries is empty.

This test uses the workspace grammar. In your own project, import your
grammar module in place of `adze_example::ambiguous_expr::grammar`.

```rust
use adze_example::ambiguous_expr::grammar::{self, Expr};

let source = "1 + 2 + 3";
let document = grammar::parse_document(source).expect("valid expression");
assert!(document.diagnostics().is_empty());
let summary = document
    .ambiguities()
    .first()
    .expect("enable the adze glr feature for this ambiguity example");
assert_eq!(summary.span, 0..source.len());
assert_eq!(summary.alternatives.len(), 2);
let selected = document.ast::<Expr>().expect("all operands fit in i32");

// Compare the two entry points in a test. An application needs only one.
assert_eq!(selected, grammar::parse(source).expect("valid expression"));
```

## Ambiguity Walkthrough

Run the example from the repository root.

```bash
cargo run -p adze --features "pure-rust,glr" --example glr_ambiguity
```

Compare the three inputs and their results.

1. `grammar::parse(source)` returns the selected typed AST.
2. `grammar::parse_document(source)` returns an `AdzeDocument` backed by the
   same selected tree.
3. `document.ambiguities()` reports where the GLR runtime retained multiple
   alternatives, which alternative was selected, and the summary-level reason.
4. In `2 * 2147483648 + 3`, the syntax is complete. The document has no
   syntax diagnostics. Both `parse()` and `document.ast::<Expr>()` report
   `ConversionFailed` at bytes `4..14` because the operand exceeds `i32::MAX`.
   Tooling can still inspect the document.
5. In `1 + @`, the `@` is a syntax error. Use the document diagnostics to
   highlight it.
6. Tree-sitter-shaped projections expose the selected tree only.

The selected typed AST and `document.ast()` should agree for the same source.
That is the main adoption rule: use `parse()` for the ordinary typed value, and
use `parse_document()` when a tool needs diagnostics, ranges, selected-tree
metadata, JSON, or ambiguity summaries.

Ambiguity summaries are intentionally not a stable raw-forest API. They tell a
tool enough to explain that more than one parse existed at a span without
requiring users to depend on GLR forest internals. Full forest export, matching
queries over every alternative, and typed extraction from non-selected
alternatives remain outside the stable product claim until they get separate
specification and proof.

## .parsetable Files

`.parsetable` files are an advanced distribution format for pre-generated parse
table data. They are useful when a build or deployment pipeline needs to carry
table artifacts separately from source generation.

Use them for:

- ABI roundtrip proof;
- build artifact inspection;
- controlled internal tooling;
- future dynamic grammar distribution experiments.

Do not use them as the default beginner path. A new user should not need to
hand-load parse tables to parse input with Adze.

## Advanced Pipeline Shape

The high-level `.parsetable` flow is:

```text
Rust grammar / grammar JSON
  -> adze-tool / adze-tablegen
  -> generated parser module
  -> optional .parsetable artifact
  -> validation / ABI roundtrip proof
```

If an integration stores `.parsetable` artifacts, keep these receipts:

- exact Adze crate versions;
- grammar fingerprint or equivalent build identity;
- tablegen ABI proof command;
- generated parser proof command;
- regeneration instructions for version upgrades.

## Proof Commands

Use focused GLR and tablegen proof before relying on serialized table behavior:

```bash
cargo run -p adze --features "pure-rust,glr" --example glr_ambiguity
cargo test --locked --manifest-path example/Cargo.toml --features adze/glr --test number_conversion
cargo test --locked -p adze --features "pure-rust,glr,ts-compat" --test cookbook
cargo test --locked -p adze-glr-core --test conflict_detection_comprehensive --test ambiguity_detection_comprehensive
cargo test --locked -p adze-tablegen --all-features --test conflict_abi_roundtrip --test test_parsetable_writer
cargo test --locked -p adze --features "pure-rust,glr,runtime-e2e" --test test_e2e_ambiguous_grammar_glr
```

For broader table generator coverage, run `cargo test --locked -p adze-tablegen --all-features`.
Use the repository-supported gate before submitting product changes:

```bash
just ci-supported
```

## Known Limits

- GLR conflict routing is Stabilizing, not broadly Stable for every grammar
  class.
- `AdzeDocument` is Stabilizing for the generated `parse_document()` tooling
  path, but it is not yet a Stable API claim.
- Tree-sitter compatibility is a selected-tree adapter, not a full
  Tree-sitter runtime parity claim.
- Query compatibility is a documented subset.
- Dynamic `.parsetable` loading is not the recommended beginner API.
- Full performance claims require benchmark receipts, not example prose.

## Troubleshooting

If the parser reports `active stack limit`, the input was too ambiguous to
keep every alternative. A sum with no precedence reaches this after about
180 operands. If the language has a fixed evaluation order, add precedence
and associativity rules. Otherwise try a shorter chain of operators. See the
[streaming GLR tests](../../runtime/tests/reliability_streaming_glr.rs)
for examples of how a document records this failure.

If table artifacts fail to decode or behave unexpectedly:

1. Regenerate artifacts with the same Adze version used by the runtime.
2. Confirm the grammar fingerprint/build identity matches the expected source.
3. Run the tablegen and GLR proof commands above.
4. Prefer generated `parse()` / `parse_document()` until the dynamic table path
   has a dedicated support-tier receipt.

## Next Steps

- [Build your first parser](./quickstart-10-minutes.md)
- [Mental Model](../explanations/mental-model.md)
- [API Reference](../reference/api.md)
- [Tree-sitter Compatibility](../reference/tree-sitter-compatibility.md)
- [Support Tiers](../status/SUPPORT_TIERS.md)
