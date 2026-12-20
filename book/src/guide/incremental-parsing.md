# Incremental Parsing

An editor might change `1 + 2` to `1 + 3`. The old document describes
the original source. Build a new document for the edited source and
compare them. This lifecycle is experimental.

## Current Contract

A parse returns an immutable snapshot. After an edit, use the new
document for syntax, diagnostics and projections. Keep any old nodes
with the old source. The same numeric node ID can refer to different
syntax in two documents.

## Compare two snapshots

Use `grammar::parse_document` on each input. Handle failure and inspect
the diagnostics on each document. Once you have both documents, compare
them as in the [document tests](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime/src/document.rs).

```rust
let ranges: Vec<Range<usize>> = old.changed_ranges(&newer).collect();

assert_eq!(ranges, vec![4..5]);
assert_eq!(newer.source_slice(ranges[0].clone()), Some("3"));
```

Here `old` and `newer` refer to the two documents above, and `Range`
is `std::ops::Range`. The range belongs to the **new** source. A
second test changes `a é c` to `a ê c`. The changed range is `2..4`,
which covers the entire UTF-8 character. Equal source strings give
an empty list.

A fresh call to `parse_document` parses the new input. It makes no
request for reuse. The runtime helper
`with_full_reparse_fallback_metadata` records an actual fallback when
a caller requested incremental work. Setting metadata does not itself
perform a parse.

## Recommended user path

Start with a full parse after each edit. Keep the previous document if
you need to compare the source. Invalidate dependent editor state even
if the change is a single byte. A quote can change the meaning of the
rest of a file.

Use `grammar::parse(source)` if the caller needs only a value. An editor
can use `grammar::parse_document(source)` and retain diagnostics even
when no typed value is available. See [Error Recovery](error-recovery.md).

## Metadata First

Use `document.metadata()` to check what happened.

| Field | Meaning |
| --- | --- |
| `incremental_requested` | The caller requested incremental work. |
| `incremental_used` | The parser actually used the incremental path. |
| `fallback_reason` | Why an incremental request needed a full reparse, when available. |

When reporting [edit performance](performance.md), include the full
reparses. Two documents can have the same syntax even if the parser
rebuilt the whole tree.

## Changed ranges

`old.changed_ranges(&newer)` compares source text. A source difference
can have effects outside its byte range. For example, after a deletion
the range in the new text may be empty. Keep the edit record as well
as the new document and refresh any affected diagnostics. The returned
ranges say nothing about reuse of nodes or subtrees.

## GLR And Ambiguity

If your grammar uses [GLR](../advanced/glr-parsing.md), inspect the
selected tree and ambiguity summaries from the new document. Avoid
showing alternatives from the previous input after an edit.

## Testing the lifecycle

Run the document-level checks from the checkout root. The first command
selects the changed-range cases. The second checks how a full reparse
is recorded.

```sh
cargo test --locked -p adze --lib document::tests::changed_ranges_
cargo test --locked -p adze --lib document::tests::reparse_fallback_metadata_records_full_reparse_fallback -- --exact
```

Check that each command ran tests. The metadata test uses a constructed
document to check the flags and fallback reason.

## Known limits

The document methods above provide no fixed reuse rate, edit-time
speedup or cross-document node identity. Check the feature and support
level of your parser before relying on an incremental path.

## Next Steps

- [Parser Generation](parser-generation.md)
- [Error Recovery](error-recovery.md)
- [Performance](performance.md)
- [Known Limitations](../reference/known-limitations.md)
- [Document lifecycle specification](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/specs/ADZE-SPEC-0009-incremental-document-lifecycle.md)
- [Support tiers](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/status/SUPPORT_TIERS.md)
