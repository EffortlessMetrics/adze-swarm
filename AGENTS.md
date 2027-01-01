# AGENTS.md — Adze

Instructions for autonomous AI agents (OpenAI Codex, etc.) working on this repository.

## Operating Repo

Active swarm implementation, CI, source-hygiene, and productization work targets
`EffortlessMetrics/adze-swarm`.

Public `EffortlessMetrics/adze` remains the release, publishing, and external
contribution intake surface. Do not open new swarm work against public `adze`
or `adze-dev` unless the user explicitly asks for a public-repo promotion or
sync.

For the durable repo-boundary and release-candidate workflow, read
`docs/reference/adze-swarm-operating-model.md`.


## Current execution contract

This is the canonical agent entrypoint; `CLAUDE.md` points here. Read this file,
`docs/reference/SPEC_SYSTEM.md`, the operating model, the current owning issue
and related PRs, then the linked accepted spec/ADR before changing a seam.

GitHub #853 defines the selected **0.10.0** product endpoint. #617 holds research;
#915–#920 own the current-v2 governance migration; #1029 owns these instructions.
GitHub issues/PRs hold live work. Accepted ADZE requirements/specs hold behavior,
PR-local slices hold scope and owned/shared/forbidden seams, receipts hold
execution evidence, and support tiers hold public claims.

There is no authoritative repository-global active task and no checked-in
active-goal file. #920 retired that file and its checker. The `.adze/goals`
files are historical records and cannot authorize work, mutation, proof,
support or release. Independent lanes proceed concurrently when their owned
seams do not overlap. Do not add a replacement singleton, and do not bypass
a check that is still enforced; record a concrete blocker for the affected
lane instead.

### Select, implement, review, continue

Refresh the live queue before opening or taking over work:

```bash
gh pr list --repo EffortlessMetrics/adze-swarm --state open
gh issue view 853 --repo EffortlessMetrics/adze-swarm
```

Read the selected issue, its current PR head and review findings. Reuse an
existing same-scope PR; do not create a competing branch. One coherent work item
belongs in each PR, but several independent PRs/workflows may progress at once.
Each writer has an isolated worktree and explicit seam ownership. Coordinate
shared compiler/runtime/CLI interfaces; waiting CI or a baseline worker does not
serialize unrelated useful work. Research answers a named question with a
bounded output; it is not a recurring permission request.

