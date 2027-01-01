# Set and test operator precedence

Start with the [calculator from the quickstart](../tutorials/quickstart-10-minutes.md).
Its `Expr` enum in `calc/src/grammar.rs` gives `Add` level 1 and `Mul` level 2.
To see how Adze groups an expression, run these commands from `calc`.

```sh
cargo run --quiet --example parse -- "1 + 2 * 3"
cargo run --quiet --example parse -- "1 + 2 + 3"
```

```text
Add(Number(1), (), Mul(Number(2), (), Number(3)))
Add(Add(Number(1), (), Number(2)), (), Number(3))
```

In the first tree multiplication sits inside addition because it has the
higher level. In the second tree the left operand is itself an addition.
The `()` in each node stands for the operator token.

## Choose a grouping

Put one attribute on each operator variant that needs a precedence level.
Operators in the same group can share a level. The highest level is 32767.

| Goal | Attribute | Example |
| --- | --- | --- |
| Group from the left | `#[adze::prec_left(1)]` | `1 - 2 - 3` becomes `(1 - 2) - 3` |
| Group from the right | `#[adze::prec_right(3)]` | `2^3^4` becomes `2^(3^4)` |
| Set a level and leave ties open | `#[adze::prec(2)]` | A recursive comparison can still accept `x < y < z` |

The level applies to every token in the rule. Put `#[adze::prec_left(5)]` on
an `Index` variant such as `Expr "[" Expr "]"` to make `-a[i]` negate the
indexed value when negation has a lower level. The level also applies when
the token is inside a separate type, such as `Call(Box<Expr>, Arguments)` or
`Sum(Box<Expr>, SumOperator, Box<Expr>)`. An optional or repeated part, such as
the `Option<()>` for `not` in `a not in b`, does not change the level of the
rule around it.

A rule that ends with an optional or repeated part can compete with itself, as
in `if a then if b then c else d`. `prec_right` keeps the `else` with the inner
`if`. With `prec_left` or `prec` the choice stays open.

Put the attribute on the rule that holds the operands, not on the operator.
All operators in one `SumOperator` enum share the level of `Sum`. If `*` must
bind before `+`, give it its own variant, such as `Product`, with a higher
level.

A rule without a level has none, even when another rule ranks the same
token. When one rule can end and the other can go on, give a level to both. A
level on one of them alone leaves the choice open. When both rules can end at
the same token, a rule without a level counts as level 0, so a positive level
on the other rule chooses it.

`build.rs` prints a Cargo warning when two rules can claim the same operand
and no level decides between them. Without the `glr` feature the later
operator takes that operand, so `a - b - c` becomes `a - (b - c)`. It also
warns about a level on a rule that is only a token.

## Find conflicts

A conflict is a place where the next token does not decide which rule
applies. Without the `glr` feature the parser follows one rule there, so it
can reject valid input. `build.rs` prints a Cargo warning for the first
conflict. It stays quiet when the crate enables `glr` on its `adze`
dependency, because GLR follows every rule.

List every conflict, with or without `glr`:

```bash
adze stats src/lib.rs
```

A list field followed by an optional separator gives output such as:

```text
Conflicts: 2 (each line below can cover several)
  empty `Next+?` in `Table` can end, or `Table` can go on, at `,`
  `Next+` in `Table` can end or go on, at `,`
```

`Next+` is a `Vec<Next>` field and `?` marks an optional part. A variant
appears as `Expr_Sub`, or as `Expr: Expr "-" Expr` when it has no rule of
its own. Rewrite the rules so that the next token decides, add a level, or
enable `glr`.

A level removes a conflict from this list by choosing one rule. If that is
the wrong rule, the parser still rejects valid input. Test an input for each
rule that was listed.

### A list followed by an optional part

A block that can end with a value, as in `{ let a = 1; a + 2 }`, is easy to
write as a struct with a `Vec<Stmt>` and an `Option<Box<Expr>>`. When a
statement can start like an expression, that struct has two conflicts. The
parser has to know at the first token of an empty list, and again after each
statement, whether another statement follows. `adze stats` prints:

