# Diagnostics And Recovery

> **Doc status:** User-experience hardening guide. Support status remains
> authoritative in [`SUPPORT_TIERS.md`](../status/SUPPORT_TIERS.md).

Run the `diagnostics_recovery` example commands on this page from the repository
root. The example uses workspace grammar dependencies.

Adze exposes diagnostics through two user paths:

```text
grammar::parse(source)
  -> typed AST or parse errors

grammar::parse_document(source)
  -> AdzeDocument
    -> diagnostics
    -> selected syntax tree with error facts where available
    -> JSON diagnostics projection where enabled
```

Use `grammar::parse(source)` when the application only needs a typed Rust
value or a typed-parser error. Use `grammar::parse_document(source)` when a
tool needs source ranges, recovered document facts, JSON projection data, or a
Tree-sitter-shaped selected tree that can report aggregate error state.

## Supported Product Shape

The current stabilizing diagnostic contract is about structured facts, not
frozen prose:

| Need | Use | Claim boundary |
| --- | --- | --- |
| Typed parser error | `grammar::parse(source)` | Stable typed parser path; structured parse errors remain Stabilizing. |
| Source span | `ParseError::byte_span()` or document diagnostics | Covered for representative generated-parser bad inputs, EOF, multiline, and UTF-8 cases. |
| Human excerpt | `display_with_source(source)` | Useful rendering canaries exist, but exact text is not a frozen public format. |
| Tooling diagnostics | `grammar::parse_document(source)?.diagnostics()` | Document path is Stabilizing for generated-parser tooling facts, not Stable ABI. |
| Error tree facts | `document.tree().has_errors()` and compatibility flags | Error/missing projection is covered for selected-tree subsets where native facts exist. |
| JSON diagnostics | `document.to_json_value()` or CLI `diagnostics-json` | Advisory/stabilizing smoke surface; not a Stable schema guarantee. |
| GLR bad input | `parse_document()` on GLR grammars | Covered no-panic and diagnostic-document canaries exist for representative grammars. |

## Rust grammar source errors

When the root Rust file cannot be opened, `adze_tool::generate_grammars`
returns `ToolError::Io`. Invalid Rust returns `ToolError::SynError` with its
source span. `adze_tool::build_parser_for_crate` adds the root path and lets
callers recover the same error with `downcast_ref::<adze_tool::ToolError>()`.
Both paths retain best-effort discovery of nested modules. Use
`adze check src/lib.rs` to check required imports in a generated starter.
Cargo's `build_parsers` entry point still terminates a failing build script.

These mistakes stop `adze check`, `adze build` and a Cargo build at the
declaration, with a one-based line and character column:

| Mistake | What the error says |
| --- | --- |
| A missing comma, as in `#[adze::leaf(pattern = "a" transform = f)]` | A `,` was expected, at the first token after the gap. |
| `#[adze::leef(...)]` | The attribute is unknown. A name within two edits of a known one is suggested. |
| A leaf that sets a parameter twice, sets both `transform` and `try_transform`, or is declared twice for one token | Which one to keep or combine. |
| `#[adze::skip]` without exactly one value | It needs the value for the field, as in `#[adze::skip(false)]`. |
| Two `#[adze::skip]` attributes on one field, also when one is written as `::adze::skip` or `r#skip` | The second one is a duplicate, or the spelling to change. |
| A grammar type with generic parameters or lifetimes | Use concrete types. A parameter with a default is accepted. |
| `#[adze::repeat(nonempty = true)]` or `non_empty = 1` | The only setting is `non_empty`, and it takes `true` or `false`. |
| `#[adze::delimited(",")]` | The separator must be a field, such as `#[adze::delimited(#[adze::leaf(text = ",")] ())]`. |
| `repeat` or `delimited` on a field that is not a `Vec` | The attribute only applies to a list. |
| A `()` field, a unit struct or a unit variant without `#[adze::leaf]` | It needs the text to read, as `#[adze::leaf(text = "...")]`. |
| A struct with no field to read, or an enum without variants | Nothing can match the type. |
| A root whose every form needs another copy of some type | No input can match that type. Add a variant that ends, or make the field optional. |
| `#[adze::grammar("my grammar")]` | The name must work inside a function name. |
| No type marked `#[adze::language]` | The error points at the grammar module. |

