# Parser Cookbook

Run these examples from the repository root with Rust 1.95.0. The
[standalone cookbook](../../examples/cookbook/src/lib.rs) and the
[workspace tests](../../runtime/tests/cookbook.rs) use generated parsers
from the checkout. The [test commands](#proof) select each example and
its features explicitly.

Choose a path based on what your application needs. Call `grammar::parse`
for a typed value. Call `grammar::parse_document` for diagnostics, syntax
nodes or source ranges. If you already have a document, use `document.ast()`
to get a typed value from it.

| Task | Recipe | Proof test |
| --- | --- | --- |
| Parse to a typed value with precedence | [Arithmetic With Precedence](#arithmetic-with-precedence) | `cookbook_typed_parser_recipes_cover_common_grammar_shapes` |
| Read an optional flag, comment lines and an empty list | [Settings](#settings-with-optional-fields-and-lists) | `config_tests::cookbook_config_*` and the `config` example |
| Read multiple identifiers in order | [Lists](#list-shape) | `cookbook_csv_multi_item_row_is_exact` and `test_delimited_nonempty_repetition_exact_values` |
| Match keywords and identifiers | [Word boundaries](#fixed-tokens-and-identifiers) | `cookbook_config_keywords_survive_as_identifiers` and `test_keyword_boundary_word_token_exact_values` |
| Reject numeric overflow | [Fallible conversion](#fallible-numeric-conversion) | `cookbook_fallible_overflow_is_structured_not_panic` |
| Tell clean input from recovered input | [Clean Versus Recovered Documents](#clean-versus-recovered-documents) | `cookbook_document_status_range_and_slice_recipe_distinguishes_clean_and_recovered_input` |
| Read fields without leaving the document | [Typed CST Fields On The Document](#typed-cst-fields-on-the-document) | `cookbook_typed_cst_fields_stay_on_document_recipe` |
| Serialize a document for tools | [Document JSON Projection](#document-json-projection) | `cookbook_document_json_projection_uses_pinned_schema_recipe` (serialization feature) |
| Inspect bad input | [Diagnostics](#diagnostics) | `cookbook_document_and_diagnostic_recipes_cover_tooling_path` |
| Work with ambiguous grammars | [GLR Ambiguity](#glr-ambiguity) | `cookbook_glr_and_ts_compat_recipes_cover_selected_tree_and_ambiguity` |
| Print the selected tree | [Compatibility adapter](#tree-sitter-compatible-selected-tree) | `cookbook_glr_and_ts_compat_recipes_cover_selected_tree_and_ambiguity` |
| Find exact cell values and their byte ranges | [Query captures](#query-captures) | `cookbook_document_query_selects_whole_cells_and_their_ranges` in the `query` example |

The Rust blocks use test assertions so you can see the expected values.
`adze_example` names the workspace's test grammars. `adze_cookbook` names
the standalone recipes. In your own code, import your grammar and handle
parse errors before using the result. See [support tiers](../status/SUPPORT_TIERS.md)
for each API's stability.

## Arithmetic With Precedence

With multiplication at higher precedence, the right operand of the
addition is a product. The [fielded grammar](../../example/src/fielded_precedence_typed_cst_contract.rs)
names the two operands `left` and `right`.

```rust
use adze_example::fielded_precedence_typed_cst_contract::grammar::{self, Expr};

let expr = grammar::parse("1 + 2 * 3").expect("valid expression");
let Expr::Add { left, right, .. } = expr else { panic!("expected addition") };
assert_eq!(*left, Expr::Number(1));
assert!(matches!(*right, Expr::Mul { .. }));
```

## List Shape

The [CSV recipe](../../examples/cookbook/src/lib.rs) combines
`#[adze::repeat(non_empty = true)]` and `#[adze::delimited(...)]` for one or
more unquoted identifiers. The [generated grammar matrix](../../runtime/tests/generated_grammar_matrix.rs)
also checks byte ranges. Parsing `alpha, beta` with
[`csv_list`](../../example/src/csv_list.rs) yields `alpha` at `0..5` and
`beta` at `7..11`. An empty row, a leading comma or a trailing comma fails.

## Object-Like Records

The [single-entry grammar](../../example/src/object_like_contract.rs) uses
token leaves for punctuation and exposes the key and value as typed fields.

```rust
use adze_example::object_like_contract::grammar;

let object = grammar::parse("{ answer: 42 }").expect("valid record");
assert_eq!(object.key, "answer");
assert_eq!(object.value, 42);
```

## Settings With Optional Fields and Lists

Try the [settings example](../../examples/cookbook/examples/config.rs) with
the built-in input or pass a record as one argument.

```bash
cargo run --locked --quiet --manifest-path examples/cookbook/Cargo.toml --example config
cargo run --locked --quiet --manifest-path examples/cookbook/Cargo.toml --example config -- "{ host: web, port: 80, debug: false, tags: [a, b] }"
```

```text
host=api port=8080 debug=unset tags=[]
host=web port=80 debug=false tags=[a, b]
```

The [grammar](../../examples/cookbook/src/lib.rs) reads `host`, `port`, an
optional `debug` clause and `tags` in that order. It skips whitespace and
`#` comments through the end of a line. Host names and tags are unquoted
identifiers. The port is parsed as an `i64`. Applications can check their
own port range.

- `Option<DebugFlag>` includes the comma **after** the flag. If the whole
  clause is absent, `tags` comes next. An explicit `false` stays distinct
  from an omitted flag.
- `#[adze::repeat(non_empty = false)]` inside the brackets allows `[]`.
  Nonempty lists preserve order and duplicate identifiers.
- Append `-- "{ host: web, port: 80, tags: [x,] }"` to the first command.
  The example exits with code 1 and points at `]` at bytes `32..33`.
  A comma requires another identifier. Change `[x,]` to `[x]` to fix it.

For a larger example, [edit a retry policy](../../samples/config-dsl/README.md#extend-break-and-repair-the-grammar).
Its [contract tests](../../samples/config-dsl/tests/contract.rs) cover
an optional timeout, a required nonempty list, CRLF comments and numeric
overflow. The [edit exercise](../../samples/config-dsl/tests/edit_debug.rs)
adds a setting, breaks the build and repairs it without cleaning.

## Fixed Tokens And Identifiers

Use a text leaf for a fixed keyword such as `#[adze::leaf(text = "true")]`.
The generated Rust lexer matches the literal bytes. The next character can
start another token immediately, as in `true&&false`. In the
[boolean grammar](../../example/src/boolean_expr.rs), `truex` produces one
diagnostic at bytes `4..5` and `true😀` produces one at `4..8`. Both preserve
the keyword and reject typed extraction.

When identifiers and keywords overlap, the lexer chooses the longest match
among tokens allowed at the current position. Lexical priority breaks
equal-length ties, then the lower symbol index wins. To keep a keyword from
splitting a longer word even where an identifier cannot be shifted, mark the
identifier leaf with `#[adze::word]`. In the
[words grammar](../../example/src/words.rs), this field follows a literal
`if` and accepts only lowercase ASCII letters and underscores.

```rust
#[adze::word]
#[adze::leaf(pattern = r"[a-z_]+", transform = |v| v.to_string())]
_word: String,
```

Here `if hello` parses and `ifhello` is refused. In the
[configuration recipe](../../examples/cookbook/src/lib.rs), `true` and
`truex` are both valid tag names. The `debug` field requires a boolean,
so `debug: truex` fails. When a longer word is disallowed, recovery can
produce several diagnostics. See
[the generated parser tests](../../runtime/tests/generated_lexer_contract.rs)
for diagnostic spans and both parser routes.

For a keyword boundary, an identifier can rule out a literal as soon as
the match is longer. A word pattern with a required suffix may need to
scan the rest of the input. For example, `[0-9]+\.[0-9]+` must reach a dot
and one more digit before it can rule out the literal `12` in `123456.7`.
A quoted string must reach its closing quote.

## Fallible Numeric Conversion

Use `try_transform` for user-supplied numbers. An overflowing `u8` returns
`ConversionFailed` with the entire token's byte range.

```rust
use adze::errors::ParseErrorReason;
use adze_cookbook::fallible;

let errors = fallible::parse("256").expect_err("u8 overflow fails");
assert!(matches!(errors[0].reason, ParseErrorReason::ConversionFailed(_)));
assert_eq!(errors[0].byte_span(), 0..3);
```

The syntax outcome stays `Complete` while `document.ast()` reports the
conversion failure (`cookbook_fallible_document_keeps_syntax_outcome_but_ast_fails`).
The tested recipes live in the `examples/cookbook` crate.

## Document Tooling Path

Use one `AdzeDocument` for syntax, diagnostics and typed values.

```rust
use adze::document::SyntaxNode;
use adze_example::fielded_precedence_typed_cst_contract::grammar::{self, Expr};

let document = grammar::parse_document("1+2*3").expect("document");
let root = grammar::syntax::source_file(&document).expect("typed root");
assert_eq!(root.text(), Some("1+2*3"));
let ast: Expr = document.ast().expect("clean input");
assert!(matches!(ast, Expr::Add { .. }));
```

## Clean Versus Recovered Documents

Check `document.outcome()` even when `parse_document` returns `Ok`.

- `Complete` means the syntax parsed cleanly. A conversion can still fail.
- `Recovered` keeps a usable selected tree alongside diagnostics.
- `Failed` can carry a synthetic error or missing node. Display the
  diagnostics and avoid using that placeholder as a value.

```rust
use adze::document::ParseOutcome;
use adze_example::{fielded_precedence_typed_cst_contract::grammar, object_like_contract};

let clean = grammar::parse_document("1+2*3").expect("clean document");
assert_eq!(clean.outcome(), ParseOutcome::Complete);
assert!(clean.diagnostics().is_empty());
assert!(!clean.tree().has_errors());
assert_eq!(clean.metadata().error_count, 0);
assert_eq!(
    clean.source_slice(clean.tree().root().byte_range()),
    Some("1+2*3")
);

let recovered = object_like_contract::grammar::parse_document("{ answer: 42, }")
    .expect("document with a recoverable error");
assert_eq!(recovered.outcome(), ParseOutcome::Recovered);
assert!(!recovered.diagnostics().is_empty());

// This grammar retains only a synthetic missing node for "1 +".
let failed = grammar::parse_document("1 +").expect("document with a missing operand");
assert_eq!(failed.outcome(), ParseOutcome::Failed);
assert!(!failed.diagnostics().is_empty());
```

The outcome is derived from the same diagnostics and tree facts, and the
JSON projection carries it as `metadata.outcome`. The tested recipe uses
`adze_example::fielded_precedence_typed_cst_contract::grammar` plus the
object-like grammar for the recovered case.

## Typed CST Fields On The Document

The fielded expression grammar places the `Expr_Add` variant inside `Expr`.
Once you reach the variant, look up the operands by their field names.

```rust
use adze_example::fielded_precedence_typed_cst_contract::grammar;

let document = grammar::parse_document("1+2").expect("document");
let expr = document.tree().root().child(0).expect("expression");
let add = expr.child(0).expect("expression variant");
assert_eq!(add.kind_name(), Some("Expr_Add"));
let left = add.child_by_field_name("left").expect("left operand");
let right = add.child_by_field_name("right").expect("right operand");
assert_eq!(left.utf8_text().ok(), Some("1"));
assert_eq!(right.utf8_text().ok(), Some("2"));
```

The tested recipe compares the `left`/`right` field-edge text with the typed
`Expr::Add` value from `grammar::parse("1+2")`.

## Document JSON Projection

Enable `serialization` to inspect the schema ID in the document JSON.

```rust
use adze_example::fielded_precedence_typed_cst_contract::grammar;

let document = grammar::parse_document("1+2").expect("document");
let json = document.to_json_value();
assert_eq!(json["schema"].as_str(), Some(adze::document::ADZE_DOCUMENT_JSON_SCHEMA));
```

The schema ID is `adze.document.v1`. The full payload shape is Experimental.

## Diagnostics

For a missing operand at the end of the input, the diagnostic has a zero-width byte range.

```rust
use adze_example::fielded_precedence_typed_cst_contract::grammar;

let document = grammar::parse_document("1 +").expect("document");
let diagnostic = document.diagnostics().first().expect("missing operand");
assert_eq!(diagnostic.byte_span(), 3..3);
```

Check the structured span and expected tokens in your tests. The diagnostics
API is Stabilizing and the wording can change.

For a runnable example that prints source excerpts, multibyte spans, GLR bad
input diagnostics, and document JSON diagnostic bytes:

```bash
cargo run --locked -p adze --features "pure-rust,glr,serialization" --example diagnostics_recovery
```

## GLR Ambiguity

Enable `glr` alongside `pure-rust` on `adze` to inspect ambiguity summaries.
The [ambiguous grammar](../../example/src/ambiguous_expr.rs) accepts both
groupings of `1 + 2 + 3`. The default features alone give you the selected
value without the alternatives.

```rust
use adze_example::ambiguous_expr::grammar;

let document = grammar::parse_document("1 + 2 + 3").expect("document");
let ambiguity = document.ambiguities().first().expect("two groupings");
assert!(ambiguity.alternatives.len() > 1);
```

Tree-sitter-compatible output exposes the selected tree. Native Adze APIs expose
ambiguity summaries separately.

For a runnable example that prints the selected typed AST, document root,
ambiguity summary, retained alternatives, and bad-input diagnostics:

```bash
cargo run --locked -p adze --features "pure-rust,glr" --example glr_ambiguity
```

## Tree-Sitter-Compatible Selected Tree

Enable `ts-compat` for Tree-sitter traversal. If you already parsed a
document, use [`Tree::from_document`](tree-sitter-compatibility.md#how-to-use-the-adapter)
with the matching language. To start from text, use the adapter's parser.

```rust
let mut parser = adze::ts_compat::Parser::new();
parser.set_language(adze_example::ts_langs::arithmetic()).expect("language");
let tree = parser.parse("1-2", None).expect("selected tree");
assert_eq!(tree.root_node().kind(), "source_file");
assert_eq!(
    tree.root_node().to_sexp(),
    "(source_file (expression (expression (number)) (expression (number))))"
);
```

The adapter exposes the selected tree. See [support tiers](../status/SUPPORT_TIERS.md) for the compatibility subset.

## Query Captures

Find the cells whose entire text equals `blue`. This uses the
[CSV grammar](../../examples/cookbook/src/lib.rs) and the Stabilizing query
subset. In your own crate, enable `adze/query` alongside `adze/pure-rust`.
In this checkout the [runnable example](../../examples/cookbook/examples/query.rs)
already declares those features.

```bash
cargo run --locked --quiet --manifest-path examples/cookbook/Cargo.toml --features query --example query
```

For `blue, green, blue` the output gives two half-open byte ranges.

```text
0..4 blue
13..17 blue
2 matches
```

1. Parse once with `csv::parse_document(source)`. This example requires
   `ParseOutcome::Complete` before presenting matches.
2. Pass `(Cell) @cell (#eq? @cell "blue")` and the document to
   `adze::query::compile_query_for_document`. The compiler looks up kinds,
   fields and allowed children in the grammar metadata on the document.
3. Call `query.matches_document(&document)`. Resolve each capture with
   `document.tree().node(capture.node_id)` on that same parse. Pass the
   node's `byte_range()` to `document.source_slice` to read the text.

Append `-- "blueberry, red"` to the command for a valid row with zero
matches. Append `-- "blue, @"` to see a diagnostic at bytes `6..7` and exit
code 1. A query compiled against a different schema can also return an error.
See [Query with metadata](../how-to/query-with-metadata.md) for how to handle
these cases and [Query compatibility](query-compatibility.md) for the limits.

Run both checks with the same feature selected.

```bash
cargo test --locked --manifest-path examples/cookbook/Cargo.toml --features query --example query
```

## External Scanners

External scanners remain an advanced integration surface. Use
[External Scanners](../how-to/external-scanners.md) for the current guide and
do not treat scanner examples as Stable unless their support-tier row lists a
proof command.

## Recipe limits

- The CSV grammar accepts identifier cells. Quoting, escapes and embedded
  commas require additional rules.
- `words::grammar::Words` stores its word in a `String`. The `word()` method
  borrows it as `&str`. For source positions, use a `Spanned<T>` field as
  in the [CSV example](../../example/src/csv_list.rs).
- The pure Rust lexer supports a subset of regex syntax, including
  [ASCII classes](../../tablegen/README.md#generated-ascii-character-classes).
  Patterns such as `[0-9a-f]+(-[0-9a-f]+)*`
  [fail during generation](diagnostics-and-recovery.md#lexer-errors-during-generation).
- See the [generated grammar matrix](../product/GENERATED_GRAMMAR_FEATURE_MATRIX.md)
  for the tested shapes and [performance baselines](../perf/baselines.md)
  for the measurement process. These examples make no speed claims.

## Proof

Run `just cookbook` from the repository root for an advisory check of
the four standalone suites and both runtime suites. This
[script](../../scripts/check-cookbook.sh) uses Bash and Python 3. It checks
the number of tests that ran in each suite and keeps the two workspaces'
build artifacts separate even if you set `CARGO_TARGET_DIR` or
`CARGO_BUILD_BUILD_DIR`.

To run individual suites, use the Cargo commands below with separate build
directories for each workspace. Cargo's defaults already do this.

Start with the [cookbook library](../../examples/cookbook/src/lib.rs) and both
runnable examples. The library has 19 tests by default and 20 with
`serialization`. Each example has two tests.

```bash
cargo test --locked --manifest-path examples/cookbook/Cargo.toml --lib
cargo test --locked --manifest-path examples/cookbook/Cargo.toml --lib --features serialization
cargo test --locked --manifest-path examples/cookbook/Cargo.toml --example config
cargo test --locked --manifest-path examples/cookbook/Cargo.toml --features query --example query
```

For the workspace and retry-policy checks, run the commands below.
The runtime cookbook covers six cases plus one JSON projection when
`serialization` is enabled. The matrix checks exact values and ranges.
The retry-policy suite checks nine contracts.

```bash
cargo test --locked -p adze --features pure-rust,glr,ts-compat --test cookbook
cargo test --locked -p adze --features pure-rust,glr,ts-compat,serialization --test cookbook
cargo test --locked -p adze --features pure-rust --test generated_grammar_matrix
cargo test --locked --manifest-path samples/config-dsl/Cargo.toml --test contract
```
