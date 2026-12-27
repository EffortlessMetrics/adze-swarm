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

## Will my editor integration work unchanged?

- **Tree traversal.** The [Tree-sitter adapter](tree-sitter-compatibility.md#how-to-use-the-adapter)
  is **Stabilizing** for the documented selected-tree operations. Use
  `Tree::from_document` with the matching language and the `ts-compat` feature.
- **Queries.** The [query subset](query-compatibility.md#start-with-a-generated-parser)
  is **Stabilizing**. Compile the pattern against your document and check
  captures with `matches_document`. Test the fields and predicates you use.
  Full highlighting and injection semantics remain outside that subset.
- **Ambiguous input.** GLR conflict routing is **Stabilizing**. Inspect
  the [selected parse and ambiguity summaries](../tutorials/glr-quickstart.md).
  A query over the selected tree sees only that choice.
- **Edits.** Incremental parsing is **Experimental** and can reparse the
  entire input. Check `last_parse_status()` on `IncrementalGLRParser` or
  `pure_incremental::IncrementalParser` for fallback and invalidation ranges.
  When you [handle a fallback](../how-to/incremental-parsing.md#handling-fallback),
  allow for the cost of a full parse.

## Can I use an existing language?

The [example grammars](language-support.md#built-in-grammars) are
**Advisory**. Check the syntax your application needs. For example, the
[JavaScript fixture](../../grammars/javascript/README.md#tested-syntax)
requires a semicolon between statements, even when they are on separate lines,
and does not parse JSX. The [Python fixture](../../grammars/python/README.md#limits)
accepts some programs that CPython refuses after parsing. Arithmetic, JSON and Go examples cover
particular grammar shapes. A complete Rust grammar is outside this set.

[External scanners](../how-to/external-scanners.md) are **Experimental**.
If you use the [Python scanner](../../grammars/python/src/scanner.rs) as a
starting point, test valid symbols and token ranges at each indentation change.

The [`ts-bridge` utility](language-support.md#importing-tree-sitter-grammars)
extracts tables from compiled grammars for inspection. Its **Advisory**
checks cover extraction. Test parsing separately with your own corpus.

## What can I deploy?

The CLI is **Stabilizing** for the starter and documented static parsing
paths. Use `adze init` to create a project and check the
[command reference](../../cli/README.md#command-reference) for the output
formats of `adze parse`. The [installation notes](../../cli/README.md#common-commands)
distinguish a checkout build from installing a published package.

The WASM demo has **Advisory** compile checks. Exercise it in your target
browser before depending on its runtime behavior. See the
[roadmap](../../ROADMAP.md) for work planned beyond these limits.
