# Conformance receipt - cfg.nullable_first_follow.v1

- Receipt version: 1
- Schema version: 1
- Corpus digest (sha256, canonical corpus JSON): `c0e4a3302e230c06bde7ea64cfa4a581d3c258733bc1dc001cd920cb99761347`
- Expectation digest: `7323dc7046ed360c361fe1e1fe7c6757a17d8af2edee56043cff0699150f6553`
- Semantic digest: `52135f5db390a910e0da45c7b119321e7f55126e1e88d81cf6dd1994bbbf2313`
- Aggregate disposition: **agrees**
- Selected cases (13): single_terminal, direct_epsilon, nullable_prefix, nullable_suffix, fully_nullable_production, nullable_chain, left_recursion, mutual_recursion, repeated_occurrence, terminal_stopping, explicit_start_not_first_declared, unreachable_component, nonproductive_terminal_prefix

## Components

- corpus: {"commit": "d2791474733d8202fe74e2aee01c6a4903371f20", "obtained_via": "git -C <corpus checkout> rev-parse HEAD", "source": "conformance/cases/cfg.nullable_first_follow.v1/corpus.json"}
- python_reference: {"commit": "d2791474733d8202fe74e2aee01c6a4903371f20", "interpreter": "3.12.16", "interpreter_implementation": "CPython", "obtained_via": "git -C <python reference checkout> rev-parse HEAD", "obtained_via_interpreter": "platform.python_version()"}
- rust_candidate: {"build": "cargo build -p adze-glr-core --example conformance_sets (once, batched request)", "commit": "d2791474733d8202fe74e2aee01c6a4903371f20", "driver": "glr-core/examples/conformance_sets.rs", "obtained_via": "git -C <rust driver checkout> rev-parse HEAD"}
- engine/python: {"engine": "adze_reference", "interpreter": "3.12.16", "interpreter_implementation": "CPython", "package_parent": "python"}
- engine/rust: {"binary_sha256": "b6a73299486cc1f61968a7e9a1cbfcbf26de03d7eeeceea931c6855460f92463", "driver": "glr-core/examples/conformance_sets.rs", "engine": "adze-glr-core", "engine_version": "0.10.0"}

## Counts

- python: selected=13 executed=13 ok=13 failed=0 missing=0
- rust: selected=13 executed=13 ok=13 failed=0 missing=0

## Per-case dispositions

| Case | Disposition | Engine statuses | Detail |
|---|---|---|---|
| single_terminal | agrees | python=ok, rust=ok |  |
| direct_epsilon | agrees | python=ok, rust=ok |  |
| nullable_prefix | agrees | python=ok, rust=ok |  |
| nullable_suffix | agrees | python=ok, rust=ok |  |
| fully_nullable_production | agrees | python=ok, rust=ok |  |
| nullable_chain | agrees | python=ok, rust=ok |  |
| left_recursion | agrees | python=ok, rust=ok |  |
| mutual_recursion | agrees | python=ok, rust=ok |  |
| repeated_occurrence | agrees | python=ok, rust=ok |  |
| terminal_stopping | agrees | python=ok, rust=ok |  |
| explicit_start_not_first_declared | agrees | python=ok, rust=ok |  |
| unreachable_component | agrees | python=ok, rust=ok |  |
| nonproductive_terminal_prefix | agrees | python=ok, rust=ok |  |