```text
empty `Stmt+?` in `Block` can end, or `Block` can go on, at `(` `[` `true` `false` and 11 more
`Stmt+` in `Block` can end or go on, at `(` `[` `true` `false` and 11 more
```

Write the block without statements as a form of its own, and require at least
one statement in the other form:

```rust
pub enum Body {
    Value(Box<Expr>),
    Stmts(
        #[adze::repeat(non_empty = true)] Vec<Stmt>,
        Option<Box<Expr>>,
    ),
}
```

`Option<Body>` between the braces then accepts `{}`, a value, statements, and
statements with a value, without `glr`. Keep the list in one variant. Two
variants that both start with a `Vec<Stmt>` conflict with each other, because
each list has rules of its own. The
[block grammar](../../example/src/block_values.rs) is a complete example.

It also holds a lambda such as `|x| x + 1`. Its body is an enum of an
expression or a block. The level of the lambda belongs on the expression
variant of that enum as well, because the choice between ending the body and
reading `+` is made there.

### A name in front of a brace

In `if ready { }`, a language with record literals such as `Point { x: 1 }`
could also read `ready { }` as a record. No level can decide this for every
input. Either change the syntax, for example with parentheses around the
condition or a keyword in front of the literal, or enable `glr`. With `glr` the
parser follows both readings and keeps the one that fits the rest of the text.

## Check the grouping

Check the shape even when evaluation gives the same number for both
groupings. Add `tests/grouping.rs` to `calc`.

```rust
use calc::grammar::{self, Expr::*};

#[test]
fn addition_groups_to_the_left() {
    let expected = Add(Box::new(Number(1)), (), Box::new(Number(2)));
    let parsed = grammar::parse("1 + 2 + 3").unwrap();
    assert_eq!(parsed, Add(Box::new(expected), (), Box::new(Number(3))));
}
```

Run `cargo test --test grouping`. To see a failure, change the attribute
above `Add` to `#[adze::prec_right(1)]` and run the test again. The inner
`Add` moves to the right operand. Restore `prec_left(1)` before continuing.

## Repair a duplicate attribute

If two edits both set the level on `Add`, the generator reports a conflict.
For example, this pair is invalid even though both names are the same.

```rust
#[adze::prec_left(1)]
#[adze::prec_left(2)]
Add(Box<Expr>, #[adze::leaf(text = "+")] (), Box<Expr>),
```

From the checkout root, check the edited file without running the parser.

```sh
cargo run --locked -p adze-cli -- check calc/src/grammar.rs
```

The error includes `found: prec_left, prec_left`. Remove the second
attribute so addition stays below multiplication. To change the grouping,
replace the original attribute. Run the check again, then run `cargo test`
in `calc`. The check validates the grammar and the tests verify its behavior.

## Prefer one reading of ambiguous input

Levels remove a choice when the parser is generated. Some choices depend on
what follows. In `a * b;` the first name could start a pointer declaration
or a product. Score the reading you prefer with `#[adze::prec_dynamic(1)]`.

```rust
#[adze::language]
#[derive(Debug, PartialEq, Eq)]
pub enum Statement {
    Multiply(
        Value,
        #[adze::leaf(text = "*")] (),
        Value,
        #[adze::leaf(text = ";")] (),
    ),
    #[adze::prec_dynamic(1)]
    Declare(
        Name,
        #[adze::leaf(text = "*")] (),
        Name,
        #[adze::leaf(text = ";")] (),
    ),
}

pub struct Value {
    pub name: Name,
}
```

The GLR parser keeps both readings and selects the tree whose rules have the
highest total. A rule without a score counts as zero, and a negative score
makes a reading less likely. Scores run from -128 to 127. A rule can have
either a score or one of the level attributes. Error-free trees are still
preferred over recovered ones.

Give competing readings the same token type, as `Name` is here. Two fields that
each repeat a regular expression are separate tokens, and the lexer picks one
before scores apply.

Enable the `glr` feature. Without it the parser follows a single path and
ignores the score. The
[tests](../../runtime/tests/dynamic_precedence.rs) check a positive and a
negative score on the same input.

## Reject chained comparisons

A rule with an expression on each side of `<` can accept another comparison
as an operand. Plain `prec` assigns a level without forbidding that nesting.
To accept exactly one comparison between two names, make each side a
name token. Append this separate grammar and its test to `calc/src/lib.rs`,
keeping the existing arithmetic module and its re-export.

```rust
#[adze::grammar("comparison")]
pub mod comparison {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Comparison {
        #[adze::leaf(pattern = r"[a-z]+", transform = |s| s.to_owned())]
        pub left: String,
        #[adze::leaf(text = "<")]
        _less: (),
        #[adze::leaf(pattern = r"[a-z]+", transform = |s| s.to_owned())]
        pub right: String,
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _ws: (),
    }
}

#[test]
fn comparison_requires_two_names() {
    let pair = comparison::parse("x < y").unwrap();
    assert_eq!(pair.left, "x");
    assert_eq!(pair.right, "y");
    assert!(comparison::parse("x < y < z").is_err());
}
```

Run `cargo test --lib comparison_requires_two_names -- --exact` in `calc`.
The first case checks both names. The second checks that a second `<`
cannot produce a typed value. An editor can still inspect diagnostics on
a [syntax document](../reference/which-api-should-i-use.md).

For a language that *allows* multiple readings, inspect the selected tree
and any ambiguity summaries on the GLR path. See the
[GLR precedence guide](../../book/src/guide/glr-precedence-resolution.md)
and the [tested grammar shapes](../../runtime/tests/generated_grammar_matrix.rs).
