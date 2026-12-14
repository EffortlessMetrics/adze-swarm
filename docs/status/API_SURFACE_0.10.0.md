# Public API surface and compatibility inventory — 0.10.0

Status: lane receipt for #1072 / #871 (public API denominator and downstream
compatibility). Base source: `09569d90` (rebased from `955319ce`; the profile
baseline still matches at the rebased head). This is a **0.10.0 pre-1.0 facade freeze**, not a
1.0 permanence promise.

This document records current reachability. It does not promote anything to
Stable, and it does not replace `docs/status/API_STABILITY.md` (stability
labels), `docs/status/SUPPORT_TIERS.md` (product claims) or
`docs/status/ACCEPTANCE_LEDGER_0.10.0.md`. Where those disagree with this
inventory, the disagreement is stated rather than resolved here.

## 1. Method

### 1.1 Tool and selection

* Profile snapshots: the repository's own compiler-based extractor,
  `cargo xtask api-snapshot` (`xtask/src/api_snapshot.rs`), which runs
  `cargo +nightly rustdoc -p adze --lib <profile args> -- -Z unstable-options
  --output-format json` and walks reachable items from the crate root.
* Whole-release-package denominator: `cargo public-api --simplified` per
  package, whose rustdoc-JSON index was then walked with the same rule set
  (module children → named and glob re-exports → definition sites).
  `cargo public-api 0.50.1`, nightly `rustc 1.102.0-nightly (3ef0c22cd
  2026-11-11)`, rustdoc `format_version` 61.
* Package list comes from `policy/release-graph.toml` (`selection =
  "ledger-published"`), not from the seven-crate core-proof list.

### 1.2 What is counted

Counted: modules, structs, enums, unions, traits, type aliases, free
functions, constants, statics, macros, public struct fields, enum variants,
and public re-export paths. A re-exported item is counted twice: once at its
definition site and once as the path a user can name. Re-export counts are
shown separately in the table so the two are never confused.

Not counted: foreign/crate-external `impl` blocks (including derived and
auto-trait impls). Inherent and trait-item signatures are covered by the `adze`
profile snapshots (`assoc_const`/associated-item lines), not by the
release-wide table.

### 1.3 Known scope limit: `#[doc(hidden)]`

Rustdoc omits `#[doc(hidden)]` items unless `--document-hidden-items` is
passed, and neither `xtask api-snapshot` nor the `cargo public-api` run passes
it. Therefore:

* reachable-but-hidden macro glue is **absent** from every snapshot baseline;
* the denominator below is the *documented* reachable surface, not every
  reachable path.

Measured `doc(hidden)` attributes in release-crate sources: `adze-glr-core` 21,
`adze-ir` 2, `adze` 1, all others 0 (24 total). `API_STABILITY.md` documents
several of those `adze-glr-core` hidden re-exports as accessible Internal
surface; they are not in the snapshot, so hidden-line churn is currently
invisible to review. See finding F2.

## 2. `adze` profile snapshots

### 2.1 New baseline: `tree-sitter-standard`

The sixth and previously blocked profile now extracts. Receipt:

```text
$ cargo xtask api-snapshot --profile tree-sitter-standard
api-snapshot: wrote docs/status/api-snapshot/adze-tree-sitter-standard.json
  (profile tree-sitter-standard, 515 items)                         exit 0
$ cargo xtask api-snapshot --profile tree-sitter-standard --check
api-snapshot: profile tree-sitter-standard matches
  docs/status/api-snapshot/adze-tree-sitter-standard.json (515 items) exit 0
$ cargo check -p adze --no-default-features --features tree-sitter-standard
    Finished `dev` profile [unoptimized + debuginfo] target(s)         exit 0
```

The snapshot records `features = ["tree-sitter-standard"]` (i.e.
`--no-default-features --features tree-sitter-standard`), extractor
`cargo xtask api-snapshot (rustdoc-json); rustc 1.102.0-nightly (3ef0c22cd
2026-11-11)`, `format_version` 61. The stale blocker note in
`docs/status/api-snapshot/README.md` is replaced with this receipt.

### 2.2 All committed profiles

