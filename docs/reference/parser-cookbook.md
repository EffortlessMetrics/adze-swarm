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
| Recognize a token that a pattern cannot, such as nested comments | [External scanners](#external-scanners) | `cookbook_external_scanner_finds_nested_comments_and_their_ranges` in the `external_scanner` example (Experimental) |
| Record timings on your own machine | [Performance receipt](#performance-receipt) | The receipt index command (Advisory) |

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

To accept a comma after the last element, write
`#[adze::delimited(#[adze::leaf(text = ",")] (), trailing = true)]`. With
[`trailing_separators`](../../example/src/trailing_separators.rs), `[a, b,] x`
and `[a, b] x` give the same names. `[,] x` and `[a,,] x` still fail.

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

Try a trailing comma after a tag. The comma requires another identifier.

```bash
cargo run --locked --quiet --manifest-path examples/cookbook/Cargo.toml --example config -- "{ host: web, port: 80, tags: [x,] }"
```

The program exits with status 1. The caret points to the closing bracket
at bytes `32..33`. This diagnostic goes to standard error.

```text
unexpected token "]", expected one of: identifier at 1:33 (bytes 32..33)
{ host: web, port: 80, tags: [x,] }
                                ^
```

Remove the comma and run the example again.

```bash
cargo run --locked --quiet --manifest-path examples/cookbook/Cargo.toml --example config -- "{ host: web, port: 80, tags: [x] }"
```

```text
host=web port=80 debug=unset tags=[x]
```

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
equal-length ties, then the token that comes first in the grammar wins.

That order matters when a keyword and a name are both allowed at the same
place, as in a value that is `true` or a variable. If the name comes first,
`true` is read as a name, and `#[adze::word]` does not change it. Give such a
keyword a type of its own and declare that type at the top of the module, above
every type that uses the name.

```rust
pub struct True(#[adze::leaf(text = "true")] ());

pub enum Value {
    True(True),
    Name(Ident),
}

pub struct Ident(#[adze::leaf(pattern = r"[a-z]+")] pub String);
```

Placing the keyword variant above `Name(Ident)` is not enough here. A tuple
struct with one pattern, such as `Ident`, takes its place in the order from the
first type that uses it. A struct with named fields takes it from its own
declaration. The [keyword order grammars](../../example/src/keyword_order.rs)
test these cases on `ready=true`.

To keep a keyword from splitting a longer word even where an identifier
cannot be shifted, mark the identifier leaf with `#[adze::word]`. In the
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

A keyword is only special where the grammar allows it. In a grammar with
`let` and `return`, `let return = 3;` declares a variable named `return`. To
refuse such names, check them in the conversion of the identifier:

```rust
#[adze::word]
#[adze::leaf(pattern = r"[a-zA-Z_]\w*", try_transform = |s| super::name(s))]
pub text: String,
```

Here `name` returns an error for each keyword. The syntax stays complete, and
typed extraction reports `ConversionFailed` at the name. The
[block grammar](../../example/src/block_values.rs) does this for `let`.

For keywords in any letter case, use a pattern such as `(?i)select` or
`[Ii][Nn]`. A pattern that leaves only the letter case open keeps the same
boundary as a text leaf: in the [SQL-like grammar](../../example/src/words.rs), `select x
INSERT` is refused rather than read as `select x IN SERT`. A pattern with one
exact spelling, another class or an open-ended repetition, such as `in`,
`v[0-9]` or `(?i)no+`, has no boundary. `test_any_case_keyword_boundary` in
[the grammar matrix](../../runtime/tests/generated_grammar_matrix.rs) checks this.
The order described above applies to these keywords too.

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

// Unfinished input keeps what came before its end.
let unfinished = grammar::parse_document("1 +").expect("document with a missing operand");
assert_eq!(unfinished.outcome(), ParseOutcome::Recovered);

// Nothing here is a token.
let failed = grammar::parse_document("@").expect("document without usable text");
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
cargo run --locked --quiet -p adze --features pure-rust,glr,serialization --example diagnostics_recovery
```

Notice the byte ranges. End of input points just past the last byte.
The character `λ` occupies two bytes but takes one caret in the display.

```text
generated bad input:
unexpected end of input, expected one of: number at 1:4 (bytes 3..3)
1 +
   ^
  json diagnostic bytes: 3..3
multibyte bad input:
unexpected token "λ", expected one of: number at 1:5 (bytes 4..6)
1 + λ
    ^
GLR bad input:
unexpected token "@", expected one of: number at 1:5 (bytes 4..5)
1 + @
    ^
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
cargo run --locked --quiet -p adze --features pure-rust,glr --example glr_ambiguity
```

Look for two alternatives spanning bytes `0..9`. The selected value groups
the expression as `1 + (2 + 3)`. The example also distinguishes an integer
conversion error at bytes `4..14` from a syntax error at bytes `4..5`.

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

A valid row with no matching cells still exits successfully. Matching
compares the whole cell, so `blueberry` does not match `blue`.

```bash
cargo run --locked --quiet --manifest-path examples/cookbook/Cargo.toml --features query --example query -- "blueberry, red"
```

```text
0 matches
```

An invalid row stops the example before matching. This command prints
a diagnostic on standard error, exits with status 1 and leaves standard
output empty.

```bash
cargo run --locked --quiet --manifest-path examples/cookbook/Cargo.toml --features query --example query -- "blue, @"
```

```text
unexpected token "@", expected one of: identifier at 1:7 (bytes 6..7)
blue, @
      ^
```

The [query example tests](#proof) cover the byte ranges and malformed
input. A query compiled against a different schema can also return an error.
See [Query with metadata](../how-to/query-with-metadata.md) for how to handle
these cases and [Query compatibility](query-compatibility.md) for the limits.

## External Scanners

Skip nested block comments such as `/* one /* two */ still one */` between
words. A leaf pattern cannot count nesting depth, so a scanner written in
Rust recognizes each comment as one token and the generated parser calls it.
External scanners are Experimental. They need no feature beyond
`adze/pure-rust`.

The [grammar and scanner](../../examples/cookbook/src/lib.rs) are in the
cookbook library. The [runnable example](../../examples/cookbook/examples/external_scanner.rs)
parses a line with them.

```bash
cargo run --locked --quiet --manifest-path examples/cookbook/Cargo.toml --example external_scanner
```

For `a /* one /* two */ still one */ b /* three */` the typed value holds the
two words. The document also has a `Comment` node for each comment. The first
one ends at byte 31. A scan that stopped at the first `*/` would end at
byte 18.

```text
words: a b
2..31 /* one /* two */ still one */
34..45 /* three */
```

The grammar module declares the token and names its scanner.

```rust
#[adze::external_scanner]
type Scanner = super::NestedComment;

#[adze::external]
pub struct Comment;
```

1. Decide where the token can appear. No field here has the `Comment` type,
   so a comment can appear between any tokens. A field of that type would
   require one at that position instead.
2. Implement `adze::external_scanner::ExternalScanner` for a type with
   `Default`. The `valid_symbols` slice has one entry for each external
   token, in declaration order. Return `None` when your token is not allowed
   at this position.
3. Look ahead with `lookahead_n` before you call `advance`. The lexer
   cannot rewind, so a mismatch should consume nothing.
4. Count the bytes you consume and call `mark_end`. Return the count as
   `ScanResult::length` and the token's place in declaration order as
   `ScanResult::symbol`. Here that is 0. One `advance` step over a CRLF pair
   consumes both bytes.

This scanner keeps no state between tokens, so `serialize` and
`deserialize` are empty. A scanner that tracks indentation would write its
stack there.

A comment that never closes produces no token, so its opener is a syntax
error. The example reports it on standard error, exits with status 1 and
leaves standard output empty.

```bash
cargo run --locked --quiet --manifest-path examples/cookbook/Cargo.toml --example external_scanner -- "ok /* open /* closed */"
```

```text
unexpected token "/*", expected one of: end of input, identifier at 1:4 (bytes 3..5)
ok /* open /* closed */
   ^^
```

Know these limits before you depend on a scanner.

- External scanners stay outside the 0.10 core contract
  ([#931](https://github.com/EffortlessMetrics/adze-swarm/issues/931)).
- Each unterminated opener makes this scanner read to the end of the input.
  Limit the input size if you parse untrusted text.
- The [example tests](#proof) cover typed values, byte ranges, CRLF, a long
  line, an unterminated comment and a comment after a syntax error. One test
  runs the scanner without a parser and needs `adze/external_scanners`. They
  do not cover scanner state or C scanners.
- See [the scanner guide](../how-to/external-scanners.md) for C scanners,
  scanner state and testing a scanner alone. The External scanners row in
  the [support tiers](../status/SUPPORT_TIERS.md) lists the parser tests.

## Performance Receipt

Record how long the measured parser paths take on your own machine. A
receipt is a JSON file that ties each timing to the commit, the machine
and the inputs. Performance evidence is Advisory. No threshold blocks a
change and this guide quotes no timings.

Start with the receipt index. It prints the plan and measures nothing.

```bash
cargo run --locked --quiet -p xtask -- perf-receipt --profile product-smoke
```

The output begins with the status of this evidence.

```text
perf-receipt profile: product-smoke
status: advisory
blocking: false
runner policy: local/manual/scheduled evidence only
```

It then lists five things.

- The surfaces covered: `parse`, `parse_document`, typed AST projection,
  JSON projection and the benchmark inventory.
- The commands that check benchmark fixtures and that benchmarks compile.
- The measurement plan. Each product path is either measured with `--run`
  or deferred with a reason.
- The command for a measured run and its `--compare` option.
- The claims this evidence does not support.

To record timings, follow [Measure twice](../perf/baselines.md#measure-twice).
Those two commands build in release mode in a fresh directory, write
`first.json` and then write `replay.json` compared with the first. Use a
clean checkout and expect the pair to take several minutes.

1. Check that both commands succeed. The run parses three arithmetic
   inputs and checks their values before it times anything. A wrong
   result stops the run and leaves no receipt.
2. Open the receipt. `commit`, `source`, `runner_class` and `environment`
   say what was measured and where. `settings` holds the warmup and
   iteration counts. Each entry in `cases` names a surface and an input
   and gives its `timing` in nanoseconds.
3. Read the comparison that the second command prints. Each case shows
   both medians and the change. A change of 10% or less is marked
   `within noise`. Two runs at one commit show how much your machine varies.
4. Read `manifest` and `limitations` in the receipt before you describe
   the result. They say which paths were not timed.

When you report a number, give the receipt with it.

- Compare receipts from the same machine with the same settings. When
  the runner class, environment or settings differ, the tool prints that
  the changes cannot establish a regression.
- A developer workstation receipt is for local investigation. The 0.10.0
  baseline on a fixed runner has not been recorded.
- The timed inputs are arithmetic expressions. They say nothing about GLR
  grammars, recovery, queries or incremental edits.

## Recipe limits

- The CSV grammar accepts identifier cells. Quoting, escapes and embedded
  commas require additional rules.
- `words::grammar::Words` stores its word in a `String`. The `word()` method
  borrows it as `&str`. For source positions, use a `Spanned<T>` field as
  in the [CSV example](../../example/src/csv_list.rs).
- The pure Rust lexer compiles regex tokens such as `[0-9a-f]+(-[0-9a-f]+)*`.
  Empty matches, anchors and word boundaries such as `[0-9a-f]+$`
  [fail during generation](diagnostics-and-recovery.md#lexer-errors-during-generation).
- See the [generated grammar matrix](../product/GENERATED_GRAMMAR_FEATURE_MATRIX.md)
  for the tested shapes. These examples make no speed claims. See
  [Performance receipt](#performance-receipt) for the measurement process.

## Proof

From the repository root, run `just cookbook` or
`bash scripts/check-cookbook.sh` with Bash, Python 3.10 or newer and
the pinned Rust toolchain. This local advisory check runs all nine suites
below and the twelve example commands above. The first run builds three
workspaces. The three examples that exit with status 1 are intentional.
The check does not run a measured performance receipt.

The [checker](../../scripts/check-cookbook.py) compares the commands in
this guide and the [book](../../book/src/cookbook.md) with its own argument
lists. It verifies that every required test runs and passes. New passing
tests are welcome. Ignored tests, changed example output and missing
diagnostics fail the check. The receipt index is the exception. The check
compares its four-line heading and requires its five sections in order,
a measured and a deferred plan entry and the last non-claim. It does not
compare the entries in each section. When a recipe changes, update its
commands, expected results and required names together.

The checker asks Cargo for each workspace's target and build directories.
It uses a separate `adze-cookbook/<workspace>` subdirectory in each one,
including when you override the defaults in the environment or Cargo
configuration. When running individual commands, use Cargo's defaults or
separate both directories by workspace.

Start with the [cookbook library](../../examples/cookbook/src/lib.rs),
with and without JSON projection, and the settings, query and external
scanner examples.

```bash
cargo test --locked --manifest-path examples/cookbook/Cargo.toml --lib
cargo test --locked --manifest-path examples/cookbook/Cargo.toml --lib --features serialization
cargo test --locked --manifest-path examples/cookbook/Cargo.toml --example config
cargo test --locked --manifest-path examples/cookbook/Cargo.toml --features query --example query
cargo test --locked --manifest-path examples/cookbook/Cargo.toml --features external-scanner --example external_scanner
```

The runtime suites cover documents, ambiguity and optional JSON projection.
The generated grammar matrix checks exact values and ranges. The retry
policy checks application values, diagnostics and command-line behavior.

```bash
cargo test --locked -p adze --features pure-rust,glr,ts-compat --test cookbook
cargo test --locked -p adze --features pure-rust,glr,ts-compat,serialization --test cookbook
cargo test --locked -p adze --features pure-rust --test generated_grammar_matrix
cargo test --locked --manifest-path samples/config-dsl/Cargo.toml --test contract
```
