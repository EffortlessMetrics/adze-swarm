# Query a parsed document

Use queries when you need the locations of matching syntax, for example to
highlight identifiers in an editor. If you only need the values, the
generated `grammar::parse` function already returns them.

## Find exact matches

Enable the `query` and `pure-rust` features on `adze`. The
[CSV example](../../examples/cookbook/examples/query.rs) uses a generated
parser for comma-separated identifiers. Run it from the checkout root.

```bash
cargo run --locked --quiet --manifest-path examples/cookbook/Cargo.toml --features query --example query -- "blue, blueberry, blue"
```

```text
0..4 blue
17..21 blue
2 matches
```

The [grammar](../../examples/cookbook/src/lib.rs) calls each cell `Cell`.
In the pattern below, `@cell` names the capture. The predicate checks its
entire text, so the middle cell does not match.

```scheme
(Cell) @cell
(#eq? @cell "blue")
```

Use the same sequence with your grammar.

1. Call `grammar::parse_document(source)`. Handle any parse errors and
   inspect `document.outcome()`. The example reports the first diagnostic
   and stops on incomplete input. An editor may choose to show partial
   results on a recovered tree.
2. Pass the pattern and `&document` to
   `adze::query::compile_query_for_document`. It uses the language on the
   document, including the allowed fields, child kinds and repetitions.
3. Call `query.matches_document(&document)`. Iterate over each match's
   `captures`. For multiple capture names, compare `capture.index` with the
   index returned by `query.capture_index("cell")`.
4. Resolve `capture.node_id` with `document.tree().node(capture.node_id)`.
   A node's `byte_range()` uses UTF-8 offsets with an exclusive end. Use
   `document.source_slice(range)` to read the captured text.

## Adapt the pattern

Check the exact spelling of node kinds in `document.language().symbols()`
and field names in `document.language().fields()`. The generated
[fielded arithmetic grammar](../../example/src/fielded_precedence_typed_cst_contract.rs)
gives addition nodes two operands. To capture just the right operand when
its text is `20`, use the following pattern.

```scheme
(Expr_Add right: (Expr @rhs))
(#eq? @rhs "20")
```

On `1+20` this selects bytes `2..4`. You can reuse the compiled query on a
new parse of `1+21`, which yields an empty vector. Resolve IDs on the
new document each time. An ID saved from a previous parse has no meaning
on the next one.

To limit a search to a subtree or byte range, use
`QueryMatcher::matches_document_with_options_checked` in
`adze::query::matcher_v2`. The [document tests](../../runtime/tests/query_document.rs)
exercise root, range and root-only selection.

## Troubleshoot a missing capture

| Observation | Next step |
| --- | --- |
| A diagnostic appears before any matches | Fix the input at the displayed span. Try `blue, @` in the CSV example to see bytes `6..7`. |
| `DocumentQueryError::Query` | Check the reported node or field on its parent. A `+` or `*` needs a repeatable field or child. |
| `DocumentQueryError::Schema` | Parse with the generated entry point. Bare ABI tables omit the canonical schema. |
| `Err(QuerySchemaError)` during matching | Check which grammar produced the new document. After changing the grammar, recompile the query and address any renamed kinds or fields. |
| `Err(QuerySchemaError::TooManyMatches { .. })` during matching | The pattern captures several children that combine in too many ways. Use fields or anchors, or capture fewer children. |
| `Ok` with zero matches | Remove predicates first and inspect the captured text. Then check the selected root and byte range. |

## Existing tree adapters

If you already have a full IR grammar, `compile_query_validated` applies
the same child and field checks. The older `compile_query` accepts patterns
without those checks. For a recursive `ParseNode`, the source-aware
`QueryMatcher::new` needs matching source and symbol metadata. A source-free
`QueryCursor` cannot evaluate text predicates or match literal tokens.

Queries inspect the selected tree. For the Stabilizing subset, including
supported predicates and the limits on Tree-sitter compatibility, see
[Query compatibility](../reference/query-compatibility.md).

## Run the checks

From the checkout root, run the example tests and the generated document
and schema tests.

```bash
cargo test --locked --manifest-path examples/cookbook/Cargo.toml --features query --example query
cargo test --locked -p adze --features pure-rust,ts-compat,query --test query_document --test query_schema_binding --test query_validated_refusal
```
