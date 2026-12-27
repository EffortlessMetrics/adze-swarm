# Symbol Normalization in adze

## Overview

Symbol normalization is a preprocessing step in the adze grammar pipeline.
It rewrites complex grammar symbols (`Optional`, `Repeat`, `RepeatOne`,
`Choice`, `Sequence`) into productions that only contain `Terminal`,
`NonTerminal`, `External`, and `Epsilon` symbols, which is the form the
FIRST/FOLLOW computation and LR item generation consume.

## How Normalization Works

`Grammar::try_normalize` rewrites rules in repeated passes until no
complex symbols remain. For example, expanding `Optional(Repeat(x))`
introduces a helper whose `Repeat(x)` is expanded on a later pass.

| Construct | Rewrite |
|---|---|
| `Optional(inner)` | One helper with productions `aux -> inner` and `aux -> ε` |
| `Repeat(inner)` | One helper with productions `aux -> aux inner` (left-recursive) and `aux -> ε` |
| `RepeatOne(inner)` | One helper with productions `aux -> aux inner` and `aux -> inner` |
| `Choice([a, b, ...])` | One helper with one production per alternative |
| `Sequence([a, b, ...])` | Flattened inline into the parent production; no helper rule |

The parent rule keeps its production slot. At the complex symbol's position,
`Optional`, `Repeat`, `RepeatOne`, and `Choice` become references to helper
nonterminals. `Sequence` flattens inline without allocating a helper.