The source line follows the message, with a marker below the reported part:

```text
src/lib.rs:31:29: grammar `retry_config`, `Policy`, field `timeout`: type `Missing` is not declared ...
31 |         pub timeout: Option<Missing>,
   |                             ^^^^^^^
```

Of a line with more than 200 characters, only the part around the mistake is
shown, with `...` for the rest. A build script that generates the C parser
prints the line as well. If only the optional Rust parser fails there, the line
is part of Cargo's warning.

An error has no line when no single place is certain, for example an invalid
pattern that several leaves repeat, or a limit of the whole grammar.

`adze check` does not run the Rust compiler. A transform that returns the wrong
type, an unknown name in a transform and two types with the same name still
pass it, and `cargo build` reports them.

A leaf that sets both `text` and `pattern` is accepted, and `pattern` is
used. A variant that can never finish is also accepted while the root still
has another form that can.

## Literals that can never match

`build.rs` and `adze check` warn when a pattern always takes the text of a
literal. The grammar still builds, and the text is read as the pattern
without an error:

```text
grammar 'settings': `true` can never match, because `/[a-z]+/` reads the same
text and comes first. Give the literal a struct of its own, above every type
that uses the pattern.
```

When two tokens match the same text, the one that comes first in the grammar
wins. A keyword struct above every type that uses the identifier comes first:

```rust,ignore
pub struct True(#[adze::leaf(text = "true")] ());

pub enum Value {
    True(True),
    Name(Ident),
}

pub struct Ident(#[adze::leaf(pattern = "[a-z]+")] String);
```

A keyword inside an enum variant can come second even if the enum is above
`Ident`, because a variant that uses `Ident` can place its pattern first.

The same warning names a pattern that always loses to an equal pattern. That
happens when both can come next, because the first one can be absent:

```rust,ignore
pub struct Pair {
    pub mark: Mark,
    #[adze::leaf(pattern = "[ef]")]
    pub last: Option<()>,
}

pub struct Mark(#[adze::leaf(pattern = "[ef]")] Option<()>);
```

Here `ef` is refused: the leaf in `Pair` comes first in the grammar, so `e` is
read as `last` and nothing can follow it. With `Mark` above `Pair`, `e` is read
as `mark` and all input is accepted.

`build.rs` names the first such literal and counts the others. `adze check`
lists them all. A literal that can still match somewhere in the grammar is not
reported, so test a keyword in each place that allows it. The next section has
one exception.

### Equal patterns after an optional part

Changing the order is not enough when the later field is required:

```rust,ignore
pub struct List {
    pub items: Vec<Item>,
    #[adze::leaf(pattern = "[ef]")]
    pub last: (),
}

pub struct Item(#[adze::leaf(pattern = "[ef]")] ());
```

In `ef`, `e` is an item and `f` is `last`, but both leaves match both letters
and the lexer always returns the same one. The parser would have to decide that
`items` is empty before it reads the first letter. Write the empty case as a
form of its own, and it decides by what comes next:

```rust,ignore
pub enum List {
    Many(
        #[adze::repeat(non_empty = true)] Vec<Item>,
        #[adze::leaf(pattern = "[ef]")] (),
    ),
    One(#[adze::leaf(pattern = "[ef]")] ()),
}
```

`build.rs` and `adze check` warn about such a leaf and name the part and the
forms to write. In a longer struct, put only the optional part and the field
behind it into an enum. The warning appears only where the two forms are enough.
There is none if more than one optional part stands in front of the leaf, if a
list follows directly, or if the input has two valid readings.

