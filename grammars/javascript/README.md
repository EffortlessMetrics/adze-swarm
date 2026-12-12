# adze-javascript

This advisory fixture exercises a small JavaScript grammar. Its support tier is
described in [the grammar catalog](../README.md) and
[the support matrix](../../docs/status/SUPPORT_TIERS.md).

## Tested syntax

- Empty statements and the whitespace extra, including the golden canary
  `canary_expression.js` with a semicolon and newline.
- Comma-separated `var`, `let` and `const` declarators. The typed tree preserves
  each name and initializer in source order. For example, `let a=10,b,c=30;`
  contains three declarators and only the first and last have initializers.
- Assignment statements with identifier targets, such as `x = x + 1;` and
  `a = b = 2;`. Chains associate to the right. Equality remains a binary
  expression.

`cargo test --locked -p adze-javascript` checks the generated parser and typed
tree. It also checks that malformed forms such as `let x = 12abc;`, `var a b;`,
`var a,;` and `x + y = z;` report parse errors. The parser may still return a
recovered root on invalid input.

## Limits

This fixture requires explicit semicolons. Assignment targets match the
fixture's `Identifier` token, which does not exclude reserved words. For
example, the fixture can accept `true = 2;` even though JavaScript rejects it.

It does not implement general
assignment expressions, member or destructuring targets, automatic semicolon
insertion, binding checks such as requiring a `const` initializer, or full
ECMAScript syntax and semantics.
