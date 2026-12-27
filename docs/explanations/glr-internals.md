# How GLR parsing works in Adze

A deterministic LR parser follows one path through its parse table. Some
grammars give the table two valid actions for the same state and token. A
GLR (generalized LR) parser follows both, and keeps every path that reaches
the end of the input.

This page explains the table, the parser that reads it and how one tree is
chosen. For what is supported, see the
[support tiers](../status/SUPPORT_TIERS.md). For which parser a generated
grammar uses, see [parser engine ownership](../reference/parser-engine-ownership.md).

## From grammar to table

`FirstFollowSets::compute` in `adze-glr-core` works on plain symbols:
terminals, nonterminals, external tokens and epsilon. Optional items,
repetitions, sequences and choices are first replaced by helper rules. The
function does this on a copy, so the grammar you pass in is unchanged. See
[symbol normalization](symbol-normalization.md) for the rules it creates.

`build_lr1_automaton` then builds the states and fills in the parse table.
Each cell holds a list of actions:

```rust,ignore
pub type ActionCell = Vec<Action>;

pub enum Action {
    Shift(StateId),
    Reduce(RuleId),
    Accept,
    Error,
    Recover,
    Fork(Vec<Action>),
}
```

An empty cell means that the token is not valid there. One action is an
ordinary LR step. Two or more actions, or a `Fork`, are a conflict.

## Precedence removes conflicts before parsing

Most operator conflicts never reach the parser. When a cell has a shift and
one reduction, the table builder compares the precedence of the token with
the precedence of the rule. The token gets its level from the rule that would
shift it:

| Comparison | Action kept |
| --- | --- |
| The token is stronger | Shift |
| The rule is stronger | Reduce |
| Equal, left associative | Reduce |
| Equal, right associative | Shift |
| Equal, no associativity | Both, as a conflict |
| Either side has no precedence | Both, as a conflict |

The losing action is removed from the table. With `*` stronger than `+`,
`1 + 2 * 3` has one path, not two paths of which one is preferred.

Reductions that compete with each other follow a different rule. Only their
levels matter, and a rule without precedence counts as level 0. The highest
level wins if every level is different. If any two are equal, all the
reductions stay, even when another one is stronger.

Reductions are compared first. When several remain and there is also a shift,
the table settles it only if the comparison above gives the same answer for
all of them.

## Follow more than one path

`adze_glr_core::Driver` reads a conflicted table. It keeps every live parse
stack in one graph. A path from the top of the graph to the bottom is one
stack.

For each token, the driver does this for every stack top:

1. Apply the reductions that the token allows. Each reduction leads to
   another top.
2. If the original top can also shift the token, keep it too.
3. Shift the token on every top that accepts it.
4. Drop the tops that can't continue.

Take a grammar with `E → E + E` and no precedence. After reading `1 + 2` in
`1 + 2 + 3`, the next `+` can end the first sum or begin a nested one:

```text
reduce first:  E + 3      gives (1 + 2) + 3
shift first:   E + E + 3  gives 1 + (2 + 3)
```

Both stacks reach the end of the input, so both trees are complete.

Stacks that reach the same state at the same position share one top, unless
their scanner states differ. The parser's next steps depend on nothing else,
so sharing loses no tree. Two ways to build the same symbol from the same
text become two alternatives of one forest node.

Ambiguity still costs time and memory. `E → E + E` parses about 180 operands
before it reaches a limit. The driver has two:

- `Driver::MAX_ACTIVE_STACKS`, 1,024 different tops at one position
- `Driver::MAX_SHARED_LINKS`, about a million extra links and alternatives
  in one parse, or 1,024 for each token of an input over 1,024 tokens

It also stops when reductions repeat without reading a token. Each limit
reports an error in place of an endless parse. See
[shared stacks and capacity](../reference/parser-engine-ownership.md#shared-stacks-and-capacity).

## Recover from an error

When no stack can use the next token, the driver tries to repair the input.
It first tries to insert a missing token, up to three times at one position.
If that doesn't help, it skips a character. Each repair adds to that stack's
cost. Stacks more than `Driver::RECOVERY_BEAM` above the lowest cost are
dropped.

Repairs appear in the forest as missing or error nodes.
[Diagnostics and recovery](../reference/diagnostics-and-recovery.md) covers
what `parse()` and `parse_document()` report for them.

## Choose one tree

The parse forest holds every complete tree. Trees that cover the same text
share a root and differ in the alternatives below it. Generated functions
return one tree. The choice compares, in order:

1. whether the tree contains an error
2. its recovery cost
3. its dynamic precedence
4. a fixed comparison of the tree structure

The last step makes the choice repeatable. It has no knowledge of what the
input means, so add precedence or change the grammar when the choice
matters.

Dynamic precedence is the total of the scores that `#[adze::prec_dynamic(n)]`
gives to the rules in a tree. It needs the `glr` feature. See
[how to score a rule](../how-to/handle-precedence.md#prefer-one-reading-of-ambiguous-input).

`parse_document()` also summarizes the ambiguity it found.
See [how to handle precedence](../how-to/handle-precedence.md) and
[how to visualize GLR](../how-to/visualize-glr.md).

## Where to read the code

| Part | Source |
| --- | --- |
| Actions and tables | [`glr-core/src/parse_table.rs`](../../glr-core/src/parse_table.rs) |
| Precedence decisions | [`glr-core/src/automaton/precedence.rs`](../../glr-core/src/automaton/precedence.rs) |
| Driver, reductions and recovery | [`glr-core/src/driver.rs`](../../glr-core/src/driver.rs) |
| Shared stacks | [`glr-core/src/driver/graph.rs`](../../glr-core/src/driver/graph.rs) |
| Forest nodes | [`glr-core/src/parse_forest.rs`](../../glr-core/src/parse_forest.rs) |

The crate also contains an older graph-structured stack in `gss.rs`. The driver
doesn't use it.

For the original algorithm, see
[GLR parser](https://en.wikipedia.org/wiki/GLR_parser) on Wikipedia.
