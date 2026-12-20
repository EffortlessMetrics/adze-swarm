# Choose what to keep from a parse

Suppose you are building a calculator. The evaluator needs an expression it
can compute. An editor needs to show the author where the expression went
wrong, even when there is no value to compute.

## Which API should I use?

| If you need | Start with | Check |
| --- | --- | --- |
| A Rust value | `grammar::parse(source)` | Handle the value or the list of parse errors. |
| Syntax and locations | `grammar::parse_document(source)` | Handle failure to construct a document, then check the returned document's outcome and diagnostics. |
| Both | The document | Extract `document.ast::<Expr>()` once the syntax is complete. Handle conversion errors too. |

`Expr` is the root type of the [arithmetic sample](../../samples/downstream-demo/src/lib.rs).
Use your own `#[adze::language]` type for another grammar. The
[API choice guide](../reference/which-api-should-i-use.md) shows the imports,
return types and runnable examples.

## How a document can be useful without a value

Try changing the input to the [sample application](../../samples/downstream-demo/src/main.rs).
From the checkout root, run the following command. This expression deliberately
causes an error.

```sh
cargo run --locked -p downstream-demo --quiet -- --document "2 * 2147483648"
```

The digits form a valid token. The document reports `complete` and zero
syntax diagnostics. When the application asks for an `Expr`, conversion
to `i32` fails at bytes `4..14`. The program exits with code 1.
Change the last digit to `7` and both steps succeed.

Now try `"1 + 2 3"`. This time the document reports `recovered`.
The editor can inspect the tree and underline the extra `3` at bytes
`6..7`. The application declines to evaluate the expression.

The [document outcome](../../runtime/src/document.rs) describes syntax.
A `Failed` document still carries diagnostics but has no trustworthy
named syntax to use. If the parser cannot construct a document at all,
`parse_document` returns `Err`. Keep both cases in your error handling.

## Work from the same source

A node's byte range belongs to its document. Read that range with
`document.source_slice(range)` and keep the exclusive end offset. After
an edit, use nodes and ranges from the new document.

Use the [query API](../reference/query-compatibility.md) for captures and
the [Tree-sitter adapter](../reference/tree-sitter-compatibility.md) for
selected-tree operations. An ambiguous parse can have more than one valid
interpretation. For the alternatives exposed by Adze, read the native
[ambiguity summaries](../tutorials/glr-quickstart.md#ambiguity-walkthrough).

## Support tiers

Typed extraction for supported pure-Rust grammars is Stable.
The native document API, query subset and selected-tree compatibility API
are Stabilizing. Check [support tiers](../status/SUPPORT_TIERS.md) for
the individual operations and limitations.

See [how the parser is generated](architecture.md) or
[run the examples](../reference/usage-examples.md).
