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

`adze_glr_core::Driver` reads a conflicted table. It keeps a list of parse
stacks. Each stack has its own LR states, the forest nodes it has built and
its recovery cost.

For each token, the driver does this for every stack:

1. Apply the reductions that the token allows. Each reduction makes a new
   stack.
2. If the original stack can also shift the token, keep it too.
3. Shift the token on every stack that accepts it.
4. Drop the stacks that can't continue.

Take a grammar with `E → E + E` and no precedence. After reading `1 + 2` in
`1 + 2 + 3`, the next `+` can end the first sum or begin a nested one:

```text
reduce first:  E + 3      gives (1 + 2) + 3
shift first:   E + E + 3  gives 1 + (2 + 3)
```

Both stacks reach the end of the input, so both trees are complete.

The stacks are separate lists. They refer to forest nodes by number, so they
share the trees built before they split. The driver discards a stack only
when another has the same top state, the same top node and the same scanner
state. It doesn't yet join stacks that reach the same state with different
trees.

That makes heavy ambiguity expensive. The driver stops with an error above
`Driver::MAX_ACTIVE_STACKS`, which is 1,024. It also stops when reductions
repeat without reading a token. Both limits report an error in place of an
endless parse.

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

The parse forest records every complete tree as a root. Generated functions
return one of them. The choice compares, in order:

1. whether the tree contains an error
2. its recovery cost
3. its dynamic precedence
4. a fixed comparison of the tree structure

The last step makes the choice repeatable. It has no knowledge of what the
input means, so add precedence or change the grammar when the choice
matters.

Dynamic precedence has no effect in generated parsers today. Their tables are
[decoded without those scores](../reference/parser-engine-ownership.md), and
Rust grammars have no attribute to set one. It applies only to a table that
you build with `dynamic_prec_by_rule`.

`parse_document()` also summarizes the ambiguity it found.
See [how to handle precedence](../how-to/handle-precedence.md) and
[how to visualize GLR](../how-to/visualize-glr.md).

## Where to read the code

| Part | Source |
| --- | --- |
| Actions and tables | [`glr-core/src/parse_table.rs`](../../glr-core/src/parse_table.rs) |
| Precedence decisions | [`glr-core/src/automaton/precedence.rs`](../../glr-core/src/automaton/precedence.rs) |
| Driver, reductions and recovery | [`glr-core/src/driver.rs`](../../glr-core/src/driver.rs) |
| Forest nodes | [`glr-core/src/parse_forest.rs`](../../glr-core/src/parse_forest.rs) |

The crate also contains a graph-structured stack in `gss.rs`. The driver
doesn't use it.

For the original algorithm, see
[GLR parser](https://en.wikipedia.org/wiki/GLR_parser) on Wikipedia.
