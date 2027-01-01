# API Stability Matrix

**Historical scope** · Workspace 0.9.0 · August 27, 2026

The classifications and counts below describe the 0.9.0 inventory.
For 0.10.0, see the [API surface review](API_SURFACE_0.10.0.md) and
[compare all six runtime profiles](api-snapshot/README.md#compare-the-six-profiles).
Those snapshots cover documented runtime items. They exclude hidden
items and the CLI. See [Support tiers](SUPPORT_TIERS.md) for supported
behavior and [the upgrade guide](../how-to/upgrade-a-parser.md) for
checking a downstream parser.

## 0.10.0 migration for arena nodes

The experimental `parser_v4::Tree::root_node` and `Tree::get_node` methods
return nodes that borrow the tree. A parser result borrows its parser's
arena. A tree returned by `tree_bridge::forest_to_v4_tree` owns its arena
and may outlive the thread that converted it.

Keep the tree in a local variable while using its nodes. Code that previously
returned a node from a temporary tree should return the tree or copy out
the value it needs. For example, this helper borrows the tree from its caller.

```rust
use adze::{node::Node, parser_v4::Tree};

fn root<'tree>(tree: &'tree Tree<'_>) -> Node<'tree> {
    tree.root_node()
}
```

The change also applies to the `parser` re-export. It affects the default,
native GLR, serialization and TS compatibility profiles. Generated
`grammar::parse` and `grammar::parse_document` callers need no changes.

## 0.10.0 change for `glr_query` predicates

All six runtime profiles gain the experimental
`glr_query::QueryCursor::matches_with_source` (#897). Predicates such as
`#eq?` compare source text, so pass the parsed text to it. `matches` has no
text, and a pattern with a predicate now matches nothing there.

## 0.10.0 change for `TreeWalker`

`VisitorAction::Stop` now ends a depth-first walk (#897). `TreeWalker` used to
skip only the current node and go on to its siblings. No later visitor method is
called, including `leave_node` for the nodes already entered. Visitors that
relied on the old behavior should return `VisitorAction::SkipChildren`, which
does call `leave_node` for the skipped node.

## Change after 0.10.0 for query patterns

The experimental types in `adze::query::ast` gain public fields (#876):

- `PatternNode`: `absent_fields`, `supertype` and `more_captures`.
- `PropertySetting` and `PropertyPredicate`: `pattern_index`.

Code that builds a `PatternNode` with a struct literal should call
`PatternNode::new` and then set the fields that it needs, so that later fields
don't break it. A literal of the other two types needs `pattern_index`, the
number of the pattern from 0. `NodeTest` gains `Error` and `Siblings`; it was
already `#[non_exhaustive]`. Code that only compiles queries and runs them
needs no changes.

## Stability Levels

| Level | Meaning |
|-------|---------|
| **Stable** | Covered by semver. Will not break without a major version bump. |
| **Unstable** | Functional and tested, but signature or behavior may change in minor releases. |
| **Experimental** | Works in limited cases. May be removed or radically redesigned. |
| **Deprecated** | Scheduled for removal. Use the noted replacement instead. |
| **Internal** | Exposed for macro/codegen use only. Not part of the public contract. |

Stable rows here identify API compatibility guarantees. They do not by themselves promote a feature to the README-stable product contract; product promotion requires a named proof command in [`SUPPORT_TIERS.md`](./SUPPORT_TIERS.md).

## Summary

| Crate | Stable | Unstable | Experimental | Deprecated | Internal | Total |
|-------|--------|----------|-------------|------------|----------|-------|
| `adze` (runtime) | 8 | 18 | 12 | 5 | 5 | 48 |
| `adze-macro` | 10 | 1 | 0 | 0 | 0 | 11 |
| `adze-tool` | 5 | 12 | 3 | 0 | 0 | 20 |
| `adze-common` | 3 | 2 | 0 | 0 | 0 | 5 |
| `adze-ir` | 14 | 7 | 1 | 0 | 0 | 22 |
| `adze-glr-core` | 10 | 14 | 5 | 1 | 8 | 38 |
| `adze-tablegen` | 6 | 10 | 3 | 0 | 0 | 19 |

---

## `adze` (runtime)

The main user-facing crate. Re-exports `adze-macro` proc-macros at the top level.

### Public Types

| API | Kind | Stability | Feature | Docs | Tests |
|-----|------|-----------|---------|------|-------|
| `Extract<Output>` | trait | **Stable** | — | ✅ | ✅ |
| `ExtractDefault<Output>` | trait | **Stable** | — | ✅ | ✅ |
| `WithLeaf<L>` | struct | **Stable** | — | ✅ | ✅ |
| `Spanned<T>` | struct | **Stable** | — | ✅ | ✅ |
| `SpanError` | struct | **Stable** | — | ✅ | ✅ |
| `SpanErrorReason` | enum | **Stable** | — | ✅ | ✅ |
| `SymbolId` (type alias) | type | **Stable** | — | ✅ | — |
| `ParserBackend` | enum | Unstable | — | ✅ | ✅ |
| `ParserFeatureProfile` | struct | Unstable | — | ✅ | — |

### Public Functions / Re-exports

| API | Kind | Stability | Feature | Docs | Tests |
|-----|------|-----------|---------|------|-------|
| `parser_feature_profile_for_runtime()` | fn | Unstable | — | ✅ | — |
| `bdd_progress_report_for_current_profile()` | fn | Unstable | — | ✅ | — |
| `bdd_status_line_for_current_profile()` | fn | Unstable | — | ✅ | — |
| `current_backend_for()` | fn | Unstable | — | ✅ | — |
| `runtime_governance_snapshot()` | fn | Unstable | — | ✅ | — |

### Public Modules

| Module | Stability | Feature | Docs | Tests |
|--------|-----------|---------|------|-------|
| `errors` (ParseError, ParseErrorReason) | **Stable** (see 0.10.0 note below) | — | ✅ | ✅ |
| `ffi` | **Internal** | — | ✅ | ✅ |
| `__private` | **Internal** | — | — | — |
| `sealed` | **Deprecated** | — | ✅ | — |
| `tree_sitter` (compat shim) | Unstable | `pure-rust` | ✅ | ✅ |
| `parser` (→ `parser_v4`) | Unstable | `pure-rust` | ✅ | ✅ |
| `pure_parser` | Unstable | — | ✅ | ✅ |
| `pure_incremental` | Unstable | — | ✅ | ✅ |
| `glr_forest` | Experimental | `pure-rust` | ✅ | ✅ |
| `glr_incremental` | Experimental | `pure-rust` | ✅ | ✅ |
| `glr_parser` | Unstable | — | ✅ | ✅ |
| `glr_lexer` | Unstable | — | ✅ | ✅ |
| `glr_query` | Experimental | — | ✅ | ✅ |
| `glr_tree_bridge` | Unstable | — | ✅ | ✅ |
| `glr_validation` | Unstable | — | ✅ | ✅ |
| `tree_bridge` | Experimental | `pure-rust` | ✅ | ✅ |
| `decoder` | Experimental | `pure-rust` | ✅ | ✅ |
| `document` | Experimental | `pure-rust` | ✅ | ✅ |
| `grammar_json` | Experimental | `pure-rust` | ✅ | ✅ |
| `parser_v4` | Experimental | `pure-rust` | ✅ | ✅ |
| `query` | Experimental | `pure-rust` | ✅ | ✅ |
| `serialization` | Unstable | `serialization` | ✅ | ✅ |
| `visitor` | Unstable | — | ✅ | ✅ |
| `error_recovery` | Unstable | — | ✅ | ✅ |
| `error_reporting` | Unstable | — | ✅ | — |
| `ts_compat` | Experimental | `ts-compat` | ✅ | — |
| `external_scanner` | Unstable | — | ✅ | ✅ |
| `external_scanner_ffi` | **Internal** | — | ✅ | — |
| `scanner_registry` | Unstable | — | ✅ | — |
| `scanners` | Unstable | — | ✅ | — |
| `concurrency_caps` | Unstable | — | ✅ | ✅ |
| `field_tree` | **Internal** | — | ✅ | — |
| `lex` | Unstable | — | ✅ | ✅ |
| `lexer` | Unstable | — | ✅ | ✅ |
| `simd_lexer` | Experimental | — | ✅ | ✅ |
| `linecol` | Unstable | — | ✅ | ✅ |
| `pool` | Unstable | — | ✅ | — |
| `ts_format` | Unstable | — | ✅ | — |
| `arena_allocator` | Unstable | — | ✅ | — |
| `node` | Unstable | — | ✅ | ✅ |
| `subtree` | Unstable | — | ✅ | — |
| `stack_pool` | Unstable | — | ✅ | — |
| `tree_node_data` | Unstable | — | ✅ | — |
| `parser_selection` | Unstable | — | ✅ | ✅ |
| `optimizations` | Unstable | — | ✅ | — |

> **0.10.0 note (visibility, #871):** 0.10.0 leaves the parser-engine, tree
> storage, lexer, backend-reporting and code-generation rows above out of
> the generated documentation. They still compile and none is a stability
> promise. `optimizations` is deprecated. The [upgrade guide](../how-to/upgrade-a-parser.md#internal-modules-left-out-of-the-documentation)
> lists them with replacements. `parser_v4`, `parser`, `node`,
> `pure_parser`, `pure_incremental` and `glr_incremental` stay documented
> because current guides or public signatures name them.

> **0.10.0 note (errors):** `ParseErrorReason` is `#[non_exhaustive]` and
> gained an explicit `UnexpectedEof` variant so true end-of-input is
> distinguishable from an unexpected non-EOF token. This is an intentional
> pre-1.0 breaking change at the 0.10.0 boundary (issue #871): downstream
> exhaustive matches need a wildcard arm. Display text is unchanged.

> **Generated extraction in 0.10.0 (#1474, #1480)**
> The existing non-exhaustive `errors::ParseErrorReason` gains
> `RecursionLimit { depth: usize, limit: usize }`. The public
> `extract_budget::TYPED_EXTRACTION_DEPTH_LIMIT` is 1,024, and
> `extract_budget::with_depth_limit` sets another limit for the values that one
> closure extracts on the current thread. A generated root
> starts at zero. Each generated struct or enum inside it adds a level.
> Transparent wrappers and list length add none. Generated `try_extract`
> reports conversion, missing-node and depth errors even for grammars with
> no fallible leaves. The legacy `extract` shim panics with the displayed
> error, which terminates the process under `panic = "abort"`. Use the
> fallible method for input-dependent code. The hidden constructor hook on
> the open `Extract` trait has a default. Existing handwritten implementations
> require no source change and remain responsible for their own recursion.

> **Generated LR lexer failures in 0.10.0 (#875)**
> With `pure-rust`, the non-exhaustive `errors::ParseErrorReason` gains
> `InvalidLexerResult(&'static str)`. A successful callback with a bad
> terminal or range stops typed parsing and document construction.
> Both return `Err` with a zero-width byte checkpoint after any earlier
> syntax errors. Match the variant to identify a lexer failure. The
> explanatory wording may change. Ordinary no-match still produces a
> source diagnostic. A scanner or grammar can use raw byte parsing for
> binary input.

> **Generated streaming failures in 0.10.0 (#896, #1030)**
> With `pure-rust` and `glr`, the non-exhaustive `errors::ParseErrorReason`
> gains `GlrStackLimit { limit: usize }`, `UnsupportedConflictedTable`
> and `GlrRuntimeFailure(String)`.
> A capacity refusal preserves the failed document. Its single diagnostic
> records a zero-width cursor, no found token and no expected tokens.
> Typed parsing and extraction from that document return the same reason.
> A conflicting language whose generated lexer cannot run in streaming
> mode fails initialization. Both generated calls return `Err` at `0..0`.
> The previous document path presented this as an input error covering
> the entire source. See [engine ownership](../reference/parser-engine-ownership.md).
> The driver keeps its existing `GlrError` variants. It exposes its
> bounds as `Driver::MAX_ACTIVE_STACKS` and `Driver::MAX_SHARED_LINKS`.
> Input over 1,024 tokens may retain 1,024 links per token instead.
> `GlrStackLimit` carries the one that was reached. After 0.10.0,
> `ambiguity_budget::with_ambiguity_limit` sets a stricter limit on links for one
> closure, and `Driver::lower_shared_link_limit` for one driver. Also after
> 0.10.0, `parse_stop` can end a generated parse at a deadline or by a flag. The
> parse then returns `ParseErrorReason::Stopped(StopCause)`. `Driver::stop_when`
> ends the parses of one driver with a `GlrError`, which does not name the stop. The
> `active_stack_limit_failure()` query returns the byte and bound for
> the latest attempt. The next attempt clears this record.
>
> If an invalid native rule, lexer contract or forest prevents the driver
> from establishing syntax, both generated entry points return
> `Err` with `GlrRuntimeFailure`. The detail explains the failure.
> The empty span marks parser progress. For example, a reduction failure
> after consuming `42` in `42+7` has span `2..2`. No token is blamed and
> no document or typed value is constructed. The underlying
> `adze_glr_core::Driver::input_checkpoint()` returns the last committed
> input boundary and resets on each parse.

> **Shared streaming forests in 0.10.0 (#858)**
> The streaming driver shares equal stacks. `ForestView::roots()` can now
> return one root where it returned one root per parse. Ambiguity between
> parses with the same span is on the forest node where they differ.
> `AdzeDocument::ambiguities()` still reports whole-tree alternatives, up
> to 1,024. See [ADZE-SPEC-0007](../specs/ADZE-SPEC-0007-glr-ambiguity-summary.md).

> **Streaming field and alias identity in 0.10.0 (#1060)**
> The already non-exhaustive `subtree::ChildEdge` retains the display
> alias selected by the streaming reduction in a private field with
> `pure-rust` and `glr`. The native GLR snapshot records a hidden field.
> Its public fields and both constructors are unchanged. Use a document
> node's `identity().alias_symbol_id()` to read the display alias. The
> driver records reduction and column metadata for the runtime adapter.
> Constructed test forests with conflicting projections can return
> a missing reduction identity error.

> **0.10.0 scoped addition (#1211):** The existing non-exhaustive
> `errors::ParseErrorReason` gains `ParserWorkLimit(errors::ParserWorkLimit)`.
> Its payload records the LR loop-body limit and the completed bodies since
> admitted progress, excluding the refused next body. The public
> `errors::ParseError` struct is unchanged; the span is a bounded zero-width
> checkpoint. A native work refusal makes the document entrypoint return a
> structured hard `Err`, preserving accompanying native errors in order.
> The Unstable `pure_parser::ParseError` adds an optional `work_limit` field;
> existing syntax-error literals initialize it to `None`. The Unstable
> `pure_parser::ParsedNode` gains iterative `Clone`, `Drop`, and `has_error`
> traversal. Its fields and tree representation stay the same, but callers
> that previously moved `node.children` or used struct-update syntax to move
> it must use `std::mem::take(&mut node.children)` and explicit construction.
> These are scoped API notes, not a refresh of the matrix or support tiers.
> See [the LR work policy and lifecycle boundary](../reference/parser-engine-ownership.md#deterministic-lr-work-refusal-and-lifecycle-1211).

> **0.10.0 lexer addition (#1501)**
> The Unstable `lexer::GrammarLexer::try_next_token` returns
> `Result<Option<Token>, LexError>`. EOF is `Ok(None)` and
> `lexer::LexError::position` gives the first unrecognized byte offset
> after skipped symbols. The existing `next_token` keeps its zero-width
> EOF token and returns `None` on failure without the offset.

> **Generated field metadata in 0.10.0 (#1498)**
> The `generated_schema` structs used by generated code changed between
> development revisions. `GeneratedOwnerProjection` now carries `alternatives`.
> Each `GeneratedOwnerAlternative` has its own `rhs` and `fields` slices.
> `GeneratedFieldOccurrence` gained a `transparent` field. Direct construction
> and access using the earlier layout can fail to compile. See the
> [migration example](../how-to/upgrade-a-parser.md#generated-projection-structs)
> and [profile comparison](api-snapshot/README.md#compare-the-six-profiles).

### Feature-Gated Re-exports

| API | Stability | Feature | Docs |
|-----|-----------|---------|------|
| `Edit`, `GLRToken`, `IncrementalGLRParser` | Experimental | `pure-rust` | ✅ |
| `adze_glr_core` (full crate) | Unstable | `ts-compat` | — |
| `adze_ir` (full crate) | Unstable | `ts-compat` | — |
| `adze_macro::*` (all macros) | **Stable** | — | ✅ |
| `tree_sitter` (external crate) | Deprecated | `tree-sitter-standard` | — |
| `tree_sitter_c2rust` | Deprecated | `tree-sitter-c2rust` | — |

> **`Spanned` comparisons in 0.10.0 (#871)**
> `Spanned<T>` implements `PartialEq`, `Eq` and `Hash` when `T` does.
> Equality and hashing include the span. Compare `.value` to ignore the
> position. Method calls that reached the value through `Deref` change:
> `spanned.eq(&value)` and `spanned.ne(&value)` no longer compile.
> `a.eq(&b)` and `a.ne(&b)` between two spanned values and
> `spanned.hash(..)` still compile but now include the span. Use
> `.value.eq(..)`, `.value.ne(..)` and `.value.hash(..)`;
> see the [upgrade guide](../how-to/upgrade-a-parser.md#spanned-comparisons).
> Trait implementations stay outside the profile snapshots, so the six
> files do not change.

> **Node path for handwritten `Extract` in 0.10.0 (#871)**
> In the pure-Rust profiles the crate root re-exports `ParsedNode` and
> `ParsedNodeBuilder`. Import them as `adze::{ParsedNode, ParsedNodeBuilder}`
> when implementing `Extract` or a visitor by hand. The
> `pure_parser::ParsedNode` and `tree_sitter::Node` paths name the same type
> and existing code needs no change. The backend profiles keep
> `adze::tree_sitter::Node`. This adds a path. It changes no stability level
> or support tier.

> **Per-profile inventory (#871/#1072):** `runtime/tests/api_profile_inventory.rs`
> is the checked downstream inventory for separately run profiles. `ts-compat`
> declares `pure-rust` because `ts_compat` is built over the document/`parser_v4`
> substrate; requesting it alone previously failed with internal `E0432`/`E0433`
> errors while `--all-features` masked the gap. `tree-sitter-standard` without
> `pure-rust` re-exports the package-renamed `tree-sitter` dependency as
> `adze::tree_sitter`; requesting it alone previously failed with
> `E0432: unresolved import crate::tree_sitter`. Run each profile separately:
> `cargo test -p adze --no-default-features --features ts-compat --test api_profile_inventory`
> and `cargo test -p adze --features pure-rust --test api_profile_inventory`.
> Standard-only proof is `cargo check -p adze --no-default-features --features tree-sitter-standard`
> (library only) plus a standalone downstream crate: an in-package test run
> under that flag re-enables `pure-rust` through dev-dependency feature
> unification, so its test count is not standard-only evidence.
> This does not promote either backend profile beyond its row above.

### Feature Flags

| Flag | Default | Description |
|------|---------|-------------|
| `pure-rust` | ✅ | Pure-Rust parser backend (WASM-compatible) |
| `glr` | — | Enable GLR parser runtime for ambiguous grammars |
| `serialization` | — | Tree serialization to JSON / S-expressions |
| `simd` | — | SIMD-accelerated lexer |
| `wasm` | — | WASM build support |
| `ts-compat` | — | Tree-sitter compatibility API (enables `pure-rust`) |
| `incremental_glr` | — | GLR incremental parsing support |
| `external_scanners` | — | External scanner support |
| `query` | — | Query predicates support |
| `debug_glr` | — | Debug output for GLR parser |
| `glr_telemetry` | — | GLR telemetry counters |

---

## `adze-macro`

Proc-macro crate providing grammar definition attributes. All macros are pass-through at compile time; actual expansion happens in `adze-common`.

### Proc-Macro Attributes

| Macro | Stability | Docs | Tests |
|-------|-----------|------|-------|
| `#[adze::grammar("name")]` | **Stable** | ✅ | ✅ |
| `#[adze::language]` | **Stable** | ✅ | ✅ |
| `#[adze::leaf(...)]` | **Stable** | ✅ | ✅ |
| `#[adze::extra]` | **Stable** | ✅ | ✅ |
| `#[adze::prec(n)]` | **Stable** | ✅ | ✅ |
| `#[adze::prec_left(n)]` | **Stable** | ✅ | ✅ |
| `#[adze::prec_right(n)]` | **Stable** | ✅ | ✅ |
| `#[adze::prec_dynamic(n)]` | Unstable | ✅ | ✅ |
| `#[adze::delimited(...)]` | **Stable** | ✅ | ✅ |
| `#[adze::repeat(...)]` | **Stable** | ✅ | ✅ |
| `#[adze::skip(value)]` | **Stable** | ✅ | ✅ |
| `#[adze::word]` | Unstable | ✅ | ✅ |
| `#[adze::external]` | Unstable | ✅ | ✅ |

### Feature Flags

| Flag | Default | Description |
|------|---------|-------------|
| `pure-rust` | — | Enables pure-Rust code generation path |
| `strict_docs` | — | Deny missing docs |

---

## `adze-tool`

Build-time code generation. Called from `build.rs` to produce parsers.

### Public Functions

| API | Kind | Stability | Feature | Docs | Tests |
|-----|------|-----------|---------|------|-------|
| `generate_grammars(root_file)` | fn | **Stable** | — | ✅ | ✅ |
| `build_parsers(root_file)` | fn | **Stable** | `build_parsers` | ✅ | ✅ |
| `build_parser(grammar)` | fn | Unstable | — | ✅ | ✅ |
| `build_parser_for_crate(root, opts)` | fn | Unstable | — | ✅ | ✅ |
| `pure_rust_builder::build_parser_from_expanded_file(root, file, opts)` | fn | Unstable | — | ✅ | [tests](../../tool/tests/expanded_file.rs) |
| `build_parser_from_grammar_js(path, options)` | fn | Experimental | — | ✅ | — |
| `parse_grammar_js(src)` | fn | Experimental | — | ✅ | — |

### Public Types

| API | Kind | Stability | Docs | Tests |
|-----|------|-----------|------|-------|
| `GrammarConverter` | struct | Unstable | ✅ | ✅ |
| `GrammarVisualizer` | struct | Unstable | ✅ | — |
| `GrammarJsConverter` | struct | Unstable | ✅ | — |
| `BuildOptions` | struct | Unstable | ✅ | ✅ |
| `BuildResult` | struct | Unstable | ✅ | ✅ |
| `ToolError` | enum | **Stable** | ✅ | ✅ |
| `ToolResult` | type alias | **Stable** | ✅ | — |

### Public Modules

| Module | Stability | Docs | Tests |
|--------|-----------|------|-------|
| `visualization` | Unstable | ✅ | — |
| `grammar_js` | Experimental | ✅ | — |
| `pure_rust_builder` | Unstable | ✅ | ✅ |
| `cli` | Unstable | ✅ | — |
| `scanner_build` | Unstable | ✅ | — |
| `error` | **Stable** | ✅ | ✅ |

### Feature Flags

| Flag | Default | Description |
|------|---------|-------------|
| `build_parsers` | ✅ | Enable `build_parsers()` entry point |
| `no_opt` | — | Declared in the manifest. No tool code currently checks this flag. |
| `optimize` | — | Forward `adze-ir/optimize` |
| `strict_docs` | — | Deny missing documentation in the tool crate |
| `serialization` | — | Forward `adze-tablegen/serialization` |

---

## `adze-common`

Shared expansion logic and syntax helpers for macro and tool crates.

### Public Types

| API | Kind | Stability | Docs | Tests |
|-----|------|-----------|------|-------|
| `NameValueExpr` | struct | **Stable** | — | ✅ |
| `FieldThenParams` | struct | **Stable** | — | ✅ |

### Public Functions

| API | Kind | Stability | Docs | Tests |
|-----|------|-----------|------|-------|
| `try_extract_inner_type(ty, ident)` | fn | **Stable** | — | ✅ |
| `filter_inner_type(ty, skip_over)` | fn | Unstable | — | ✅ |
| `wrap_leaf_type(ty, skip_over)` | fn | Unstable | — | ✅ |

### Feature Flags

| Flag | Default | Description |
|------|---------|-------------|
| `strict_docs` | — | Enable strict documentation requirements |

---

## `adze-ir`

Grammar Intermediate Representation. Core data structures for representing grammars with GLR support.

### Public Types

| API | Kind | Stability | Docs | Tests |
|-----|------|-----------|------|-------|
| `Grammar` | struct | **Stable** | ✅ | ✅ |
| `Rule` | struct | **Stable** | ✅ | ✅ |
| `Symbol` | enum | **Stable** | ✅ | ✅ |
| `Token` | struct | **Stable** | ✅ | ✅ |
| `TokenPattern` | enum | **Stable** | ✅ | ✅ |
| `SymbolId` | struct (newtype) | **Stable** | ✅ | ✅ |
| `RuleId` | struct (newtype) | **Stable** | ✅ | ✅ |
| `StateId` | struct (newtype) | **Stable** | ✅ | ✅ |
| `FieldId` | struct (newtype) | **Stable** | ✅ | ✅ |
| `ProductionId` | struct (newtype) | **Stable** | ✅ | ✅ |
| `SymbolMetadata` | struct | **Stable** | ✅ | ✅ |
| `PrecedenceKind` | enum | **Stable** | ✅ | — |
| `Associativity` | enum | **Stable** | ✅ | — |
| `Precedence` | struct | **Stable** | ✅ | — |
| `ConflictDeclaration` | struct | Unstable | ✅ | — |
| `ConflictResolution` | enum | Unstable | ✅ | — |
| `ExternalToken` | struct | Unstable | ✅ | — |
| `AliasSequence` | struct | Unstable | ✅ | — |
| `GrammarError` | enum | Unstable | ✅ | ✅ |
| `IrError` | enum | Unstable | ✅ | — |
| `IrResult` | type alias | Unstable | ✅ | — |

### Grammar Methods

| Method | Stability | Docs | Tests |
|--------|-----------|------|-------|
| `Grammar::new(name)` | **Stable** | ✅ | ✅ |
| `Grammar::add_rule(rule)` | **Stable** | ✅ | ✅ |
| `Grammar::get_rules_for_symbol(id)` | **Stable** | ✅ | ✅ |
| `Grammar::all_rules()` | **Stable** | ✅ | ✅ |
| `Grammar::start_symbol()` | Unstable | ✅ | ✅ |
| `Grammar::find_symbol_by_name(name)` | Unstable | ✅ | — |
| `Grammar::get_or_build_registry()` | Unstable | ✅ | — |
| `Grammar::check_empty_terminals()` | Unstable | ✅ | — |
| `Grammar::build_registry()` | Unstable | ✅ | — |
| `Grammar::from_macro_output(data)` | Unstable | ✅ | — |
| `Grammar::validate()` | Unstable | ✅ | ✅ |
| `Grammar::optimize()` | Experimental | ✅ | — |
| `Grammar::normalize()` | Unstable | ✅ | ✅ |

### Re-exported Types

| API | Source | Stability | Docs | Tests |
|-----|--------|-----------|------|-------|
| `GrammarOptimizer` | `optimizer` | Unstable | ✅ | ✅ |
| `OptimizationStats` | `optimizer` | Unstable | ✅ | ✅ |
| `optimize_grammar()` | `optimizer` | Unstable | ✅ | ✅ |
| `GrammarValidator` | `validation` | Unstable | ✅ | ✅ |
| `ValidationError` | `validation` | Unstable | ✅ | ✅ |
| `ValidationResult` | `validation` | Unstable | ✅ | ✅ |
| `ValidationWarning` | `validation` | Unstable | ✅ | ✅ |
| `SymbolInfo` | `symbol_registry` | Unstable | ✅ | — |
| `SymbolRegistry` | `symbol_registry` | Unstable | ✅ | ✅ |

### Public Modules

| Module | Stability | Docs | Tests |
|--------|-----------|------|-------|
| `error` | Unstable | ✅ | — |
| `optimizer` | Unstable | ✅ | ✅ |
| `validation` | Unstable | ✅ | ✅ |
| `debug_macros` | Unstable | ✅ | — |
| `symbol_registry` | Unstable | ✅ | ✅ |
| `builder` | Unstable | ✅ | ✅ |

### Feature Flags

| Flag | Default | Description |
|------|---------|-------------|
| `strict_docs` | — | Strict documentation enforcement |

---

## `adze-glr-core`

GLR parser generation algorithms. Builds LR(1) automata and handles conflict resolution.

### Primary Public Types

| API | Kind | Stability | Docs | Tests |
|-----|------|-----------|------|-------|
| `FirstFollowSets` | struct | **Stable** | ✅ | ✅ |
| `ParseTable` | struct | **Stable** | ✅ | ✅ |
| `ParseRule` | struct | **Stable** | ✅ | ✅ |
| `LRItem` | struct | **Stable** | ✅ | ✅ |
| `ItemSet` | struct | **Stable** | ✅ | ✅ |
| `ItemSetCollection` | struct | **Stable** | ✅ | ✅ |
| `Action` | enum (`#[non_exhaustive]`) | **Stable** | ✅ | ✅ |
| `ActionCell` | type alias | **Stable** | ✅ | — |
| `SymbolMetadata` | struct | **Stable** | ✅ | ✅ |
| `LexMode` | struct | Unstable | ✅ | — |
| `GotoIndexing` | enum | Unstable | ✅ | — |
| `GLRError` | enum | **Stable** | ✅ | ✅ |
| `GlrError` (alias) | type alias | **Stable** | ✅ | — |
| `GlrResult` | type alias | **Stable** | ✅ | — |
| `TableError` | enum | Unstable | ✅ | ✅ |
| `ConflictResolver` | struct | Unstable | ✅ | ✅ |
| `Conflict` | struct | Unstable | ✅ | ✅ |
| `ConflictType` | enum | Unstable | ✅ | ✅ |

### Primary Public Functions

| API | Stability | Docs | Tests |
|-----|-----------|------|-------|
| `build_lr1_automaton(grammar, ff)` | **Stable** | ✅ | ✅ |
| `build_lr1_automaton_res(grammar, ff)` | Unstable | ✅ | — |
| `sanity_check_tables(pt)` | Unstable | ✅ | ✅ |
| `FirstFollowSets::compute(grammar)` | **Stable** | ✅ | ✅ |
| `FirstFollowSets::compute_normalized(grammar)` | **Stable** | ✅ | ✅ |
| `FirstFollowSets::first(symbol)` | **Stable** | ✅ | ✅ |
| `FirstFollowSets::follow(symbol)` | **Stable** | ✅ | ✅ |
| `FirstFollowSets::is_nullable(symbol)` | **Stable** | ✅ | ✅ |
| `FirstFollowSets::first_of_sequence(symbols)` | Unstable | ✅ | ✅ |
| `ConflictResolver::detect_conflicts(...)` | Unstable | ✅ | ✅ |

### Prelude

| API | Stability | Docs |
|-----|-----------|------|
| `prelude::FirstFollowSets` | **Stable** | — |
| `prelude::ParseTable` | **Stable** | — |
| `prelude::build_lr1_automaton` | **Stable** | — |

### `#[doc(hidden)]` Re-exports (Internal)

These are publicly accessible but not part of the stability contract.

| API | Source Module | Stability |
|-----|--------------|-----------|
| `ConflictAnalyzer`, `ConflictStats`, `PrecedenceDecision`, `PrecedenceResolver` | `advanced_conflict` | **Internal** |
| `RuntimeConflictResolver`, `VecWrapperResolver` | `conflict_resolution` | **Internal** |
| `ConflictVisualizer`, `generate_dot_graph` | `conflict_visualizer` | **Internal** |
| `GSSStats`, `GraphStructuredStack`, `StackNode` | `gss` | **Internal** |
| `ForestNode`, `ParseError`, `ParseForest`, `ParseNode`, `ParseTree` | `parse_forest` | **Internal** |
| `ParseTableCache`, `PerfStats`, `StackDeduplicator`, `StackPool` | `perf_optimizations` | **Internal** |
| `PrecedenceComparison`, `PrecedenceInfo`, `StaticPrecedenceResolver`, `compare_precedences` | `precedence_compare` | **Internal** |
| `compare_symbols`, `compare_versions_with_symbols` | `symbol_comparison` | **Internal** |
| `CompareResult`, `VersionInfo`, `compare_versions` | `version_info` | **Internal** |

### Stable Public Modules

| Module | Stability | Docs | Tests |
|--------|-----------|------|-------|
| `driver` (→ `Driver`) | Unstable | ✅ | ✅ |
| `forest_view` (→ `Forest`, `ForestView`, `Span`) | Unstable | ✅ | ✅ |
| `stack` | Unstable | ✅ | ✅ |
| `telemetry` | Unstable | ✅ | — |
| `ts_lexer` | Unstable | ✅ | — |
| `conflict_inspection` | Unstable | ✅ | ✅ |
| `error` | **Stable** | ✅ | — |
| `serialization` | Experimental | `serialization` | ✅ |
| `perf` | Experimental | `perf-counters` | ✅ |

### Macros

| Macro | Stability | Feature | Docs |
|-------|-----------|---------|------|
| `debug_trace!` | **Internal** | `glr-trace` / `debug_glr` | ✅ |
| `glr_trace!` | **Internal** | `glr-trace` / `debug_glr` | ✅ |

### Re-exports from `adze-ir`

| API | Stability |
|-----|-----------|
| `Grammar` | **Stable** |
| `RuleId` | **Stable** |
| `StateId` | **Stable** |
| `SymbolId` | **Stable** |

### Feature Flags

| Flag | Default | Description |
|------|---------|-------------|
| `parallel` | — | Enable rayon-based parallel algorithms |
| `serialization` | — | ParseTable serialization via postcard |
| `perf-counters` | — | Runtime performance counters |
| `glr-trace` | — | Trace macro output for GLR debugging |
| `debug_glr` | — | Alias for `glr-trace` |
| `strict_docs` | — | Strict documentation enforcement |
| `strict_api` | — | Strict API surface checking |

---

## `adze-engine`

A parsing engine with Tree-sitter's C functions. The whole crate is
**Experimental**: all functions and types may change in any release. The release
index lists its items, and [its README](../../engine/README.md) says how to use it.

| Flag | Default | Description |
|------|---------|-------------|
| `capi` | — | Export the functions under their C names |

---

## `adze-tablegen`

Table generation and compression. Produces FFI-compatible Language structs.

### Public Types

| API | Kind | Stability | Feature | Docs | Tests |
|-----|------|-----------|---------|------|-------|
| `StaticLanguageGenerator` | struct | Unstable | — | ✅ | ✅ |
| `AbiLanguageBuilder` | struct | Unstable | — | ✅ | ✅ |
| `TableCompressor` | struct | Unstable | — | ✅ | ✅ |
| `CompressedTables` | struct | Unstable | — | ✅ | ✅ |
| `CompressedParseTable` | struct | Unstable | — | ✅ | ✅ |
| `CompressedActionTable` | struct | Unstable | — | ✅ | ✅ |
| `CompressedGotoTable` | struct | Unstable | — | ✅ | ✅ |
| `CompressedActionEntry` | struct | Unstable | — | ✅ | — |
| `CompressedGotoEntry` | struct | Unstable | — | ✅ | — |
| `ActionEntry` | struct | Unstable | — | ✅ | — |
| `GotoEntry` | struct | Unstable | — | ✅ | — |
| `ExternalScannerGenerator` | struct | Unstable | — | ✅ | — |
| `LanguageBuilder` | struct | Unstable | — | ✅ | ✅ |
| `NodeTypesGenerator` | struct | Unstable | — | ✅ | — |
| `LanguageValidator` | struct | **Stable** | — | ✅ | ✅ |
| `ValidationError` (tablegen) | enum | **Stable** | — | ✅ | ✅ |
| `TableGenError` | enum | **Stable** | — | ✅ | ✅ |
| `Result` (type alias) | type | **Stable** | — | ✅ | — |

### Serialization Types (feature-gated)

| API | Kind | Stability | Feature | Docs | Tests |
|-----|------|-----------|---------|------|-------|
| `ParsetableWriter` | struct | Experimental | `serialization` | ✅ | ✅ |
| `ParsetableMetadata` | struct | Experimental | `serialization` | ✅ | ✅ |
| `ParsetableError` | enum | Experimental | `serialization` | ✅ | — |
| `GrammarInfo` | struct | Experimental | `serialization` | ✅ | — |
| `GenerationInfo` | struct | Experimental | `serialization` | ✅ | — |
| `GovernanceMetadata` | struct | Experimental | `serialization` | ✅ | — |
| `ParserFeatureProfileSnapshot` | struct | Experimental | `serialization` | ✅ | — |
| `FeatureFlags` | struct | Experimental | `serialization` | ✅ | — |
| `TableStatistics` | struct | Experimental | `serialization` | ✅ | — |
| `MAGIC_NUMBER` | const | Experimental | `serialization` | ✅ | — |
| `FORMAT_VERSION` | const | Experimental | `serialization` | ✅ | — |
| `METADATA_SCHEMA_VERSION` | const | Experimental | `serialization` | ✅ | — |

### Public Functions

| API | Stability | Docs | Tests |
|-----|-----------|------|-------|
| `StaticLanguageGenerator::new(grammar, table)` | Unstable | ✅ | ✅ |
| `StaticLanguageGenerator::generate_language_code()` | Unstable | ✅ | ✅ |
| `StaticLanguageGenerator::generate_node_types()` | Unstable | ✅ | — |
| `StaticLanguageGenerator::set_start_can_be_empty(bool)` | Unstable | ✅ | — |
| `collect_token_indices(...)` | **Stable** | ✅ | ✅ |
| `eof_accepts_or_reduces(...)` | **Stable** | ✅ | ✅ |

### Public Modules

| Module | Stability | Docs | Tests |
|--------|-----------|------|-------|
| `abi` | Unstable | ✅ | ✅ |
| `abi_builder` | Unstable | ✅ | ✅ |
| `compress` | Unstable | ✅ | ✅ |
| `compression` | Unstable | ✅ | ✅ |
| `error` | **Stable** | ✅ | ✅ |
| `external_scanner` | Unstable | ✅ | — |
| `external_scanner_v2` | Experimental | ✅ | — |
| `generate` | Unstable | ✅ | ✅ |
| `helpers` | **Stable** | ✅ | ✅ |
| `language_gen` | Unstable | ✅ | ✅ |
| `lexer_gen` | Unstable | ✅ | — |
| `node_types` | Unstable | ✅ | — |
| `parser` | Unstable | ✅ | ✅ |
| `parsetable_writer` | Experimental | `serialization` | ✅ |
| `schema` | Unstable | ✅ | ✅ |
| `serializer` | Unstable | ✅ | — |
| `validation` | **Stable** | ✅ | ✅ |

### Test-Only Exports

| API | Kind | Stability | Feature |
|-----|------|-----------|---------|
| `make_empty_table()` | fn | **Internal** | `#[cfg(test)]` |
| `make_minimal_table()` | fn | **Internal** | `#[cfg(test)]` |

### Feature Flags

| Flag | Default | Description |
|------|---------|-------------|
| `tree-sitter-c2rust` | ✅ | c2rust-transpiled TS runtime |
| `serialization` | ✅ | `.parsetable` file generation |
| `tree-sitter-standard` | — | Standard C Tree-sitter runtime |
| `compression` | — | Compression/decompression utilities |
| `small-table` | — | Compressed table generation |
| `incremental_glr` | — | Incremental GLR parsing support |
| `strict_docs` | — | Strict documentation enforcement |
| `strict_api` | — | Strict API surface checking |

---

## Conventions

1. **`#[non_exhaustive]`** is applied to `Action` enum to allow future variants.
2. **Open traits**: `Extract` (and `ExtractDefault`, which inherits it) is intentionally open —
   downstream crates may implement it, and `#[adze::grammar]` relies on that. Every new trait item
   must carry a default; adding a *required* item is a breaking change reserved for a pre-1.0
   breaking release. See [ADZE-ADR-0008](../adr/ADZE-ADR-0008-extract-is-an-open-trait.md).
   `adze-glr-core`'s `ForestView` is genuinely sealed via a `pub(crate)` marker.
3. **`#[doc(hidden)]`** modules in `adze-glr-core` are accessible but carry no stability guarantee.
4. **`#[must_use]`** is applied to validation and computation functions returning `Result`.
5. **All ID newtypes** (`SymbolId`, `RuleId`, `StateId`, `FieldId`, `ProductionId`) derive `Serialize`/`Deserialize` and are stable.

## Related Documents

- [NOW_NEXT_LATER.md](./NOW_NEXT_LATER.md) — Release status and execution plan
- [FRICTION_LOG.md](./FRICTION_LOG.md) — Paper cuts and pain points
- [KNOWN_RED.md](./KNOWN_RED.md) — Known failures and red items
- [PERFORMANCE.md](./PERFORMANCE.md) — Performance benchmarks and targets
