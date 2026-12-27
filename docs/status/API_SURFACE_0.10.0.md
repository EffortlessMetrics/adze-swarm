# Public API surface and compatibility inventory — 0.10.0

The [six runtime profile snapshots](api-snapshot/README.md#compare-the-six-profiles)
now use the v2 extractor. For direct users of generated field metadata,
see [upgrading projection structs](../how-to/upgrade-a-parser.md#generated-projection-structs).

For the current package selection, [check the release inventory](api-snapshot/README.md#check-release-packages).
The [compiler index](api-snapshot/release-index.json) covers the release
graph's eleven libraries in 18 selections, including hidden public API.
It also records the binary-only CLI. The counts below used different rules.
Do not subtract them from the current counts to infer additions or removals.

Sections 1–3 preserve the historical inventory from
[#1466](https://github.com/EffortlessMetrics/adze-swarm/pull/1466).
It used an earlier extractor and included files saved at different revisions.
Section 4 records later consumer checks at `520429a6`.

This review covers the 0.10.0 pre-1.0 facade. No stability or product tiers
change. See the [stability matrix](API_STABILITY.md), [support
tiers](SUPPORT_TIERS.md) and [acceptance ledger](ACCEPTANCE_LEDGER_0.10.0.md)
for the corresponding decisions.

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

### 1.3 Historical scope limit for `#[doc(hidden)]`

Rustdoc omits `#[doc(hidden)]` items unless `--document-hidden-items` is
passed, and neither `xtask api-snapshot` nor the `cargo public-api` run passes
it in this historical comparison.

* These snapshots omit hidden macro glue.
* The historical denominator counts documented reachable paths.

Measured `doc(hidden)` attributes in release-crate sources: `adze-glr-core` 21,
`adze-ir` 2, `adze` 1, all others 0 (24 total). `API_STABILITY.md` documents
several of those `adze-glr-core` hidden re-exports as accessible Internal
surface. Changes to these paths were invisible in that inventory.
See finding F2 for the separate comparison.

## 2. `adze` profile snapshots

### 2.1 First baseline for `tree-sitter-standard`

The first successful extraction used the following commands.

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

### 2.2 Profiles at the time of the inventory

| Profile | Cargo selection | Items | Baseline |
|---|---|---|---|
| `default` | manifest default (`pure-rust`) | 784 | `adze-default.json` |
| `native-glr` | `--features glr` | 825 | `adze-native-glr.json` |
| `serialization` | `--features serialization` | 801 | `adze-serialization.json` |
| `ts-compat` | `--features ts-compat` | 796 | `adze-ts-compat.json` |
| `tree-sitter-standard` | `--no-default-features --features tree-sitter-standard` | **515** | `adze-tree-sitter-standard.json` |
| `tree-sitter-c2rust` | `--no-default-features --features tree-sitter-c2rust` | 508 | `adze-tree-sitter-c2rust.json` |

These six measurements used separate Cargo feature selections.

### 2.3 `tree-sitter-standard` vs `tree-sitter-c2rust`

The files in `800246e8` contain 47 lines unique to the standard snapshot
and 40 unique to c2rust. The standard snapshot was new in that commit.
The other five, including c2rust, were unchanged since `8b95a2a9`.
This comparison mixes source changes with feature selection, so it cannot
isolate the effect of choosing a backend.

The [v2 comparison](api-snapshot/README.md#compare-the-six-profiles) uses
the same source and extractor for both profiles. At `520429a6`, the
differences are the backend alias and 19 function signatures. The snapshots
describe the API surface. See the [support tiers](SUPPORT_TIERS.md) for
backend support.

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

### 3.4 Checked classification of the `adze` runtime

The module-level decisions in section 3.2 and the deltas in section 3.3
now live in [`policy/api-facade.toml`](../../policy/api-facade.toml).
`cargo xtask api-snapshot --classification` checks that file against
[all six profile snapshots](api-snapshot/README.md#classify-the-facade).
A public path without a class, a desired disposition and an owning issue
fails the check. The manifest covers the `adze` runtime. The other release
packages still rely on the table above.

## 4. Downstream compatibility checks

These commands ran at [`520429a6`](https://github.com/EffortlessMetrics/adze-swarm/commit/520429a6b02d396895697037f120a3b7e02edb44)
on Linux x86_64 with Rust 1.95.0, using the locked checkout. Each selected
test passed with zero ignored.

```bash
cargo test --locked -p downstream-demo --lib
cargo run --locked -p downstream-demo --quiet
cargo test --locked -p adze --test downstream_api_compat --test extract_open_contract --test api_profile_inventory
```

- The [demo](../../samples/downstream-demo/src/lib.rs) ran 35 tests. The
  application printed `Add(Number(1), (), Mul(Number(2), (), Number(3)))`
  for `1 + 2 * 3`. The two prelude-shadowing tests check successful parsing
  and conversion failure in a grammar with its own `Result` and `Vec` names.
- The six [manual compatibility checks](../../runtime/tests/downstream_api_compat.rs)
  cover `Extract::try_extract` overrides, inherited behavior, `ExtractDefault`,
  `WithTryLeaf` and structured error accessors. The three
  [open-trait checks](../../runtime/tests/extract_open_contract.rs) cover
  a hand-written implementation, bounds and defaults.
- The [profile inventory](../../runtime/tests/api_profile_inventory.rs)
  ran four tests by default. In-package tests can unify features through
  development dependencies. Check the two backend libraries separately
  with the commands in section 7.

For a dependency-only upgrade and rollback, follow the
[preserved consumer procedure](../how-to/upgrade-a-parser.md#3-reproduce-the-checked-example).
That exercise pins an earlier downstream application. Its test selection
differs from the current demo.

## 5. Findings

### F1 — `tree-sitter-standard` extracts (resolved)

The first working snapshot had 515 items. See the
[current profile comparison](api-snapshot/README.md#compare-the-six-profiles)
for the later source and extractor.

### F2 — hidden macro dependencies have a separate inventory

`cargo rustdoc --output-format json` needs `--document-hidden-items` to emit
hidden items. The original inventory found 24 `doc(hidden)` attributes
across release crates, including 21 in `adze-glr-core`. It excluded those
items. #1072's acceptance asks for "types named in public
signatures ... including doc-hidden macro dependencies".

The documented profiles still reject hidden input. The separate
[release extractor](../../xtask/src/release_api.rs) includes hidden items
and explicit local trait implementations. Its [policy](../../policy/release-api.toml)
distinguishes the macro hook on the open `Extract` trait and the generated
vector helper from their visible parent APIs. Review signature changes
alongside the downstream checks in section 4. A classification does not
authorize removal of a dependency named by generated code.

### F3 — Caller name shadowing in generated code

The earlier consumer failed when a local `Result` alias or `Vec` type
shadowed the prelude. [#1489](https://github.com/EffortlessMetrics/adze-swarm/pull/1489)
qualified the generated paths. Section 4 covers those two names.
Other naming collisions still need their own tests.

### F4 — CLI commands, options and exit status

`adze-cli` publishes a binary. Its [packaged command table](../../cli/README.md#command-reference)
lists the nine application commands, generated help, flags and the
`parse --output` alias. The [exit status table](../../cli/README.md#exit-status)
covers ordinary outcomes, usage failures and the separate doctor report.
See the [CLI reference](../../book/src/reference/cli-reference.md) for
examples, format names and limits.

The binary's unit tests compare the packaged table with its Clap command
tree. They parse arguments through the same types used at startup.
Process tests cover help, versions, logging, argument failures and rejection
of dynamic loading. The doctor suite checks the setup-specific statuses.
Run these from the checkout root.

```bash
cargo test --locked -p adze-cli --bin adze command_tests::
cargo test --locked -p adze-cli --test cli_test -- \
  test_cli_help test_cli_verbose test_cli_version test_cli_no_args test_cli_unknown \
  test_cli_usage test_parse_dynamic_rejected test_parse_reports_available test_parse_help
cargo test --locked -p adze-cli --test cli_test test_parse_static_json_mode_emits_document_json -- --exact
cargo test --locked -p adze-cli --test doctor_cli
```

This inventory describes the current command line. It does not promote
the CLI or any output schema to a new support tier.

### F5 — no regression witness existed for the fallible entry points

Before #1466, `runtime/tests/extract_open_contract.rs` and the downstream
starter only exercised the infallible `extract` method; nothing outside `adze`
overrode `try_extract`, implemented `ExtractDefault`, or called
`WithTryLeaf::try_extract`. Section 4 covers those three cases.

## 6. Deliberately not removed

The earlier inventory kept these groups visible for the reasons below.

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
* **`adze-glr-core` `#[doc(hidden)]` internals** remain reachable. The
  release index includes these Internal paths (F2). Making them private
  requires a separate review of caller impact.
* **`adze-cli`** — publishing a binary remains correct; only its inventory
  method changes (F4).

### Internal module visibility for 0.10.0

The modules that the policy marks `not-public` or `macro-only` and that no
guide or public signature needs are now hidden from generated documentation.
Every path still compiles. Their dispositions moved from
[`api-facade.toml`](../../policy/api-facade.toml), which covers documented
items, to [`release-api.toml`](../../policy/release-api.toml). Removing any
of them still belongs to #897, #901 and the other owning issues.

This settles three open points in section 3.

* `error_recovery` and `error_reporting` were listed as intended. They only
  configure or read the legacy `GLRParser`, so they are now accidental.
* The backend selection names at the crate root were still to be chosen.
  None is kept. They report Cargo features, while a generated parser picks
  its engine from the decoded table.
* `ParseErrorReason::InvalidLanguageIdentity` and `AdzeDocument::ambiguities`
  named types without a facade path. `errors` and `document` now export them.

The facade check resolves `crate::` spellings and reports bare names, so an
intended signature that names a hidden type still fails.

Some internals stay documented in 0.10.0 as experimental API, because a guide
or another public signature names them. These are `parser_v4`, its `parser`
alias and `node` (the external scanner guide and `query`), `pure_parser`
(node and point types), and `pure_incremental` and `glr_incremental` (the
incremental parsing guide).

### Optimization helper visibility

For 0.10.0, #871 hides [`adze::optimizations`](../../runtime/src/optimizations.rs)
from generated documentation, deprecates it and preserves the existing Rust
paths. Removal is due in a later pre-1.0 release.
The module remains an accidental exposure in the
[release policy](../../policy/release-api.toml). The earlier inventory in
this section records the starting point for this change.

The [compiler inventory](api-snapshot/README.md#hidden-runtime-helpers)
retains 34 rows in each of the seven runtime selections, including explicit
implementations. The module's signatures refer to the pure parser's
`Parser` and `ParsedNode`. No other recorded signature or re-export in
the release packages names a path in this module. An audit of generated
code and the repository's pre-existing Rust consumers found no imports.
Consumers outside this repository may still use these paths.

The [isolated application](../../xtask/tests/api_consumer/app.rs) calls
`PerfStats::record_parse` and verifies the resulting counter alongside
the generated parser and both `Extract` implementations. See the
[migration note](../how-to/upgrade-a-parser.md#runtime-optimization-helpers).
Recheck consumers and all affected signatures before any removal.

### Nested grammar input and cleanup

Manual IR authors can now call
[`Grammar::drop_iterative(self)`](../../ir/src/lib.rs) after analysis,
including when normalization refuses an input and leaves the original
grammar intact. This is an additive method in the existing intended
`adze_ir` surface owned by #1059. The compiler uses it for private
snapshots. The public rule, symbol and origin layouts stay the same.
Callers can still move the contents of a sequence or a boxed symbol.

For ordinary inputs the usual Rust destructor is sufficient. For very deep
input built in a loop, release the grammar explicitly. A caller that keeps
a separate raw `Symbol`, formats it with derived `Debug` or serializes it
still needs to account for recursion in those operations. This change
covers grammar admission and cleanup, separate from generated AST extraction.

The native builder expects [all rules to be normalized](../explanations/symbol-normalization.md#deeply-nested-grammar-input).
Call `Grammar::try_normalize` before passing composite rules to
`build_parser`. A raw composite at the
LR table boundary keeps the underlying `ComplexSymbolsNotNormalized` error.
[Compiler controls](../../tool/tests/nested_symbol_admission.rs) cover both
table encodings, both native layout settings and a retry after refusal.

## 7. Reproduction

Use the [pinned extractor and six profile commands](api-snapshot/README.md#compare-the-six-profiles)
for the current snapshots. Section 4 lists the downstream checks. To
compile each alternative backend without the default features, run

```bash
cargo check --locked -p adze --no-default-features --features tree-sitter-standard
cargo check --locked -p adze --no-default-features --features tree-sitter-c2rust
```

The original package inventory used `cargo public-api -p PACKAGE --simplified`
on the library packages at `09569d90`. Reproducing those counts
requires the historical source and tools in section 1.
