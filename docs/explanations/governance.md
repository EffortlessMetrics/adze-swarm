# How Adze checks its own behavior

Changing a lexer or a parse table can break a grammar far away from the
change. Adze guards against that with ordinary Rust tests, a small ledger of
parser scenarios and a policy that picks the parser backend. This page
explains how they fit together and where to add a check.

## What decides that a behavior works

A test decides. [Support tiers](../status/SUPPORT_TIERS.md) list the
supported behaviors and the exact command that tests each one.
[SPEC_SYSTEM.md](../reference/SPEC_SYSTEM.md) explains how an accepted
specification states a requirement and names its evidence.

A scenario marked as implemented in a ledger isn't evidence by itself.

## The scenario ledger

[`adze-bdd-governance-core`](../../crates/bdd-governance-core/src/grid/mod.rs)
holds `GLR_CONFLICT_PRESERVATION_GRID`. It is a list of eight scenarios about
how the parser keeps and explores grammar conflicts. Each row has:

- a title, such as "Detect shift/reduce conflicts in ambiguous grammars"
- a link to the scenario text
- a status for the core crates and one for the runtime, either `Implemented`
  or `Deferred` with a reason

A person sets each status in the code. The crate can count the rows, print a
report and store the result in parse table metadata. Its tests check that
the counts, report and metadata agree. They don't run the scenarios.

## Backend policy

The same crate decides which parser a build can use. `ParserFeatureProfile`
records the enabled Cargo features. `ParserBackend::select` combines them
with one fact about the grammar: whether its table has conflicts.

For a conflicted grammar in a pure-Rust build without `glr`, this helper panics
with a message that names the feature to enable. `select_contract` returns the
same outcome without a panic.

Generated parsers don't use this helper to choose. Without `glr`, they run the
deterministic LR parser for every table, including a conflicted one. See
[parser engine ownership](../reference/parser-engine-ownership.md) for their
rules. Tests in
[`tests/governance`](../../tests/governance/tests/governance_integration.rs)
cover the policy and the metadata together.

## Feature files

[`glr_runtime_integration.feature`](../../tests/features/glr_runtime_integration.feature)
describes parser behavior in Gherkin. It is the only `.feature` file in the
repository. The `feature_scenarios` test in `runtime/tests` runs every scenario
against generated parsers. Scenarios tagged `@glr` need that feature, and
`@no-glr` ones need it off. A step the test does not know fails it, so add the
step there when you write a new one.

```bash
cargo test --locked -p adze --test feature_scenarios
cargo test --locked -p adze --features glr --test feature_scenarios
```

Comparisons with Tree-sitter exist for specific areas. The
[support tiers](../status/SUPPORT_TIERS.md) say which ones have a test. No
check compares every scenario on every backend.

## Add a check for a bug

1. Write a Rust test that fails because of the bug. Put it in the crate that
   owns the behavior.
2. Fix the bug and run that test.
3. If the bug is about keeping a GLR conflict, see whether a ledger row
   describes it. Change the row only if its status changed.
4. If the fix changes a supported claim, update the support tier and its
   command.

```bash
cargo test --locked -p adze-bdd-governance-core
cargo test --locked -p governance-integration-tests
```

[AGENTS.md](../../AGENTS.md) has the rules for choosing and recording tests.