Source rules keep their order in `Grammar::rules` and their dense `RuleId`s.
Helper rules are appended after them. A grammar with no declared start,
whose start is its first rule, therefore keeps that start. A `Choice` with
no alternatives has no helper rule to stand for it, so `try_normalize`
returns `GrammarError::EmptyChoice` and leaves the grammar unchanged. The
[source identity tests](../../ir/tests/normalize_source_identity_979.rs)
check both
([#979](https://github.com/EffortlessMetrics/adze-swarm/issues/979)).

### Helper symbol IDs

The allocator reserves `SymbolId(0)` for EOF and skips IDs occupied by
rules, nested RHS symbols, tokens, externals, grammar metadata, and retained
optional and repeat provenance. Its
search starts at the highest occupied ID plus 1000 and walks upward. When
that range is exhausted or starts beyond `u16::MAX`, it takes the lowest
free nonzero ID. A helper can therefore have a low ID. The
[allocation tests](../../ir/tests/normalize_helper_allocation_978.rs)
cover collisions, sparse IDs and exhaustion
([#978](https://github.com/EffortlessMetrics/adze-swarm/issues/978)).

### Rule names and production identity

Helper symbols do not receive entries in `Grammar::rule_names`. Each helper
alternative gets a fresh `ProductionId` above the largest slot used by an
existing rule. When a new slot would exceed `u16::MAX`, normalization
returns `GrammarError::ProductionSpaceExhausted`.

`RuleId` identifies a rule by its dense index in `Grammar::all_rules()`
order. Rules with compatible field and alias metadata may share a production
slot. The builder calls `refresh_production_ids()` to populate
`Grammar::production_ids` with a `RuleId -> ProductionId` entry for every
rule. Normalization rebuilds the same map after expansion. The
[production identity tests](../../ir/tests/production_identity_normalize_980.rs)
check fresh helper slots, map coverage and metadata sharing
([#980](https://github.com/EffortlessMetrics/adze-swarm/issues/980)).

### Positional fields and aliases

When `try_normalize` flattens a sequence, it tracks which output positions
came from each input position. For example, `[Sequence(a, b), c]` becomes
`[a, b, c]`. A field on `c` moves from index 1 to index 2. An alias on
the same child moves with it. The alias vector for the parent production
changes from `[None, Some("c")]` to `[None, None, Some("c")]`.

Metadata on the sequence itself has different behavior. A field on
`Sequence(a, b)` applies to both expanded children. An alias on that
sequence would need a single target, so `try_normalize` returns
`GrammarError::AliasOnExpandedSequence` and leaves the grammar unchanged.

The [field tests](../../ir/tests/normalize_field_origins_981.rs) and
[alias and field tests](../../ir/tests/compiler_integrity_1059_981.rs)
check these cases in normalized IR. Downstream field and alias behavior
is tracked in [#981](https://github.com/EffortlessMetrics/adze-swarm/issues/981).

## API Usage

Use `try_normalize(&mut self) -> Result<Vec<Rule>, GrammarError>` to
normalize a grammar in place. Success returns all normalized rules.
On failure the caller receives a typed error and the grammar is unchanged.
The legacy `normalize` method returns the rule vector on success and
panics on a normalization error.

```rust
use adze_ir::{Grammar, GrammarError, Rule};

fn normalized_rules(grammar: &mut Grammar) -> Result<Vec<Rule>, GrammarError> {
    grammar.try_normalize()
}
```

FIRST/FOLLOW entry points in `adze-glr-core`:

- `FirstFollowSets::compute(&Grammar)` clones the grammar and normalizes
  the clone; the caller's grammar is unchanged.
- `FirstFollowSets::compute_normalized(&mut Grammar)` normalizes the
  caller's grammar in place first.

Both return `Result<FirstFollowSets, GLRError>` and propagate errors from
normalization or set computation. To size its bitsets, FIRST/FOLLOW
converts the largest symbol ID to `usize` before adding two. This keeps
`SymbolId(u16::MAX)` representable in the sets
([#982](https://github.com/EffortlessMetrics/adze-swarm/issues/982)).

### Deeply nested grammar input

When you construct composite rules manually, pass them through
`Grammar::try_normalize` before `adze_tool::build_parser`. The LR table
builder indexes every alternative, including unused rules. A raw composite
there yields a `GLRError::ComplexSymbolsNotNormalized` cause. Keep epsilon
in its own alternative.

Analysis walks nested symbols iteratively. The helper calculation counts
the two copies of an item under `RepeatOne` before allocating IDs. If the
demand is too large you can edit the original grammar and retry.

For unusually deep input, explicitly release the original grammar even
when analysis fails. Ordinary Rust destruction still follows the nesting
of caller-owned boxes and vectors. Save the result of borrowed analysis,
call [`grammar.drop_iterative()`](../../ir/src/lib.rs), then propagate
the saved result. This also applies to the snapshot in `table.grammar`
if a hand-built grammar retains deeply nested field origins.

An optional debug artifact has an additional limit. The default JSON
reader accepts at most 127 nested objects and arrays. A retained repeat
item can exceed that limit even after the corresponding rule has been
flattened. With `BuildOptions::emit_artifacts` enabled, generation reports
the limit before writing `grammar.ir.json`, node types or parser source.
Simplify the field expression if you need that file. To generate just the
parser, set `emit_artifacts` to `false` (the default without
`ADZE_EMIT_ARTIFACTS`).

This is a compiler input path. It does not change the stack requirements
of formatting, generic serialization or extraction from a parsed tree.
See the [bounded-stack controls](../../tool/tests/nested_symbol_admission.rs).

### Idempotency

Normalization is idempotent: once no complex symbols remain, a second
call allocates no new helpers and returns the same rules. This is covered
by the `adze-ir` normalization suites.

## Testing

```bash
# Normalization behavior (adze-ir)
cargo test -p adze-ir normalize

# FIRST/FOLLOW integration (adze-glr-core)
cargo test -p adze-glr-core first_follow

# This page's accuracy contract
cargo test -p adze-ir --test normalization_doc_contract

# Admission, rollback and native parser preservation
cargo test --locked -p adze-tool --test nested_symbol_admission
```

## Error Handling

`Grammar::try_normalize` returns a `GrammarError` and leaves the grammar
unchanged on failure. For example, it returns `SymbolSpaceExhausted` when
a helper needs a symbol ID and none is free, or `AliasOnExpandedSequence`
when an alias targets a sequence that expands to two children. The legacy
`Grammar::normalize(&mut self) -> Vec<Rule>` calls `try_normalize` and
panics if it returns an error.

`try_normalize` also checks how each rule names its symbols. A rule owner
named as `Terminal`, or a token or external token named as `NonTerminal`,
returns `GrammarError::SymbolCategoryMismatch`. Table construction follows
the reference variant, so either form would otherwise build a parser that
cannot match the rule. A rule owner is the `lhs` of an actual rule; a key
in `Grammar::rules` with no such rule behind it does not count. An ID that
is both a token and a rule owner may be
named either way, and a reference to an undefined ID is left to
`Grammar::validate`. The
[category tests](../../ir/tests/normalize_reference_category_1059.rs) cover
these cases
([#1059](https://github.com/EffortlessMetrics/adze-swarm/issues/1059)).

`FirstFollowSets::compute(&Grammar)` and
`compute_normalized(&mut Grammar)` return typed `GLRError`s for
set-computation problems.

## Known limits

These are current behavior, each pinned by the
[limit tests](../../ir/tests/normalization_doc_contract.rs).

- **Undefined references pass.** `try_normalize` does not check that a
  referenced ID is defined. A rule naming an ID with no token, rule or
  external token behind it normalizes successfully; `Grammar::validate`
  reports it
  ([#1059](https://github.com/EffortlessMetrics/adze-swarm/issues/1059)).
- **`SymbolId(0)` is not refused as input.** Helpers never take the
  reserved EOF ID, but a grammar that already uses it as a rule owner
  normalizes successfully
  ([#1059](https://github.com/EffortlessMetrics/adze-swarm/issues/1059)).
- **`Epsilon` inside a longer right-hand side is kept.** Flattening
  `[Sequence(a, Epsilon), b]` gives `[a, Epsilon, b]`. Normalization
  succeeds, and LR table construction then refuses the rule with
  `GLRError::ComplexSymbolsNotNormalized`. Only a right-hand side that is
  exactly `[Epsilon]`, or empty, is an empty alternative.

## Performance Considerations

- `Optional`, `Repeat`, and `RepeatOne` each add two productions per
  helper. A `Choice` helper has one production per alternative.
- Nested rewrites can add more productions on later passes. `RepeatOne`
  copies its item into two alternatives, so a complex item can require
  expansion in both.
- Normalization runs at grammar-processing time, before parsing.

## Compatibility Notes

- A primitive RHS needs no rewrite and creates no helper. Normalization
  still refreshes the rule-to-production map.
- A successful rewrite alone does not validate every input symbol. See
  [Known limits](#known-limits).
- The positional metadata tests above inspect normalized IR. Equivalence of
  generated parsers requires separate evidence; a bounded comparison of
  original and normalized grammars is future work under
  [#984](https://github.com/EffortlessMetrics/adze-swarm/issues/984). For rules that share a
  production slot, [#1060](https://github.com/EffortlessMetrics/adze-swarm/issues/1060)
  tracks how parse tables and runtime consumers distinguish the rules.
- The [API inventory](../status/API_STABILITY.md) lists `Grammar::normalize`
  as Unstable and both FIRST/FOLLOW entry points above as Stable.
  [Support tiers](../status/SUPPORT_TIERS.md) describe the parser behavior
  covered by product tests.
