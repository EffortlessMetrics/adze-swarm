# Which API should I use?

- **I need a Rust value.** Call `grammar::parse(source)`. For example, a
  calculator needs an expression, and a configuration loader needs settings.
- **I need syntax, source ranges or diagnostics.** Call
  `grammar::parse_document(source)`. For example, an editor can keep useful
  parts of an incomplete expression and highlight the error.
- **I need both.** Start with the document. After checking its outcome,
  call `document.ast::<Expr>()` to extract the selected value from the
  same parse. Replace `Expr` with your grammar's root type.

New to Adze? [Build your first parser](../tutorials/quickstart-10-minutes.md)
creates a project. The snippets below use the
[arithmetic grammar](../../samples/downstream-demo/src/lib.rs)
in the checkout. If you generated `calc`, change `downstream_demo` to `calc`
in the imports.

## Try both paths

From the checkout root, run the same expression through the
[example application](../../samples/downstream-demo/src/main.rs).
Quote the expression so the shell passes it as one argument.

```sh
cargo run --locked -p downstream-demo --quiet -- "4 + 5 * 6"
cargo run --locked -p downstream-demo --quiet -- --document "4 + 5 * 6"
```

Both commands print the same final value. The second also shows what the
parser recognized before conversion to Rust types. The preview escapes
line breaks and control characters. Byte ranges refer to the original input.

```text
input: 4 + 5 * 6
syntax: complete
root: source_file (bytes 0..9)
diagnostics: 0
typed AST: Add(Number(4), (), Mul(Number(5), (), Number(6)))
```

The `--document` switch belongs to this sample. The [Adze CLI](../../cli/README.md)
has its own commands. These commands build from local source. See
[CLI installation status](../../cli/README.md#common-commands) before
relying on `cargo install adze-cli`.

## Read a typed value

This test checks the result of the application-facing call. In an
application, handle the error list, for example by displaying each
`error.display_with_source(source)`.

```rust
use downstream_demo::grammar::{self, Expr};

let value = grammar::parse("4 + 5").expect("valid expression");
assert_eq!(
    value,
    Expr::Add(Box::new(Expr::Number(4)), (), Box::new(Expr::Number(5)))
);
```

## Inspect a document

A tool can read the source and walk the syntax tree without converting
the tokens to application types. Ranges use byte offsets and exclude
the end position.

```rust
use adze::document::ParseOutcome;
use downstream_demo::grammar::{self, Expr};

let document = grammar::parse_document("4 + 5").expect("document");
assert_eq!(document.outcome(), ParseOutcome::Complete);
assert!(document.diagnostics().is_empty());

let root = document.tree().root();
assert_eq!(root.kind_name(), Some("source_file"));
assert_eq!(root.byte_range(), 0..5);
assert_eq!(document.source_slice(root.byte_range()), Some("4 + 5"));

let value = document.ast::<Expr>().expect("operands fit in i32");
assert_eq!(
    value,
    Expr::Add(Box::new(Expr::Number(4)), (), Box::new(Expr::Number(5)))
);
```

## Understand a rejected expression

Returning a document means the tool can inspect it. Check
`document.outcome()` before deciding what to do with it. Even complete
syntax can fail typed conversion.

```sh
cargo run --locked -p downstream-demo --quiet -- --document "2 * 2147483648"
```

The number is well formed, so the sample reports `complete` and zero syntax
diagnostics. It then prints a conversion error at bytes `4..14` on stderr
and exits with code 1. Change the last digit to `7` to get a typed value.

Try these inputs in place of the quoted expression. The sample prints
document facts on stdout and errors on stderr. It returns a value only for
a complete document with successful extraction.

| Expression | Syntax | What to inspect |
| --- | --- | --- |
| `2 * 2147483647` | `complete` | The second operand fits in `i32`. |
| `2 * 2147483648` | `complete` | Typed extraction reports `ConversionFailed`. |
| `1 + 2 3` | `recovered` | A partial tree is available. The extra `3` starts at byte 6. |
| `1 +` | `recovered` | The missing operand has an empty range at `3..3`. |

Use the [diagnostic guide](diagnostics-and-recovery.md) for source excerpts
and the [cookbook](parser-cookbook.md#clean-versus-recovered-documents)
for handling partial trees.

## Quick choice table

| Need | Use | Support boundary |
| --- | --- | --- |
| Typed value | `grammar::parse(source)` | Stable for supported pure Rust grammars and extraction shapes |
| Structured errors | `error.byte_span()` and `error.display_with_source(source)` | Stabilizing |
| Native tree, source and diagnostics | `grammar::parse_document(source)`, `document.tree()`, `document.diagnostics()` | Stabilizing |
| Typed syntax nodes | Generated `grammar::syntax` wrappers on the document | Experimental |
| Tree-sitter traversal | [`Tree::from_document`](tree-sitter-compatibility.md#how-to-use-the-adapter) with the matching language and `ts-compat` | Stabilizing selected-tree subset |
| Named matches and ranges | [`compile_query_for_document` and `matches_document`](query-compatibility.md#start-with-a-generated-parser) with `query` | Stabilizing subset on the selected tree |
| Retained alternatives | [`document.ambiguities()`](../tutorials/glr-quickstart.md#ambiguity-walkthrough) with `glr` | Summaries for supported ambiguous parses. Raw forests are internal. |
| Document JSON | [`document.to_json_value()`](parser-cookbook.md#document-json-projection) with `serialization` | Experimental schema |
| Edit and reparse | [Incremental parsing](../how-to/incremental-parsing.md) | Experimental. Check fallback metadata. |

For the complete boundaries, including CLI, WASM and performance,
see [support tiers](../status/SUPPORT_TIERS.md) and the
[API reference](api.md).

## Check the examples

The commands below exercise the starter, the sample application and its
library in this checkout. Running the sample without an argument keeps
the original `1 + 2 * 3` precedence check.

```sh
cargo test --locked -p adze-cli --test cli_test test_init_default_cwd_generates_buildable_project -- --exact
cargo test --locked -p adze-cli --test cli_test test_init_generates_buildable_project -- --exact
cargo test --locked -p downstream-demo
cargo run --locked -p downstream-demo --quiet
```

See the [parser cookbook](parser-cookbook.md) for more grammar shapes and
the [product acceptance matrix](../product/ACCEPTANCE_MATRIX.md) for the
evidence behind each feature.
