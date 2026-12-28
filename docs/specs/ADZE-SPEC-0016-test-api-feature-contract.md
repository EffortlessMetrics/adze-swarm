# ADZE-SPEC-0016: test-api feature contract

Status: accepted
Owner: core/test
Created: 2026-06-22
Amended: 2026-12-27 (B2 to B4: the merge queue runs these tests, #879)
Linked proposal: ../proposals/ADZE-PROP-0001-0.9-contract-convergence.md
Linked ADRs:
Linked plan: ../../plans/0.9.0/implementation-plan.md
Linked issues: #771
Support-tier impact: ../status/SUPPORT_TIERS.md

## Problem

The `test-api` Cargo feature gates most integration tests in `glr-core/tests/`
(83 files on 2026-12-27). It is off by default, so a build with default
features compiles those files to nothing and reports `running 0 tests`. This
spec says what the feature is, and where its tests must run.

Until 2026-12-27 it kept them out of the supported proof. Only nightly runs
executed them, so a change could break them and merge. They take about a minute
to build and run, so the merge queue now includes them.

## Behavior

### B1. test-api is test infrastructure, not a published surface

The `test-api` feature exposes internal APIs for testing purposes (e.g.
`Driver`, `Forest`, `GSS` internals). It is **not** part of the stable public
API. Users should not depend on it.

### B2. The supported proof runs test-api tests

`just ci-supported` and the merge queue run the tests behind `test-api`, in the
`tests-features` part of `scripts/ci-supported.sh`. A failure blocks the merge.
`scripts/lib/feature-gated-tests.txt` lists the files, and a listed file that
executes no test fails too. This checks internals and adds no support claim.

### B3. test-api tests must run in nightly CI

The `core-tests.yml` nightly workflow must enable `test-api` when running
`glr-core` tests. It adds `perf-counters`, and the library tests with both.

### B4. Non-Goals

This spec does not:
- Require `test-api` to be a default feature (it should stay opt-in).
- Change the library's public API surface (`#[cfg(any(test, feature = "test-api"))]`
  guards are the correct pattern for test-only access to internals).

## Acceptance examples

| Scenario | Expected behavior |
|---|---|
| Developer runs `just ci-supported` | `test-api` tests ARE run, in the `tests-features` part |
| Nightly `core-tests.yml` runs | `test-api` tests ARE run |
| External user builds `adze-glr-core` | `test-api` is off; internal APIs are hidden |
| Test file has `#![cfg(feature = "test-api")]` | It compiles only when the feature is enabled |

## Test mapping

| Behavior | Proof |
|---|---|
| B1 (test-api is infra) | The feature is non-default; documented here |
| B2 (supported proof runs them) | `scripts/test_evaluate_required_result.py` checks the list and the runner |
| B3 (nightly runs them) | `core-tests.yml` includes `--features test-api` for glr-core |

## CI Proof

The supported gate (`Rust Small Result` + `Supported Proof`) runs `just ci-supported`,
which includes these tests. The nightly lane runs them with `perf-counters` as well.
