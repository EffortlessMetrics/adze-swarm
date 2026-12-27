# Changelog

All notable changes to this project will be documented in this file.

## [Unreleased]

- **General regex tokens**: a leaf pattern with no specialized matcher, such
  as `-?\d+`, `[a-z]+(-[a-z]+)*` or `(?s)/\*.*?\*/`, now compiles to a byte
  automaton in the generated lexer and matches what the `regex` crate
  matches at the cursor. Zero-width patterns, anchors, word boundaries and
  automata over 4,096 states are still refused during generation.
- `\d`, `\w` and `\s` in a token pattern match ASCII only, as in Tree-sitter.
  Before, `\d+` was ASCII but `-?\d+` also accepted digits such as `٣`, and
  `\s+` stopped at a vertical tab. Write `\p{Nd}` or `\p{L}` for Unicode
  (#876).
- A named pattern rule accepts named groups such as `(?P<id>a)`, as an inline
  pattern already did (#876).

## [0.10.0] - In development

Changes for 0.10.0 include streaming GLR parsing, fallible token conversion,
document outcomes and diagnostics, and fixes to the CLI starter and runner.
[Support tiers](./docs/status/SUPPORT_TIERS.md) describes which paths are supported.
This changelog is not a release announcement or a crates.io install receipt.
See [the release tracker](https://github.com/EffortlessMetrics/adze-swarm/issues/325)
for publication and install verification.

### Upgrading a parser

- Save your manifests and lockfile. Update `adze` and `adze-tool` together
  and regenerate the parser. Use separate Cargo build and target directories
  for each revision to avoid linking against a stale runtime.
  The [upgrade guide](./docs/how-to/upgrade-a-parser.md) shows how to compare
  results using a preserved 0.9.0 application (#1526, #1582).
- **Breaking change for direct users of generated metadata.** Between 0.10.0
  development revisions, `rhs` and `fields` moved from
  `GeneratedOwnerProjection` to `GeneratedOwnerAlternative`. Supply one
  alternative per prepared rule in producer order.
  Set `GeneratedFieldOccurrence.transparent` to `None` for direct fields.
  See the [migration guide](./docs/how-to/upgrade-a-parser.md#generated-projection-structs)
  for helper fields and projection revisions (#1498, #1586).
- If you still call `compressor.compress(&table)` in `adze-tablegen`, see the
  [compression example](./tablegen/MIGRATING.md) to supply token columns
  and the nullable start flag.
- **Breaking change for direct callers of `pure_parser`.**
  `set_cancellation_flag` takes `Option<Arc<AtomicBool>>` rather than a raw
  pointer. Pass `Some(Arc::clone(&flag))` and keep `flag` to cancel.
- **Internal modules are no longer in the generated documentation.** Parser
  engines, tree storage, backend reporting and build steps were listed beside
  the application API. Existing imports still compile, with no stability
  guarantee. The
  [upgrade guide](./docs/how-to/upgrade-a-parser.md#internal-modules-left-out-of-the-documentation)
  lists each module and what to use instead (#871).
- **Deprecated:** `adze::optimizations`. No Adze parser uses it. It will be
  removed in a later pre-1.0 release (#871).
- **Breaking change for direct readers of parsed query patterns.** An entry in
  `query::ast::PatternNode::fields` no longer lists the fields nested inside
  it, so `root.fields["left"].fields["name"]` is absent. Follow
  `PatternChild::Field` in `children`, which holds the complete pattern.
- **Breaking change for callers of the JSON tree helpers.** In
  `adze::serialization`, `tree_to_json`, `node_to_json` and
  `TreeSerializer::serialize_node` return `Result<_, serde_json::Error>`. Add
  `?` or handle the error, which reports a tree nested deeper than 1,024
  levels. Dropping such a value could overflow the stack. For deep trees, use
  `ParseDocument::to_json_string` or `SExpressionSerializer` (#1745).

### Added
- **Experimental:** `AdzeDocument::reparse` takes the new source and a list of
  `adze::document::SourceEdit`, and returns the next document. It parses the
  whole source for now and records that in the metadata. Documents from parsers
  that were generated earlier return an error, so generate them again.
- The [JavaScript example grammar](./grammars/javascript/README.md) parses
  everyday code: member assignment, arrow functions, classes, templates,
  regular expressions, modules and comments. It still needs a semicolon between
  statements. Its typed nodes changed shape, for example
  `Program.statements` is now `Program.body`.
- Parser tables with more than 65,535 action or goto entries are reduced by
  merging compatible states before the build reports them as too large.
- On Linux and macOS, `adze parse` keeps its compiled dependencies between
  runs. It still rebuilds the parser from the current grammar each time. See
  [static runner builds](./cli/README.md#static-runner-builds-and-cache-admission)
  for the location, the size limit and how to turn it off (#1067).
- The `pure_rust_parsers` feature of `adze-tool` provides `build_parsers` and
  `try_build_parsers` for Rust parsers without compiling the C generator, `cc`
  or the Tree-sitter C library. The first `adze parse` uses it and compiles
  about a third fewer packages (#1067).
- **Changed for `adze-tool` users without default features.** The `cli` module
  and the `adze-gen` command now need the `cli` feature, which is on by
  default (#1067).
- Parsers generated by the pure-Rust backend run external scanners. Use a
  Tree-sitter `src/scanner.c` unchanged, or name a Rust scanner with
  `#[adze::external_scanner]`. A parser can have more than 16 external tokens.
  External scanners remain experimental. An `#[adze::external]` token that a
  rule uses is no longer also an extra. See the
  [scanner guide](./book/src/advanced/external-scanners.md) (#931).
- `adze::errors::NativeIdentityError` and `adze::document::AmbiguitySummary`
  name types that public signatures already used (#871).
- `GrammarLexer::try_next_token` distinguishes end of input from a byte that
  matches no token. Use `LexError.position` to locate the error (#1511).
- The [configuration sample](./samples/config-dsl/README.md) walks through a
  grammar edit, a failed build and a repair. The [parser cookbook](./docs/reference/parser-cookbook.md)
  shows when to use a typed value or a syntax document. Run the recipes with
  `just cookbook` from the checkout (#1581, #1588).
- **Streaming GLR runtime**: generated internal lexers and external scanners adapted to the streaming driver, conflicted parses routed through it, and the fixed pretokenization bridge removed from the supported path (#889–#892, #921, #922, #932, #954–#962)
- `#[adze::prec_dynamic(n)]` scores a rule so the GLR parser can choose
  between complete readings of ambiguous input. See
  [Set and test operator precedence](./docs/how-to/handle-precedence.md#prefer-one-reading-of-ambiguous-input)
  (#876). Where the importer keeps `prec.dynamic`, it now scores the rule. It no longer
  resolves a conflict during generation, so such a grammar can need `glr`.
- **Explicit document outcome**: generated `parse_document` reports Complete/Recovered/Failed, with direct flat-record traversal, sibling access, and construction validation (#1036, #1094)
- **Fallible leaf transforms**: `try_transform` extraction with structured conversion diagnostics and invalid-leaf failures that never call the converter (#864, #1045, #1082, #1085)
- **Release graph authority**: explicit Cargo publish metadata, a package-policy checker, and the generated ledger-selected release crate graph consumed by release tooling (#855, #904–#908)
- **Local-registry testing**: tooling to exercise packaging, installation, and `adze init` against an isolated registry (#856, #909–#912)
- `build.rs` prints a Cargo warning when the next token cannot decide between
  two rules and the crate does not enable `glr`. Such a parser can reject
  valid input. `adze stats` now lists the rules and tokens of every conflict.
  `BuildStats` has a new `conflicts` field, so code that builds one by hand
  must supply it. See
  [Find conflicts](./docs/how-to/handle-precedence.md#find-conflicts) (#876).
- **Conformance profile**: nullable/FIRST/FOLLOW spec, corpus, independent Python reference, and denominator-complete Rust/Python agreement receipt (#974–#977)
- **`Spanned` comparisons**: `adze::Spanned<T>` implements `PartialEq`, `Eq` and `Hash` when `T` does, comparing the value and the span, so grammar types with spanned fields can derive them (#871)
- **Root node path for handwritten `Extract`**: `adze::ParsedNode` and `adze::ParsedNodeBuilder` name the pure-Rust node type without importing `pure_parser`, and a checked manifest classifies every public `adze` item (#871, #1072)
- **Friendly ABI aliases** for TS-prefixed runtime types and node-types field cardinality derived from grammar structure (#871, #1055, #1032)

### Changed
- **Experimental:** `pure_incremental::IncrementalParser` and the
  `parse_*_with_tree` methods now keep unchanged nodes from the previous
  tree, and `IncrementalGLRParser` resumes from before the first changed
  token. Both used to parse the whole input again after an ordinary edit.
  `full_reparse_fallback` is now true only when nothing was kept. Regenerate
  the parser to also keep nodes before the edit. See
  [incremental parsing](./docs/how-to/incremental-parsing.md#performance).
- `adze::Spanned<T>` now has its own `PartialEq`, `Eq` and `Hash`, so
  method calls that used to reach the value through `Deref` change.
  `spanned.eq(&value)` and `spanned.ne(&value)` no longer compile.
  `a.eq(&b)` and `a.ne(&b)` between two spanned values and
  `spanned.hash(..)` still compile but now include the span. Use
  `.value.eq(..)`, `.value.ne(..)` and `.value.hash(..)`. See the
  [upgrade guide](./docs/how-to/upgrade-a-parser.md#spanned-comparisons) (#871)
- Build scripts now write [diagnostic logs](./tool/README.md#inspect-a-build)
  only when `ADZE_DEBUG_FILE` is `1` or `true`. Look for `adze-debug-*.log`
  in Cargo's `OUT_DIR`. Scripts that read `adze_debug.txt` in the project
  or a grammar log in the system temp directory need to use the new path.
  `RUST_LOG=debug` still controls console diagnostics.
- [`cargo xtask lint --fast`](./QUICK_REFERENCE.md#while-editing) runs
  Clippy on the seven core crates. The default command still checks the
  workspace with all features. Both modes return an error if Clippy fails
  or cannot start (#1594).
- Build scripts generate parsers for large grammars in about half the time.
  The generated source is the same (#876).
- Generated parsers for large grammars are smaller and compile faster. The
  JavaScript example takes rustc about half as long in a development build.
  Lexer modes share one table of tokens and typed wrapper methods are inline
  (#876).
- `adze doc` names each type, variant and field it describes. It used to print
  the comments alone (#1130).
- Generated typed extraction now accepts up to 1,024 levels below the root.
  Deeper values return `ParseErrorReason::RecursionLimit` from `parse`,
  `try_extract` and document projections (#1474, #1480). Use the existing
  syntax document for deeper inputs. The legacy `Extract::extract` method
  still panics when conversion fails.
- `NODE_TYPES.json` now lists visible pattern tokens and external tokens, such
  as `number` or `indent`. Other rows already referred to them. Literals that
  share a spelling have one row (#863).
- A variant with one named field that refers to another rule, such as
  `Pair { inner: Pair }`, now has its own node in the document tree and
  `NODE_TYPES.json`. In an enum `Item` it is `Item_Pair`, and the
  `inner` field belongs to it. Typed conversion of such a variant used to
  fail. Regenerate parsers together with the updated macro, and update queries
  that expected the field directly on the enum (#864).
- **Diagnostics**: true EOF named as end of input, GLR cannot-lex errors point at the offending byte, and expected tokens use friendly names (#1007–#1021)
- **IR normalization**: total `RuleId`-to-`ProductionId` map, full-symbol-domain helper allocation, and field origins preserved when sequences flatten (#978–#981, #1044–#1054)
- **CLI project handling**: `adze init` refuses a non-empty destination and validates the project name; `adze test` uses the requested project path (#997, #1023, #1024, #1073, #1092)

### Fixed
- An enum variant holding one literal, such as `Comma(#[adze::leaf(text = ",")] ())`,
  can share that literal with a list separator or a struct field. Such input
  used to fail with "Could not determine enum variant from tree structure".
- Precedence attributes now apply to rules whose operator is not their last
  token, such as `a[i]`, `f(x)` and `a ? b : c`. Regenerated parsers can
  group these differently. Check grammars that worked around the old
  grouping (#876).
- A declared level also applies when the operator is inside its own struct or
  enum. `Binary(Expr, Operator, Expr)` with `prec_left` used to group
  `a - b - c` from the right (#876).
- Generated builds warn when no level decides which operator takes a shared
  operand, and when a level is on a rule that is only one token. See
  [Choose a grouping](./docs/how-to/handle-precedence.md#choose-a-grouping) (#876).
- A rule without a level no longer takes one from another rule that uses the
  same token. The borrowed level settled conflicts between unrelated rules
  without a warning, and the parser then rejected valid input. If your grammar
  relied on it, `adze stats` now lists the conflict. Give both rules a level
  (#876).
- A list separated by a grammar type, such as `#[adze::delimited(Comma)]`, no
  longer returns each separator as an extra element. `a,b` used to give three
  elements, or run the element's converter on the comma (#876).
- Grammars whose rules can start with an empty symbol and then themselves, such
  as `S -> S S b | b S | <empty>`, parse instead of failing with "reduction
  cycle". An input with infinitely many parses is still refused, but no longer
  when only an unused rule is infinitely ambiguous (#858).
- `IncrementalGLRParser` builds and frees its forest without recursion, so long
  input no longer overflows the stack. `ForestNode` therefore implements
  `Drop`: clone its fields or take them with `std::mem::take` instead of moving
  them out (#879).
- Named pattern rules accept `(?x)` patterns whose comments contain text such
  as `(?=` or `\1` (#876).
- Long lines no longer exhaust memory, time or the call stack. Reparsing with
  a previous tree stopped copying the subtree of every node, tree walkers for
  the pure-Rust runtime no longer recurse, and documents with many errors relate them to nodes in one
  pass. Printing an error past column 65,535 no longer panics. Query patterns
  nest at most 128 levels, match any number of siblings, and no longer double
  in size for each nested field. `parse_sexpr` and the JSON tree serializers accept
  1,024 levels and return an error for deeper input.
- Conflicted grammars parse much longer ambiguous input. The streaming GLR
  driver kept a separate stack for every parse and refused at 1,024, so a sum
  of nine operands without precedence failed. Equal stacks are now shared, and
  that sum parses up to about 180 operands. A document lists at most 1,024
  alternatives. Direct users of `Forest` can see fewer roots; see
  [API stability](./docs/status/API_STABILITY.md) (#858).
- `adze init` accounts for `--output` in its next steps and handles
  mixed-case and hyphenated project names. [`adze doctor`](./cli/README.md#inspecting-a-project)
  explains what to do when a new project has no lockfile (#1532, #1544).
- `adze parse` works when the grammar is in `src/lib.rs` and other modules
  refer to it with `crate::` paths. It used to stop with an unresolved import.
- [`adze build --watch`](./cli/README.md#generating-parsers) picks up edits to
  sibling modules. After the first successful build, a grammar error leaves
  the previous parser in place and the watcher running. `adze doc` follows
  Rust modules from the crate root (#1535, #1580).
- A precedence level above 32767 is now an error in the native generator. It
  used to wrap to a negative level and could reverse the grouping (#876).
- `adze parse` shows the cause of grammar and offline dependency errors
  when Cargo reports them. The
  [`--verbose` flag](./cli/README.md#command-reference) sends debug logs to
  standard error, keeping logs out of JSON output. An explicit `RUST_LOG`
  filter takes precedence (#1570, #1589).
- `adze_glr_core::glr_trace!` now resolves its own `debug_trace!` helper.
  Remove the `debug_trace` import if you needed it only for this macro
  (#1576).
- Long native lists preserve element order and spans without recursively
  traversing repetition helpers (#1474).
- **Ambiguity retention**: reduce/reduce and shift/reduce ambiguity retained in the streaming driver with deterministic document-JSON summaries (#954, #955, #959, #1021, #1037)
- **Repetition traversal**: exact aux-tail selection and atomic `try_normalize` accounting for nested `RepeatOne` (#1059, #1062, #1089, #1093)
- **Macro hygiene**: scoped `WithLeaf` rewrite and hygienic fallible bindings (#1086, #1091)
- **Delimited repetitions**: multi-element separator lists (for example `alpha, beta, gamma`) generate tables and extract exact items instead of being rejected at the first delimiter (#1095)
- A field named like a typed handle's constructor (`cast` or `try_cast`) no
  longer breaks the build. Its generated accessor has a numbered name, such as
  `cast_1()`. The field name in trees and queries is unchanged. When two names
  give the same typed handle name, the choice no longer depends on the order in
  which a grammar was assembled (#1165).
- **Nested grammar semantics**: nested grammar.js constructs keep their admitted semantics in conversion, and unsupported constructs such as `ALIAS` are rejected explicitly instead of being silently dropped (#1076)
- **ABI safety**: generated ABI construction rejects right-hand sides longer than the child-count limit instead of silently truncating them (#1077)
- `glr_query` predicates compare source text. They used to compare symbol
  IDs, so `#eq?` held for any two nodes of the same kind. Call
  `QueryCursor::matches_with_source`. `matches` has no source and now finds
  nothing for a pattern with a predicate. The parser also accepts `#not-eq?`,
  `#not-match?` and `#any-of?`, and refuses an invalid regex. Regexes must
  match the whole text, as in document queries (#897).
- The `glr_query` parser accepts non-ASCII text. Error positions are byte offsets.
- A `glr_query` match no longer includes captures from branches the matcher tried
  and gave up on (#897).
- `GLRNode::parent`, `GLRNode::field_name` and `GLRTreeCursor::field_name`
  return the parent and field instead of always `None` (#897).
- `ConflictAnalyzer::analyze_table` counts the conflicts in the table instead
  of always reporting zero (#897).
- `adze_tablegen::LanguageBuilder::generate_language_code` emits a
  `language()` that returns the language instead of a null pointer. A grammar or table
  it cannot use becomes a `compile_error!` with the reason (#897).
- `adze-gen info --node-types` prints the generated node types (#897).
- `GLRParser::expected_symbols` lists the symbols the parser can act on. It used
  to list every token, so error messages called the rejected token expected.
  `ErrorReporter` positions count whitespace between tokens (#897).
- `#match?` accepts a verbose regex that ends in a comment, such as
  `(?x)foo # word` (#897).
- `Highlighter::highlight` returns disjoint ranges in source order. Nested
  captures could color text that nothing matched or lose the inner range (#897).
- `TreeWalker` ends the walk at `VisitorAction::Stop`, as documented and as
  `BreadthFirstWalker` does. It used to visit the remaining siblings. Return
  `SkipChildren` to skip one subtree (#897).
- `ConflictResolver` no longer reports one shift shared by several rules as a
  conflict, and prefers the higher static precedence between two reductions (#897).
- `validate_parse_table` reports repeated actions and reductions to rules that
  the table does not have (#897).
- `.parsetable` files hash the whole grammar, not only rule shapes, and flag
  external scanners only when the grammar has some (#897).
- Grammar and conflict diagrams show rule names instead of `rule_N`, and the
  dependency graph follows nested symbols (#897).
- **Bool leaf variants**: variant-level `#[adze::leaf(text = "true")]` variants extract by token kind instead of panicking during enum-variant determination (#1107)
- **Parse-error diagnostics**: GLR CSV parse errors report expected tokens and distinct multi-error diagnostics, and a trailing list delimiter is reported at the delimiter itself (#1097)
- **CLI build/init**: `adze build` works outside a Cargo build script (no undocumented `OUT_DIR` requirement), `adze-gen init` is retired and points users to `adze init`, and `adze parse` failures surface the runner's root cause instead of an opaque exit code (#1079, #1080, #1099)
- **Release tooling**: the xtask release-install dry run no longer overflows the Windows main-thread stack (#1098), and the QUICK_START guide's examples compile and are compile-tested (#1100)
- A grammar field typed `Vec<>`, or another container without an inner type,
  is reported with its location. Builds and `adze check` used to panic.
- Generated lexers no longer contain constant conditions. One made
  `cargo clippy` fail in crates with a token such as `//[^\r\n]*`.
- When C parser generation fails in a crate without a `pure-rust` feature
  and the pure-Rust parser was generated successfully, the build error shows
  the `Cargo.toml` lines that select it.
- The [mini-language example](./examples/comprehensive/README.md) builds
  from the checkout and parses its sample program.

### Known limitations
- Nested grammar support is bounded: `ALIAS` is rejected rather than implemented, and dynamic precedence (`PREC_DYNAMIC`) is kept on a whole rule and on members of a nested choice, and dropped elsewhere (#1076).
- Unit leaf variants (for example a keyword-only enum variant) still have no token-root extraction; variant-level leaves with fields are supported (#1107).
- Check the [Linux and Windows installation results](https://github.com/EffortlessMetrics/adze-swarm/issues/880)
  for the exact candidate. A local registry rehearsal only covers the tested revision.
- Installation of the 0.10.0 packages from crates.io is not verified.

---

## [0.9.0]

Added parser and grammar test infrastructure, expanded the documentation, and
introduced advisory platform checks.

### Added
- **BDD scenario tests** for runtime crate using declarative test patterns
- **Property-based testing** with `proptest` for grammar and parser invariants
- **Mutation testing** setup with `cargo-mutants` for test-quality verification
- **Feature combination checks** for selected feature sets
- **Benchmark baselines** with `criterion` for parser and table-generation performance
- **Fuzz targets** for parser inputs, grammar construction, serialization, external scanners, stack pool, and concurrency
- **Golden test expansion** — additional reference grammars and hash-verified parse trees
- **Cross-crate integration tests** validating the full IR → GLR → tablegen → runtime pipeline
- **Book** covering grammar design, GLR parsing, external scanners, and the API
- **Cross-platform CI advisory jobs** for macOS and Windows alongside Linux verification
- **Publish order documentation** for crates.io release sequence
- **`.editorconfig` and VS Code settings** for consistent contributor experience

### Fixed
- Fixed Clippy and rustdoc warnings
- **Runtime compilation errors** fixed for edge-case feature combinations
- Updated parser diagnostics
- **Snapshot test assertions corrected** to match current parser output

### Changed
- Added WASM build checks
- **Workspace dependencies centralized** — 9 common deps lifted to `[workspace.dependencies]`
- **`cargo-deny` configuration** updated with current advisory database
- **CI workflow enhanced** with feature matrix covering default, `glr-core`, `incremental`, and `all-features`
- **Concurrency caps** standardized across CI and local testing (RUST_TEST_THREADS=2, RAYON_NUM_THREADS=4)

### Security
- Added safety comments to `unsafe` blocks and dependency checks with `cargo-audit`.

---

## [0.8.0] - 2026-02-22

**Focus**: Publishable baseline, documentation sync, and governance-as-code.

### Added
- **Governance-as-Code**: Integrated policy enforcement for backend selection (Pure-Rust vs GLR) and progress tracking via 25+ micro-crates in `crates/`.
- **Table Compression**: Optimized parse tables using Tree-sitter's format, achieving >10x reduction in binary size for large grammars.
- **Improved Macro Extraction**: Enhanced `Extract` trait for more robust typed AST construction from both LR(1) and GLR trees.
- **Standardized CI Lane**: Defined the "Supported Lane" (`just ci-supported`) ensuring core reliability across platforms.
- **Comprehensive Documentation**: Complete overhaul of all guides and READMEs to reflect the transition from `rust-sitter` to Adze.

### Changed
- **Project Rename**: Formally transitioned from `rust-sitter` to **Adze**.
- **MSRV**: Updated Minimum Supported Rust Version to **1.92** (Rust 2024 edition).
- **Default Backend**: Pure-Rust LR(1) is now the default and primary recommended path.

### Fixed
- **Precedence Disambiguation**: Corrected operator precedence conflicts in the GLR runtime.
- **EOF Handling**: Fixed proper end-of-input processing in the pure-Rust parser.
- **FFI Hardening**: Eliminated potential segmentation faults in the legacy C bridge.

---

## [0.7.0] - 2025-12-20

**Focus**: GLR Engine Completion and Ambiguity Handling.

### Added
- **GLR Fork/Merge**: Implementation of stack forking and merging (SPPF) for ambiguous grammars.
- **External Scanners**: Support for custom lexing logic in Rust (implemented for Python indentation).
- **Initial Query Support**: Basic Tree-sitter query pattern matching (`.scm` files).

---

## [0.6.1-beta] - 2025-01-22

### Fixed
- Fixed Accept action encoding (0x7FFF to 0xFFFF).
- Corrected decoder check order.
- Fixed token_count calculation to include EOF symbol.
- Added missing GOTO table entries to compressed parse tables.
