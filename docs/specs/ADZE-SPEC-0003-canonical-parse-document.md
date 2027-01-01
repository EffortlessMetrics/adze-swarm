# ADZE-SPEC-0003: Canonical parse document

Status: accepted
Owner: runtime/api
Created: 2026-05-13
Linked proposal: ../proposals/ADZE-PROP-0002-api-foundation.md
Linked ADRs: ../adr/ADZE-ADR-0001-adze-document-one-parse-truth.md
Linked plan: ../../plans/0.9.0/api-foundation.md
Linked issues:
Linked PRs:
Support-tier impact: ../status/SUPPORT_TIERS.md
Policy impact: ../../policy/doc-artifacts.toml

## Problem

Adze needs one native parse product that owns the selected syntax tree, source
snapshot, diagnostics, metadata, ambiguity summaries, and projection inputs.
Without this document, generic CST, typed CST, typed AST, diagnostics,
Tree-sitter compatibility, JSON, CLI, WASM, and GLR output can drift.

## Behavior

### B1. `AdzeDocument` is the canonical parse product

All native and compatibility views must derive from `AdzeDocument`.

Views include:

- generic CST;
- generated typed CST;
- typed AST lowering;
- diagnostics rendering;
- GLR ambiguity summaries;
- Tree-sitter compatibility;
- JSON, CLI, and WASM projections.

### B2. `parse()` remains the typed AST fast path

Generated grammars continue to expose the stable ergonomic path:

```rust
let ast: ast::Root = grammar::parse(source)?;
```

The target implementation may delegate through `parse_document().ast()`, but
the public shortcut remains.

### B3. `parse_document()` returns document-shaped output

Generated grammars expose document parsing:

```rust
let doc = grammar::parse_document(source)?;
```

Syntax errors, recovery, missing nodes, bad tokens, and ambiguity should usually
produce a document with diagnostics. Infrastructure failures are separate.

### B4. `AdzeDocument` is monomorphic

The canonical document is not generic over AST type. Typed CST and typed AST are
views or projections, not fields on the document.

### B5. The document owns direct node and edge facts

The production document must expose document-local nodes, edge order, field
metadata, parent relationships, node identity, flags, ranges, diagnostics, and
parse metadata.

Fields live on edges. A field is a parent-child relation, not an intrinsic child
node property.

A document can keep these facts as the tree of the parser engine that made it,
and number nodes and edges only when a caller asks for their records. Both ways
of reading must give the same answers.

### B6. Nodes expose visible and grammar identity

Nodes must be able to answer visible identity and grammar identity separately so
aliases, typed CST casts, node-types metadata, and Tree-sitter compatibility can
be precise.

### B7. IDs are document-local

`NodeId`, token IDs, diagnostic IDs, and ambiguity IDs are local to a document.
They are not stable across reparses unless an explicit incremental mapping says
otherwise.

### B8. Projections are lazy where practical

The document eagerly stores the selected tree, source snapshot, diagnostics,
metadata, and summary ambiguity data when available. Typed CST wrappers, typed
AST lowering, Tree-sitter views, JSON serialization, query indexes, and full
forest data should be lazy where possible.

## Normative Requirements

```toml cargo-allow-requirements
schema_version = "1.0"

[[requirement]]
id = "canonical-parse-product"
generation = 1
status = "accepted"
statement = "All native and compatibility views must derive from AdzeDocument."
claim_class = "runtime_behavior"

[[requirement]]
id = "parse-document-diagnostics"
generation = 1
status = "accepted"
statement = "Syntax errors, recovery, missing nodes, bad tokens, and ambiguity usually produce a document with diagnostics, and infrastructure failures are separate."
claim_class = "runtime_behavior"

[[requirement]]
id = "document-local-ids"
generation = 1
status = "accepted"
statement = "NodeId, token IDs, diagnostic IDs, and ambiguity IDs are local to a document and are not stable across reparses unless an explicit incremental mapping says otherwise."
claim_class = "runtime_behavior"

[[requirement]]
id = "selected-tree-storage"
generation = 1
status = "accepted"
statement = "The document owns the source snapshot, selected tree, diagnostics and parse metadata. It preserves edge order, field IDs on edges, parent relationships, node flags, ranges and separate visible and grammar identities."
claim_class = "runtime_behavior"
```

## Non-Goals

- No stable cross-document node identity guarantee.
- No full GLR forest by default.
- No Tree-sitter query parity.
- No stable JSON schema until schema snapshots exist.
- No stabilization of legacy placeholder node APIs.

## Required Evidence

- Document root kind/span/text canary.
- Node ID lookup canary.
- Edge field metadata canary.
- Visible versus grammar identity canary.
- Missing/error/extra flag canary.
- Diagnostics canary over bad input.
- `parse()` equals `parse_document().ast()` for supported fixtures.
- Typed CST wrapper reads the same node/span/text as generic CST.
- `ts_compat` projection reads from document data.

## Acceptance Examples

```rust
let doc = grammar::parse_document("1 +")?;
assert!(!doc.diagnostics().is_empty());
let root = doc.tree().root();
assert!(root.kind().is_some());
```

```rust
let fast_ast = grammar::parse("1 + 2")?;
let doc_ast: ast::Expr = grammar::parse_document("1 + 2")?.ast()?;
assert_eq!(fast_ast, doc_ast);
```

