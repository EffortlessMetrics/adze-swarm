# Generated Grammar Feature Matrix

Status: active
Owner: runtime/product
Created: 2026-10-21
Linked issue: #876
Support-tier map: ../status/SUPPORT_TIERS.md

This matrix answers one user question: "Which Rust type and annotation shapes
can I rely on in a generated grammar, and what evidence proves each one?" It
is not a support-tier promotion by itself. Support tiers in
`docs/status/SUPPORT_TIERS.md` remain the sole source of truth for public
stability claims; rows below link to that file instead of restating tiers.

## Rules

- A row is `Proved` only when a checked-in test asserts the exact typed
  AST/CST value, not merely parse success.
- Unproved constructs stay visible as `Gap` or `Blocked` rows. Do not mark an
  unproved construct supported, and do not adjust snapshots to make a failing
  construct look proved (issue #876 rollback rule).
- Adding a future supported annotation requires adding or updating a matrix
  row and its proof command.
- Proof for every `Proved` row in the matrix-test harness is:
  `cargo test -p adze --features pure-rust --test generated_grammar_matrix -- --nocapture`.
  Rows proved by a named sibling harness name their exact command and
  selected/executed counts in the Status cell.
- The merge queue runs every `example` test with and without `glr`, and the
  `glr`-only files such as `dynamic_precedence`, in the `tests-features` part
  of `scripts/ci-supported.sh`. The five `example` tests that still differ with
  `glr` on are named there.

## Proved rows

| Construct | Fixture | Expected typed shape | Engine | Status |
| --- | --- | --- | --- | --- |
| Explicit acyclic inline rules | [Generated consumer](../../tool/tests/fixtures/native_start_identity/inline_rules.rs) and [refusal controls](../../tool/tests/declared_inline.rs) | `()123!` has four physical children with spans `0..1`, `1..2`, `2..5` and `5..6` from the CLI and JSON. For `(abc)!` and `(123)!` the Rust builder preserves both aliases and selects the correct `part` and `tail` IDs, including with a hidden supertype on the field. A bad inline list leaves the generated parser intact. | Dense and compressed deterministic LR. The hidden supertype case also runs both streaming GLR layouts. | Proved by `cargo test --locked -p adze-tool --test declared_inline --test native_start_identity -- --nocapture`. Thirty-two generator and importer tests and one harness, with 21 default, 37 GLR and 41 selected-tree consumer tests. Zero ignored. [Declaration limits](#explicit-inline-declarations). |
| Upstream `grammar.js` with helper functions, named and numeric precedence, `conflicts`, `prec.dynamic`, `inline`, supertypes, aliases, comments and newline terminators | [Imported grammar](../../tool/tests/fixtures/upstream_grammar_import/features.js) and the published `tree-sitter-json` 0.24.8 grammar | Every node kind, field, range and anonymous token equals the tree from the C parser that Tree-sitter generates from the same file. A small C scanner runs beside comments. External scanners stay Experimental (#931). | Streaming GLR, compressed tables | Proved by `cargo test --locked -p adze-tool --test upstream_grammar_import` (1 harness, 11 tests in the consumer). The ignored Go case adds the published `tree-sitter-go` 0.25.0 grammar. |
| Regex leaf + transform closure (`\d+` -> `i32`) | `example/src/typed_ast_contract.rs` | `parse("42") == Expr::Number(42)` | pure-rust | Proved (`test_regex_leaf_transform_valid_number_exact_value`) |
| ASCII bracket classes + word-token narrowing (`[A-Z]+`, `[A-Z_]+` with `#[adze::word]`, `[0-9a-f]+`, `[a-cX-Z]`, control classes) | `example/src/character_classes.rs` (`marker`, `record`, `controls`) + downstream `tool/tests/lexer_admission.rs` | `<ADZE>` yields name `ADZE` at `(1,5)`; `A_:09af` yields key `A_` and value `09af` at `(3,7)` through `parse()` and diagnostic-free `parse_document().ast()`; lowercase/digit/underscore/non-ASCII/NUL and widened-identifier inputs (`<a>`, `<_>`, `A2:0/X`, `A:FF/a`, `a:0/X`) rejected | pure-rust | Proved (`character_classes::*` 3 tests via `cargo test --manifest-path example/Cargo.toml --lib -- character_classes`; downstream `downstream_build_rejects_an_unemittable_declaration_then_recovers` asserts the `(3,7)` value span and `parse()`/document agreement via `cargo test -p adze-tool --test lexer_admission`) |
| Unsupported anchored or zero-width lexical pattern | `tool/tests/lexer_admission.rs` | Generation refuses the anchored `[0-9a-f]+$` and the zero-width `\s*` before writing parser files. See [author diagnostics](../reference/diagnostics-and-recovery.md#lexer-errors-during-generation). | shared generation before LR/GLR dispatch | Rejection proved (6 tests via `cargo test -p adze-tool --test lexer_admission`: compound refusal without overwriting, extra/conflicted admission, typed refusal at both native ABI entry points, whitespace-extra refusal, downstream build refusal-then-recovery, grammar.js refusal). Compound patterns that consume input are compiled to an automaton (`cargo test -p adze-tablegen --lib lexer_gen::dfa`); anchors, word boundaries and automata over 4,096 states remain refused. |
| Tuple enum variant + `Box<T>` recursion + `#[adze::prec_left(1)]` | `example/src/typed_ast_contract.rs` | `1 + 2 + 3` parses as left-nested `Add(Add(1, 2), 3)` | pure-rust | Proved (`test_tuple_variant_box_recursion_prec_left_exact_shape`) |
| Right-associative binary operator (`#[adze::prec_right(1)]`) | `example/src/right_associative_power.rs` | `2^3^4` yields `Pow(2, Pow(3, 4))` from both `parse()` and the diagnostic-free document AST | pure-rust, deterministic LR | Proved (`test_prec_right_power_exact_shape`) |
| Indexing, calls and conditionals whose operator is not the last token | `example/src/postfix_precedence.rs` | `-a[c]` yields `-(a[c])`, `a + b ? c : d` yields `(a + b) ? c : d` and `a ? b : c ? d : e` nests to the right. With indexing declared below negation, `-a[c]` yields `(-a)[c]`. A sum of 80 indexing and call terms parses. | pure-rust, with and without `glr` | Proved (`cargo test --locked --manifest-path example/Cargo.toml --lib -- postfix_precedence`, 4 selected, 4 executed, 0 ignored. Repeat with `--features adze/glr`) |
| Operators and argument lists in their own types | `example/src/nested_operator_precedence.rs` | `a - b + c` yields `(a - b) + c`, `a + b * c` yields `a + (b * c)`, `a = b = c` nests to the right and `-f(x)` negates the call. | pure-rust, with and without `glr` | Proved (`cargo test --locked --manifest-path example/Cargo.toml --lib -- nested_operator_precedence`, 1 selected, 1 executed, 0 ignored. Repeat with `--features adze/glr`) |
| Prefix negation and left-associative subtraction on the same token | `example/src/test_precedence.rs` | Both `parse()` and the diagnostic-free document AST group `8 - 3 - 1` as `(8 - 3) - 1`, `8--3-1` as `(8 - (-3)) - 1`, `-8*2-1` as `((-8) * 2) - 1` and `8-3*-1` as `8 - (3 * (-1))` | pure-rust | Proved (`cargo test --locked --manifest-path example/Cargo.toml --lib -- --exact test_precedence::prefix_and_infix_minus_have_distinct_precedence`, 1 selected, 1 executed, 0 ignored) |
| Dynamic score on an ambiguous rule (`#[adze::prec_dynamic(1)]`) | `example/src/dynamic_precedence.rs` | `a * b;` yields `Declare` with a score of 1 and `Multiply` with -1. The table keeps the shift/reduce conflict and the document AST agrees with `parse()`. | streaming GLR | Proved (`cargo test --locked -p adze --features pure-rust,glr --test dynamic_precedence`, 3 selected, 3 executed, 0 ignored) |
| Extras (whitespace) skipped around tokens | `example/src/typed_ast_contract.rs` | `"  1   +   2  "` equals the unspaced `Add(1, 2)` value | pure-rust | Proved (`test_extras_whitespace_skipped_exact_value`) |
| Named-field struct variants + two precedence levels | `example/src/fielded_precedence_typed_cst_contract.rs` | `1 + 2 * 3` parses as `Add { left: 1, right: Mul { left: 2, right: 3 } }` | pure-rust | Proved (`test_named_fields_precedence_levels_exact_shape`) |
| `parse()` / `parse_document().ast()` agreement | `example/src/fielded_precedence_typed_cst_contract.rs` | Document-extracted AST equals the typed `parse()` value for `1 + 2 * 3` | pure-rust | Proved (`test_parse_and_document_when_clean_input_ast_agrees`) |
| Fallible leaf transforms (`try_transform`, #864) | `example/src/typed_ast_contract.rs`, `example/src/fallible_transforms.rs` | Valid values keep exact typed shape; overflowing digits return `ConversionFailed` over the token byte range from `parse()`, `parse_document().ast()`, and node-targeted extraction | pure-rust | Proved (`test_fallible_transform_overflow_structured_error`; sibling harness `runtime/tests/fallible_transforms.rs`) |
| List separated by a named struct or enum | `example/src/named_separators.rs` | `a; b / c \| 1, 65535, 3 \| x; y` yields the words `a`, `b`, `c`, the numbers 1, 65535, 3 and the words `x`, `y`. The separators are not elements, also behind a hidden wrapper. | pure-rust, GLR | Proved (`named_separators_are_not_list_elements`) |
| Inline operators and same-arity token alternatives | [Generated consumer](../../tool/tests/fixtures/native_dense_actions/alternatives.rs) | Exact values for `1+2`, `1 × 2` and selected mixed operators. The literal `_/[0-9]+/` stays distinct from a digit pattern with that display name. A tie runs no conversions. | pure-rust, GLR | Proved by [three downstream tests](#inline-rust-constructors-with-the-same-number-of-children) in `native_dense_actions` |
| Enum literal shared with a list separator or struct field | `example/src/shared_literals.rs` | `(a, b), c; d.! !e` yields the separators `Comma`, `Semicolon` and `Bang` with their names. `,` also separates the head list and `!` also ends an item. | pure-rust | Proved (`test_enum_literals_shared_with_other_rules`) |
| Optional and repeated parts in same-arity, precedence and single-field variants | [Generated consumer](../../tool/tests/fixtures/native_dense_actions/constructor_shapes.rs) | `[[ ],{}]` yields `Array([Array([]), Object([])])`. `print 1 2;` yields `Print([1, 2])` beside a sibling that ends in `!`. `Option<()>` and `Vec<()>` tokens stay optional in a precedence variant. A `Spanned` value ends at its last token when its last part is absent. | pure-rust, GLR | Proved by the seven `constructor_shapes::` tests in `native_dense_actions`, in both consumers |
| Generated C parser with fallible leaves | [Downstream consumer](../../tool/tests/fixtures/tree_sitter_transforms/lib.rs) | `λ 255 mm` yields a measure with count 255 and unit Mm. `λ 256 mm` fails conversion at bytes 3..6. Lexical newtypes, named and tuple fields, referenced types, enum variants and nested arithmetic preserve their typed values. | `tree-sitter-standard` and `tree-sitter-c2rust` separately | Checked by `cargo test --locked -p adze-tool --test generated_tree_sitter_transforms -- --nocapture` (1 harness, 22 tests on each backend, no ignored or filtered cases). See [C parser details](#generated-c-parser-extraction). |
| `Option<T>` and optional fields | `example/src/optionals.rs` | Present/absent combinations of `Option<i32>`, `Spanned<Option<Number>>`, and `Option<()>` return exact values; nested span is the value range or zero-width when absent; optional-leaf overflow is `ConversionFailed` over the token range | pure-rust | Proved (`test_optional_fields_exact_values_and_overflow`) |
| Delimited non-empty repetition (`Spanned<Vec<Spanned<String>>>`, comma) | `example/src/csv_list.rs` | `alpha, beta` yields exact `[("alpha",(0,5)),("beta",(7,11))]`, container `(0,11)`; empty/leading/trailing delimiters rejected | pure-rust | Proved (`test_delimited_nonempty_repetition_exact_values`) |
| Undelimited `Vec<T>` repetition | `example/src/repetitions.rs` (`grammar2`) | `""` yields `[]` at `(0,0)`; `"1 2"` yields `[(1,(0,1)),(2,(2,3))]`, container `(0,3)`; `parse()` agrees with `parse_document().ast()`; `"abc"` and `"1, 2"` rejected with bounded diagnostics | pure-rust | Proved (`test_undelimited_repetition_exact_values`; siblings `repetitions_undelimited_exact_1062`, `repetitions_undelimited_matches_document_ast_1062`, `test_repetitions_undelimited_rejects_invalid_input_1174`) |
| Keyword-versus-identifier (word tokens) | `example/src/words.rs` | `if hello`, `if iffy`, `if hello_world`, `if ___` yield the exact word value; `ifhello`, `if HELLO`, empty/numeric/keyword-only inputs rejected | pure-rust | Proved (`test_keyword_boundary_word_token_exact_values`) |
| Keywords in any letter case (`(?i)select`, `[Ii][Nn]`) with a word token | [`words::any_case`](../../example/src/words.rs) | `SELECT inner iN selected` yields the column `inner` and the table `selected`. `SELECTED` and `select x INSERT` are rejected. | pure-rust | Proved (`test_any_case_keyword_boundary`) |
| Word-leaf byte spans (`#[adze::word]` on `Spanned<String>`) | [`words::binding`](../../example/src/words.rs) | `let letter = 7` yields `letter` at `4..10`. After `# café\r\n`, `let _key = 42` yields `_key` at `13..17`. Typed and document extraction agree. `let λ=0` reports the invalid identifier at `4..6`. | pure-rust | Proved (`test_word_leaf_byte_spans`) |
| Leaf `RepeatOne` (`OneOrMore`) field projection | `tablegen/tests/fixtures/typed_cst_occurrences/lib.rs` (`ir_repeat_one`) + `runtime/src/document.rs` | Document projection (not only parse success): `[a]` yields 1 target `a` at `(1,2)`; `[abc]` yields 3 targets at `(1,2),(2,3),(3,4)` in NodeId order with opaque item nodes; `[]` is not `Complete` and projection reports an explicit error, never a silent empty view | shared projection (engine-independent unit oracle) + pure-rust generated fixture | Proved (`document::tests::test_repeat_one_leaf_projection_one_and_several_in_order` via `cargo test -p adze --features pure-rust --lib test_repeat_one_leaf_projection_one_and_several_in_order`; `test_generated_occurrence_physical_baseline_1187` with 6/6 child controls via `cargo test -p adze-tablegen --test typed_cst_schema_consumer test_generated_occurrence_physical_baseline_1187`). Landed in #1449. Composite `RepeatOne` items and nested carriers stay future rev-4 work under #1187. |
| Field on an explicit IR `Sequence(a, b)` followed by an aliased token | `tool/tests/fixtures/native_dense_actions/sequence.rs` and its sibling `build.rs` | For `abc`, required `pair` contains `a` and `b` in order. `pair_a()` and `pair_b()` each return one typed token. `chosen` is required and singular. Its `Option<TailToken>` accessor returns `Some` for child three at bytes `2..3` with display alias `c`. The checked query captures both `pair` children and rejects `chosen: (a)`. | Generated Rust, dense and compressed tables | Proved for this public IR shape by `cargo test --locked -p adze-tool --test native_dense_actions -- --nocapture`. One outer test requires both origin and typed-accessor cases under each LR and GLR feature profile, plus one exact query case. No new annotation or grammar.js alias syntax is implied. |
| One field with required, optional and repeated values | [Annotated mixed fields](../../tool/tests/fixtures/native_dense_actions/mixed.rs) | In `(12ok:4,abc,_,4)` the `value` field contains six nodes in source order. The `part` field selects a number or a word and is absent for `_`. The query selects the named entries. Direct and document extraction convert each selected spelling once. [Literal and regex identities](../../tool/tests/fixtures/native_dense_actions/mixed_terminals.rs) follow the selected terminal even when a separate rule interns a literal. Regenerate native parsers when adopting the updated macro. The literal `/[0-9]+/` and digits have distinct native terminal identities despite their shared display name. A shared token needs a distinct field or wrapper to choose a converter. | Generated Rust, dense and compressed tables | Proved by `cargo test --locked -p adze-tool --test native_dense_actions -- --nocapture`. One outer test requires ten named cases in both LR and GLR profiles, plus the mixed-field and IR sequence queries selected by exact name. |
| Nullable list and missing tail entries | [`repetitions::grammar3`](../../example/src/repetitions.rs) | Empty input yields `[]` at `0..0` with metadata 123. In `1,, 2,`, absent slots at `2..2` and `6..6` preserve their order between and after the numbers. A leading blank is rejected. Overflow after a gap reports `ConversionFailed` at `4..14` through typed parse and document extraction. | pure-rust | Proved (`test_nullable_list_empty_and_missing_entries`). |
| Hidden wrapper and hidden supertype on a field | [Generated native consumer](../../tool/tests/fixtures/native_dense_actions/visibility.rs) | `123!` selects `part_number()` and `abc!` selects `part_name()` at bytes 0..3. The same named IDs reach checked query captures. `ab!3` preserves both field positions. A field on the inner wrapper, an optional field and a nonempty list keep the selected values. A scanner-only alternative preserves the number accessor. The `special` tag distinguishes a direct alternative even beside a transparent wrapper. The omitted field on `!` preserves `tail()` when another arm uses an optional, repetition, choice or sequence. The compressed GLR fixtures also check the whole nominal field when present. Both profiles reject stale unary alternatives or subtype facts on a nested cast. A direct compound declaration keeps its whole field. With a hidden helper for a named, literal or optional pair, `!` still yields `tail()` and LR explicitly refuses the elided compound on `1a!`. | Native deterministic LR and streaming GLR | Proved by `cargo test --locked -p adze-tool --test native_dense_actions -- --nocapture`. One harness, 51 LR and 53 GLR cases, then three query cases and one query case with GLR enabled. Zero ignored. See the [projection contract](../reference/generated-field-schema-transport.md#fields-declared-through-hidden-supertypes). |

## Inline Rust constructors with the same number of children

Two unannotated binary alternatives can both produce an `Expr` with
three children. In the [operator grammar](../../tool/tests/fixtures/native_dense_actions/alternatives.rs),
`1+2` yields `Add(Number(1), (), Number(2))` and `1 × 2` yields
`Mul(Number(1), (), Number(2))`. The operator identifies the constructor
even when the parser keeps both alternatives inline. This preserves the
tree the parser selected. Use precedence annotations when grouping matters.

Generated Rust extraction checks every mandatory token that an
alternative declares and selects the only alternative whose tokens all
match. The alternatives need no token position in common. An optional or
repeated part keeps its position when it is empty, so `[1, 2]` and
`{ a: 1 }` can be `Array((), Vec<Value>, ())` and
`Object((), Vec<Pair>, ())` in one enum. Whitespace extras and skipped
Rust fields do not take a position. The comparison uses the selected terminal kind, pattern
column and literal bytes without trying conversions. Keep the macro,
runtime and generator versions together.

### Fields that share a label

`#[adze::field("value")]` may repeat the Rust name of another field, or the
label of one, in the same struct or variant:

```rust
pub struct Row {
    #[adze::leaf(pattern = "[a-z]+", transform = |s| s.to_string())]
    pub value: Option<String>,
    #[adze::field("value")]
    #[adze::leaf(text = "!")]
    pub end: (),
}
```

Both nodes have the label `value`, and each field keeps its own matcher. The
rule that adze adds for a repeated label ends in the position of its field,
here `Row_value_1`. If two declarations need a rule of the same name with
different content, the build stops and names the rule. The fixture
`tool/tests/fixtures/field_label_cases.rs` runs on the native backend and on
both C backends.

### Variants that their tokens do not tell apart

Variants with the same number of parts need no token of their own:

```rust
pub enum Call {
    Table(Name, Table),
    Text(Name, Text),
}
```

A tree of one variant can match every mandatory token of another, either
because the other has none or because it contains the same ones. The
generator then keeps a named node for that variant, here `Call_Table` and
`Call_Text`, as if it were declared with `#[adze::no_inline]`. The macro
applies the same rule, so `f{}` and `f"x"` select the right variant. The
nodes are visible in the document tree, the generated node types and
queries. A variant without a mandatory token gets a node whenever another has
its length. A variant with a distinguishing token stays inline.

An optional token and a tuple struct that holds one token count too, because
they can put the token of another variant in its place. Beside
`After(Side, "b")`, the variant `Before("a", Mark)` keeps its node if `Mark`
is the token `b`. The fixture `tool/tests/fixtures/typed_shape_cases.rs` runs
such variants on the native backend and on both C backends.

Two inline variants whose parts accept exactly the same input, such as
`A(Name, Text)` and `B(Name, Text)`, stop the build. The message names both.
Remove one, or give one a different token or part. The build also stops when
another type, variant or field already uses the name that the node needs.

Terminal columns are local to a language. A document from another
grammar cannot supply this discriminator, even if the enum name and
literal spellings match. Use one of `pattern` or `text` per leaf. When
both are present the native generator and extractor use the pattern.

Run `cargo test --locked -p adze-tool --test native_dense_actions -- --nocapture`.
The three `alternatives::` tests run in the generated default and GLR
consumers. They cover operator values, tuple and named constructors,
conversion counts, foreign documents and precise failure locations.
Two further runs select just the operator case with `runtime-e2e`
instrumentation. Each direct or document call must record one engine
selection followed by one input event on the calling thread. The default
profile runs LR and the GLR profile runs the streaming driver, including
when the input ends in a NUL, an emoji or an incomplete expression.
The seven `constructor_shapes::` tests in the same consumers cover
[optional and repeated parts](../../tool/tests/fixtures/native_dense_actions/constructor_shapes.rs).
The content of such a part never identifies the constructor.
`variants_of_one_length_need_no_token_of_their_own` covers the named nodes
described above.

### Leaves with the same pattern

The lexer returns one token for a text. Where a grammar allows two leaves with
the same pattern at one place, what comes next selects the constructor. In
[these grammars](../../tool/tests/fixtures/native_dense_actions/shared_patterns.rs),
`2+` and `2-` select the operator in either declaration order, and `2`,
`2 .. 35`, `2%` and `2 m` select four forms that all begin with `[0-9]+`. Only
the converter of the selected leaf runs. The `shared_patterns::` tests run in
the native consumer with and without `glr`.

This needs a grammar in which the next token decides. In a `Vec` of
`digits ";"` followed by digits, the parser has to end the empty list before it
sees whether a `;` follows. Such leaves keep separate tokens, and the input
`1;2;3.` is still refused, also with `glr`. They also keep separate tokens where
one token could change what the lexer returned before, as when a keyword that
the pattern matches is declared between the two. The word token and extras always
keep their own token.

## Generated C parser extraction

Run `cargo fetch --locked` first on a cold machine. The [test
driver](../../tool/tests/generated_tree_sitter_transforms.rs) builds an
isolated Cargo consumer offline. Its build script calls `adze_tool::build_parsers`.
Each run disables the runtime's default features and selects one Tree-sitter
implementation. The tests check the generated language directly and then
call the generated `parse()`. Syntax errors prevent conversion. A failed
conversion reports the selected leaf once and stops before later transforms.

The reference fixture shares a field named `part` between two alternatives.
`42` yields the single number, `42mm` keeps both fields and `42kg` fails at
bytes 2..4. Whitespace between the number and unit shifts the diagnostic
without taking a field slot. The measure fixture also names its count field
`Whitespace` to check that an extra with that kind cannot supply the count.

An inline variant with several parts and no token of its own, such as
`Two(Name, Pair)`, is recognized by the field labels and node kinds of its
children in order. Optional parts and lists that may be empty can be absent.
The fixture `foreign_shapes` covers different lengths and overlapping labels
on both C backends.

Regenerate the C parser when updating the macro. The native tree keeps
`source_file` as the parent of the declared type. Inline tuple regex arms
now expose the selected token as a named child such as `Readout_Count` or
`Readout_Unit`. Previously both could appear as the same childless
`Readout`. Code that counts raw Tree-sitter children should account for
this change. The generated typed entry uses the selected identity.

The Adze C builder records a private, per-grammar Cargo marker when
compilation succeeds. Only marked grammars use the wrapper check. A
visible declared type must be the only non-extra child of that wrapper.
Rebuild the generator and the macro together. Separately linked languages
keep their native outer node, even a `source_file` with one matching
child. The downstream test links both kinds in one crate. A native
provider keeps numeric tuple fields, unlabelled extras selected by kind,
named enum wrappers and an unambiguous single regex arm. The generated
newtype probes cover both field and container conversions, including an
output type with no `Extract` implementation. A childless native token with no
distinguishing identity and multiple candidate regex arms now reports
`UnexpectedToken`. Give the token a distinct named kind to select its arm.
A Rust type named `Root` can also read Tree-sitter JSON's `document` node. Run
`cargo test --locked -p adze-macro --test extraction_depth_backends`
to check the JSON conversion and depth limits on both C backends.

Use a visible root for lexical conversions. An inlined hidden root can
keep visible child fields, but a gap in the visible child spans prevents
extraction because the tree has omitted bytes. The diagnostic identifies
the gap and recommends a visible root. These checks cover the listed
fixtures. They do not establish document API parity, arbitrary hidden
grammar shapes or a complete C build of every bundled example.

## Empty roots in the GLR token driver

The [empty and Python-like controls](../../tablegen/tests/test_e2e_grammars.rs)
verify an independent forest-level property. Empty input produces one
`start` or `module` root at `0..0` with no children, inserted symbols,
errors or recovery cost. An empty grammar with no start rule instead returns
the [original unresolved-symbol error](../../tablegen/tests/error_roundtrip_fail.rs).
Run `cargo test --locked -p adze-tablegen --test test_e2e_grammars --test error_roundtrip_fail`
(5 + 1 passed, 0 ignored, default features).

## External tokens in generated tables

When a grammar starts with a scanner token, compression must keep that
initial shift. The [external grammar](../../tablegen/tests/fixtures/lex_mode_lookahead/external_grammar.rs)
declares two external symbols with sparse IDs. The compiled native consumer
decodes their names and columns, verifies the valid-symbol masks
`[true, false]`, `[false, true]`, `[false, false]`, then supplies tokens to
the GLR driver. The selected `document` forest root spans `0..5` with two children,
`HEREDOC_BODY` at `0..3` and `TEMPLATE_STRING` at `3..5`, and no recovery.

Another native parser uses a stateless scanner for the required `!` in
`a!`. Only the second scanner slot is valid while reducing `a` to
`prefix`. The LR tree retains `prefix` at `0..1` and the external token
at `1..2`. The same parser rejects `a`, `!a`, `a!!` and `a?` and then
accepts `a!` again. Both ABI writers reject missing or spurious scanner
bits on a direct reduction or the same reduction inside a fork. They
also reject a compressed stream that moves the reduction to the unused
slot, including when the table omits the grammar snapshot.

Run `cargo test --locked -p adze-tablegen --test external_scanner_integration --test helpers_util_tests --test lex_mode_lookahead_1186 -- --nocapture`
(3 + 12 + 2 passed, 0 ignored). The wrapper compiles and executes all 7
downstream controls with `pure-rust` and `glr`. The sparse-ID case supplies
token boundaries. Scanner callbacks and branch-local state remain Experimental
under [#931](https://github.com/EffortlessMetrics/adze-swarm/issues/931).

## Selected annotation diagnostics

The compiler checks the following five errors through the real grammar
attribute. The [UI cases](../../macro/tests/ui.rs) compare both the diagnostic
and the marked source text. The fixtures import `adze_macro` directly
because these errors must stop expansion before the runtime is needed.

| Input | Required result |
| --- | --- |
| Grammar on a struct | Require a module at the struct declaration. |
| Grammar module without a root | Require a type marked `#[adze::language]`. |
| Two root attributes on one enum | Point to the second attribute and tell the author to remove it. |
| A struct and an enum marked as roots | Name both declarations and point to the second annotation. |
| `transform` and `try_transform` on the same field | Identify the conflicting transforms on that leaf. |

The [build test](../../tool/tests/undeclared_type_location.rs) repeats the
same-type error for a struct and an enum. It checks the file, line and
column, verifies that a rejected edit leaves the parser unchanged, then
repairs the grammar and requires a new parser. The [corrected
grammar](../../macro/tests/ui/valid_grammar_simple.rs) compiles with the
runtime and native generator. Both typed parse and document extraction
return `Decision::Go` for `go` and `Decision::Stop` for `stop`. The
typed parser rejects `go!`.

```bash
cargo test --locked -p adze-macro --test ui --test pattern_leaf_native -- --nocapture
cargo test --locked -p adze-tool --test undeclared_type_location -- a_second_language_annotation_on_one_type_stops_generation_at_that_attribute --exact
```

The first command runs one UI suite and one downstream consumer with
21 native tests. The second selects the single edit and repair test.
Both targets also run in Supported Proof. The separate IR check for
an unresolved declared start remains in `normalization_start_admission`
and `compiler_identity_v1` under #1426. These cases cover the listed
mistakes only.

## Explicit inline declarations

To remove a syntax wrapper, name it in `inline: $ => [$.prefix, $.bridge]`
in [grammar.js](../../tool/tests/fixtures/native_start_identity/inline.js),
in the JSON `inline` array of rule names, or in `GrammarBuilder::inline`.
Use the static list form for JavaScript. A missing rule or malformed list
stops generation. Removing the declaration preserves the wrapper.

For file generation, put the object directly in
`module.exports = grammar({ ... })`. The separate legacy corpus reader
(`adze_tool::parse_grammar_js`) also reads a single static object in a
named `const` when `grammar(desc)` names that binding. It checks the outer
list even if the grammar is incomplete. Keep the object literal in place
when a computed reference or multiple candidate objects make it ambiguous.

```sh
adze-gen generate --grammar grammar.js --output src
```

The generator substitutes each declared syntax rule before computing
parse tables and node types. An unlabelled sequence can contribute
multiple children. An outer field requires one child with no inner field.
An outer alias likewise needs one child with no inner alias. The generator
moves later fields and aliases to their new positions. If a diagnostic
names an incompatible role, keep that rule as a wrapper or move the
annotation to the intended child.

The field in the [combined fixture](../../tool/tests/fixtures/native_start_identity/inline_rules.rs)
passes through two inlined rules, `group` and `atom`. It still names the
declared supertype `_value`. On `(abc)!`, a query for `part` with either
`_value` or `word` captures the same node as `part_word()` at bytes 1..4.
A query for `number` returns no matches. On `(123)!`, the number accessor
and query select those bytes instead. In both inputs `tail()` selects the
aliased `!` at 5..6. Leave `_value` out of the inline list.

The generator refuses recursive inline declarations, explicit and implicit
start rules, extra tokens, scanner or precedence roles, declared supertypes,
conflicts and changes to retained optional, repeat or vector origins.
For raw IR, normalize composite
symbols first. A substitution can use at most 65,536 intermediate and
final alternatives in total. The separate work limit of 1,048,576 counts
slot visits, copied symbols and copied alias bytes. Keep a shared rule
named when distributing it across choices exceeds either limit.
The native limit of 255 children applies to each expanded production.
The builder checks that width before computing FIRST and FOLLOW sets.

## Gap and blocked rows (not supported claims)

The remaining gaps concern cases beyond the exact rows above. The
explicit inline row covers the listed substitutions and refusals only.

| Construct | Status | Evidence / blocker |
| --- | --- | --- |
| General field and alias cardinality in the node schema | Open under #863 | The rows above cover a leaf `RepeatOne` and one explicit IR sequence with a following alias. Check each additional owner, alternative and nested carrier against its own generated schema and projected children before relying on it. |
| Numeric transform overflow | Proved via fallible transforms row | Digit strings beyond `i32` range return a structured `ConversionFailed` diagnostic when the leaf uses `try_transform`; unwrapping `transform` closures remain the caller's responsibility. |
| External scanner callbacks | Excluded from the 0.10 core contract (#931) | See [external tokens in generated tables](#external-tokens-in-generated-tables) for the boundary between emitted tables and scanner execution. |
| Other hidden rule shapes | Open under #863 and #1061 | A hidden compound can lack a verified path to the selected child. The checked cast refuses the elided case described in the hidden supertype row. See the [projection limits](../reference/generated-field-schema-transport.md#fields-declared-through-hidden-supertypes). |

## Follow-up rule

Each subsequent slice moves exactly one `Gap` row to `Proved` by adding an
exact-value test to `runtime/tests/generated_grammar_matrix.rs` (or a named
sibling harness) and updating this table in the same PR. Issue #876 stays
open until every selected 0.10.0 row is either `Proved` or explicitly
excluded with a named blocker.
