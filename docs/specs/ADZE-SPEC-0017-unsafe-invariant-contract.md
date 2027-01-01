# ADZE-SPEC-0017: unsafe invariant contract

Status: accepted
Owner: runtime/safety
Created: 2026-06-22
Linked proposal: ../proposals/ADZE-PROP-0001-0.9-contract-convergence.md
Linked ADRs: ../adr/0001-arena-allocator-for-parse-trees.md
Linked plan: ../../plans/0.9.0/implementation-plan.md
Linked issues: #774
Support-tier impact: ../status/SUPPORT_TIERS.md
Policy impact: ../../docs/ci/unsafe-review.md, ../../policy/clippy-lints.toml

## Problem

`runtime/src/` contains 238 `unsafe` occurrences across 27 files. The workspace
lint `unsafe_op_in_unsafe_fn = "deny"` catches unsafe-inside-unsafe-fn but does
not audit raw `unsafe { }` blocks or require safety documentation.

Several `unsafe` blocks carry `TODO(safety)` markers indicating documented but
unverified invariants. The `ffi.rs:132` double-free TODO was resolved in #819
(the existing guard was correct); this spec governs the broader contract.

## Behavior

### B1. Every unsafe block must have a SAFETY comment

Every `unsafe { }` block and `unsafe fn` in the supported crates (`runtime`,
`macro`, `tool`, `common`, `ir`, `glr-core`, `tablegen`, `engine`) must carry a `// SAFETY:`
comment documenting why the operation is sound. The comment must state the
invariant that makes the operation safe (e.g. "pointer was created by
`Box::into_raw`", "index is bounds-checked above").

### B2. TODO(safety) markers must be resolved or tracked

Any `TODO(safety)` marker in `unsafe` code must either:
1. Be resolved (the invariant is verified, the TODO removed), OR
2. Be tracked as a GitHub issue with the `security` label and a `review_after`
   date in the issue body.

Untracked `TODO(safety)` markers are a spec violation.

### B3. No new unsafe without a witness

New `unsafe` blocks added to supported crates must include a test that exercises
the unsafe path (a "witness"). The witness can be a unit test, integration test,
or Miri run. The `docs/ci/unsafe-review.md` policy defines the witness card
format.

### B4. Non-Goals

This spec does not:
- Require elimination of all `unsafe` (some is necessary for FFI, arena
  allocation, performance).
- Require Miri on every PR (Miri is a nightly/advisory witness, not a gate).
- Change the `unsafe_op_in_unsafe_fn = "deny"` lint (that stays).

## Normative Requirements

```toml cargo-allow-requirements
schema_version = "1.0"

[[requirement]]
id = "arena-node-lifetime"
generation = 1
status = "accepted"
statement = "For trees returned by parser_v4::Parser::parse, an arena node and its borrowed metadata refer to the same live parse. They expose the selected symbol, ordered children and half-open byte range. Reusing a slot must not expose metadata from an earlier tree."
claim_class = "runtime_behavior"

[[requirement]]
id = "bridge-tree-ownership"
generation = 1
status = "accepted"
statement = "A tree converted from a forest owns its backing storage independently of the producer thread. Neither root nor handle lookup may return a node that outlives the tree borrow."
claim_class = "runtime_behavior"

[[requirement]]
id = "fallback-tree-borrows"
generation = 1
status = "accepted"
statement = "With all backend features disabled, the runtime library builds without development dependencies. Compatibility nodes, cursors and iterated children borrow their tree. Walks start at the supplied node and visit children in source order. No returned handle may outlive the tree."
claim_class = "runtime_behavior"
```

For `parser_v4::Parser::parse`, the owned `ParseNode` tree supplies
these values. If an offset does not fit the view's `u32` representation, the
conversion must fail. The view does not promise named-node flags, per-node
recovery flags or field IDs. Handles are local to the current tree.

Run `cargo test --locked -p adze --features pure-rust --test node_api_tests -- arena_`
for multibyte input and parser reuse. Run
`cargo test --locked -p adze --features pure-rust --lib -- arena_copy`
for deep trees and, on 64-bit targets, the offset boundary.

The experimental forest bridge copies the symbol and ordered children of
the first alternative at each node. Conversion retains no source spans.
Exercise the ownership boundary with
`cargo test --locked -p adze --test tree_bridge_comprehensive -- converted_tree_`
and `cargo test --locked -p adze --doc -- forest_to_v4_tree`. The second
command includes examples that the compiler must reject.

## Acceptance examples

| Scenario | Expected |
|---|---|
| PR adds `unsafe { Box::from_raw(ptr) }` without SAFETY comment | clippy/review blocks it |
| Existing `unsafe` block has `TODO(safety)` with no tracking issue | spec violation; file an issue |
| `unsafe fn` in FFI has `# Safety` doc section | compliant |
| New `unsafe` in `pure_parser.rs` has a unit test witness | compliant |

## Test mapping

| Behavior | Proof |
|---|---|
| B1 (SAFETY comments) | `grep -rn 'unsafe' runtime/src --include='*.rs' \| grep -v '// SAFETY:' \| wc -l` approaches 0 (staged) |
| B2 (TODO tracking) | All `TODO(safety)` markers have linked issues |
| B3 (witnesses) | New unsafe paths have test coverage |

Check the [library without backend features](../status/api-snapshot/README.md#compare-the-six-profiles)
separately. Run `cargo test --locked -p adze --lib -- tree_sitter_compat::tests::`
to exercise the same module with nested nodes, extras and two successive
parses. In a consumer with default features disabled, returning a root,
cursor or iterated child from a locally owned tree must fail to compile.

## Implementation mapping

The fix is a staged campaign:
1. **Phase 1** (done): resolve the `ffi.rs:132` double-free TODO (#819).
2. **Phase 2**: add SAFETY comments to the remaining ~238 unsafe blocks in
   `runtime/src/`, split per hotspot (pure_parser, parser, ffi, decoder).
3. **Phase 3**: revive the `policy/unsafe-review*.toml` ledgers that
   `docs/ci/unsafe-review.md` references but don't exist yet.
4. **Phase 4**: consider promoting `clippy::missing_safety_doc` to warn in
   `policy/clippy-lints.toml`.

## CI Proof

The supported gate runs `cargo clippy -- -D warnings` which includes
`unsafe_op_in_unsafe_fn = "deny"`. Miri runs are advisory (nightly only).