The enum accepts `e`, `ef` and longer input, with and without `glr`. For an
`Option<Item>`, use `Item` in the first form. To keep the struct as it is, use
`pub last: Item` instead, and enable the `glr` feature. The parser then has one
token and tries both readings.

Sharing a type can change the value of input that has two valid readings. With
`Option<Item>` followed by `Option<Item>`, `glr` reads a single `e` as the
second field, and the default parser reads it as the first.

## Lexer errors during generation

A token pattern is a regular expression matched at the current position.
It finds the same text as the `regex` crate would for that pattern: the
first alternative that matches wins, `+` and `*` are greedy and `+?` and
`*?` are lazy. A compound pattern such as `[0-9a-f]+(-[0-9a-f]+)*` or
`-?\d+` is compiled into the generated lexer. A pattern imported from a
`grammar.js` file follows Tree-sitter instead and takes its longest match, so
an imported `/a|ab/` consumes all of `ab`. When two tokens match at the same
position, the one with the higher explicit lexical precedence wins. Without
such a difference, the longer match wins.

There is one difference: `\d`, `\w` and `\s` match ASCII only, as they do in
Tree-sitter. `\d` is `[0-9]`, `\w` is `[0-9A-Za-z_]`, and `\s` is a space, tab,
newline, vertical tab, form feed or carriage return. `\D`, `\W` and `\S` match
every other character. Use `\p{Nd}` for digits and `\p{L}` for letters in any
script.

A token must consume input, and it cannot look at its surroundings. For
example, the following declaration stops generation because `$` is an
anchor.

```rust,ignore
#[adze::leaf(pattern = r"[0-9a-f]+$")]
```

Look for the grammar, token and original pattern in the build error.
For a unique Rust leaf, the CLI points to the literal with a one-based
line and character column. The message names the struct or enum variant
and any named field. Cargo can also identify an imported file when the
declaration matches one source file. If multiple leaves share the pattern,
search for the pattern in the reported grammar and check each use.

The fallible ABI builders return
`TableGenError::UnsupportedLexerPattern` with the lexical error as its
source. The crate builder checks each grammar before replacing any parser.
Word-token metadata controls keyword handling and cannot extend a class.

Remove `^`, `$` and `\b` from a token and express the boundary in the
grammar, or mark the identifier leaf with `#[adze::word]` for the boundaries of
`text` keywords. A pattern whose automaton exceeds 4,096 states is also
refused. Simplify it or split it into several tokens joined by grammar
rules. Use `text = "+"` for a literal plus. For whitespace, `\s`
matches one character and `\s+` matches a run. A token such as `\s*` can
match the empty string. Express optionality in the grammar instead.

If the message says `cannot be represented as a single-token extra`,
look at the type that it points at. The native lexer skips one
token at a time. For a literal opener such as `/*`, give the extra one
leaf with `text = "/*"`. Two separate leaves could incorrectly allow a
lone slash or star. For alternatives, each branch must reach one token.
A cycle of extra rules with no token exit is an error, even if another
extra matches whitespace. Keep skipped tokens separate from required
syntax. A required child that is always skipped cannot fill its field.

The multi-grammar builder generates and formats every module before
replacing the parsers. A rejected grammar leaves the existing parser
files and their metadata in place. A filesystem failure during the
subsequent writes can still leave partial output. Fix the error and
rebuild the crate before using the results.

