# ADZE-SPEC-0013: Query compatibility

Status: accepted
Owner: runtime/query
Created: 2026-05-17
Linked proposal: ../proposals/ADZE-PROP-0003-glr-toolkit-productization.md
Linked ADRs:
Linked plan: ../../plans/glr-toolkit/productization-plan.md
Linked issues:
Linked PRs:
Support-tier impact:
- Defines the promotion path for the Tree-sitter query compatibility subset.
- Does not promote the query surface by itself.
Policy impact:
- Registers the query compatibility spec in `policy/doc-artifacts.toml`.

## Problem

Adze has query parsing and matching machinery, plus recent canaries for cursor
byte-range filtering, root-only matching, source-free predicate behavior, and
child quantifier backtracking. That is useful, but it is not the same as full
Tree-sitter query compatibility.

Users and agents need a contract that says which query features are supported,
which are advisory, which need source text, and which remain future work. Without
that contract, editor and highlighting integrations can accidentally rely on
unproven behavior.

## Behavior

### B1. Query compatibility is a subset claim

Adze must not claim full Tree-sitter query parity until every method family in
this spec has fixture-backed proof and support-tier promotion.

The query compatibility surface starts as a documented subset. Unsupported
features are expected gaps, not hidden failures.

### B2. Query matching uses selected-tree facts

Query matching targets the selected tree exposed by Adze's Tree-sitter
compatibility layer. GLR ambiguity summaries remain native document facts and
are not matched as multiple Tree-sitter trees by default.

Query behavior must not invent alias identity, field metadata, ranges, or node
types independently of the selected tree and language metadata.

### B3. Named node patterns are the base supported shape

Named node patterns are the base query shape:

```scheme
(expression) @expr
```

The query compiler must reject unknown node kinds instead of treating them as
wildcards. A kind is the one that the selected tree shows, so an alias counts
and the grammar symbol under it does not.

`(_)` matches any named node and `_` any node. `[ ... ]` matches what any of its
branches matches, and a capture or quantifier after it applies to each branch.

A supertype matches the nodes that stand for it in their place, and
`(supertype/kind)` those of one kind. In checked compilation `(ERROR)` matches an
error node, `!field` a node without that field, and a group at the start of a
pattern a sequence of siblings below any node.

### B4. Captures are stable by query capture index

Captures must preserve query capture indexes and be returned in capture-index
order when a match is materialized.

### B5. Child sequences and quantifiers are supported for the covered subset

Child sequences may match ordered child patterns. The covered quantifiers are:

| Quantifier | Meaning |
| --- | --- |
| none | exactly one |
| `?` | zero or one |
| `*` | zero or more |
| `+` | one or more |

Quantified child patterns must be able to backtrack far enough for later sibling
patterns to match.

Every way to fit the children gives a match, and predicates test each match on
its own. A match whose captures all appear in another match of the same node is
dropped.

### B6. Anonymous token patterns are source-aware

Anonymous token patterns such as `"+"` are supported only when the matcher has
enough source and metadata to compare token text honestly. Source-free matching
must fail closed rather than matching arbitrary nodes.

### B7. Field constraints are supported for the covered subset

Field constraints are part of the target subset:

```scheme
(binary_expression
  left: (expression) @left
  right: (expression) @right)
```

They are a covered subset claim when generated field metadata, matcher behavior,
and negative canaries agree. Broader generated-language parity remains subject
to the differential fixture matrix.

### B8. Anchors are supported for the covered subset

Tree-sitter anchors are supported for first-child, last-child, and adjacent
sibling constraints in the source-aware matcher. They remain scoped to the
covered matcher fixtures until imported grammar differential proof exists.

### B9. Predicates are source-aware

The supported predicate family is:

| Predicate | Target behavior |
| --- | --- |
| `#eq?` | compare capture text to literal or capture text to capture text |
| `#not-eq?` | every captured text differs from the literal or from the other capture's texts; missing captures fail closed |
| `#match?` | regex match anywhere in the captured source text |
| `#not-match?` | regex matches in no captured text; missing captures fail closed |
| `#any-of?` | captured source text equals one listed literal |
| `#not-any-of?` | captured source text equals none of the listed literals; missing captures fail closed |

Checked compilation keeps any other predicate whose name ends in `?` or `!` with
its pattern and does not evaluate it. The caller reads and applies it. It rejects
`#any-eq?`, `#any-not-eq?`, `#any-match?` and `#any-not-match?`, because ignoring
them would give wrong matches without notice.

When source text is unavailable, text predicates must fail closed. They must not
return matches on node kind alone. Missing captures, invalid regexes, and node
ranges that cannot be sliced from the source must also fail closed.

