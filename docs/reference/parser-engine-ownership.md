# Parser engine ownership and dispatch (#895)

Status: current-v2 ownership map for the generated production routes.
Program: #853. Dispatch: #896. Retirement: #897. Native GLR failure
facts: #1030. This document records ownership; it promotes no support
tier and makes no Stable GLR claim.

## The one dispatch

Generated `parse()` and `parse_document()` in `runtime/src/__private.rs`
both consume `engine_dispatch_for_table(language, &decoded_table)`
(`EngineDispatch`). The decoded table is authoritative; the generated
`HAS_CONFLICTS` hint never overrides it, so a hint/table mismatch
cannot silently select a different engine.

| Decoded table | Capability | Decision | Engine |
| --- | --- | --- | --- |
| Any, in a parser built from a `grammar.js` or `grammar.json` | the language links Tree-sitter's own tables | `TreeEngine` | `adze-engine`, with and without `glr` |
| Conflict-free / precedence-resolved | any | `DeterministicLr` | `pure_parser::Parser` (`parse_bytes_observing`) |
| Genuinely conflicted | generated `lex_fn`, streaming-routable | `StreamingGlr` | `adze_glr_core::Driver::parse_streaming` via `glr_streaming_runtime` |
| Genuinely conflicted | no generated `lex_fn` | `LegacyGlrWithoutLexFn` | `glr_lexer` feeds fixed tokens to `adze_glr_core::Driver::parse_tokens` (synthetic languages only) |
| Genuinely conflicted | lexer not streaming-routable (`glr` on) | `UnsupportedConflictedTable` | none: explicit capability/init error |
| Any | `glr` feature off | `DeterministicLr` | `pure_parser` (the profile's sole selected engine; upfront capability decision, never a retry — profile-semantics compatibility is owned by #1072) |

The crate [`adze-engine`](../../engine/README.md) runs Tree-sitter's own tables and
is experimental. Only [imported grammars](#imported-grammars) select it. It also
has Tree-sitter's C functions, which no generated parser calls. See
[what those were compared with](tree-sitter-compatibility.md#the-c-functions-of-adze-engine).

For generated pure-Rust calls with valid language identity

- Exactly one decision is made per invocation, from the table decoded
  in that invocation. No table is decoded twice on the generated path.
- The selected engine's result, recovery document, or error is
  returned as-is. No public path silently retries another engine after
  a selected-engine failure (#897).
- Only terminals resolved from grammar extras carry the native extra
  bit. A name containing `whitespace` or a pattern matching a space
  does not declare trivia. Regenerate existing parsers to pick up the
  corrected metadata. On synthetic input a declared terminal without a
  parser action stays in the lexical record. After the last semantic
  child, declared extras must cover every remaining byte. An unaccounted
  gap still fails. A fixed lexer can identify an entire unexpected token
  where a generated mode can identify only the first unlexable scalar.
- A generated lexer assigns a specific meaning to each mode number.
  When the language supplies one mode per parser state, streaming
  preparation preserves the internal mode and external scanner mask
  together. Reconstructing the mode numbers from decoded actions can
  make a parser reject an operator that it lists as expected. Raw table
  preparation can still reconstruct scanner masks. A reconstructed mask
  alone cannot authorize checked execution without the emitted modes.
- The streaming adapter carries the GLR driver's `GlrUnexpectedToken`
  facts into both views. It keeps the found symbol name or unlexable
  scalar separate from the formatted message. A literal NUL is input.
  Only the physical end of the source can have an EOF diagnostic.
- Expected names come from the driver's structured set, a missing
  terminal's symbol, or the decoded table. The adapter consults the
  initial ACTION row only at byte zero. For a recovered chunk farther
  into the input it can replay the selected terminal prefix against the
  GLR table. No LR observer reparse is retained. The #1097
  trailing-delimiter presentation (delimiter span, only `end`
  expected) is applied to those native facts on both surfaces.
- A selected-tree conversion failure runs typed extraction exactly
  once and preserves its message/span; obtaining diagnostics never
  runs another engine's extraction or user converters (#1030/#864).

### Imported grammars

For a `grammar.js` or `grammar.json`, the build writes the tables that
`tree-sitter generate` would write beside Adze's own. A bit in the language says
that they are there, so `TreeEngine` is a property of the generated parser and
not a second attempt. `adze-engine` takes the same steps as Tree-sitter, and the
document has its tree, with `ERROR` and `MISSING` nodes where the text has a
mistake.

Three kinds of imported grammars keep the engines of the other rows, and the
build decides this too. A grammar that `tree-sitter generate` refuses gives a
warning. So does one with a rule that can hold itself over the same text, such as
`_item: $ => choice($._item, "a")`, because Tree-sitter's steps would not end for
it. A grammar with external tokens but without a C scanner has no scanner that
the engine could call.

- The document keeps the engine's tree. Nodes, edges and the compatibility
  cursor read it in place. A `NodeId` needs one list with the place of each node,
  which is made on first use. Only a caller that asks for records builds their
  tables.
- The engine's own query code runs the patterns of a query, in one pass for all
  of them. A pattern that Tree-sitter reads in another way than Adze, or that
  could give its matches in another order, runs on the tables of records. Both
  give the same matches.
- Adze's tables of the grammar still serve `ambiguities()` and ambiguity limits.
  The runtime decodes their states on the first such call. A limit makes the
  GLR driver count the readings first. It refuses the text or has no say.
- The tree of an imported grammar has no node for a hidden rule around a single
  node, unless the two have different fields, and none for a repetition helper.
  Trees of the GLR driver have both.
- Diagnostics come from the tree: one for each outermost `ERROR` and each
  `MISSING` node. Expected tokens are those that the parser could shift at the
  first byte that does not fit.
- `AdzeDocument::reparse` gives the engine the earlier tree with its edits. The
  result equals a parse of the new text alone.

### Native failures and extraction

The macro emits `parse()` through `parse_with_identity`. The build tool
emits `parse_document()` through `parse_document_with_descriptor_v2_and_identity`.
Each validates the language before dispatch. A selected engine's failure
ends the attempt. A diagnostic must never require a second parser.

| Situation | Typed result | Document result |
| --- | --- | --- |
| Wrong or missing generated identity | `InvalidLanguageIdentity` at `0..0` | Same hard error before dispatch |
| Invalid success from the generated LR lexer | `InvalidLexerResult` at the callback's byte position | Same hard error after any earlier syntax diagnostics |
| Conflicting generated table without compatible streaming configuration | `UnsupportedConflictedTable` at `0..0` | Same hard error before any engine reads input |
| Streaming driver invariant failure or invalid token range | `GlrRuntimeFailure` at a bounded input checkpoint | Same hard error before document construction |
| GLR active stack limit | `GlrStackLimit { limit }` at the refused stack's byte cursor | `Failed`, one zero-width diagnostic, no found token or expected tokens. Both retained extraction paths report the same reason. |
| A limit from `adze::parse_stop` ends the parse | `Stopped(StopCause)` at `0..0` | Same hard error, whatever the engine had found. No fallback engine and no repair starts after the stop. |
| Generated typed depth exceeded after a complete parse | `RecursionLimit` | `Complete` syntax stays available. The typed projection refuses at the same depth. |

An internal lexer may report no match on malformed source. A callback
that reports success must return a terminal other than EOF, advance
the input and end on a character boundary. An explicit mark at the
start is an empty token even if the lexer read ahead. When there was
no mark, the consumed bytes define the end. Check the lexer and symbol
columns from the same generated build if the runtime refuses a callback.
Low-level byte parsing accepts binary input without checking UTF-8.

For a configuration error, check that the language and mode table came
from the same build. A capacity refusal can occur on valid input. In the
200-operand example the LR-only profile accepts a right-nested expression.
Streaming GLR refuses at byte 369 without running a converter.
`Driver::active_stack_limit_failure()` returns the checkpoint and bound
until the next parse starts on that driver. See
[how the driver shares stacks](#shared-stacks-and-capacity). The raw driver keeps its
existing `GlrError` variants.

If the driver reports an inconsistent reduction, verify that the rules
and actions came from the same language build. `Driver::input_checkpoint()`
reports progress for the current invocation. A runtime failure points
to this boundary with a zero-width span and no expected tokens. The
message is for diagnosis. Applications can match the error variant.

Each generated lexer mode must return a valid terminal that consumes
whole input characters. An invalid symbol, a zero-width match or an EOF
token before exhaustion fails at that mode's byte offset, even if another
mode matches a longer token. Ordinary no-match still allows other modes
to proceed. Once recognized extras consume the rest of the input, the
adapter supplies EOF at the physical end.

For a supplied token stream, `Driver::parse_tokens` also allows an
implicit EOF at the end of the last token. Both forms require an
`Accept` action at EOF with one complete start symbol on the stack.
Reducing a start rule alone cannot finish a parse. A missing final
action produces an EOF diagnostic at that byte offset.

Run `just ci-supported` to exercise generated LR-only and GLR-enabled
parsing in separate Cargo invocations, plus streaming depth and native
failure tests. To rerun those checks alone, use
`bash scripts/check-generated-views.sh`. Each suite requires its named
passes, including the LR-only control and serialized GLR diagnostics.

### Shared stacks and capacity

The streaming driver keeps its live parses in one graph. Two parses in the
same parser state at the same input position share a stack top, unless their
external scanner states differ. Later actions depend on nothing else, so
sharing drops no parse and adds none. Different derivations between the same
two graph vertices with the same symbol and span become alternatives of one
forest node. `ForestView::best_children` reports the first of them and
`Forest::later_derivations` the rest. The streaming adapter compares them all.

A grammar such as `Expr + Expr` with no precedence has one tree per way to
bracket the operands. The driver keeps them in space that grows with the
cube of the operand count, instead of one stack for each. Two bounds remain:

- `Driver::MAX_ACTIVE_STACKS` (1,024) limits the different parser states
  live at one position. It depends on the grammar more than on input length.
- `Driver::MAX_SHARED_LINKS` (1,048,576) limits the extra links and
  derivations that one parse of up to 1,024 tokens retains. A longer parse may
  retain 1,024 for each token. A single live stack uses none. The
  `Expr + Expr` example reaches the bound at the 185th operand.

`adze::ambiguity_budget::with_ambiguity_limit` sets a stricter limit on links for
one closure, whatever the input length.
`GlrStackLimit { limit }` carries whichever bound was reached. Declaring
precedence and associativity removes the ambiguity and the cost.

A rule can begin with an empty symbol and then its own symbol. Any number of
empty symbols can then precede the next token, so a graph vertex can lie below
itself. Each reduction still pops a fixed number of symbols, and the forest
stays acyclic. If a node could contain itself over the same span, the driver
leaves out that derivation and marks the node. A complete parse that uses a
marked node has infinitely many trees, and the driver refuses it with
`parse aborted: reduction cycle`.

### Tokens shared by stacks

Stacks at one position can expect different tokens. They all take one: the
earliest, then the longest. A stack that has no action for it ends. This keeps
a stack that does not expect a keyword from reading it as a name, and one that
does not expect a line end from skipping it.

Operators are the exception. In `List<List<T>> x;`, a stack inside type
arguments expects `>`, while an expression stack expects `>>`. Both readings
continue: the longest operator goes first, and stacks that read a shorter one
lex again at the same position. An operator is text of ASCII punctuation only,
without quotes, backquotes and underscores. Stacks that read different tokens
join again when they reach one position in one parser state. Within one state,
the longest match still wins.

Tokens from an external scanner are the other exception. If the scanner has
snapshots, each stack scans from its own state, and a scanner token goes only
to the stacks whose scan produced it. The others lex again at the same
position. A zero-width scanner token goes first. A scanner without snapshots
runs once for each lex mode, and all stacks share its token.

White space that one stack skips does not come between a scanner token that
ends there and the next token of another stack. So a `token.immediate` can
follow the scanner token.

Parsers built from a `grammar.js` or `grammar.json` have no shared token. Each
stack takes the token that its own state reads, as in Tree-sitter, also if two
of them have the same text. The earliest and longest goes first, and the other
stacks lex again at the same position. Published grammars rely on this: the `<`
of a C++ template and the one of a comparison are two tokens.
`Driver::read_tokens_per_stack` turns it on.

If no stack can use any token, recovery and the error start from all of them
and the longest token.

### Streaming rule identity and selected roots

Two rules can have the same left side and width while giving their
children different field names and aliases. Each driver reduction carries
its syntax `RuleId` into the forest. The streaming adapter uses that rule
and the driving table's symbol columns to read the selected metadata.
A skipped input chunk consumes no grammar slot. An inserted terminal
occupies its slot but receives no display alias. An empty field row
remains empty, even if an earlier row has invalid production metadata.

The selected child edge retains the field and display identity. Direct
typed extraction sees the grammar symbol and its field. A document also
exposes the display alias through `node.identity().alias_symbol_id()`.
This holds for both forest-to-document conversion and conversion through
the selected tree. Both input routes use the same forest conversion.
The synthetic route preserves the reduction's alias column even when
public symbol IDs differ from dense execution columns.

The streaming adapter prefers a complete root, then a clean tree, lower
recovery cost and higher dynamic precedence. When the supplied table
has `dynamic_prec_by_rule` scores, each reduction contributes its signed
value once. Generated tables carry the scores declared with
`#[adze::prec_dynamic]`.
The final tie uses the structural key,
including display aliases in edge order after syntax and fields.
The summary records the selected alternative's canonical index. The
canonical sort itself does not select a winner.

The document wraps its selected root in the declared start when needed.
The streaming ambiguity summary counts the bare tree and reports its
execution symbol. A legacy summary can include the augmented start.
Use the document node's grammar identity for public symbol comparisons,
as described in [the ambiguity contract](../specs/ADZE-SPEC-0007-glr-ambiguity-summary.md#b6-alternative-ordering-and-deduplication-are-canonical).

Constructed test forests have no driver history. Materialization can use
a unique matching rule or equivalent projections. If the possible
projections disagree and syntax cannot distinguish them, it returns a
missing reduction identity error. The older infallible adapter for
hand-built subtrees leaves an unresolved alias absent.

### Native action tables and metadata

Each generated reduction selects a syntax rule. Two rules can share a
production slot even when their left sides and widths differ. The parser
reads the left side and width from `TS_RULES[rule_id]`, then follows
`PRODUCTION_ID_MAP[rule_id]` to the field and alias rows. The displayed
alias is independent of the child's grammar symbol. The same position
can have both a field and an alias.

An uncompressed Rust module can store a prefix of single-action states
in a rectangular table. A terminal cell indexes a versioned action array.
Index zero means no action. Its reserved record describes the layout and
the last usable index. Reductions carry zero-based rule IDs. A nonterminal
cell contains the destination state directly.

From the first conflict or fork onward, every state uses pairs of columns
and values. Modules built with compression use this format throughout.
Repeated columns retain competing actions. The automaton orders shifts
before reductions. Deterministic LR follows the first action, while
streaming GLR can reduce a prefix or an empty list before shifting the
same lookahead. A list starter elsewhere in the grammar cannot decide
that conflict. Its public symbol ID can also differ from its column.

Reduction values carry a tagged one-based rule number.
An explicit zero shift for a declared extra in state
zero keeps that initial loop distinct from an absent pair. The generator
checks an independently supplied compressed stream against the automaton.
It rejects stale rule ordering, missing or duplicate column owners,
incomplete ACTION and GOTO rows, displaced EOF columns, stale scanner
slots, conflicting uses of a shared field slot and alias vectors whose
length differs from the normalized rule width before writing parser
output. Raw LR diagnostics include expected terminal columns, including
external terminals. They omit automatically skipped extras and GOTO
columns in both layouts. Shared alias rows can have wide padding.
The decoder can discard padding beyond each rule's arity when expanding
those rows.

A single-token nonterminal extra makes its leaves eligible in each lexer
mode. Its synthetic self-loop does not replace the GOTO for that column.
Use one token pattern per alternative. A multi-token sequence is refused
because skipping each part separately would also accept incomplete input.
An external extra retains the terminal flag, extra flag and self-loops,
including the one in state zero. The tool registers wrapped external leaves
before constructing the automaton. Callers supplying their own automaton
must declare those leaves as extras so that shifts and scanner slots agree.
With up to 16 external tokens, a native lex mode holds the scanner mask.
With more, it holds a number for each distinct set of usable tokens, zero
for none, and both engines read the set from the state's row in the
language's external scanner table.
Use distinct terminals for skipped input and required syntax. The native
builder refuses to emit a parser when an extra also shifts to a new state. In
a grammar imported from Tree-sitter, a rule can require an extra that the
external scanner returns, because the parser asks the scanner in each state.
In each state the scanner mask and lex mode must enable exactly the
external tokens usable as lookahead. This also applies to executable
tables supplied without a grammar snapshot. Extra bits can change which
token a scanner returns. For example, parsing `a!` can require the external
`!` as lookahead to reduce the prefix `a` before shifting `!`.

The downstream test uses a stateless LR scanner with both a
required token and a skipped token, alongside a controlled lexer for a
separate external terminal.
Scanner state across calls and divergent GLR branches remains Experimental
under #931.

Run `cargo test --locked -p adze-tool --test native_dense_actions -- --nocapture`
for the downstream build. It compares generated dense, mixed and compressed
modules, including reordered alternatives, sparse IDs, extras and both sides
of a conflict. A separate grammar checks the field and alias on a third
child before and after grammar serialization and repeated normalization.
Raw untagged action records retain their compatibility reader.
When it needs a left-side and width lookup, the match must be unique.

The generated streaming parser requires the original state-to-lexer-mode
mapping. External masks alone cannot identify a mode. The same language
can number two modes in either order. Both orderings must parse with their
own mapping and refuse a missing mapping before calling the lexer.

The synthetic route reads the token patterns present in the decoded
grammar. A token without pattern metadata uses its name as the literal.
Removing a generated lexer cannot reconstruct a differently spelled
literal or a lexical mode from the token name.

For both GLR inputs an empty production is located at the pending token
or explicit EOF, including after skipped trivia. An automatic extra shift
advances the cursor without adding a child. With either core LR builder,
an ordinary shift contributes a child even when recursion returns to the
same state. When a token also starts a production, the driver follows
active grammar prefixes from the start, using the shift actions and
nonterminal transitions. It checks whether a rule was predicted before
the shift, even when a later precedence decision removes a reduction.
The driver computes these distinctions at most once. Both layout
conversions and previously serialized version-2 tables retain the
necessary information, including tables without terminal GOTO entries.
A hand-built table that omits this grammar or transition information
treats a same-state shift on a declared extra as trivia.
The native builder still requires separate terminals for syntax and
skipped input. When recovery
inserts a token at EOF, the trailing-separator diagnostic applies only
to a separately shifted comma or semicolon after a prefix that accepts
EOF without repair. It must be the final nonempty terminal after
excluding extras. A shifted newline after a semicolon can still require
another token at EOF. A required separator or a semicolon inside a longer
terminal stays part of the input. Several insertions at the same EOF
describe one failure there. For fixed tokens, only the furthest complete
roots participate in selection and ambiguity summaries.

At EOF each accepting branch must contain one tree of the declared start
symbol. An incomplete branch may have reduced only the last token, leaving
an older token underneath. The driver discards that branch and keeps any
complete siblings, in either action order. When every accepting branch is
incomplete, the driver returns a parse error. An accept before EOF still
fails immediately. These rules apply to streaming input and fixed tokens
with either an explicit or an implicit EOF.

The Python streaming example illustrates why retained syntax matters.
For `def foo(\n` the parser reports `Failed` at byte 9. Finishing an inline
function needs at least four more tokens, for example `):x\n`, beyond the
three insertions allowed at one position. A synthetic identifier at EOF
does not represent the function. With the closing `)` present, recovery
retains the original `def`, name and parameters, and links three missing
nodes at byte 10. Adding `:`, then `x`, then a newline takes the missing
count from three to zero. Only the complete input yields a typed function.

#### Rule and metadata consumers

| Boundary | Identity check |
| --- | --- |
| IR and builder | [Normalization](../explanations/symbol-normalization.md#positional-fields-and-aliases) and wrapper desugaring rebuild the derived rule map. Shared metadata never implies shared syntax. |
| Automaton and writer | The reduction uses the dense rule index. Native generation compares the rule array, the automaton's grammar snapshot when supplied, and both derived maps before encoding actions. |
| Generated identity and LR | The checked entry requires a complete map. LR reads the syntax row first. Only a legacy language without a rule array uses the production-indexed left side and width. |
| Decoder and streaming | The decoder rebuilds grammar rules in order, reads field and alias rows by slot, and keeps reductions indexed by syntax rule. The streaming projection follows the driver's rule on each reduction. The rule width alone cannot reconstruct arbitrary RHS symbols. |
| Synthetic language adapters | The fixed-token route reads the aligned table's start. The legacy slot-zero heuristic remains confined to direct `GLRParser` clients. |

## Source positions in generated documents

When a native parse produces a document, its diagnostics and selected tree
share a temporary index of line starts. LF advances the zero-based row.
Columns count bytes, including CR and tab. The index clamps offsets at EOF.
The document retains the resulting points and the immutable source. Reading a
node or diagnostic does not build a new index.

`bash scripts/check-generated-views.sh` counts index builds and indexed bytes
for generated LR and streaming GLR documents. It checks every node and
diagnostic against an independent byte count on complete and failed parses
and on a recovered streaming parse. These counts cover line indexing only.
Lexing, copying the source into the snapshot and rendering excerpts do
separate work.

To inspect construction costs locally, run

```sh
cargo test --locked -p adze --no-default-features \
  --features pure-rust,glr,runtime-e2e,serialization --lib \
  flat_document_phases_preserve_one_index_and_shared_clone_storage -- --nocapture
```

The test reports nine-sample medians for a wide tree and a chain. Each
has 4,097 nodes and 12,288 source bytes. Timings separate line indexing,
flat records, traversal with parent checks, 256 snapshot clones, dropping
those clones and dropping the last owner. They exclude parsing, fixture
setup and source snapshot creation. This instrumented test gates counts,
structure and shared storage. Its timings are advisory.

## Entry-point inventory

| Entry point | Owner/status | Notes |
| --- | --- | --- |
| `grammar::parse` | canonical production | Checked typed entry. The fast path can construct the value without allocating a document. |
| `grammar::parse_document` | canonical production | Checked descriptor and start identity. Projects the selected tree and diagnostics into `AdzeDocument`. |
| Raw `__private::parse` and `__private::parse_document` | compatibility adapters | Older callers can supply a raw language without the checked start identity. |
| `ts_compat::Parser::parse` | compatibility adapter | A language from `Language::from_generated` uses the checked descriptor and start identity. One from `from_ts_language` uses raw document dispatch. A grammar/table pair uses `parser_v4`. The optional old tree does not imply reuse. |
| `adze_python::parse`, `adze_python_subset::parse` and Python in `golden-tests` | advisory syntax adapters | Use generated start identity and dispatch. Return the selected raw node. The subset also checks statement boundaries. The boxed error carries the first native diagnostic on parser failure. |
| JavaScript and Go in `golden-tests` | advisory LR callers | These fixture readers still call the raw LR parser. |
| `pure_parser::Parser` | canonical deterministic LR engine | The `DeterministicLr` engine. Every entry, such as `parse_string`, runs `parse_bytes_observing`. It is also the tree-sitter-shaped `Parser`/`Language` compat surface in `tree_sitter` module aliases. |
| `adze_engine` | canonical engine for imported grammars | The `TreeEngine` engine. `runtime/src/__private/tree_engine.rs` calls it, and `runtime/src/document/engine_tree.rs` gives its tree the document's symbol numbers. |
| `adze_glr_core::Driver` | canonical GLR engine | `parse_streaming` handles conflicted tables with a generated lexer. `parse_tokens` handles synthetic conflicted tables without one. |
| `glr_streaming_runtime` | canonical adapter | Lex-mode preparation, forest materialization, native error projection for the streaming driver. |
| `glr_lexer` | compatibility adapter | Tokenizes synthetic input for the core driver and provides a direct token callback. |
| `glr_parser::GLRParser` | legacy public parser | Direct clients and `glr_incremental` retain this parser. Generated entry points no longer instantiate it. |
| `parser_v4::Parser` (`parser` alias) | second LR engine, no generated caller | A complete table-driven LR parser with its own lexer. `ts_compat` runs it for a `Language::new` pair, and direct callers can build one. It refuses a table with conflicts. |
| `parser_v4::ParseNode` | document-tree substrate | The tree that generated documents and queries are built from. Generated parsing uses this type and never `parser_v4::Parser`. |
| `parser_v2`, `parser_v3`, `glr` (legacy), `incremental`, `incremental_v2`, `incremental_v3`, `parallel_parser` | deleted (see #897) | Modules and the former `legacy-parsers` feature were removed by the #897 retirement. These are historical entries, not available engines. |
| `adze_tablegen::parser::Parser` | deprecated placeholder, no caller | It treats every rule as two symbols long, guesses the next state and has a fixed tokenizer, so it can't parse real grammars. It is hidden from the documentation and will be removed in a later pre-1.0 release (#897). |
| `pure_incremental`, `glr_incremental` | experimental adapters | Incremental/reparse helpers; not selected by the generated dispatch. |
| `unified_parser` | deleted experimental adapter (#897 / #871) | Intentional 0.10.0 pre-1.0 facade cleanup after #1205 migrated its six in-tree callers. Generated `parse()` / `parse_document()` remain the intended entry points; this retirement does not promote `parser_v4` or qualify incremental reuse. |
| `parser_selection` / `adze_bdd_governance_core::ParserBackend` | governance/reporting shim | Describes feature profiles for BDD governance. It no longer selects the generated engine; the table-derived dispatch above does. |
| `runtime2/` | experimental, dev-only | It has its own `GLREngine` and a second path through `adze_glr_core::Driver`. It is not a production runtime, and this map does not promote it. |
| Tree-sitter C (`__private::parse`, non-`pure-rust`) | compatibility surface | Selected by profile, not by table dispatch; unchanged. |
| Test-only harnesses (`runtime-e2e` helpers such as `lex_with_language_fn`, `glr-test-support`) | test-only | Characterization seams; production routes must not call them. |

## Synthetic grammars without a lexer

`LegacyGlrWithoutLexFn` names the compatibility lexer. It has no generated
lexical modes or scanner state. The caller lexes the entire input before
submitting fixed tokens and one final EOF to the same GLR driver that
handles generated streams. The first unrecognized scalar stops the lexer
at its UTF-8 byte range. The driver never sees a truncated token stream.
A zero-width boundary assertion cannot consume a character or hide a
real token. A complete root must reach the last byte or be followed by
an uninterrupted run of lexed, declared extras to EOF. Skipped trailing
whitespace alone cannot satisfy this requirement. A nullable tail at EOF
still takes precedence over a shorter root.

The driver reports the actual offending token. For a grammar accepting
one `x`, parsing `xx` rejects bytes `1..2`. At EOF the driver can insert
a missing terminal. For the empty input in this grammar the document
changes from `Failed` to `Recovered` with a missing `x` at `0..0`.
Both typed paths still return an error without running conversions.
This route buffers the input and token offsets. It has no effect on
generated lexer selection.

The core driver checks accept actions on both input routes. Acceptance
requires EOF and a single stack node matching the analysis start. A
contradictory table, remaining prefix or early accept is a runtime error.
The driver can insert a terminal before a real token and then shift that
token. In that case the diagnostic spans the entire shifted token. In
`xqq` with a missing `a`, the diagnostic spans `qq` at `1..3` and links
to the recovered construct. Its missing child stays at `1..1`.

Direct callers of `GLRLexer::tokenize_all` must check `invalid_span()`
before accepting the returned prefix. `tokenize_and_parse` returns an
error with that byte range after delivering any preceding tokens. Discard
the partial parse on error.

## Remaining retirement debt (#897)

The implementations listed as deleted above, including `parallel_parser` and
the experimental `unified_parser` adapter, and the `legacy-parsers` feature
have been removed. They are no longer remaining retirement work. The following
boundaries remain:

- `glr_parser::GLRParser` remains public for existing direct clients and
  the incremental adapter. Removing that API requires a separate migration.
  The generated routes share the driver's forest and selection policy.
- `parser_v4::Parser` remains an LR engine for `ts_compat::Language::new`
  and direct callers. #897 owns its retirement. `ParseNode` stays, because
  documents are built from it.
- `runtime2` remains an experimental, dev-only proving ground. Its non-claim
  above remains in effect; this retirement does not promote it.

## Deterministic LR work refusal and lifecycle (#1211)

The deterministic engine admits at most 10,000 LR loop bodies without a
declared progress event. Credit resets when the maximum consumed input
frontier strictly advances, or when the semantic LR stack reaches a strictly
smaller minimum at that same frontier. A rewind cannot earn credit, and
temporary stack growth does not raise the saved minimum. Progress made by
the last admitted body is observed before deciding whether to refuse the next
one. The counter measures loop bodies, not lexer calls or elapsed time.

This permits long inputs and finite EOF stack unwinding without increasing
the threshold. It remains a bounded policy: more than 10,000 same-depth unary
reductions can be refused even for a finite valid derivation. Refusal does not
prove an infinite loop. For a frontier phase starting at depth d, the minimum
can decrease at most d times, so at most 10,000 × (d + 1) bodies are admitted
before another frontier advance, completion, or refusal. The frontier is
bounded by source length. This is not a wall-clock or allocation bound and
cannot bound arbitrary code inside an external scanner callback.

Native refusal carries `pure_parser::ParseError.work_limit = Some(...)`.
The public `ParseErrorReason::ParserWorkLimit` carries the same limit and
completed-body count; its source span is a bounded zero-width checkpoint,
with no alleged unexpected token or expected-token list. Text projections also
floor an interior UTF-8 offset to a character boundary. Typed and document
entrypoints preserve all native errors in order. If any native work refusal
occurred, `parse_document` returns a structured hard `Err` before constructing
a syntax document. No engine retry, token-ID inference, or display-text
classification is used. Other historical native infrastructure-error classes
are outside this narrow addition.

The newly admitted tree depth is handled in the same native representations:
native tree conversion, `ParsedNode::clone`, `has_error`, and normal disposal
are iterative, as are document adapter conversion and disposal of its temporary
recursive input. `AdzeDocument` retains its existing flat canonical records
(#1068). This does not qualify arbitrary recursive user ASTs, `Debug` output,
visitors, or the experimental incremental adapter's old-tree/edit traversal.

The focused default-profile oracle reconstructs the published 263/264/1,000
Python-simple assignments and checks every value and terminal span. Native
unit controls cover a 12,000-token EOF unwind, real epsilon and visible unary
cycles, cleanup/reuse, and typed/document hard refusal. These controls are
correctness prerequisites for any later #869 measurements; a refused parse
must not be used as a successful parsing benchmark.

## Migration and rollback

Each row has its own rollback boundary. Preserve the named counterexample
when reverting a change and reopen the corresponding acceptance item.

| Change | Compatibility and rollback |
| --- | --- |
| #1136 centralized selection | Keep the decoded table authoritative. A revert reopens #896 and requires both generated entry points to be checked for duplicate engines. |
| #1204 and #1237 retired older routes | #1204 records earlier deletions. Restore the experimental unified adapter separately from its caller migrations in #1205. Do not restore selection by hint. |
| #1236 made generated start identity explicit | Keep raw language helpers available to older generated code. Reverting the checked path reopens the renamed and sparse start cases. |
| #1257 bounded LR work | Restore the LR loop and diagnostic contract together. Keep the progress and deep-node tests. |
| #1495 projected one native failure per frontier | Preserve physical EOF, token spans and expected sets. Reverting reopens the duplicate frontier failure under #1030. |
| #1548 and #1640 preserved selected fields and emitted modes | Review vector and enum identity separately from mode preservation. Recheck optional carriers, repeated fields and operators after either revert. |
| #896 and #1030 added scoped execution tests and native refusal facts | Keep the driver query, runtime reason, document projection and native API snapshot consistent. Reverting restores false token reports for resource and configuration failures. |
| #1060 carries reductions to the selected tree | Keep driver history and projection together. Reverting can assign one rule's fields to a different alternative of equal width. |
| Python subset syntax and edit callers (#897, #879) | Revert the standalone feature default and syntax adapter together. Keep the raw-node newline check. The fixed-token verifier is independent of generated dispatch. |
| Remaining #897 migrations | Preserve the compatibility adapter's document facts. Migrate each caller separately before retiring its implementation. Keep the synthetic no-lexer route explicit while its callers remain. |

### Python syntax and edits

The standalone `adze-python-subset` crate enables GLR by default. Its conflicted
table can keep both interpretations of the semicolon in
`def hello(): pass;\n`. The selected inline suite has one statement and
a trailing semicolon. A pure-Rust build without GLR returns the LR error
at bytes `17..18`. A runtime dev-dependency leaves the profile choice to
the runtime tests. Cargo can unify features across workspace members, so
run the single-package commands below separately.

The raw syntax tree keeps the selected engine's whitespace policy. For
`"  x = 1  "` the LR root spans bytes `0..9` and includes six extras.
Streaming GLR skips the extras. The assignment spans `2..7`. The absent
statement terminator is an empty production at EOF, so the root spans
`2..9`.
Use `document.source_bytes()` to retain the full input in both profiles.

The advisory grammar allows a missing final newline. The syntax adapter
also checks that a simple statement inside the file ends at a newline.
Its extra check reports the missing newline before intervening spaces,
tabs, carriage returns, form feeds or vertical tabs.
The generated typed and document APIs alone can still read `pass pass`
as two statements. The separate `adze-python` crate has the
[full grammar and its indentation scanner](../../grammars/python/README.md).

The edit examples obtain terminal kinds and byte ranges from complete
generated documents. Each document is a fresh parse. The separate
experimental `IncrementalGLRParser` checks the whole token stream and can
reuse its own forest when kinds and ranges stay fixed. An empty reduction
at the lookahead consumes no token. An implicit zero-width terminal still
consumes one. After a token changes kind or range, the parser resumes from
the nearest state it saved before that token. A change before the first saved
state requires a full parse.
The tests compare edited results, including all alternatives,
with a fresh fixed-token parser.

```bash
cargo test --locked -p adze-python-subset --test inline_suite_test --test syntax_route --test incremental_glr_test
cargo test --locked -p adze-python-subset --no-default-features --features pure-rust --test syntax_route --test incremental_glr_test
cargo test --locked -p adze --no-default-features --features pure-rust,glr,incremental_glr --test glr_edit_oracle
cargo test --locked -p adze-golden-tests --lib --features python-grammar python_
```

The [Python fixture guide](../../golden-tests/README.md#inspect-python-fixture-coverage)
lists the strict goldens and their comparison commands. Within delimiters, whitespace is a grammar
extra. For example, at the end of `def foo(\n` the parser expects a closing
parenthesis or a parameter name.

## Proof

Exercise streaming rule identity through the driver, both document
adapters and generated downstream grammars in both declaration orders.

```sh
cargo test --locked -p adze-glr-core --features test-api --test parser_driver_tests --test streaming_lexer_comprehensive
cargo test --locked -p adze --features pure-rust,glr --test streaming_forest_document
cargo test --locked -p adze-tool --test native_start_identity -- --nocapture
```

The opt-in `runtime-e2e` observer records the decision and physical LR,
streaming or legacy entry on the current thread. Nested observations
have separate scopes. An extra attempt is a second event. The tests
cover concurrent calls, reversed conflict hints, both conflict classes,
success after failure and the absence of engine calls during extraction
from a retained document. They do not rely on the process-wide last route.

```bash
cargo test --locked -p adze --no-default-features --features pure-rust,runtime-e2e --test generated_engine_execution
cargo test --locked -p adze --no-default-features --features pure-rust,glr,runtime-e2e,serialization --test generated_engine_execution --test generated_streaming_depth --test reliability_streaming_glr
cargo test --locked -p adze-glr-core --test parser_driver_tests
```


The `generated_streaming_modes` cases use the `adze-python-subset` grammar to
exercise a genuinely conflicted generated parser with external token
declarations. They check both typed paths, the selected tree, optional
punctuation, exact invalid suffix bytes and reuse after failure. They do
not qualify a Python implementation or an indentation scanner.

```bash
cargo test --locked -p adze --no-default-features --features pure-rust,glr --test generated_streaming_modes
cargo test --locked -p adze --no-default-features --features pure-rust --test generated_lr_work_budget -- --nocapture
cargo test --locked -p adze --no-default-features --features pure-rust --lib pure_parser::work_budget_tests:: -- --nocapture
cargo test --locked -p adze --no-default-features --features pure-rust --lib pure_parser::progress::tests:: -- --nocapture
cargo test --locked -p adze --no-default-features --features pure-rust,glr --lib pure_parser::work_budget_tests:: -- --nocapture
cargo test --locked -p adze --no-default-features --features pure-rust,glr --lib pure_parser::progress::tests:: -- --nocapture
cargo test -p adze --features "pure-rust,glr" parser_selection -- --nocapture
cargo test -p adze --features "pure-rust,glr" --test generated_parse_errors -- --nocapture
cargo test -p adze --features "pure-rust,glr,runtime-e2e,serialization,query" --test gate_a_failure_stack -- --nocapture
```
