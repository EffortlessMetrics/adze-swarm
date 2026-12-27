# Public API snapshots and release inventory (#1072)

The six `adze-*.json` files record the documented public runtime API for
individual Cargo profiles. The [release index](release-index.json) also
covers the other release libraries and hidden public items. Both commands
use locked dependencies and the host of the pinned nightly.

## Check release packages

Install the [pinned compiler](#check-a-profile), then run the comparison
from the workspace root. To see a full diff, generate a separate copy.

```bash
cargo xtask api-inventory --check
cargo xtask api-inventory --output target/release-index.json
git diff --no-index docs/status/api-snapshot/release-index.json target/release-index.json
```

The last command returns 1 for differences. Review both additions and
removals, check the affected consumers and update the disposition of each
changed path. To replace the reviewed baseline, run `cargo xtask api-inventory`
without arguments and repeat the read-only check. Keep the six documented
comparisons separate. Each compiler invocation uses its own output directory.
When comparing worktrees, give each one separate Cargo target and build
directories too.

### Which packages and profiles run

The current [release graph](../../../policy/release-graph.toml) selects
12 packages. The tool rejects a stale graph. Eleven packages supply a
library, including the procedural macro. `adze-cli` has a binary named
`adze` and no library. Check its commands through the CLI reference and
the executable journeys. A binary has no Rust item count here.

The index contains 18 library selections.

* Compile the runtime in each of the [six profiles](#profiles) and
  independently with `--no-default-features --features pure-rust,glr,serialization,ts-compat,query`.
  The latter records the document query surface. It shares the native GLR
  facade decisions for the pure-Rust node aliases.
* Compile the other ten libraries with their individual manifest defaults.
  Compile `adze-macro` again with `--features pure-rust`.

Each selection records the actual Cargo feature set alongside the requested
arguments. Before reading the fresh rustdoc file the extractor checks the
package ID, manifest, source file, target kind and crate types, output path
and unique artifact. It checks the library name, version, public visibility
and rustdoc format. The committed host is `x86_64-unknown-linux-gnu`. Other
targets and unselected feature combinations need their own comparisons.

### How to read a change

In `packages.PACKAGE.items`, a comma-separated key lists every selection
exposing an identical row. A row records the present and desired class,
owner and matched rule, followed by the item path and compiler facts.
The command prints the row count for each selection. The file leaves the
counts out, so two changes that each add an item merge correctly. An alias and its local
definition have separate rows. A local trait implementation can appear
under both a trait and a type. Hidden markers on individual declarations
and implementations describe the compiler attribute at that location.
Children may inherit the enclosing module's documentation visibility.

The [runtime facade](../../../policy/api-facade.toml) owns documented
runtime paths. [Additional rules](../../../policy/release-api.toml)
distinguish hidden extraction hooks and classify the other libraries by
their most specific matching path. Hidden local re-exports without a more
specific rule inherit the resolved target's class. New signatures still
change the baseline under an existing rule. An unclassified runtime path,
a duplicate or an unused additional rule fails generation.

Review explicit local trait implementations and associated bindings,
named and glob re-exports, field and variant order, type references,
`repr`, `non_exhaustive`, `must_use` and deprecation changes. This
comparison excludes private code, inferred auto-trait and compiler
blanket implementations, prose documentation, method bodies and CLI
behavior. It cannot establish source compatibility, runtime semantics,
platform coverage or support tiers on its own.

### Exercise the extractor

```bash
cargo test --locked -p xtask --bin xtask -- release_api::
cargo test --locked -p xtask --bin xtask -- --ignored --exact release_api::tests::isolated_compiler_mutations
```

The second command runs the opt-in pinned compiler test. It changes a
temporary package's exported paths, associated type, visibility, attributes,
field type, traits and a feature-gated function. A private rename leaves
the inventory unchanged. A public compilation error must fail extraction
even after a successful run.

### Check a standalone consumer

Prepare the Cargo cache for the host, then run the following command with
a temporary directory outside the repository.

```bash
cargo test --locked -p xtask --test api_consumer -- --ignored --exact isolated_generated_consumer --nocapture
```

The [test](../../../xtask/tests/api_consumer.rs) copies the downstream demo's
grammar and build script into an independent Cargo root. Its only direct
dependencies are the current source paths for `adze` and `adze-tool`.
Cargo resolves a fresh offline lockfile once. The test builds both default
and native GLR with that lock, checks the runtime features Cargo reports,
and runs each [application](../../../xtask/tests/api_consumer/app.rs).
Check that the test reports a passing application for each profile.

The checks cover the open `Extract` default, a fallible override, typed
and document results, exact conversion spans and caller names that shadow
`Result` and `Vec`. The GLR feature selection tests compilation and use
of that public API. The arithmetic grammar has a deterministic parse.
Engine execution, the [preserved consumer upgrade](../../how-to/upgrade-a-parser.md#3-reproduce-the-checked-example)
and installation from archives require separate proof.

## Check a profile

From a checkout with Rustup, install the compiler recorded by the baselines
and compare one profile without rewriting its file.

```bash
rustup toolchain install nightly-2026-11-12 --profile minimal
cargo xtask api-snapshot --profile default --check
```

Use `--output` to experiment with a separate file. The first command writes
the candidate. The second extracts again and compares with that candidate.

```bash
cargo xtask api-snapshot --profile native-glr --output target/api-review/native-glr.json
cargo xtask api-snapshot --profile native-glr --output target/api-review/native-glr.json --check
```

Each invocation uses its own output directory under Cargo's target directory
and reuses the configured build cache. Cargo's JSON messages identify the
runtime artifact, including when `CARGO_TARGET_DIR` points outside the checkout.
Another profile's `target/doc/adze.json` cannot supply a result.

A failed extraction, missing runtime artifact or fewer than 20 item lines
stops the command before it writes a baseline. Check mode exits nonzero
for a difference in crate, profile, feature selection, extractor identity,
rustdoc format or item lines. Review the reported additions and removals.
Cargo's resolved runtime features must match the profile, including
defaults and implicit dependencies. Review intentional changes in
[`Profile::resolved_features`](../../../xtask/src/api_snapshot.rs) alongside
the manifest. Changing the pinned compiler requires a review of all six
profiles.

## What the diff covers

The `rustdoc-json v2` extractor walks public modules, records re-exports and
includes canonical definition paths for local items. For a type re-exported
from a private module, read the re-export line to find the path users can
import. Each public type links to its own fields and inherent implementations.
Rustdoc's `paths` table alone omits many of those members.

The diff includes struct, union and variant fields, tuple positions, enum
variants, trait members, inherent methods and associated constants. Method
lines include the receiver type and constraints from the surrounding impl.
For a resolved type or trait with a definition in rustdoc's paths table, the
snapshot uses its definition path. Renaming a private import of that item
leaves the signature unchanged. Switching to a different item with the same
short name changes the signature. References without a path table entry
retain their source spelling.
Private and hidden items, blanket and trait implementation lists, docs,
source locations and raw rustdoc item IDs stay outside these lines. The
JSON envelope remains schema version 1. A baseline written by the old
extractor needs review even if the runtime source stayed unchanged.

Run the focused tests and the small dependency-free consumer fixture
with the pinned toolchain installed. Use the actual build output path for
`xtask` if Cargo places it elsewhere.

```bash
cargo test --locked -p xtask --lib api_snapshot
cargo test --locked -p xtask --test api_snapshot
cargo build --locked -p xtask
python3 scripts/check-api-snapshot.py target/debug/xtask
```

The fixture runs the real generator in an isolated Cargo workspace. It
checks public and private members, a feature-only export, a renamed
re-export, changed signatures and the restored baseline.

## Profiles

| Profile | Cargo selection | Baseline |
|---|---|---|
| `default` | (manifest default = `pure-rust`) | `adze-default.json` |
| `native-glr` | `--features glr` | `adze-native-glr.json` |
| `serialization` | `--features serialization` | `adze-serialization.json` |
| `ts-compat` | `--features ts-compat` | `adze-ts-compat.json` |
| `tree-sitter-c2rust` | `--no-default-features --features tree-sitter-c2rust` | `adze-tree-sitter-c2rust.json` |
| `tree-sitter-standard` | `--no-default-features --features tree-sitter-standard` | `adze-tree-sitter-standard.json` |

An all-features run is not a substitute for these per-profile snapshots.

## Compare the six profiles

Install the [pinned nightly](#check-a-profile) and run `just check-api`
from the repository root. To run the checks without Just, run these
commands in order and check both exit codes. On Linux x86_64 also run
`just check-api-inventory`, which compares the [release index](#check-release-packages).
It fails on other hosts, because the index records its host. The merge queue
runs both recipes, so a pull request that changes the public API without
updating these files doesn't land.

```sh
cargo run --locked -q -p xtask -- api-snapshot --all-profiles --check
cargo check --locked -p adze --lib --no-default-features
```

The first command starts with the [facade classification](#classify-the-facade)
of the checked-in files. It then runs rustdoc separately for each profile,
prints the item count for each match and continues after a difference or
an extraction error. The command exits unsuccessfully if the classification
or any profile fails. Review the listed checks and the individual errors
above the summary.

The second command compiles the compatibility module used when the
runtime has no backend features. Checking the library alone matters
because test dependencies can enable `pure-rust`. This build check adds
no snapshot or support tier. Applications that use generated grammars
should keep the default `pure-rust` feature enabled.

`--all-profiles` requires `--check` and rejects `--profile` and `--output`.
It never rewrites a baseline. To investigate a difference, compare one
profile with `--profile NAME --check`. After reviewing an intentional
change, regenerate that profile alone without `--check`, inspect its JSON
diff and rerun all six checks. Use the same compiler and extractor for
both revisions.

The previous files used an earlier extractor. The table separates its line
counts from a comparison with the current [extractor](../../../xtask/src/api_snapshot.rs)
at [`520429a6`](https://github.com/EffortlessMetrics/adze-swarm/commit/520429a6b02d396895697037f120a3b7e02edb44).
Both v2 columns use Rustdoc format 61 on Linux x86_64 with
`nightly-2026-11-12` (`3ef0c22cd`). The counts include paths through
re-exports. One type can contribute several lines.

| Profile | Previous file | Previous source with v2 | `520429a6` with v2 |
| --- | ---: | ---: | ---: |
| `default` | 818 | 2,089 | 2,103 |
| `native-glr` | 859 | 2,137 | 2,151 |
| `serialization` | 845 | 2,173 | 2,187 |
| `ts-compat` | 830 | 2,195 | 2,209 |
| `tree-sitter-c2rust` | 515 | 1,240 | 1,254 |
| `tree-sitter-standard` | 516 | 1,240 | 1,254 |

The previous source is [`76539755`](https://github.com/EffortlessMetrics/adze-swarm/commit/765397551747314221894b0bfcb1bd83188b7510)
except for `tree-sitter-standard`, last written at
[`26be475d`](https://github.com/EffortlessMetrics/adze-swarm/commit/26be475dc39d59f7482d670733672ab506a89ef1).
The standard profile produced identical v2 files for both earlier revisions.

The two backend profiles have the same line count at `520429a6` but
differ in 20 lines on each side. Each re-exports a different backend as
`adze::tree_sitter`. Nineteen function signatures also differ, including
`Extract::extract` and `Extract::try_extract`.

To reproduce the middle column, build the current `xtask` once, then run
that binary from a checkout of the earlier source. Pass
`api-snapshot --profile PROFILE --output PATH` with a new path outside the
checkout. Give each checkout a separate Cargo target and build directory.
Repeat with `--check` before comparing the two files.

### Reviewed changes in this comparison

Each profile gained 16 names, lost two and changed three existing definitions.
Within each profile, all re-export lines stayed the same. The changes fall into three groups.

- [Field projection](https://github.com/EffortlessMetrics/adze-swarm/pull/1498)
  changed the layout of `GeneratedOwnerProjection` and
  `GeneratedFieldOccurrence`. The removed `rhs` and `fields` members retain
  their types on `GeneratedOwnerAlternative`. The new `alternatives` and
  `transparent` fields and `GeneratedTransparentCarrier` describe the producer's
  choices. [Upgrade instructions](../../how-to/upgrade-a-parser.md#generated-projection-structs)
  cover direct consumers.
- [Lexer errors](https://github.com/EffortlessMetrics/adze-swarm/pull/1511)
  added `GrammarLexer::try_next_token`, `LexError` and its `position` field.
- [Typed extraction](https://github.com/EffortlessMetrics/adze-swarm/pull/1518)
  added `extract_budget::TYPED_EXTRACTION_DEPTH_LIMIT` and the
  `RecursionLimit { depth, limit }` variant to the non-exhaustive
  `ParseErrorReason`.

The four pure-Rust profiles later gained two root re-export lines each,
`adze::ParsedNode` and `adze::ParsedNodeBuilder`. They give handwritten
`Extract` implementations a [node path outside `pure_parser`](../API_STABILITY.md#feature-gated-re-exports).
The two backend profiles stayed at 1,254 lines at that point.

The standard and c2rust profiles now also include the generated C helpers
`adze::__private::extract_field_c_try` and `adze::__private::parse_generated`.
Both are [macro-only](../../../policy/api-facade.toml) across the crate
boundary. Generated parsers use them for fallible extraction and parsing.
After the visibility change below, each backend snapshot has 1,227 items.

### Hidden runtime helpers

The first visibility change under #871 hides `adze::optimizations` from
rustdoc. Each documented profile loses the same 29 lines. The release
inventory keeps 34 rows across all seven runtime selections. Only the
module gains the `hidden-` marker. The classifier looks up the enclosing
module in each selection so a public re-export elsewhere still needs its
own facade review. See the [signature review](../API_SURFACE_0.10.0.md#optimization-helper-visibility)
and [upgrade note](../../how-to/upgrade-a-parser.md#runtime-optimization-helpers).

### Internal modules hidden for 0.10.0

The second visibility change under #871 hides the modules listed in the
[upgrade guide](../../how-to/upgrade-a-parser.md#internal-modules-left-out-of-the-documentation).
The Rust paths still compile and stay in the release inventory with a
`hidden-` marker on each module. The documented files shrink as follows.

| Profile | Before | After |
| --- | ---: | ---: |
| `default` | 2,098 | 1,243 |
| `native-glr` | 2,175 | 1,248 |
| `serialization` | 2,182 | 1,327 |
| `ts-compat` | 2,205 | 1,350 |
| `tree-sitter-c2rust` | 1,228 | 457 |
| `tree-sitter-standard` | 1,228 | 457 |

Two re-exports are new in the pure-Rust profiles, `adze::errors::NativeIdentityError`
and `adze::document::AmbiguitySummary`. Rustdoc keeps no canonical path for a
hidden definition, so a few experimental signatures now show the source
spelling, such as `crate::subtree::Subtree`. The classifier resolves those
spellings and fails if an intended item names one without a public path.

These files cover the documented runtime API. The
[package inventory](../API_SURFACE_0.10.0.md) has a separate source and
scope. The [stability matrix](../API_STABILITY.md) and
[support tiers](../SUPPORT_TIERS.md) still govern the corresponding claims.

## Classify the facade

[`policy/api-facade.toml`](../../../policy/api-facade.toml) gives every line
of the six files a class, a desired 0.10.0 disposition and an owning issue.
The check reads the checked-in files and needs no nightly compiler.

```bash
cargo xtask api-snapshot --classification
cargo test --locked -p xtask --test api_facade
```

The command prints the line count of each class for each profile. It fails
for a public path with no entry and for an entry that decides no line in
any profile. An entry covers its path and everything below it unless a
longer entry covers the item. The entry for the crate root covers root
lines alone, so a new root module or re-export needs its own entry in the
same change that adds it to a snapshot.

Each file must declare the profile selected by its filename. The checker
rejects duplicate profiles. A rule with a `profiles` list applies only to
those profiles. Elsewhere, the closest matching parent applies. For example,
the four pure-Rust profiles expose `adze::ParsedNode` and
`adze::ParsedNodeBuilder`. In the two backend-only profiles those root
aliases are absent. Their engine definitions inherit the macro-only
`pure_parser` classification.

Each profile listed in a rule must contain that exact path. The
`reexport_target` entries check both links from a root alias through
`pure_parser` to its definition. Removing or redirecting either link in
one profile fails even if the other profiles are unchanged. Repeated
item lines fail before counting or snapshot comparison. Different items
such as a field and a method can still share a path.

| `class` | Exposure today | Allowed `desired` |
| --- | --- | --- |
| `intended` | A published entry point that users are expected to name | `intended` |
| `experimental` | Deliberately reachable experimentation | `intended`, `experimental`, `not-public` |
| `compat` | Kept so existing source and C-shaped layouts keep working | `compat`, `not-public` |
| `macro-only` | Public because generated code names it across the crate boundary | `macro-only` |
| `accidental` | Reachable with no user contract and no expected caller | `intended`, `experimental`, `macro-only`, `not-public` |

`desired` records a reviewed proposal for the [0.10.0 facade](https://github.com/EffortlessMetrics/adze-swarm/issues/871).
An entry changes no visibility, promotes no support tier and makes no
item Stable. The owning issue decides each move. Entries with a class
other than `intended` carry a note with the reason.

An intended item must not name a type outside the intended facade in
its signature. A user who names the item would then have to name that
type too. The check reads the crate-local definition paths in each
intended line. It fails for a named type of another class unless a
`[[signature_exception]]` entry covers the pair with an owning issue and
a note. An exception that excuses nothing also fails. The current entries
record existing cases, such as error reporting taking the GLR engine type. Types from other crates and re-export targets
stay outside this check.

The manifest separates `macro-only` from `accidental`. The
[package inventory](../API_SURFACE_0.10.0.md#31-class-definitions-applied-identically-to-every-package)
counted both as accidental, and it counted names once where these files
count every member line. The two sets of counts are therefore not comparable.
Hidden items stay outside the snapshots and outside this manifest.

## Historical `tree-sitter-standard` baseline

The profile previously failed closed (no snapshot written) at `29dd540f` with
`error[E0432]: unresolved import tree_sitter` at `runtime/src/lib.rs:261`,
because the crate root re-export named `tree_sitter` while the manifest renames
the dependency. `runtime/src/lib.rs` now aliases
`tree_sitter_runtime_standard as tree_sitter`, so the sixth profile extracts.

The original extractor produced the following historical receipt at
`955319ce` and again at the rebased `09569d90`. The item count predates
member traversal.

```text
cargo xtask api-snapshot --profile tree-sitter-standard
api-snapshot: wrote docs/status/api-snapshot/adze-tree-sitter-standard.json
  (profile tree-sitter-standard, 515 items)                     exit 0
cargo xtask api-snapshot --profile tree-sitter-standard --check
api-snapshot: profile tree-sitter-standard matches ... (515 items)  exit 0
cargo check -p adze --no-default-features --features tree-sitter-standard
    Finished `dev` profile ...                                     exit 0
```

The original extractor used `rustc 1.102.0-nightly (3ef0c22cd 2026-11-11)`
and rustdoc `format_version` 61.

## Scope limit: `#[doc(hidden)]` is not in these snapshots

`cargo rustdoc --output-format json` omits `#[doc(hidden)]` items unless
`--document-hidden-items` is also passed, and the extractor does not pass it.
Reachable-but-hidden macro glue is therefore **not** in any baseline; the
extracted denominator is the documented reachable surface. See
[the earlier release inventory](../API_SURFACE_0.10.0.md) for the measured
gap and the open decision about widening extraction.

## Intentional changes

Review intentional API changes against the affected consumers. Regenerate
each affected profile in the same PR and note the change in
[`API_STABILITY.md`](../API_STABILITY.md). For example, after reviewing a
change to the default profile, run these commands.

```bash
cargo xtask api-snapshot --profile default
cargo xtask api-snapshot --profile default --check
```

Recording a visible item does not promote it to Stable.

## Witness (deliberate change)

Validated on this branch: adding
`pub fn api_snapshot_witness() {}` to `runtime/src/lib.rs` makes
`cargo xtask api-snapshot --profile default --check` exit 1 with
`+ function adze::api_snapshot_witness ...`; removing it makes the
same command pass again.