For behavior changes, follow the [slice guide](docs/reference/SPEC_SYSTEM.md#scope-a-change-with-an-implementation-slice).
Match the issue to a requirement and generation. Inspect the other slices with
`scripts/spec-system.sh explain '<qualified-id>'`. Compare the diff to owned,
shared and forbidden paths. Coordinate shared changes and run
`scripts/spec-system.sh` before claiming structural coverage. A passing graph
can still list outstanding behavior and evidence.

Use focused red/green tests, substantive review and repair before integration
qualification. A previous clean review never suppresses a new finding. Fix a
coherent defect in its owning PR, or link a separate durable owner. Do not change
an oracle merely because the implementation disagrees with it.

For [directed review](.agents/skills/adze-directed-review/SKILL.md), keep the
same reviewer in the active thread. Ask one question about the change, check
the answer against the source or a test and use it to choose the next question.
Carry the findings through repairs and recheck the final diff.

Use [Rust verification](.agents/skills/adze-rust-verification/SKILL.md) for
build and test questions and [release evidence](.agents/skills/adze-release-evidence/SKILL.md)
for package journeys. Continue in the same review thread. When a failure
reveals a reusable lesson, put the reproduction in a test or the
[verification guide](docs/reference/verification.md) and link it from the
relevant skill. Keep live run IDs and temporary worktree paths in receipts.

After each merge or checkpoint, reconcile the landed child acceptance and pick
the next eligible issue under #853. A session percentage, finished PR batch,
empty queue or green subset is not product completion. Stop for the selected
product acceptance being satisfied, Steven's pause, or concrete blockers covering
all useful remaining work. A blocked lane names the missing capability, decision,
interface or evidence while independent lanes continue.

### Proof and landing

#1025–#1028 own the requested lifecycle:

```text
focused local proof + review + repair
 -> exact source head H + revocable conditional landing authorization
 -> cheap trusted admission
 -> actual integration composition G qualified once
 -> protected landing M + cheap acceptance readback
```

H, a PR test-merge/check subject, G and M are different identities. New findings,
changed heads and revoked authorization invalidate eligibility. Successful G
fulfills the conditional landing decision without a routine second approval wait.

The [December 12, 2026 audit](https://github.com/EffortlessMetrics/adze-swarm/issues/1028)
records cheap non-draft PR admission and selected qualification on G. This
supersedes October's #1070 workaround. Check current effective protection,
workflow producers and authorization before acting. The audit leaves inherited
protection and revocation checks open. Never relax protection, manufacture
success or retire a required producer before its replacement works.

When another change lands during review, compare the actual merged tree with
both parents. For a shared workflow, verify that each parent's intended tests
still run. Recheck the merged commands and their failure paths, including
platform-specific steps. See [combined changes](docs/reference/verification.md#review-combined-changes).

Record source/build identity, features, full command, exit status and actual
selected/executed/ignored counts. Zero selected tests, an ignored-only run, absent
failure text, or a count of `test result:` lines is not executed proof. Record
unavailable commands and their exact effect on qualification; substitute checks
retain their actual scope. A source review or model cross-check is not a Rust run.

Cancel only explicitly owned process/run IDs after checking repository, workflow
identity, event and subject/ref. A repository-wide sweep based on workflow display
names is forbidden. Do not discard in-progress attempts before selecting the
current required check: an older success must not hide current pending/failing
work. Preserve actual group membership and current authorization; queue limits or
one PR number in a ref are not a membership oracle.

Clean only owned worktrees/caches after changes and receipts are retained. Never
delete another worker's uncommitted work or cancel an unknown owner's run.

### Generated status and policy

Run the named generator/checker; do not hand-edit generated status. New exceptions
need the relevant policy ledger's owner, reason, coverage, review date and required
expiry. Baseline generation proposes exceptions; it does not approve them. Keep
scope and evidence accurate rather than weakening a gate to obtain green.

## Project Overview

Adze is an AST-first grammar toolchain for Rust. It generates Tree-sitter parsers from Rust type annotations using a pure-Rust GLR implementation.

- **Language**: Rust 2024 edition
- **MSRV**: 1.95.0
- **Workspace/package scope**: derive from `Cargo.toml` and the release graph; do not treat the core proof list as the publish denominator.
- **Command runner**: `just` (see `justfile`)

## Setup

`rust-toolchain.toml` selects the toolchain. Verify the required tools are actually available before reporting a build or test receipt.

```bash
# Verify toolchain
rustc --version   # Should be >= 1.95.0
just --version    # Command runner

# System dependency (only needed for ts-bridge)
# apt install libtree-sitter-dev
```

## Essential Commands

### GitHub PR Gate

The required `adze-swarm` merge gates are:

```text
Rust Small Result
Product Proof Result
```

Check both aggregate contexts for `main`. Individual routed jobs are
implementation details. In the audited workflows drafts get no admission.
Ready PRs get formatting, detection and a canary dry run. The actual
`merge_group` runs routed Rust and Supported Proof, plus Linux and Windows
Product proof when selected. A green PR or a no-work decision proves no
runtime execution.

### Local Supported Proof

Use this when the selected supported-core proof obligation requires the aggregate:

```bash
just ci-supported
```

This runs formatting, clippy, and tests on the 7 core pipeline crates. It is
the local supported/product proof, not the `adze-swarm` branch-protection
context. Do not precede it with duplicate full core lint/test commands by habit.
Start with focused tests; retain all distinct selected obligations.

### Building

```bash
cargo build                # Build all workspace members
cargo build -p adze        # Build specific crate
just build                 # Build everything
```

### Testing

```bash
just test                  # Core lib tests (recommended)
cargo t2                   # All tests, 2 threads
cargo test -p <crate>      # Test specific crate
cargo test test_name       # Run specific test

# Snapshot testing
cargo insta review         # Review snapshot changes
just snap                  # Same as above

# Advanced
just matrix                # Feature matrix testing
just mutate                # Mutation testing (adze-ir default)
just mutate-all            # Mutation testing all crates
```

### Fast Iteration

For quick iteration during development, use:
```bash
just check-fast  # Fast check with minimal debug info
```

This uses the `dev-fast` profile which sacrifices some debug info for faster builds.

### Build Caching with sccache

For faster rebuilds, especially after `cargo clean`, use sccache:

```bash
# Install sccache
cargo install sccache

# Enable in your shell
export RUSTC_WRAPPER=sccache
```

Add to `~/.bashrc` or `~/.zshrc` for persistence:

```bash
export RUSTC_WRAPPER=sccache
```

sccache caches compiled artifacts, significantly reducing rebuild times. This is
still useful for the workspace, especially after
`cargo clean` or toolchain updates.

### Linting

```bash
just fmt                   # Check declared members via scripts/fmt-workspace.sh
just clippy                # Lint the four libraries selected in justfile with -D warnings
cargo fmt --all            # Auto-format
```

### MSRV Verification

```bash
just check-msrv            # Verify all Cargo.toml rust-version fields match
```

## Architecture

### Core Pipeline (8 crates — supported proof scope)

These are checked by `just ci-supported`:

| Crate | Path | Purpose |
|-------|------|---------|
| `adze` | `runtime/` | Main runtime library, `Extract` trait |
| `adze-macro` | `macro/` | Proc-macro attributes |
| `adze-tool` | `tool/` | Build-time code generation |
| `adze-common` | `common/` | Shared grammar expansion |
| `adze-ir` | `ir/` | Grammar IR with GLR support |
| `adze-glr-core` | `glr-core/` | GLR parser generation |
| `adze-tablegen` | `tablegen/` | Table compression, FFI generation |
| `adze-engine` | `engine/` | Parsing engine with Tree-sitter's C interface (experimental) |

### Other Layers

- [`runtime2/`](runtime2/) — Development-only proving ground. The supported runtime lives in [`runtime/`](runtime/).
- [`grammars/`](grammars/) — Python, JavaScript, Go, `python-simple`, `python-subset` and `test-vec-wrapper` grammars
- [`crates/`](crates/) — Support crates for [BDD governance](crates/bdd-governance-core/),
  [type operations](crates/common-type-ops-core/), [line and column offsets](crates/linecol-core/)
  and [parse table metadata](crates/parsetable-metadata/)
- [`tools/ts-bridge/`](tools/ts-bridge/) — Tree-sitter parse table extraction
- [`cli/`](cli/), [`lsp-generator/`](lsp-generator/), [`playground/`](playground/) and [`wasm-demo/`](wasm-demo/) — Developer tools
- [`golden-tests/`](golden-tests/) — Tree-sitter parity validation
- [`benchmarks/`](benchmarks/) — Criterion benchmarks
- [`glr-test-support/`](glr-test-support/) and [`tests/governance/`](tests/governance/) — Test helpers and governance integration tests

### Workspace Exclusions

The [workspace manifest](Cargo.toml) excludes [`runtime/fuzz`](runtime/fuzz/Cargo.toml),
[`tools/ts-bridge`](tools/ts-bridge/Cargo.toml), [`example`](example/Cargo.toml)
and [`engine/parity`](engine/parity/Cargo.toml).
Use `--manifest-path <path>/Cargo.toml` with the package's required features
to select one explicitly.

## Code Conventions

### Dependencies

Use shared versions from `[workspace.dependencies]` in the [root manifest](Cargo.toml).
For example, a workspace member can declare these dependencies.

```toml
[dependencies]
serde = { workspace = true }
thiserror = { workspace = true }
```

### Error Types

Library crates use `thiserror`:
```rust
#[derive(Debug, thiserror::Error)]
pub enum MyError {
    #[error("description: {0}")]
    Variant(String),
}
```

Application crates use `anyhow`.

### Workspace Lints

The [root manifest](Cargo.toml) defines these settings in `[workspace.lints.rust]`.
A member inherits them only if it sets `workspace = true` under `[lints]`.
Check the member manifest, crate attributes and command flags for effective levels.

- `unsafe_op_in_unsafe_fn = "deny"`
- `unused_must_use = "deny"`
- `missing_docs = "warn"`
- `unused_extern_crates = "deny"`

### Collections

- `rustc_hash::FxHashMap` in hot paths (parser tables, symbol lookups)
- `smallvec::SmallVec` for small stack-allocated collections
- `indexmap::IndexMap` when insertion order matters

### Testing Patterns

- Snapshots: `insta::assert_snapshot!()` — review with `cargo insta review`
- Property tests: `proptest` crate
- Feature-gated helpers: `#[cfg(feature = "test-api")]`
- Test naming: `test_<what>_<condition>_<expected>`
- Default test threads: 2 (`RUST_TEST_THREADS=2`)

## Verification and CI selection

Read `.github/workflows/`, `docs/ci/inventory.md`, and the current #1028 readback
for actual triggers and required contexts. A workflow catalogue is not an
instruction to run every lane. `docs/status/KNOWN_RED.md` records exclusions.

For each slice:

1. Run focused failing/passing tests with the required feature profile; verify
   nonzero selection. Run relevant formatting/lint checks.
2. Review the diff and repair findings. Recheck affected obligations after edits.
3. Run the selected aggregate only where required, without duplicating its work.
   Broad matrix, fuzz, coverage and performance campaigns need an explicit scope.
4. Review intentional snapshot changes against independently expected semantics.
5. Admit only the exact reviewed head through the current protected path. Retain
   integration and landing identities; reconcile the actual landed acceptance.

Keep build outputs separate across worktrees. Check Cargo target and build
directory overrides when an artifact disagrees with source. For changed test
helpers, include test targets in Clippy. The supported script uses
`--all-targets` across eight crates. For install evidence, check the CLI
and starter dependency sets separately and read the qualification verdict
even when the command exits successfully.

`--all-features` is not a substitute for separately advertised feature profiles.
Do not invalidate unaffected evidence merely because main moved; do refresh
proof whose source, dependencies, configuration or integration composition changed.

## Environment Variables

| Variable | Default | Purpose |
|----------|---------|---------|
| `RUST_TEST_THREADS` | `2` (Supported Proof: `4`) | Test thread concurrency |
| `RAYON_NUM_THREADS` | `4` | Rayon thread pool size |
| `CARGO_BUILD_JOBS` | `4` (most CI: `2`; Supported Proof: `4`) | Parallel build jobs |
| `TOKIO_WORKER_THREADS` | `2` | Tokio worker threads |
| `ADZE_EMIT_ARTIFACTS` | unset | Set `true` to output generated grammar files |
| `ADZE_LOG_PERFORMANCE` | unset | Enables GLR performance logging |

## Key Files

- `justfile` — Development recipes
- `rust-toolchain.toml` — Toolchain pinning
- `Cargo.toml` — Workspace membership and dependency definitions
- `.githooks/pre-commit` — Pre-commit checks (install via `.githooks/install.sh`)
- `docs/status/KNOWN_RED.md` — Intentional CI exclusions
- `scripts/test-matrix.sh` — Feature matrix testing
- `scripts/check-test-connectivity.sh` — Verify no tests are silently disabled
