# Query and pattern matching

Suppose an editor needs to highlight every cell named `blue` in
`blue, green, blue`. Searching the raw text also finds `blue` in
`blueberry`. A query can select whole cells and return the byte ranges to
highlight.

## Run the example

From the root of the Adze checkout, run the
[CSV recipe](https://github.com/EffortlessMetrics/adze-swarm/blob/main/examples/cookbook/examples/query.rs).

```bash
cargo run --locked --quiet --manifest-path examples/cookbook/Cargo.toml --features query --example query
```

```text
0..4 blue
13..17 blue
2 matches
```

Append `-- "blueberry, green"` for a valid row with zero matches. Try
`-- "blue, @"` to see the diagnostic at bytes `6..7`. The example checks
the parse outcome before offering highlights.

## Capture a named node

Enable the `query` feature on `adze` alongside `pure-rust`. Obtain a
document with the generated `csv::parse_document(source)` function. The
following code uses that document for both the language and the text.

```rust
{{#include ../../../examples/cookbook/examples/query.rs:captures}}
```

The grammar calls each named node `Cell`. The pattern `(Cell) @cell`
captures one such node per match. The predicate `(#eq? @cell "blue")`
keeps only exact matches. Use `document.source_slice(range)` to retrieve
the corresponding text. The end offset is exclusive.

## Reuse a query after an edit

Keep the compiled query and run `query.matches_document(&new_document)`.
Resolve each captured ID on the document that returned it. The same ID can
refer to a different node after reparsing.

An empty result means the checked pattern found no matches. A schema
error means the query and the document could not be verified together.
After a grammar change, compile the pattern again against the new document
and check for renamed fields or kinds.

See the [cookbook](../cookbook.md) for related recipes and the
[query compatibility reference](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/query-compatibility.md)
for the supported subset.
