# Adze API Reference

Start with [Which API should I use?](./which-api-should-i-use.md) for a
runnable comparison. See [Support tiers](../status/SUPPORT_TIERS.md) for
the supported grammar shapes and the maturity of each API.

## The Stable Front Door: Generated `parse()`

With the [starter's build setup](../tutorials/quickstart-10-minutes.md),
put this module in `src/grammar.rs`. The language root is `Expr`.
Multiplication binds more tightly than addition. The root operation in
`1 + 2 * 3` is addition.

```rust
#[adze::grammar("arithmetic")]
pub mod grammar {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Expr {
        Number(
            #[adze::leaf(pattern = r"\d+", try_transform = |v| v.parse::<i32>())]
            i32,
        ),

        #[adze::prec_left(1)]
        Add(Box<Expr>, #[adze::leaf(text = "+")] (), Box<Expr>),

        #[adze::prec_left(2)]
        Mul(Box<Expr>, #[adze::leaf(text = "*")] (), Box<Expr>),
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _ws: (),
    }
}
```

To check the typed result, add this test alongside the module. Handle
the returned list of errors when parsing user input.

```rust
#[test]
fn reads_a_typed_expression() {
    use grammar::Expr;

    let result = grammar::parse("1 + 2 * 3").expect("valid expression");
    let Expr::Add(left, (), right) = result else {
        panic!("expected an addition");
    };
    assert_eq!(*left, Expr::Number(1));
    assert_eq!(
        *right,
        Expr::Mul(Box::new(Expr::Number(2)), (), Box::new(Expr::Number(3)))
    );
}
```

## Tooling Path: Generated `parse_document()`

Use `grammar::parse_document` to inspect syntax even when parsing fails.
A successful return can carry diagnostics. For example, the missing
operand in `1 +` is at the end of the input.

```rust
#[test]
fn inspects_an_incomplete_expression() {
    let document = grammar::parse_document("1 +").expect("document");
    let error = document.diagnostics().first().expect("missing operand");
    assert_eq!(error.byte_span(), 3..3);
    assert_eq!(document.source_text(), "1 +");
}
```

The generated document API is **Stabilizing**. Check `document.outcome()`
before extracting `document.ast::<grammar::Expr>()`. Even with complete
syntax, conversion to `i32` can fail. The [API guide](which-api-should-i-use.md#understand-a-rejected-expression)
shows how to tell the difference.

## Grammar Attributes

See [Grammar examples](grammar-examples.md) for more tested shapes.

| Attribute | Purpose | Support |
|---|---|---|
| `#[adze::grammar("name")]` | Declares a generated grammar module. | Stable front door |
| `#[adze::language]` | Selects the single root struct or enum of the grammar. | Stable front door |
| `#[adze::leaf(pattern = "...")]` | Defines a token using a [supported pattern](diagnostics-and-recovery.md#lexer-errors-during-generation). | Stable front door |
| `#[adze::leaf(text = "...")]` | Defines a literal token. | Stable front door |
| `transform` on a leaf | Converts text when the conversion always succeeds. | Typed extraction |
| `try_transform` on a leaf | Accepts a conversion that returns `Result`. An error preserves the token range. | [Fallible conversion](parser-cookbook.md#fallible-numeric-conversion) |
| `#[adze::extra]` | Defines whitespace/comments or other skipped tokens. | Covered by parser proof; scanner-heavy uses may be experimental |
| `#[adze::prec_left(...)]`, `#[adze::prec_right(...)]` | Defines precedence/associativity for expression grammars. | Stable for documented arithmetic shapes |
| `#[adze::prec_dynamic(...)]` | Scores a rule from -128 to 127. The GLR parser selects the complete tree with the highest total. | Unstable. Needs the `glr` feature |

See [Getting Started](../tutorials/getting-started.md) and the
[Parser Cookbook](./parser-cookbook.md) for complete examples.

## Runtime Traits

### `Extract`

`Extract` powers generated typed AST extraction. Most users should not implement
it manually; the macros generate the implementation for grammar structs and
enums.

Stable supported shapes include:

- `String` token text extraction;
- `Vec<T>` repeated elements;
- `Option<T>` optional elements;
- `Box<T>` recursive structures;
- generated structs and enums.

The current proof includes exact-value and repeated-parse determinism canaries.

For an integer, float or boolean leaf without a conversion closure, typed
extraction uses the primitive's Rust `FromStr` implementation. For example,
matching `256` as a `u8` returns `ConversionFailed` over the digits. Syntax
can still be complete. Generated `parse()`, `document.ast()` and
`document.ast_from_node()` on the matching syntax node report the same
conversion failure. Use `try_transform` to add a domain rule such as
requiring a finite float.

For direct trait calls use `Extract::try_extract` to observe these errors.
The infallible primitive `Extract::extract` adapter retains its historical
default on a failed conversion for compatibility.

For an ordinary `String` leaf or a `transform` closure, checked extraction
validates the bytes of a present token before reading the string or calling
the closure. A missing `WithLeaf` transform, an invalid source range or
invalid UTF-8 returns `ConversionFailed` at the token. In direct trait calls
an absent node still supplies empty text. Use `Option<T>` to represent an
optional child. A `transform` closure remains responsible for its own
behavior. Use `try_transform` when conversion itself can fail.

For raw pure-Rust nodes, trailing extras must cover a continuous suffix of
the token, in order and without overlaps. A broken suffix reports the full
node range before either kind of converter runs. Prefer `try_extract` when
supplying a node or source directly. Generated types and `WithTryLeaf`
can panic on a failed check through their infallible `extract` adapters.

### `Spanned<T>` and parse errors

`Spanned<T>` attaches source spans to extracted values. Generated parser errors
are structured and include spans and expected-token information for the
documented generated grammar matrix. The structured parse-error surface is
**Stabilizing**, not yet Stable.

### Depth of typed values

Typed extraction refuses a value that nests more than 1,024 levels and returns
`ParseErrorReason::RecursionLimit`. Every generated struct or enum inside another
is a level. A sum such as `1 + 2 + 3` nests at least one level per operator, so a
sum of thousands of terms reaches the limit. The document from
`parse_document()` has no such limit.

The limit protects the stack, because Rust drops, prints and compares nested
values recursively. A program that runs on a thread with enough stack can raise
it with `adze::extract_budget::with_depth_limit`:

```rust
use adze::extract_budget::with_depth_limit;

const DEPTH: usize = 20_000;
std::thread::Builder::new()
    .stack_size(DEPTH * 2048)
    .spawn(move || {
        let value = with_depth_limit(DEPTH, || grammar::parse(&source));
        // Use and drop the value on this thread.
    })?;
```

Plan 2 KiB of stack per level for an unoptimized build. Failed
conversions need it too, because they drop the part that was already built.
Types with very large values can need more. A stack that is too small ends the
process, so keep the default for input that you do not trust.

### Limit for ambiguous input

With the `glr` feature, a parse stops with `ParseErrorReason::GlrStackLimit`
when it would keep more than about a million extra stack links and readings.
`adze::ambiguity_budget::with_ambiguity_limit` sets a lower limit for the parses
that one closure starts on the current thread. See
[how large an input can I accept](known-limitations.md#how-large-an-input-can-i-accept).
The parser of an [imported grammar](tree-sitter-compatibility.md#ties-in-an-imported-grammar)
usually follows only a few readings of valid text and stays far below the limit.
The limit still applies to text with a mistake, to a rare text on which that parser
gives up, and to the search that `document.ambiguities()` starts.

### Parsing from several threads

One parse runs on the thread that starts it. Any number of threads can parse at
the same time, with the same grammar or with several, and get the same results
as one thread. This also holds for imported grammars and their C scanners. There
is nothing to set up and no parser object to share: call `grammar::parse` or
`grammar::parse_document` on each thread.

```rust
use adze::document::AdzeDocument;

fn parse_all(sources: &[String]) -> Vec<AdzeDocument> {
    std::thread::scope(|scope| {
        let workers: Vec<_> = sources
            .iter()
            .map(|source| scope.spawn(move || grammar::parse_document(source).unwrap()))
            .collect();
        workers.into_iter().map(|worker| worker.join().unwrap()).collect()
    })
}
```

For many files, use a thread pool instead of one thread for each file.

| Value | Between threads |
| --- | --- |
| `AdzeDocument`, its tree and nodes, parse errors, a compiled `Query` | Move or share them. A clone of a document shares its content, and `reparse` leaves the document unchanged. |
| Typed values | As their fields allow, like any Rust type |
| `ts_compat::Language`, `Tree` and `Node` | Move or share them |
| `ts_compat::Parser` | Move it, or use one on each thread. `parse` needs `&mut self`. |
| `pure_parser` and `pure_incremental` parsers and trees | Keep them on the thread that made them. The compiler refuses to move them. |

- The first parse of a language decodes its tables, and other threads that need the
  same language wait for that. The program keeps one copy until it ends, shared by
  all threads. For a large imported grammar that copy can take several hundred
  megabytes with `glr`.
- `with_depth_limit`, `with_ambiguity_limit`, `with_time_limit` and `with_stop_flag`
  apply to the current thread only. Set them inside the closure that runs on a worker
  thread. Several threads can share one stop flag.
- Each parse creates its own external scanner. A scanner must keep its state in that
  instance. See [scanners and threads](../how-to/external-scanners.md#scanners-and-threads).

### Limit the time of a parse

`adze::parse_stop::with_time_limit` stops every parse that one closure starts on
the current thread and that is not done in time. All parses in the closure share
the time. `with_stop_flag` stops them once a flag is set, usually from another
thread:

```rust
use adze::errors::ParseErrorReason;
use adze::parse_stop::{StopCause, with_stop_flag, with_time_limit};
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Duration;

// Set this to `true` from another thread when the text has changed.
let stop = Arc::new(AtomicBool::new(false));
let result = with_stop_flag(&stop, || {
    with_time_limit(Duration::from_secs(1), || grammar::parse_document(source))
});
if let Err(errors) = &result
    && let Some(ParseErrorReason::Stopped(cause)) = errors.first().map(|error| &error.reason)
{
    // `StopCause::TimeLimit` or `StopCause::StopFlag`.
}
```

- This holds for `parse`, `parse_document`, `AdzeDocument::reparse` and
  `ts_compat::Parser::parse` with the language of a generated grammar, which returns
  `None`. It holds for both parsing engines and while they look for a way past a
  mistake.
- A stopped parse returns one error at `0..0` with the reason `Stopped`. It says
  nothing about the text, so there is no partial document. Parse the same text again
  to get the usual result.
- Limits can be nested. The deadline that ends first counts, and so does every flag.
- A parse that the closure starts on another thread has no limit. Call
  `with_time_limit` on that thread.
- The parser looks at the limits between its steps, so it can end a little later. See
  [how large an input can I accept](known-limitations.md#how-large-an-input-can-i-accept).

## Feature Flags

| Feature | Description | Support |
|---|---|---|
| `pure-rust` | Pure-Rust parser backend. Default stable front door. | Stable |
| `glr` | Enables GLR parsing for ambiguous grammars. | Stabilizing |
| `serialization` | Enables core table serialization, runtime S-expression helpers, and experimental document JSON. | Stable for core tables; runtime S-expression helpers and document JSON are non-Stable |
| `ts-compat` | Tree-sitter-compatible selected-tree adapter. | Stabilizing selected-tree subset |
| `query` | Selects document-backed query matching. | Stabilizing documented subset |
| `incremental_glr` | Incremental parsing and fallback metadata. | Experimental |
| `wasm` | WASM build support. | Advisory compile signal |

### Serialization helpers

With `serialization`, `adze::serialization::parse_sexpr()` parses one top-level
S-expression, and `SExpr::to_canonical_sexpr()` /
`SExpr::write_canonical_sexpr()` emit a parseable canonical representation for
helper values. The parser accepts at most 1,024 nested lists and returns an
error for deeper text, which the writers can still produce. `Display for SExpr` remains the historical raw/debug formatter,
so use the canonical methods when a roundtrip string is required.

`tree_to_json()`, `node_to_json()` and the JSON tree serializers return an error
for a tree nested deeper than 1,024 levels.

This is a helper surface, not a Stable README product claim. Core parse-table
serialization is the Stable serialization row; document JSON and runtime
tree/S-expression projections remain non-Stable until promoted with
support-tier proof.

## Compatibility And Tooling Surfaces

### Tree-sitter compatibility

Tree-sitter compatibility is an adapter over native document data. It exposes a
selected-tree subset and language metadata where proof exists. It is not a full
Tree-sitter runtime, query, node-types, or imported grammar corpus parity claim.

Use [Tree-sitter Compatibility](./tree-sitter-compatibility.md) for the exact
subset and known gaps.

### Query compatibility

With `pure-rust` and `query` enabled, call
`adze::query::compile_query_for_document(pattern, &document)`. Run the
compiled query with `query.matches_document(&document)` and resolve captured
node IDs on the same document. See [Query Compatibility](./query-compatibility.md)
for supported patterns and [Query Captures](parser-cookbook.md#query-captures)
for a runnable example.

### CLI, WASM, runtime2, and grammar crates

These surfaces are useful but outside the stable product contract unless the
support-tier row says otherwise:

- CLI project scaffolding and document projection output are **Stabilizing**.
- WASM currently has compile-check signal, not browser/runtime certification.
- `runtime2/` is intentionally excluded from the public-primary runtime
  contract.
- bundled grammar crates are reference/integration fixtures, not stable
  language packages.

## Lower-Level Parser APIs

The runtime contains lower-level parser, tree, and compatibility modules for
generated code and implementation work. They are not the ordinary user entry
point. Prefer generated `grammar::parse()` for typed values and
`grammar::parse_document()` for tooling-oriented parse facts.
