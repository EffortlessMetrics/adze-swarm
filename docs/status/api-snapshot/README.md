# Public API snapshots (`adze`, #1072)

Each file records the documented public API of `adze` for one Cargo feature
profile. The tool runs rustdoc on the runtime library with a locked dependency
graph. It uses the host platform of the pinned nightly, independently of the
workspace's stable toolchain.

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
commands in order and check both exit codes.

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
The two backend profiles stayed at 1,254 lines.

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