### B10. Directives are parsed before they are product claims

Property directives and predicates such as `#set!`, `#is?`, and `#is-not?` may
be parsed and stored with the number of their pattern, but they are not a
product compatibility claim until a consumer contract and fixture proof exist.

`HighlightLanguage` is the one consumer. It reads a highlight, an injection and
a locals query, and applies `injection.language`, `injection.self`,
`injection.parent`, `injection.combined`, `injection.include-children`,
`local.scope-inherits` and `(#is-not? local)`, with the meaning that the
`tree-sitter-highlight` crate gives them. `runtime/tests/query_highlights.rs`
is the fixture proof. Other directives stay advisory.

### B11. Cursor options affect matching

The query cursor must honor:

- byte-range filtering;
- clearing byte-range filtering;
- root-only matching.

Byte-range filtering may keep a match when either the candidate node or its
captures overlap the configured range.

### B12. Errors are explicit

Query compilation should reject unsupported syntax, unknown node kinds, unknown
fields, invalid captures, predicates that B9 does not admit, and invalid regexes with structured
errors where available.

## Normative Requirements

```toml cargo-allow-requirements
schema_version = "1.0"

[[requirement]]
id = "checked-query-matching"
generation = 1
status = "accepted"
statement = "Match against the selected tree and language metadata, reject unknown named kinds, preserve capture indices and decline text-dependent matches when the required source is unavailable."
claim_class = "runtime_behavior"
```

## Non-Goals

- No full Tree-sitter query parity claim.
- No directive semantics beyond those that B10 lists.
- No multiple-parse-alternative query matching over GLR forests.
- No imported grammar corpus parity guarantee.
- No query JSON schema stability.

## Required Evidence

- Parser canaries for node patterns, captures, fields, quantifiers, predicates,
  directives, and expected syntax errors.
- Matcher canaries for named nodes, child sequences, child quantifiers, field
  constraints, anchors, predicates, byte-range filtering, and root-only matching.
- Source-aware predicate canaries for literal and capture comparisons.
- Source-free negative canaries proving text predicates and literal token
  patterns fail closed.
- Local fixture canaries for the supported subset.
- A comparison with upstream Tree-sitter on eight small ambiguous grammars.
- Future upstream fixtures for larger grammars.

## Acceptance Examples

Supported named-node capture:

```scheme
(expression) @expr
```

Target field constraint:

```scheme
(binary_expression left: (expression) @lhs)
```

Source-aware text predicate:

```scheme
((identifier) @name
 (#match? @name "^[a-z_][a-z0-9_]*$"))
```

Expected gap:

```text
Do not claim directives beyond the list in B10 until consumer behavior and
fixture proof exist.
```

## Test Mapping

- `runtime/src/query/parser.rs` parser unit tests;
- `runtime/src/query/matcher.rs` source-free matcher tests;
- `runtime/src/query/matcher_v2.rs` source-aware matcher tests;
- `runtime/src/query/cursor.rs` cursor option tests;
- `runtime/tests/query_differential.rs` supported-subset fixture canary.

The current `query_differential` target uses local Tree-sitter-shaped fixtures.
It is not an upstream Tree-sitter differential corpus.
`tool/tests/ambiguous_equivalence.rs` runs the same queries with Tree-sitter's
own engine on eight small grammars. It is not a language corpus either.

## Implementation Mapping

Primary implementation surfaces:

- `runtime/src/query/`;
- `runtime/src/glr_query.rs`;
- `runtime/src/ts_compat/`;
- `docs/reference/query-compatibility.md`;
- `docs/testing/glr-fixture-taxonomy.md`.

## CI Proof

```bash
cargo test -p adze --features query --lib query -- --nocapture
cargo test -p adze --features query --lib query::matcher_v2 -- --nocapture
git diff --check
```

## Metrics And Promotion Rule

The query surface remains advisory until the supported subset has:

- documented feature status;
- parser and matcher canaries;
- source-aware and source-free predicate proof;
- local fixture canaries for supported syntax;
- Tree-sitter comparisons on imported language grammars before any
  broader parity promotion;
- support-tier rows with proof commands and explicit known gaps.

The current supported-subset fixture canary command is:

```bash
cargo test -p adze --features "pure-rust,ts-compat,query" --test query_differential -- --nocapture
```

The upstream comparison command is:

```bash
cargo test --locked -p adze-tool --test ambiguous_equivalence
```

A wider upstream proof must name the compared grammar, source
input, query pattern set, and expected Tree-sitter behavior.