An alias sequence length error names the production, its stored entry
count and the normalized rule width. Rebuild the positional metadata
along with the rule. For example, when `[Sequence(a, b), c]` flattens,
an alias on `c` needs two empty positions before it. Increasing the
storage stride alone leaves the alias on the wrong child. See
[positional fields and aliases](../explanations/symbol-normalization.md#positional-fields-and-aliases).

Run the build, rejection and recovery controls from the workspace root.

```sh
cargo test --locked -p adze-tool --test grammar_mistakes
cargo test --locked -p adze-tool --test lexer_admission
cargo test --locked -p adze-cli --test leaf_diagnostics
```

## Typed Parser Errors

The generated typed parser returns parse errors when it cannot produce a typed
AST:

```rust
let source = "1 + @";
let errors = grammar::parse(source).expect_err("bad input should fail");
let first = errors.first().expect("expected at least one parse error");

assert_eq!(first.byte_span(), 4..5);
eprintln!("{}", first.display_with_source(source));
```

Use this path for ordinary application parsing. It keeps the beginner path
small and avoids requiring document/projection APIs.

## Document Diagnostics

Tools should prefer `parse_document()` when they need diagnostics and parse
facts from the same parse:

```rust
let document = grammar::parse_document("1 +")?;

assert!(document.tree().has_errors());
assert!(!document.diagnostics().is_empty());

for diagnostic in document.diagnostics() {
    eprintln!("{}", diagnostic.display_with_source(document.source_text()));
}
```

The document is the parse truth. Diagnostics, selected tree error facts,
Tree-sitter-compatible error flags, JSON projection, and typed-AST projection
must all come from the same document facts instead of separate reparses.

## Walkthrough: One Error, Several Views

The useful mental model is to start from the smallest API that answers the
question:

1. Use `grammar::parse(source)` when a typed parser should either return a
   typed value or structured parse errors.
2. Use `grammar::parse_document(source)` when tooling needs recovered document
   facts from the same parse.
3. Compare `diagnostic.byte_span()` and `diagnostic.point_range` before
   rendering text. Rendered diagnostic wording is helpful, but it is not the
   stable contract.
4. Inspect `document.tree().has_errors()` and related nodes when a selected
   tree exists. Missing/error-node parity is still support-tier-bounded.
5. Use document JSON only as an experimental projection of the same diagnostic
   facts.

The runnable example checks this ladder for generated parser EOF, multibyte bad
tokens, GLR bad input, and document JSON bytes:

```bash
cargo run -p adze --features "pure-rust,glr,serialization" --example diagnostics_recovery
```

That command is a walkthrough receipt, not a Stable schema or wording promise.
The broader recovery matrix remains the stronger proof for representative bad
input classes:

```bash
cargo test -p adze --features "pure-rust,glr,serialization,ts-compat" --test recovery_matrix -- --nocapture
```

## One Mistake, One Error

This section applies to grammars with and without conflicts. The parser reports
a mistake once and continues with the text after it. `let b = ;`
between two complete statements gives one error at the `;`, and both statements
stay in the tree.

- An unexpected token is reported whole. Text that no token matches is
  read up to the next whitespace, so `@@@@` is one error.
- A token for free text, such as the text inside a template, matches almost
  anything. It never names an unexpected token elsewhere, because the error
  would then cover the rest of the file. A string that spans lines does not
  name one either, because a missing quote pairs up with one on a later line.
- The list of expected tokens shows a literal as it is written. Common patterns
  for digits, quoted text, names, spaces and line breaks are called `number`,
  `decimal number`, `string`, `identifier`, `whitespace` and `newline`. A pattern
  that is not recognized is shown between slashes, such as `/[0-9a-f]+/`.
- Unusable tokens in a row, with nothing usable between them, give one error at
  the first of them.
- The parser first looks for one repair that explains what follows: it then
  reads 24 more tokens or finishes. It leaves the token out, or adds one missing
  token before it, or leaves out the end of a quotation that has no start.
  So a call without its `)` gives one error, and the lines after it are not
  read as more arguments.
- A missing word can stand further back. If `match` is missing in front of
  `x { 1 => 2 }`, the text starts like a record, and only the `1` does not fit.
  So the parser next tries one missing token in front of each of the last 12
  entries on its stack, and reads the text from there again. An entry is one
  token or a finished part, such as a whole statement. The repair has to read 24 tokens from the
  mistake on, or finish. The error still names the `1`, and the tree holds the
  missing `match` in front of the `x`. Text before an earlier mistake is not
  read again, and neither is text before the last change of a scanner's state.
- If there is none, for example because the next mistake is near, it tries to
  leave the token out, then to add one missing token before it, then to put a
  missing token in its place. It accepts the first repair after which it can
  read three more tokens or finish.
- It adds no opening quote if the text after it would then read as quoted to the
  end of the line. Such a guess fits anywhere and would swap quoted and unquoted
  text in the rest of the file.
- If a longer part is missing, such as a whole required statement, it adds up to
  six tokens. It then has to read eight more tokens or finish.
- If none of these works, it gives up as little as possible around the
  mistake. An error node holds the skipped text and the parts it had read.
- Unfinished input is completed with missing tokens. `1 +` keeps the `1` and
  gets a missing number at `3..3`.
- The outcome is `Failed` if nothing before or after the mistakes was usable.
  The end of the input is then reported as well, so `@` alone gives two
  errors.

One mistake can still give several errors when the parser needs more than one
missing token to continue, for example when a required setting at the start is
left out. Then the first error is the one to act on. The later ones can name
text that is correct.

A repair is a guess about the tree, not a suggested fix. Use the `expected`
list for suggestions. The search has a fixed limit for each parse. After it, in
a long file full of mistakes, the parser only leaves out tokens until one fits.
Each such run still gives one error, at its first token, and can cover several
mistakes. The error nodes in the tree show all the text that was left out. For an
imported grammar, the lists there can also name a token that another part of
the grammar would allow, such as a `)` without a `(`.

An external scanner takes part in the search if it can save its state. A missing
token can then also belong in front of a line break, because a scanner may end a
line only outside brackets. The error still names the first token that does not
fit, which is on the next line. For a scanner that cannot, the parser still reports whole words, but leaves out each
unexpected token without trying another repair.

With `glr`, a grammar with conflicts uses a different parser that searches for
repairs in the same order. Ambiguities before and after a mistake are kept.
The two parsers can still choose different repairs when several mistakes
stand close together. With a scanner that cannot save its state, it can still
add a missing token or two. At any other unexpected token it stops and keeps
no tree.

## UTF-8 And Multiline Spans

A `ParseError` and a document diagnostic show the same sentence, such as
`unexpected token "@", expected one of: number`. A list of more than 12 names
shows 8 of them and the number of the others. It starts with closing brackets
and separators, then names and values. The `expected` field holds every name.

Diagnostic headings report one-based line numbers and byte columns.
Document points use the same byte offsets with zero-based rows and columns.
Only LF starts a new row. In `1+\r\nλ`, the `λ` starts at `2:1`. In
`1+\rλ`, it starts at `1:4`. The excerpt shows the lone carriage return
as the two visible characters `\r`, so it cannot move the terminal cursor.

Both `display_with_source` methods align carets to terminal cells on the
first affected line. They expand tabs to eight-cell stops and escape
control characters. For `1 + λ`, the error starts at `1:5` and covers
bytes `4..6`. A single caret marks `λ`. When unfinished input ends in a line
break, the last line with text appears above the empty line with the caret.

The generated decimal matcher checks the next Unicode character before
ending a number. In the Python example, `x = 50😀` points at the emoji
at bytes `6..10`. The digits belong to the number. A character that can
continue an identifier, such as `π` in `50π`, keeps the two parts from
being read as separate tokens. This check uses the generated lexer's
identifier rules, which cover a subset of combining marks.

```rust
let source = "1 + \u{03bb}";
let document = grammar::parse_document(source)?;
let diagnostic = &document.diagnostics()[0];

assert_eq!(document.source_slice(diagnostic.byte_span()), Some("\u{03bb}"));
```

Do not treat this as a claim that every possible invalid-span case is Stable.
Support-tier promotion still depends on the generated parser matrix and future
external-scanner recovery proof.

## GLR Recovery

GLR bad input should return structured errors or a diagnostic document instead
of panicking for the covered grammar classes:

```rust
let document = ambiguous_grammar::parse_document("1 + @")?;

assert!(document.tree().has_errors());
assert!(!document.diagnostics().is_empty());
```

GLR ambiguity summaries remain native `AdzeDocument` data. Tree-sitter-shaped
compatibility output exposes one selected tree and may project error state; it
does not expose every GLR forest alternative.

## JSON And CLI Projection

Run these commands in a starter project. Both arguments to `adze parse`
are file paths. The first file declares the grammar. The second holds
the complete input, including any trailing whitespace.

```bash
printf '%s' '1 +' > incomplete.txt
adze parse src/grammar.rs incomplete.txt
adze parse src/grammar.rs incomplete.txt --format document-json
adze parse src/grammar.rs incomplete.txt --format diagnostics-json
```

The CLI can successfully print a document for invalid syntax. Inspect
`metadata.outcome`, `metadata.error_count` and `diagnostics` before using
the tree. For this input the starter reports `recovered` with one diagnostic.
The expected number is missing at byte range `3..3`.

The first command prints the selected tree on standard output and the
following diagnostic on standard error. A build progress message may
precede it.

```text
Parse recovered, 1 error, 1 diagnostic
  bytes 3..3 (1:4 to 1:4)  found "end of input"  expected ["number"]
```

Byte ranges start at zero and exclude the end. In the human view,
line and byte column both start at one. JSON points start at zero.
The error total and the number of retained diagnostics can differ.
Diagnostics appear in document order. A clean parse prints no
diagnostic summary. For automation use the JSON fields below.

Use `related_nodes` to find the affected nodes by ID within
the same document. The smaller `diagnostics-json` and `tree-json`
projections carry the corresponding parts of the document.

The [streaming example](../../cli/tests/fixtures/stream_898.rs) leaves
a binary expression ambiguous. Its generated parser recovers at EOF in
`7 +`, with a missing node at `3..3`. It reports `failed` for
`7 + + 2`, pointing to the second plus at `4..5`. An out-of-range
integer can still have `complete` syntax. Typed extraction reports the
conversion failure. These pre-1.0 JSON projections remain experimental.

## Runnable Example

The diagnostics walkthrough prints and asserts generated-parser EOF
diagnostics, multibyte bad-token diagnostics, GLR bad-input diagnostics, and
document JSON diagnostic bytes:

```bash
cargo run -p adze --features "pure-rust,glr,serialization" --example diagnostics_recovery
```

## Not Claimed

- Exact human diagnostic wording is not frozen.
- Stable JSON schema compatibility is not claimed.
- Full external-scanner recovery is not promoted.
- Full Tree-sitter error/missing-node parity is not promoted.
- Recovery from every malformed input shape is not promoted.
- `parse_document()` is not a second parser truth; it is the document path.

## Related Surfaces

- [Tree-sitter Compatibility](./tree-sitter-compatibility.md) documents the
  selected-tree error and missing-node subset.
- [Query Compatibility](./query-compatibility.md) documents query matching over
  the selected tree and support-tier-bounded source-aware predicates.
- [Parser Cookbook](./parser-cookbook.md) lists runnable diagnostics, GLR
  ambiguity, and query examples together.

## Proof Commands

Representative local proof:

```bash
cargo run -p adze --features "pure-rust,glr,serialization" --example diagnostics_recovery
cargo test -p adze --features "pure-rust,glr,serialization,ts-compat" --test recovery_matrix generated_object_like_bad_input_matrix_preserves_document_diagnostics_and_json -- --exact --nocapture
cargo test -p adze --features "pure-rust,glr" --test generated_parse_errors generated_typed_parser_multibyte_bad_token_reports_utf8_byte_span -- --exact --nocapture
```

See [`SUPPORT_TIERS.md`](../status/SUPPORT_TIERS.md) for the full diagnostic
proof list and current promotion status.
