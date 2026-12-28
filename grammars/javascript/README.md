# adze-javascript

This advisory fixture parses everyday JavaScript, with or without semicolons at
the end of a line. Its support tier is described in [the grammar catalog](../README.md)
and [the support matrix](../../docs/status/SUPPORT_TIERS.md).

## Tested syntax

- Declarations with `var`, `let` and `const`, including destructuring,
  defaults and rest elements.
- Assignment to names, members and patterns, with every compound operator.
  `a.b = c = d;` groups to the right.
- Every binary, unary and update operator, `? :`, optional chaining, calls,
  `new`, spread and the comma operator.
- Arrow functions, functions, generators, `async` and `await`, `yield`.
- Classes with fields, private names, accessors, static members and static
  blocks. Object literals with shorthand, computed names and methods.
- `if`, `for`, `for-in`, `for-of`, `for await`, `while`, `do`, `switch`, `try`,
  labels, `break`, `continue`, `return` and `throw`.
- `import` and `export` declarations, `import()`, `import.meta`
  and `new.target`.
- JSX elements and fragments, attributes, spread, nested elements and text.
- Template literals, regular expression literals, numbers and BigInts in every
  base, and line and block comments. Names can use letters outside ASCII.

A missing semicolon is added at a line break, before a closing brace and at the
end of the file. The [scanner](src/scanner.rs) that finds it uses the external
scanner support, which is **Experimental**.

`cargo test --locked -p adze-javascript` checks the typed tree. It parses the
[five source files](tests/fixtures) and the [short programs](tests/trees.rs) and
compares each tree with one printed by [acorn](https://github.com/acornjs/acorn)
8.19.2 and [acorn-jsx](https://github.com/acornjs/acorn-jsx) 5.3.2. `{...list}`
between tags has no tree from acorn-jsx, so that one follows the JSX
specification. The tests also check that malformed programs are rejected.

The parser returns a `Result`. On invalid input the lower-level parser may still
return a recovered root beside its errors.

## Limits

- **A line break is ignored if the next token can continue an expression.**
  `a` followed by `(b)` on the next line is a call, as the language defines. The
  same check refuses `let a` or `a++` followed by a line that starts with `(`,
  `[` or another such token, although the language adds a semicolon there.
  `do a(); while (b) c()` on one line is also refused. After `yield`, a line that
  starts with such a token is read as its value.
- These forms are rejected: a class or object literal as the left operand
  of a binary operator, or as the right one after a looser operator as in
  `a || b in {}`; `\u` escapes in names; and `a?.5:b` without a space after `?`.
- `async` is an ordinary name except in `async(a)`, `async => a` and the
  shorthand `{ async }`, which are rejected.
- The shorthands `{ get }`, `{ set }` and `{ static }` are rejected, also in a
  pattern such as `let { get } = x`. Write `{ get: get }` instead.
- An assignment to a name or member in parentheses is rejected, as in
  `(a) = 1`, `(a.b) = 1`, `(a) += 1` and `(a)++`.
- JSX needs `</` without a space between its two characters. The names of an
  opening and closing tag are not compared. Entities such as `&nbsp;` stay as
  written in the text.
- Some invalid programs are accepted. The `Identifier` token does not exclude
  every reserved word. Patterns such as `(a + b) => 1` and targets such as `a?.b
  = 1` are not checked after parsing. A line break after `throw` is allowed.
  There are no scope or binding checks, such as requiring a `const` initializer.
- Typed extraction stops at 1,024 nested values. A long chain such as `exports.a =
  exports.b = ...` can reach that limit. A program can
  [raise it](../../docs/reference/api.md#depth-of-typed-values).
