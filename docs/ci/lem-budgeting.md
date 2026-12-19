# LEM budgeting

## Definition

```
LEM = wall-clock job minutes × runner multiplier
```

LEM is the unit of CI cost we report. It is intentionally coarse: a single,
linear number that any reviewer can compare against the budget bands.

## Runner multipliers

| Runner | Multiplier | Notes |
| --- | --- | --- |
| `ubuntu-latest` / `ubuntu-22.04` | 1.0 | the unit |
| `windows-latest` | 2.0 | doubles every minute |
| `macos-latest` | 10.0 | use sparingly, rarely on PR |
| docker build farm | 6.0 | only when truly required |
| external AI review | 4.0 | external service multiplier |

Multipliers live in `policy/ci-lane-whitelist.toml` under `[runner_multipliers]`.

## Budget bands

| Band | LEM | PR behavior |
| --- | --- | --- |
| ordinary | 0–35 | green; preferred default <25 |
| elevated | 36–75 | warning; reviewer should see why |
| high | 76–125 | warning, label-ack expected |
| over ceiling | >125 | warning by default, optional hard enforcement |

Budget bands live in `policy/ci-lane-whitelist.toml` under `[budget]`.

## Estimation

Run `cargo xtask ci-plan` to preview the cost of committed changes.
For each selected lane, the planner multiplies `base_lem` by its runner
multiplier and rounds to the nearest integer. It sums those values in
`budget.estimated_lem` in `target/ci/ci-plan.json`.

The current estimate is static. The deferred
[learned estimates proposal](./learned-estimates.md) would use durations
from `target/ci/ci-actuals.json` in the following model.

```
estimate = max(static_floor, p50_recent_actual × 1.15)
warning  = p90_recent_actual
hard     = p95_recent_actual
```

The proposal keeps a static fallback. Raising the hard ceiling requires an
explicit policy update.

## Soft enforcement

`cargo xtask ci-plan` records budget warnings in `target/ci/ci-plan.json`
and in the optional GitHub step summary. The Python fallback reports the
estimated band and omits the budget warning list.

| Band | Behavior |
| --- | --- |
| ordinary | no warning |
| elevated | warning unless `ci-budget-ack` is present |
| high | warning suggesting `ci-budget-ack` |
| over-ceiling | warning unless `ci-budget-override` or `full-ci` is present |

For an opt-in check, run `cargo xtask ci-plan --enforce-hard-ceiling`.
An over-ceiling estimate then exits non-zero unless `full-ci` or
`ci-budget-override` is present. The [PR Plan workflow](./pr-plan.md)
leaves this flag off. Rollout PR 17 described a separate, deferred change
to branch protection.

## Ack and override labels

The rollout's labels express intended checks. Actual job selection depends
on each workflow's triggers and conditions.

| Label | Forecast or intended effect |
| --- | --- |
| `ci-budget-ack` | suppress the elevated warning and leave the high warning visible |
| `ci-budget-override` | allow >125 LEM |
| `full-ci` | include matched packs' deep lanes and the OS matrix in the forecast, with a budget override |
| `ci:perf` / `ci:golden` / `ci:microcrate` / `ci:concurrency` | risk-pack opt-in |
| `platform-matrix` | run full OS/toolchain matrix |
| `fuzz` | run fuzz runtime on this PR |
| `coverage` | run coverage instrumentation |
| `wasm` | run wasm-check |
| `security-audit` | run security audit on this PR |
| `release-check` | run release-gate verification |

See `docs/ci/labels.md` for the full label vocabulary.

## What LEM is not

LEM is not dollars. It is a proxy for dollars that is stable across runner
price changes and across self-hosted vs cloud. To convert, multiply by the
operator's effective per-minute Linux cost.
