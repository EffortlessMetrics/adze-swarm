# Known Limitations

For a configuration loader, start with a typed value. For an editor, keep
the source and its syntax tree. [Which API should I use?](which-api-should-i-use.md)
shows both paths on the same input. The [support tiers](../status/SUPPORT_TIERS.md)
define the guarantees and link to the tests behind them.

## Stable product surface

`grammar::parse(source)` is the **Stable** path for extracting Rust values
from supported generated pure-Rust grammars. The [arithmetic starter](../tutorials/quickstart-10-minutes.md)
shows multiplication binding more tightly than addition. Check the exact
tree for your own expression grammar before relying on its precedence.

The `tree-sitter-standard` and `tree-sitter-c2rust` features drop empty
elements from a delimited `Vec<Option<T>>`. With a comma as the delimiter,
`A , , B` gives two elements there, without an error. The pure-Rust parser
gives three, with `None` in the middle. Use the pure-Rust parser when the
position of an element matters, as in a table row.

The pure-Rust parser refuses a delimited `Vec<Option<T>>` whose first element is
absent, such as `,1`. It also refuses a `Vec` without a delimiter when its
elements can be empty, as in `Vec<Option<T>>`.

Two leaves with the same pattern can both come next when the first one can be
absent. An example is `mark: Mark`, where `Mark` holds only an optional leaf,
followed by a field with the same pattern. The lexer returns the leaf that is declared first in the grammar. If
that is the later one, valid input such as `ef` is refused, with and without
`glr`. If the later field is optional too, declare the type that is read first
above the other one. If the later field is required, as in `Vec<Item>` followed
by a field with the pattern of `Item`, neither order accepts all valid input:
write the empty case as a form of its own. See
[an example](diagnostics-and-recovery.md#equal-patterns-after-an-optional-part).
`build.rs` and `adze check`
[warn when a leaf can never match](diagnostics-and-recovery.md#literals-that-can-never-match)
for this reason, and when a single optional part in front of a required field
is the cause. They do not warn in the other cases where it can still match
somewhere else in the grammar.

Core `ParseTable` serialization in `adze-glr-core` is **Stable**. Runtime
tree projections and CLI output have separate formats. With the runtime
`serialization` feature, use `SExpr::to_canonical_sexpr()` for values you
plan to read with `parse_sexpr()`. Treat `Display` as debug output.

## Why can a complete document fail to produce a value?

`grammar::parse_document(source)` and structured parse errors are
**Stabilizing**. Handle an error from the call itself. If you get a
document, [check its outcome and diagnostics](diagnostics-and-recovery.md#document-diagnostics)
before using the tree. A recovered tree can still be useful for highlighting.
Even complete syntax can contain a number outside your Rust type's range.

Try these two commands from the checkout root. The second deliberately
exits with code 1. The `--document` flag belongs to this sample.

```sh
cargo run --locked -p downstream-demo --quiet -- --document "2 * 2147483647"
cargo run --locked -p downstream-demo --quiet -- --document "2 * 2147483648"
```

Both report complete syntax and zero diagnostics. The first prints
`Mul(Number(2), (), Number(2147483647))`. In the second, the number at
bytes `4..14` exceeds `i32::MAX`.
Use [`try_transform`](api.md#grammar-attributes) to report failed
conversions at the offending token. See
[rejected expressions](which-api-should-i-use.md#understand-a-rejected-expression)
to compare this with a missing operand.

Generated `grammar::syntax` wrappers for typed syntax nodes are
**Experimental**. An application that needs only Rust values can stay
with typed extraction.

## How large an input can I accept?

Generated parsers have no time limit by default. If the text comes from someone
you don't trust, check its length before you parse it, and set a limit:

```rust
use adze::parse_stop::with_time_limit;
use std::time::Duration;

let result = with_time_limit(Duration::from_millis(200), || grammar::parse(source));
```

The parser looks at the clock between its steps. Once the time is over, the parse
returns `ParseErrorReason::Stopped` and no document.
See [Limit the time of a parse](api.md#limit-the-time-of-a-parse), also for how to
stop a parse from another thread. Some things to know:

- A parse can end later than its deadline. With an imported Java, Python or JSON
  grammar and files of up to 1 MB, half of the parses ended within 20 ms of it.
  The slowest took 0.2 s longer, for a Java file with a mistake at its end.
- A call of an external scanner is not interrupted.
- Memory is not limited by this. A parse can use a lot of it in a short time.
- `document.ambiguities()` may parse the text again. Inside a limit, an empty
  answer can mean that this search was stopped.
- On `wasm32-unknown-unknown` there is no clock, so a time limit stops every parse
  at once. A stop flag works there.

The length matters most with the `glr` feature and an ambiguous grammar. The parser
then keeps every reading of the input. Take `if` with an optional `else`, and
no precedence to say which `if` an `else` belongs to. The time and memory grow
at least with the square of the nesting depth:

| Nested `if … else` | Time | Peak memory |
| ---: | ---: | ---: |
| 500 levels | 0.8 s | 190 MB |
| 1,000 levels | 4.9 s | 730 MB |
| 2,000 levels | refused after 11 s | 1.2 GB |

These are single optimized runs on one Linux machine, so read them as orders
of magnitude. The refusal is the [limit on shared links](parser-engine-ownership.md),
which bounds the work but is no substitute for a length check.

An application can set a lower limit. Input that needs more ambiguity returns
`ParseErrorReason::GlrStackLimit`, and all other input parses as before:

```rust
use adze::ambiguity_budget::with_ambiguity_limit;

let result = with_ambiguity_limit(50_000, || grammar::parse(source));
```

On the same machine this refused 4,000 nested `if … else` after 0.04 s and
20 MB. It still accepted 100 levels. Try your own largest valid input to choose
a limit.

Precedence removes the cost. Write `if` and `if … else` as two variants and
put the same `prec_right` on both. Each `else` then joins the nearest `if`,
and 1,000 levels took about 3 ms on the same machine:

```rust
#[adze::prec_right(1)]
If(#[adze::leaf(text = "if")] (), Box<Stmt>),
#[adze::prec_right(1)]
IfElse(
    #[adze::leaf(text = "if")] (),
    Box<Stmt>,
    #[adze::leaf(text = "else")] (),
    Box<Stmt>,
),
```

## Will my editor integration work unchanged?

- **Tree traversal.** The [Tree-sitter adapter](tree-sitter-compatibility.md#how-to-use-the-adapter)
  is **Stabilizing** for the documented selected-tree operations. Use
  `Tree::from_document` with the matching language and the `ts-compat` feature.
- **Queries.** The [query subset](query-compatibility.md#start-with-a-generated-parser)
  is **Stabilizing**. Compile the pattern against your document and check
  captures with `matches_document`. Test the fields and predicates you use.
  [Highlighting](query-compatibility.md#highlight-a-document) covers injections
  and local names. Editor directives such as `#offset!` are not applied.
- **Ambiguous input.** GLR conflict routing is **Stabilizing**. Inspect
  the [selected parse and ambiguity summaries](../tutorials/glr-quickstart.md).
  A query over the selected tree sees only that choice.
- **Edits.** Incremental parsing is **Experimental** and can reparse the
  entire input. Grammars with an external scanner always do. Both parsers
  below reuse part of the previous result after most edits. Check `last_parse_status()` on `IncrementalGLRParser` or
  `pure_incremental::IncrementalParser` for fallback and invalidation ranges.
  When you [handle a fallback](../how-to/incremental-parsing.md#handling-fallback),
  allow for the cost of a full parse.

## Can I use an existing language?

The [example grammars](language-support.md#built-in-grammars) are
**Advisory**. Check the syntax your application needs. For example, the
[JavaScript fixture](../../grammars/javascript/README.md#tested-syntax)
refuses a missing semicolon in a few places where the language allows it.
The [Python fixture](../../grammars/python/README.md#limits)
accepts some programs that CPython refuses after parsing. Arithmetic, JSON and Go examples cover
particular grammar shapes. A complete Rust grammar is outside this set.

[External scanners](../how-to/external-scanners.md) are **Experimental**.
If you use the [Python scanner](../../grammars/python/src/scanner.rs) as a
starting point, test valid symbols and token ranges at each indentation change.
A parser generated by `#[adze::grammar]` runs the grammar's scanner. Without
one, a rule that needs an `#[adze::external]` token reports a syntax error.
A scanner can save at most 1,024 bytes of state. External scanners stay
outside the 0.10 core contract ([#931](https://github.com/EffortlessMetrics/adze-swarm/issues/931)).

You can also [import a `grammar.js` file](tree-sitter-compatibility.md#importing-grammarjs).
Of 102 published grammars, 101 import. The parsers gave the same trees as
Tree-sitter on nearly all files compared, for more than 30 languages. Most need
the `glr` feature, and many need their C scanner. For Perl, use the maintained
grammar (crate `ts-parser-perl`). The older one is refused.

The [`ts-bridge` utility](language-support.md#importing-tree-sitter-grammars)
extracts tables from compiled grammars for inspection. Its **Advisory**
checks cover extraction. Test parsing separately with your own corpus.

## What can I deploy?

The CLI is **Stabilizing** for the starter and documented static parsing
paths. Use `adze init` to create a project and check the
[command reference](../../cli/README.md#command-reference) for the output
formats of `adze parse`. The [installation notes](../../cli/README.md#common-commands)
describe how to install the released command.

The WASM demo has **Advisory** compile checks. Exercise it in your target
browser before depending on its runtime behavior. See the
[roadmap](../../ROADMAP.md) for work planned beyond these limits.
