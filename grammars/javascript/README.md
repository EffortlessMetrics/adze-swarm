# adze-javascript — claim boundary

Advisory/stabilizing fixture grammar (see `grammars/README.md` and
`docs/status/SUPPORT_TIERS.md`). It is not a JavaScript conformance claim.

## Claimed today

- The grammar compiles and `grammar::language()` constructs.
- Empty statements and the declared whitespace extra parse through
  `adze::pure_parser` (crate tests; golden canary `canary_expression.js` = `";\n"`).

## Explicit non-claims

- **Variable declarations are not claimed to parse.** `VariableDeclaration`
  holds `Vec<VariableDeclarator>` with `#[adze::repeat(non_empty = true)]`
  and no comma separator, and there is no assignment `Expression` variant,
  so the shape alone would read `let x = 12abc;` (Number `12` followed by
  Identifier `abc`) as two comma-less declarators and cannot represent
  `x = 1;`. Do not cite this grammar for either behavior.
- Measured on `origin/main` (29dd540f) through `pure_parser`, even valid
  declarations are rejected before any separator question arises:
  `let x = 1, y = 2;` and `let x = 1;` return no root and a `ParseError`
  at byte 4 (the declarator identifier, expected token ids `[14, 34]`,
  found `0`); `x = 1;` likewise produces `ParseError`s and represents no
  assignment (a bare `Program` root may still be returned). A separator/assignment
  grammar edit plus regeneration was tried and did not change this, so
  the blocking defect sits below this grammar (generated scanner/parser
  seam), not in the separator. Fixing it is prerequisite to any
  declaration claim; only then add `#[adze::delimited(... ",")]` on
  `declarations` and an assignment expression, regenerate, and replace
  the witness below with positive tests.

## Witness

`cargo test -p adze-javascript` runs
`test_variable_declarations_not_claimed_witness` (covers
`let x = 12abc;`, `let x = 1, y = 2;`, `let x = 1;`, `var a, b;`) and
`test_assignment_not_claimed_witness` (`x = 1;`), pinning the current
rejection. If either starts failing because the input now parses, the
non-claim above must be updated in the same change.