| Profile | Cargo selection | Items | Baseline |
|---|---|---|---|
| `default` | manifest default (`pure-rust`) | 784 | `adze-default.json` |
| `native-glr` | `--features glr` | 825 | `adze-native-glr.json` |
| `serialization` | `--features serialization` | 801 | `adze-serialization.json` |
| `ts-compat` | `--features ts-compat` | 796 | `adze-ts-compat.json` |
| `tree-sitter-standard` | `--no-default-features --features tree-sitter-standard` | **515** | `adze-tree-sitter-standard.json` |
| `tree-sitter-c2rust` | `--no-default-features --features tree-sitter-c2rust` | 508 | `adze-tree-sitter-c2rust.json` |

Six separated profiles now have a compiler-derived baseline. An all-features
run is still not a substitute for any of them.

### 2.3 `tree-sitter-standard` vs `tree-sitter-c2rust`

The two non-`pure-rust` baselines differ in 47 (standard-only) and 40
(c2rust-only) lines. Path-level comparison: 38 paths appear on both sides and
differ only in canonicalized payload (cfg'd variant/field details), and the
substantive path differences are the backend alias and external-scanner
module layout:

```text
standard only : reexport adze::tree_sitter -> tree_sitter_runtime_standard
                reexport adze::external_scanner_ffi::RustLexerAdapter -> cursor::RustLexerAdapter
                struct adze::external_scanner_ffi::cursor::RustLexerAdapter
c2rust only   : reexport adze::tree_sitter -> tree_sitter_runtime_c2rust
                struct adze::external_scanner_ffi::RustLexerAdapter
```

`adze::document` is absent from both non-`pure-rust` profiles (as expected:
the document substrate is `pure-rust`). This parity note is an observation,
not a claim that either backend profile is supported.

## 3. Release-package denominator

Each package is profiled with its own manifest default features; `adze` is
profiled with the manifest default `pure-rust` (its six per-profile baselines
are in §2). `adze-cli` publishes **no library target**, so it has no Rust item
denominator; its public surface is a CLI argument surface and is excluded
explicitly rather than counted as zero.

| Package | Items | Intended | Experimental | Compat | Accidental | of which re-exports |
|---|---:|---:|---:|---:|---:|---:|
| `adze` | 705 | 114 | 257 | 65 | 269 | 160 |
| `adze-tool` | 119 | 50 | 45 | 0 | 24 | 18 |
| `adze-glr-core` | 128 | 115 | 8 | 0 | 5 | 30 |
| `adze-ir` | 133 | 133 | 0 | 0 | 0 | 23 |
| `adze-tablegen` | 163 | 96 | 1 | 0 | 66 | 21 |
| `adze-common` | 12 | 12 | 0 | 0 | 0 | 4 |
| `adze-common-type-ops-core` | 3 | 3 | 0 | 0 | 0 | 3 |
| `adze-linecol-core` | 1 | 1 | 0 | 0 | 0 | 1 |
| `adze-macro` | 12 | 12 | 0 | 0 | 0 | 0 |
| `adze-parsetable-metadata` | 18 | 18 | 0 | 0 | 0 | 2 |
| `adze-bdd-governance-core` | 91 | 91 | 0 | 0 | 0 | 49 |
| `adze-cli` | — | — | — | — | — | — (binary only) |
| **Total** | **1385** | **645** | **311** | **65** | **364** | **311** |

### 3.1 Class definitions (applied identically to every package)

| Class | Meaning |
|---|---|
| **Intended** | A deliberately published entry point an external user is expected to name: the package's documented contract, including deliberately published data structures of a contract crate. It may still carry `Unstable` in `API_STABILITY.md`. |
| **Experimental** | Deliberately reachable experimentation: modules documented `Experimental`, or gated behind an explicitly experimental/opt-in feature (`query`, `glr_*`, `decoder`, `document`, `grammar_json`, `parser_v4`, `simd_lexer`, `ts-compat`, `grammar_js`, `perf`, `external_scanner_v2`). |
| **Compat** | Paths kept so existing source keeps compiling: the deprecated `sealed` marker, the `parser` → `parser_v4` alias, `tree_sitter` backend aliases, and the `ffi` / `external_scanner_ffi` / `ts_format` ABI shims that macro-expanded code and C-shaped layouts depend on. |
| **Accidental** | Reachable because of crate split-up, macro glue or codegen plumbing, with no user contract claimed and no expected external caller. Includes build-pipeline internals of `adze-tablegen`/`adze-tool` and the `adze` parser-engine, allocator, lexer, scanner-plumbing, governance-counter and generated-schema modules. |

`Unstable` in `API_STABILITY.md` is **not** the same signal as *intended*. Most
accidental exposures are currently labelled `Unstable`; that label honest-cases
change, it does not assert a caller contract.

### 3.2 How the `adze` 705 split is derived

`adze` is the only package whose classification is materially arguable, so the
module-level decisions are recorded here (default-profile reachability):

* **Intended (114):** `errors`, the root-level facade items (`Extract`,
  `ExtractDefault`, `WithLeaf`, `WithTryLeaf`, `Spanned`, `SpanError`,
  `SpanErrorReason`, `SymbolId`), the `adze_macro` glob re-export, `visitor`,
  `linecol`, `error_recovery`, `error_reporting`, `external_scanner`,
  `scanners`, `scanner_registry`.
* **Experimental (257):** `query` (largest group), `document`, `glr_query`,
  `glr_forest`, `glr_incremental`, `pure_incremental`, `parser_v4`,
  `tree_bridge`, `decoder`, `grammar_json`, `simd_lexer`, plus the
  `glr_incremental` re-exports `Edit`, `GLRToken`, `IncrementalGLRParser`.
* **Compat (65):** `ffi`, `external_scanner_ffi`, `ts_format`, `tree_sitter`,
  `parser`, `sealed`, and `TSSymbol`.
* **Accidental (269):** `concurrency_caps` (largest group), `__private`,
  `generated_schema`, `generated_identity`, `glr_validation`, `glr_parser`,
  `glr_lexer`, `glr_tree_bridge`, `lex`, `lexer`, `arena_allocator`,
  `optimizations`, `parser_selection` (plus its root-level re-exported
  governance functions and `ParserBackend`/`ParserFeatureProfile`), `node`,
  `subtree`, `tree_node_data`, `field_tree`, `pool`, `stack_pool`.

`document` being *experimental* and not *intended* is the largest
current-vs-target divergence: #871 names `AdzeDocument` and node/document
handles as the 0.10.0 facade centrepiece, while its current documented
disposition is Experimental. That reclassification belongs to the
accompanying facade PR, not to this inventory.

### 3.3 0.10.0 target deltas implied by #871

Not applied here (no wholesale facade cleanup, see §5), listed so the
reclassification is reviewable:

1. `adze::document` and its document-backed `query`/`decoder` entry points move
   from *experimental* to *intended* once the document API is declared the
   supported projection path.
2. `adze` parser engines, allocators, pools, lexers and generated-schema
   modules (*accidental*, 269 items) either become private, become
   `#[doc(hidden)]`, or move under one explicit unstable namespace.
3. `ts_compat` stays a *compat* surface but must be documented as a scoped
   compatibility boundary, not as the primary facade.
4. `adze-tablegen` build-pipeline modules (66 items) stay public only while
   `adze-tool` and generated code name them; each needs a stated owner.
5. `adze-cli` gets a CLI-surface inventory (flags/subcommands) instead of a
   Rust item count.

## 4. Downstream compatibility witnesses

Two independent consumers are used. Neither is a new parallel starter.

### 4.1 `samples/downstream-demo` (existing isolated consumer)

Generated grammar from a real downstream crate (`#[adze::grammar]` +
`#[adze::language]` + `try_transform` leaf), `parse`, `parse_document`,
document diagnostics/source slices, `ts_compat` parser/tree, and a
hand-written open `Extract` implementation:

```text
$ cargo test -p downstream-demo
running 33 tests
test result: ok. 33 passed; 0 failed; 0 ignored                              exit 0
$ cargo run -p downstream-demo     # typed AST over "1 + 2 * 3"
```

### 4.2 `runtime/tests/w4_api_compat.rs` (new, 6 tests)

Added because three downstream capabilities had no checked witness: a fallible
`Extract::try_extract` override, a downstream `ExtractDefault` implementation,
and `WithTryLeaf`'s fallible transform path.

```text
$ cargo test -p adze --test w4_api_compat
running 6 tests
test test_downstream_try_extract_override_returns_structured_conversion_failure ... ok
test test_downstream_try_extract_override_leaves_infallible_extract_usable ... ok
test test_downstream_extract_without_override_keeps_ok_default ... ok
test test_downstream_extract_default_impl_is_usable ... ok
test test_downstream_with_try_leaf_transform_success_and_failure ... ok
test test_downstream_structured_error_accessors_are_public ... ok
test result: ok. 6 passed; 0 failed; 0 ignored                              exit 0
```

What it proves, from outside the crate: the fallible override point is
reachable and produces a structured `ParseErrorReason::ConversionFailed` with
the failing token's byte range; implementations that only write `extract`
inherit the `Ok` default (ADR-0008 evolution rule); `ExtractDefault` is
implementable; `WithTryLeaf` failure is an error rather than a panic at the
`try_extract` boundary; and `ParseError::byte_span` / `source_span` /
`display_with_source` are usable downstream. The file is `pure-rust` only
because constructing `ParsedNode` requires that backend; the standard-backend
node signature is covered by `runtime/tests/api_profile_inventory.rs`.

### 4.3 Caller-name shadowing — not satisfiable today

A standalone consumer outside the workspace (`w4-shadow`, own `[workspace]`,
own lockfile, path dependency on `adze`) was used to check whether macro
expansion survives caller-scope shadowing. Control build of the same grammar
with no shadowing compiles cleanly. Two realistic shadows fail. See F3.

## 5. Findings

### F1 — `tree-sitter-standard` extracts (resolved)

The profile pointed at by #1072 now builds and its compiler-derived baseline
is committed (515 items, `--check` clean). The previous `E0432: unresolved
import tree_sitter` blocker no longer reproduces at `955319ce`.

### F2 — the denominator omits `#[doc(hidden)]` macro glue (open, tooling)

`cargo rustdoc --output-format json` needs `--document-hidden-items` to emit
hidden items; the extractor does not pass it, so 24 `doc(hidden)` attributes
across the release crates (21 in `adze-glr-core`) are invisible to snapshots
and to this denominator. #1072's acceptance asks for "types named in public
signatures ... including doc-hidden macro dependencies".

Owner: `xtask/src/api_snapshot.rs` + the six baselines. The fix is one added
rustdoc flag, but it changes every committed baseline at once, so it belongs in
a dedicated PR that also decides which hidden paths are acceptable churn.
This lane corrects the misleading extractor doc comment and records the scope
limit; it does not regenerate baselines.

### F3 — generated code is not caller-name-hygienic (open, macro/codegen)

Two unqualified names in generated code resolve in the caller's scope:

1. `adze-macro` emits `-> Result<Self, ::adze::errors::ParseError>` for the
   `try_extract` impl of any grammar that uses a fallible leaf
   (`macro/src/expansion.rs`, the `(_, true)` match arms). With
   `type Result<T> = std::result::Result<T, String>;` in the caller and the
   usual `use super::*;` inside the grammar module:

   ```text
   error[E0107]: type alias takes 1 generic argument but 2 generic arguments were supplied
     --> src/lib.rs:6:1        # the #[adze::grammar(...)] attribute
   error[E0053]: method `try_extract` has an incompatible type for trait
      = note: expected signature `... -> Result<_, adze::errors::ParseError>`
            found signature    `... -> Result<_, std::string::String>`
   ```

2. `adze-macro` emits `-> core::result::Result<#root_type,
   Vec<::adze::errors::ParseError>>` for `parse` (unqualified `Vec`), and the
   `adze-tool` generated parser file also uses unqualified `Vec` (including
   `Vec::new`, indexing, `len`, `is_empty`). With `struct Vec;` in the caller
   and `use super::*;` in the grammar module the same crate produces 9 errors,
   starting with:

   ```text
   error[E0107]: struct takes 0 generic arguments but 1 generic argument was supplied
     --> .../out/grammar_w4_shadow_vec/parser_w4_shadow_vec.rs:319:5
   319 |     Vec<::adze::errors::ParseError>,
   ```

   `use anyhow::Result;` is the common real-world form of the first case;
   `Read`/`Write`-style trait imports do not help because the name is *used*,
   not imported, by the expansion.

Owner: `macro/src/expansion.rs` (emit `::core::result::Result`, `::std::vec::Vec`)
and the `adze-tool` parser template (qualify prelude names). Both are outside
this lane's file ownership; the reproducer lives in the task record and is
deliberately not committed as a failing test.

### F4 — `adze-cli` has no library denominator (open, bookkeeping)

`cargo public-api -p adze-cli` fails with `no library targets found in package
adze-cli`. The release graph still lists `adze-cli`, so "every release package
has an inventory" needs a CLI-surface inventory (subcommands/flags/exit codes)
rather than a Rust item snapshot. Counted as an explicit gap, not as zero items.

### F5 — no regression witness existed for the fallible entry points

Before this lane, `runtime/tests/extract_open_contract.rs` and the downstream
starter only exercised the infallible `extract` method; nothing outside `adze`
overrode `try_extract`, implemented `ExtractDefault`, or called
`WithTryLeaf::try_extract`. §4.2 closes those three gaps.

## 6. Deliberately not removed

No visibility was changed in this lane, and none of the following was
internalized or hidden. Reasons are per group:

* **`adze` accidental groups (269 items)** — `concurrency_caps`,
  `__private`, `generated_schema`, `generated_identity`, `glr_*` engines,
  `lex`/`lexer`, `arena_allocator`, `optimizations`, `parser_selection`,
  `pool`, `stack_pool`, `node`, `subtree`, `tree_node_data`, `field_tree`.
  Generated code and macro expansion name several of these across the crate
  boundary (`__private::extract_field*`, `__private::parse*`,
  `concurrency_caps` re-exports), and downstream usage outside this repository
  is not fully known. Hiding them requires a compatible replacement path first,
  which is the #871 facade PR, not this inventory.
* **`adze` compat group (65 items)** — `ffi`, `external_scanner_ffi`,
  `ts_format`, `tree_sitter` aliases, `parser`, `sealed`. `sealed` is
  deprecated but must survive until its announced pre-1.0 removal; the ABI
  shims are named by generated code and by `ts_compat` consumers.
* **`adze` experimental group (257 items)** — `query`, `document`,
  `glr_forest`, `glr_incremental`, `glr_query`, `parser_v4`, `decoder`,
  `tree_bridge`, `grammar_json`, `pure_incremental`, `simd_lexer`. Removing
  experimental access before the facade freeze would delete the only external
  access to work that #871 intends to promote.
* **`adze-tablegen` (66 accidental) and `adze-tool` (24 accidental)** —
  build-time codegen internals are public because the pipeline is split across
  `adze-tool`, `adze-tablegen`, generated `OUT_DIR` files and grammar crates'
  `build.rs`. They need a declared owner and a replacement path before any
  hiding.
* **`adze-glr-core` `#[doc(hidden)]` internals** — reachable, documented as
  Internal, and absent from snapshots (F2). Making them private is a separate
  decision that must not silently shrink the denominator further.
* **`adze-cli`** — publishing a binary remains correct; only its inventory
  method changes (F4).

## 7. Reproduction

```bash
# profile snapshot (this lane's new baseline)
cargo xtask api-snapshot --profile tree-sitter-standard
cargo xtask api-snapshot --profile tree-sitter-standard --check
cargo check -p adze --no-default-features --features tree-sitter-standard

# release-package denominator (per package, default features)
cargo public-api -p <release-package> --simplified

# downstream compatibility
cargo test -p downstream-demo
cargo run -p downstream-demo
cargo test -p adze --test w4_api_compat
cargo test -p adze --test api_profile_inventory            # per-profile inventory
```
