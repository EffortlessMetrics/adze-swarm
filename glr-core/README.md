# adze-glr-core

This crate is an internal part of [Adze](https://crates.io/crates/adze). To write
a parser, start with the `adze` crate.

`adze-glr-core` implements the GLR parser generation pipeline used by the core
`adze` toolchain. It provides conflict handling, table construction, and
supporting APIs for deterministic and non-deterministic parse processing.

## Assign input symbols before analysis

Declare a token or external before using input ID zero. Otherwise zero
denotes EOF in FOLLOW. When the grammar declares zero, FOLLOW uses its
last bit (`set.len() - 1`) for EOF and keeps bit zero for the input.
This index can exceed `u16::MAX`. The canonical table keeps EOF in
column zero, regardless of public grammar IDs. The v2 adapter reserves
**symbol** zero for EOF and rejects grammars that already use it.
Each rule owner needs a GOTO column separate from input columns,
including external scanner tokens. A token entry may still describe a
rule owner used only as a nonterminal, or name an external token.
Register each external scanner ID exactly once. The named grammar builder
reserves a separate ID for a scanner declaration shadowed by an explicit
rule, without changing scanner order or declaration names. Rule references
keep their original ID. An extra of the same name enables the scanner slot,
which gets a private kind in the symbol inventory. For handwritten IR,
`ExternalToken::kind_name` keeps the scanner declaration authoritative
even if its ID has an unrelated rule label. An unused empty rule bucket
keeps its ID through normalization without adding a GOTO column, node
type or typed wrapper. Only actual productions can supply a start or
satisfy a rule reference.

A terminal and external reference
that identify the same scanner input share a transition and keep both
alternatives. Extras need an existing input or rule, including wrapper
rules and terminals used only on the right-hand side.

`FirstFollowSets::compute_normalized` checks these boundaries before it
adds helper rules. Both LR table builders also check the supplied grammar.
FIRST/FOLLOW permits a forward reference to a nonterminal with no
declaration, which contributes no symbols to FIRST. Building either table
requires the corresponding rule.
For example, if a rule uses symbol 2 as a terminal while another rule
defines symbol 2, give the terminal a separate ID and update the reference.
Standalone IR normalization can preserve legacy IDs that cannot be used
as executable input symbols. Passing that structural check alone does not
qualify a grammar for table construction.

## Run focused tests

From the root of an Adze source checkout, use `serialization` for the
grammar-to-table round trip and `test-api` for driver properties.

```sh
cargo test -p adze-glr-core --features serialization --test e2e_table_build_v1
cargo test -p adze-glr-core --features test-api --test driver_property_tests
```

Enable both features for the detailed table fixtures. These tests check
what survives a round trip and how the decoder handles truncated input
and incompatible format versions.

```sh
cargo test -p adze-glr-core --features test-api,serialization --test serialization_roundtrip --test serialization_v2_comprehensive
```

`test-api` is for contributor tests only. Check each test binary's summary
for executed tests before relying on a green exit status.
