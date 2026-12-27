# adze-javascript

This advisory fixture parses everyday JavaScript that ends its statements with
semicolons. Its support tier is described in [the grammar catalog](../README.md)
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

The last semicolon can be left out before a closing brace and at the end of the
file, unless it belongs to the body of an `if` or loop without braces.

`cargo test --locked -p adze-javascript` checks the typed tree. It parses the
[five source files](tests/fixtures) and the [short programs](tests/trees.rs) and
compares each tree with one printed by [acorn](https://github.com/acornjs/acorn)
8.19.2 and [acorn-jsx](https://github.com/acornjs/acorn-jsx) 5.3.2. `{...list}`
between tags has no tree from acorn-jsx, so that one follows the JSX
specification. The tests also check that malformed programs are rejected.

The parser returns a `Result`. On invalid input the lower-level parser may still
return a recovered root beside its errors.

## Limits

- **A newline does not end a statement.** `a = 1` followed by `b = 2` on the
  next line is a syntax error. Automatic semicolon insertion depends on the line
  break, which needs an external scanner.
- These forms are rejected: a class or object literal as the left operand
  of a binary operator, `async` used as an ordinary name, `\u` escapes in names,
  and `a?.5:b` without a space after `?`.
- JSX needs `</` without a space between its two characters. The names of an
  opening and closing tag are not compared. Entities such as `&nbsp;` stay as
  written in the text.
- Some invalid programs are accepted. The `Identifier` token does not exclude
  every reserved word. Patterns such as `(a + b) => 1` and targets such as `a?.b
  = 1` are not checked after parsing. The last statement of a `case` may omit
  its semicolon even when another `case` follows. There are no scope or binding
  checks, such as requiring a `const` initializer.
- Typed extraction stops at 1,024 nested values. A long chain such as `exports.a =
  exports.b = ...` can reach that limit. A program can
  [raise it](../../docs/reference/api.md#depth-of-typed-values).
