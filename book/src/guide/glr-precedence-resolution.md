# Operator precedence and GLR ambiguity

For `1 + 2 * 3`, two different trees make sense if the grammar gives both
operators the same unrestricted binary rule. One adds first and returns
`9`. The other multiplies first and returns `7`. Decide whether the language
specifies the grouping or whether a user needs to inspect both readings.

## Set the operator levels

Give each operator its own variant. In this grammar `Mul` has the higher
level, so it binds more tightly than `Add`. The `Box<Expr>` operands allow
nesting. Each `()` consumes an operator token. Named fields let tools find
the left and right operands in the syntax tree.

```rust
{{#include ../../../example/src/fielded_precedence_typed_cst_contract.rs}}
```

The outer variant for `1 + 2 * 3` is `Add`. Its left operand is `Number(1)`
and its right operand is `Mul`. This is the tree the
[generated grammar tests](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime/tests/generated_grammar_matrix.rs)
check. Run them from the root of the checkout.

```sh
cargo test --locked -p adze --features pure-rust --test generated_grammar_matrix
```

### Choose how ties group

Use one precedence attribute per operator variant. Different operators
can share the same level. For example, give `+` and `-` one level, then
give `*` and `/` a higher level. Precedence numbers are relative. Leaving
gaps lets you insert another level later.

| Desired interpretation | Attribute | Input | Expected grouping |
| --- | --- | --- | --- |
| Left associative | `#[adze::prec_left(1)]` | `1 + 2 + 3` | `(1 + 2) + 3` |
| Right associative | `#[adze::prec_right(1)]` | `2^3^4` | `2^(3^4)` |
| Level only | `#[adze::prec(1)]` | `x < y < z` | Depends on the grammar and selected parse |

The power example uses its own grammar. See
[grammar design patterns](grammar_patterns.md#associativity) for the
complete right-associative rule. When porting a Tree-sitter grammar,
`prec.left`, `prec.right` and `prec` correspond to these three attributes.
Each takes an integer literal. Use separate tests for mixed levels and
repeated uses of one operator. A sum of three numbers can have the same
value with the wrong tree.

### Rank indexing, calls and conditionals

The level applies to every token written in the variant, not only to the
last one. Give an `Index` variant such as `Expr "[" Expr "]"` the highest
level to read `-a[c]` as `-(a[c])`. Give a conditional such as
`Expr "?" Expr ":" Expr` a level below addition to read `a + b ? c : d` as
`(a + b) ? c : d`. The level also reaches a token inside a separate type,
such as [an argument list](https://github.com/EffortlessMetrics/adze-swarm/blob/main/example/src/nested_operator_precedence.rs). The
[postfix example](https://github.com/EffortlessMetrics/adze-swarm/blob/main/example/src/postfix_precedence.rs)
tests these groupings.

### Forbid a comparison chain

Suppose `<` should accept two names and nothing more. An operand of type
`Box<Expr>` allows another comparison anywhere that `Expr` is legal.
Giving this rule `#[adze::prec(1)]` can still leave both readings of
`x < y < z` available.

Restrict the operands themselves. For example, use a struct with a name
token on the left, the literal `<`, and a name token on the right. A richer
language can use arithmetic expressions on each side, provided those
expressions cannot expand to a bare comparison. The
[calculator walkthrough](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/how-to/handle-precedence.md#reject-chained-comparisons)
includes an executable grammar and tests for the accepted and rejected inputs.

## Inspect an intentional ambiguity

After recognizing `1 + 2` with `*` coming next, a parser can reduce the
addition now or shift `*` to keep building the right operand. A GLR parser
can keep competing actions when the grammar leaves this choice unresolved.
An input reaching that state may still have only one successful reading.

Use `grammar::parse_document(source)` to inspect a result. First check
`outcome()` and `diagnostics()` for syntax errors. The document's `tree()`
is the selected tree, and `ast::<Expr>()` extracts from it. With GLR
enabled, `ambiguities()` reports the sites the parser recorded. An empty
list describes this parse. It cannot prove that the entire grammar is
unambiguous.

Run the [conflict matrix](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime/tests/glr_conflict_matrix.rs)
with both features enabled. It checks the generated tables, the selected
trees and malformed input in three tests.

```sh
cargo test --locked -p adze --features pure-rust,glr --test glr_conflict_matrix
```

| Grammar and input | What to check |
| --- | --- |
| One binary rule, `1 + 2 + 3` | At least one ambiguity summary. Repeated parses select the same tree. |
| Separate precedence levels, `1+2*3` | No ambiguity summaries. Typed parsing and document extraction agree. |
| One binary rule, `1 + @` | The diagnostic document identifies a syntax problem. |

The [binary grammar](https://github.com/EffortlessMetrics/adze-swarm/blob/main/example/src/ambiguous_expr.rs)
deliberately leaves its operators unordered. Keep that choice if the
application needs the alternatives. See the
[ambiguity contract](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/specs/ADZE-SPEC-0007-glr-ambiguity-summary.md)
for what a summary contains.

## Troubleshoot an unexpected result

- **The build reports two attributes.** Keep one declaration. Changing
  `prec_left(1)` to `prec_right(1)` means replacing the existing line.
  Adding a second `prec_left` also causes a conflict.
- **The wrong operator is at the root.** Check both `1 + 2 * 3` and
  `1 * 2 + 3`. In both trees addition should be outermost.
- **The right operator is at the root but the nesting is wrong.** Test
  three operands with one operator and inspect the left and right branches.
- **A bad input produced a document.** Check the diagnostics before
  extracting a value. A document can describe recovered or failed syntax.
