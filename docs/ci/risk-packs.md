# CI risk packs

Risk packs are the bridge between "what changed" and "what to verify". Each
pack names a surface (parser, tablegen, grammar/golden, governance,
concurrency owner modules, wasm, performance, manifest/release) and lists the lanes that
should run when that surface is touched.

## File

`policy/ci-risk-packs.toml`

## Pack fields

| Field | Required | Notes |
| --- | --- | --- |
| `description` | yes | one-line surface description |
| `paths` | yes | glob list of file paths that imply this pack |
| `keywords` | no | substring matches against changed file paths/names |
| `lanes` | yes | lane IDs added to the estimate when the pack matches |
| `deep_lanes` | yes | additional lane IDs for a matching pack when `full-ci` is present |
| `labels` | yes | labels that opt into this pack regardless of paths |

## How packs are selected

PR Plan selects a pack when any of the following is true:

1. a changed file matches `paths` for the pack,
2. a changed file's name contains any `keywords`,
3. a PR label matches one of `labels`.

A PR can match multiple packs. The planner counts each selected lane once,
including its default lanes. A pack-specific label such as `ci:golden`
selects the matching pack. Adding `full-ci` also includes the `deep_lanes`
of matched packs.

To isolate the effect of a label, compare the same commit to itself.
`cargo xtask ci-plan --base HEAD --labels ci:golden` selects the
`grammar_golden` pack and adds `golden-tests` to the forecast. Inspect
`selection` in `target/ci/ci-plan.json` for the lanes and their reasons.

## Why packs and not directories

The same directory can serve multiple intents — `crates/parser-*` is
parser surface, `crates/governance-*` is governance surface, but both
live under `crates/`. Risk packs let routing follow product semantics
rather than filesystem layout.

## Where packs are read

| Reader | Behavior |
| --- | --- |
| `cargo xtask ci-plan` (rollout PR 09) | reads `ci-risk-packs.toml` directly |
| `scripts/ci/pr-plan.py` | approximates the packs for the Python fallback |

Rollout PRs 10–14 described workflow routing. The
[planner](./pr-plan.md) forecasts lanes. Each workflow's triggers and
conditions determine which jobs actually run.

## Updating packs

When adding a new product surface (a new support crate, a new grammar
implementation, a new runtime layer), add a pack first, then route the
relevant lanes to it. The PR for the new surface should include the pack
update; the rollout plan in `docs/ci/adze-rollout-plan.md` describes the
lifecycle.