```rust
let doc = grammar::parse_document("1 + 2")?;
let syntax: syntax::SourceFile = doc.syntax()?;
assert_eq!(syntax.syntax().text(), "1 + 2");
```

## Test Mapping

Expected or existing tests include:

- `runtime/tests/adze_document_alpha.rs`
- `runtime/tests/typed_ast_contract.rs`
- `runtime/tests/typed_cst_generated_document.rs`
- `runtime/tests/adze_document_json.rs`
- `runtime/tests/projection_equivalence.rs`
- `runtime/tests/ts_compat_selected_tree.rs`

## Implementation Mapping

Primary implementation surfaces:

- `runtime/src/document*`
- `runtime/src/ts_compat/`
- `tool/src/pure_rust_builder.rs`
- `tablegen/`
- generated grammar modules

## CI Proof

```bash
cargo test -p adze --features "pure-rust,ts-compat" --test adze_document_alpha -- --nocapture
cargo test -p adze --features pure-rust --test typed_ast_contract -- --nocapture
cargo test -p adze --features pure-rust --test typed_cst_generated_document -- --nocapture
git diff --check
```

## Metrics / Promotion Rule

`AdzeDocument` remains experimental until document construction, node/edge
lookup, typed AST projection, diagnostics, typed CST projection, and
Tree-sitter projection canaries pass for supported generated parser shapes.

It can move toward stabilizing only when `docs/status/SUPPORT_TIERS.md` maps the
public claim to proof commands.

## Open Questions

- Which ambiguity summaries are collected by default.

### Settled by the implemented store

Issue #901 tracks the retirement of the earlier recursive root and path index.
The current source answers three earlier questions:

- **Failed documents.** `ParseOutcome` separates `Complete`, `Recovered` and
  `Failed`. A failure too severe to build a document is the `Err` of
  `parse_document()`, not a `Failed` document.
- **Parent links and point ranges are eager.** Construction builds flat
  preorder node and edge records once, with parent links and point ranges,
  from one line index over the source.
- **Source text is always retained.** The document holds its source, the
  selected tree, diagnostics and ambiguity summaries in one shared immutable
  snapshot. A clone shares that snapshot and does not copy the tree.

The recursive parser node is construction input only. It is consumed while the
flat records are built and is not kept for the life of the document.

### Remaining uses of the recursive parser node

`parser_v4::ParseNode` is still a public, recursive tree type. This inventory
was read from `runtime/src` at main `60c57b4`, and its first two rows again at
`02d83848a`. No use keeps a second selected
tree inside a document.

| Use | Lifetime | Boundary |
| --- | --- | --- |
| `AdzeDocument::from_parse_result*` | The `parser_v4` constructor takes the root by value. Generated parsers pass one flat table, `document/source_nodes.rs`, in which child lists hold row numbers. `document/tree_builder.rs` reads either into flat records. Only when the language carries a generated field projection of the current revision and the parse has no errors and no diagnostics, `document/vector_fields.rs` first moves the elements of repeated fields inside that table. The input is dropped when construction returns. | Crate-private construction input. |
| `__private.rs` native tree conversion, start-symbol wrapping and recovery diagnostics | Built and read inside one `parse_document` call. A pure-Rust parse without conflicts goes from its own nodes to the flat table without a `ParseNode`. Conversion and the diagnostic walks are iterative. | Crate-private. |
| `parser_v4::Parser::parse_tree` and `parse_tree_with_error_count` | Returned to the caller, who owns it. | Compatibility parser for a grammar and table pair. It refuses a table with conflicted actions before it reads any input. |
| `parser_v4::Parser::parse_document` | Passed by value into the document and dropped there. | Same parser, document result. |
| `parser_v4::Parser::parse` and `reparse` | Copied into the parser's arena as a `parser_v4::Tree`, then dropped. `reparse` is a fresh `parse`. | Same parser, arena result. |
| `parser_v4::ParserState.stack` | A public struct whose entries may each hold a `ParseNode`. Nothing in `runtime/src` constructs or reads it. | Public compatibility type. |
| `glr_forest::forest_to_parse_tree` and `forest_to_parse_trees` | Returned to the caller: the first alternative, or one tree per alternative. Both recurse over the forest. | Forest adapters for callers that select trees themselves. Not called by generated `parse_document` or elsewhere in `runtime/src`. |
| `query::QueryCursor`, `query::matcher::QueryMatcher` and `query::Highlighter` | Caller-owned tree, no source text. Each `QueryCapture.node` is a clone of the captured node. Literals and text predicates fail closed. | Source-free compatibility query route. |
| `query::matcher_v2::QueryMatcher::matches` and `PredicateContext` | Caller-owned tree plus source text. Captures are again cloned nodes. | Source-aware compatibility query route. |

The document query route is `Query::matches_document`; its captures are
document node ids. The ts-compat tree, JSON and document queries read the flat
records.

`runtime/tests/document_storage_receipts.rs` covers this much. For deep
`Complete` and `Recovered` documents on both engines, and for `Failed`
documents on both engines, a clone allocates nothing, its root is the same
record, and dropping it frees nothing. A failed parse of deep input keeps only
a root and one error leaf, so the failed rows have a long source and a
two-record tree. For the same six documents, native traversal and JSON text
each yield every node id once in preorder. The ts-compat view is walked in
preorder and matched position by position against the native records on kind,
byte range, child count and error flag; it is not compared by id. A document
query is checked
on the deep `Complete` deterministic document only. Typed AST and typed CST
extraction of deep input are not checked there.
