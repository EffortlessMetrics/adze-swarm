# Migrating from Tree-sitter

Keep the parts of your application that walk a tree. First port one rule
to a Rust grammar, then compare the results on a few of your own inputs.
Adze's `ts-compat` feature exposes a Tree-sitter-shaped view of the selected
syntax tree. The [support tiers](../status/SUPPORT_TIERS.md) classify this
subset as **Stabilizing**. This guide covers an application using generated
Rust parsers. Check the features of each imported grammar against the
[compatibility reference](./tree-sitter-compatibility.md).

To keep your `grammar.js` and build a parser from it, follow
[Import a Tree-sitter grammar](../how-to/import-a-tree-sitter-grammar.md).
Already using Adze? See [Upgrade an existing parser](../how-to/upgrade-a-parser.md).

## Run a small migration

From the repository root, run the [example](../../samples/downstream-demo/examples/inspect_tree.rs)
with the [arithmetic grammar](../../samples/downstream-demo/src/lib.rs).

```sh
cargo run --locked -p downstream-demo --example inspect_tree -- "1 + 2 * 3"
```

Look for `syntax  complete`, a `source_file` root covering bytes `0..9` and
an `Expr_Mul` inside `Expr_Add` in the S-expression. The Rust value is
`Add(Number(1), (), Mul(Number(2), (), Number(3)))`. The example parses once.
The adapter and typed value both come from that document.

Change the last quoted argument to see how your application should handle
errors. Each of these inputs produces a tree, a diagnostic and a nonzero exit.

| Input | Syntax outcome | What a consumer sees |
| --- | --- | --- |
| `1 +` | `recovered` | A missing operand at EOF, bytes `3..3`. |
| `1 + 2 3` | `recovered` | Usable expression nodes and an unexpected final `3` at `6..7`. |
| `2 + 2147483648` | `complete` | A valid number token at `4..14` that cannot fit in the grammar's `i32`. |

Keep your old parser available while porting. Compare node kinds, fields,
ranges and diagnostic locations for valid input, a partial edit and a
multibyte character. A successful build alone says little about these facts.

## Entry points

| What your caller needs | Start with |
| --- | --- |
| A typed Rust value | `grammar::parse(source)` |
| A tree and diagnostics, or more than one view | `grammar::parse_document(source)` |
| Tree-sitter-shaped traversal of an existing document | `Tree::from_document(language, &document)` |
| A tree-only entry point for an existing consumer | `ts_compat::Parser` |
| A Rust value after inspecting syntax | `document.ast::<Expr>()` |

See the [quick start](../../QUICK_START.md) for a generated parser and
[Choosing an API](./which-api-should-i-use.md) for other projections. To
use the adapter in your application, enable `ts-compat` on its `adze`
dependency. The [sample manifest](../../samples/downstream-demo/Cargo.toml)
enables it as a development dependency for examples and tests.

## Tree and node traversal

### Reuse an existing document

Use the generated language for the grammar that parsed the input. The
adapter shares the document snapshot. Keep the tree alive while borrowing
nodes from it. This function fits in an example using the sample crate.

```rust
use adze::document::AdzeDocument;
use adze::ts_compat::{Language, Tree};
use downstream_demo::grammar;
use std::sync::Arc;

fn selected_tree(document: &AdzeDocument) -> Result<Tree, String> {
    let language = Arc::new(Language::from_generated(
        grammar::GRAMMAR_NAME,
        &grammar::LANGUAGE_DESCRIPTOR_V2,
        &grammar::START_IDENTITY,
    )?);
    Ok(Tree::from_document(language, document))
}
```

Call `selected_tree(&document)?` and keep the result in `tree`. Start at
`tree.root_node()`. Use `child(i)` for all children or `named_child(i)`
for named ones. Use `document.source_slice(node.byte_range())` to read a
token. Ranges are half-open UTF-8 byte offsets. The S-expression describes
structure and may omit anonymous punctuation and token text.

### Parse directly into a tree

If your consumer only takes a tree, try this as a separate example.
`set_language` returns a `Result` and `parse` returns an `Option`.
Convert a missing tree to an error before using `?` in a function that
returns `Result`.

```rust
use adze::ts_compat::{Language, Parser};
use downstream_demo::grammar;
use std::sync::Arc;

fn main() -> Result<(), String> {
    let mut parser = Parser::new();
    parser.set_language(Arc::new(Language::from_generated(
        grammar::GRAMMAR_NAME,
        &grammar::LANGUAGE_DESCRIPTOR_V2,
        &grammar::START_IDENTITY,
    )?))?;
    let tree = parser.parse("1 + 2 * 3", None).ok_or("no syntax tree")?;
    let root = tree.root_node();
    assert_eq!(root.byte_range(), 0..9);
    assert!(!root.has_error());
    println!("{}", root.to_sexp());
    Ok(())
}
```

A returned tree can contain errors. Passing an old tree currently falls
back to a fresh parse. See [Tree-sitter compatibility](./tree-sitter-compatibility.md)
for the exact traversal subset.

## Fields and node identity

Fields belong to a particular parent-child edge. For a grammar with a
`left` field, use `parent.child_by_field_name("left")` or look up
`language.field_id_for_name("left")`. Check for `None` when a field is
absent. The arithmetic example uses tuple variants and assumes no field names.

| Question | Compatibility API |
| --- | --- |
| Which kind is visible, including an alias? | `kind()`, `kind_id()` |
| Which grammar symbol produced this node? | `grammar_name()`, `grammar_id()` |
| Is this a named or extra node? | `is_named()`, `is_extra()` |
| Is this node an error or a missing token? | `is_error()`, `is_missing()` |
| Does this subtree contain an error? | `has_error()` |

## Error and missing nodes

Use `document.diagnostics()` and `diagnostic.display_with_source(source)`
for messages with source locations. Check `document.outcome()` before
extracting a value and handle extraction errors separately. The example
requires complete syntax. An editor can still use trustworthy nodes from
a recovered document.

## Queries and node-types JSON

Check existing patterns against the [query subset](./query-compatibility.md).
For instance, `(identifier) @name` requires an actual `identifier` node in
your grammar. Text predicates need source-aware matching. Confirm capture
names and byte spans against representative inputs before moving consumers.

`language.node_types_json()` provides an advisory metadata projection.
Alias-visible parity across generated grammars remains a known gap.

## GLR ambiguity

The adapter exposes one selected tree. If you need ambiguity summaries,
keep the document and read `document.ambiguities()`. A conflict-free
document has an empty summary. The adapter does not export the full forest.

## Migration checklist

1. Start with a small grammar and a valid input with a known value.
2. Check the corresponding subtree, node identities and fields.
3. Verify incomplete input, recovery and typed conversion failures separately.
4. Compare query captures on your own corpus before retiring the old path.

Run the example’s range checks and the sample’s adapter tests locally.

```sh
cargo test --locked -p downstream-demo --example inspect_tree
cargo test --locked -p downstream-demo --lib ts_compat_tests::
```

## Known gaps

Treat full query parity, arbitrary grammar imports, C ABI compatibility
and incremental changed-range parity as separate requirements. Consult
the [compatibility reference](./tree-sitter-compatibility.md) and
[support tiers](../status/SUPPORT_TIERS.md) before relying on them. For a
program that calls Tree-sitter's C functions, see the experimental
[`adze-engine`](../../engine/README.md).
