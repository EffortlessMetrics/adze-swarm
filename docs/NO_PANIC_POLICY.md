# No-Panic Policy

Adze tracks potential panic sites in production and test code. The supported
build blocks increases in unreviewed production findings. The checker looks
for calls such as `unwrap`, `expect`, `panic!`, `todo!`, `unimplemented!`,
`unreachable!`, indexing and slicing. It distinguishes `unwrap` inside
functions with an explicit `Result` return type.

Test assertions such as `assert!`, `assert_eq!` and `assert_ne!` serve as test
oracles and stay outside the first version of this scan. A green scan has
[coverage limits](#coverage-limits). It cannot establish that execution is
panic-free.

## What is enforced, and where

| Surface | Command | Mode |
| --- | --- | --- |
| Local policy check | `just policy-no-panic` | `blocking-ceiling` |
| Supported proof → required `Rust Small Result` (merge queue) | `just ci-supported` | runs the same blocking command before the fmt/clippy/test proof |
| Policy job on `main` and manual dispatch | `.github/workflows/ci-policy.yml` → `No-Panic Policy` | same command, with uploaded receipts |

The `blocking-ceiling` mode fails in any of these cases.

- A production file has more findings in a family than the
  [audited ceiling](../policy/no-panic-production-ceiling.toml) permits,
  after accounting for reviewed exceptions.
- An exception no longer matches, has expired or exceeds its review window.
- The ceiling is missing, malformed, internally inconsistent or expired.
- The scan misses a published production package, cannot traverse a
  directory or cannot read or parse a selected file.

The report separates test-only and development-only findings. These do
not count toward the production ceiling. Review intentional exceptions
individually and record the owner, reason and expiry.

The pull request checks cover admission. The required `Rust Small Result`
includes the supported build on the merge group's integrated source.
Run `just policy-no-panic` locally before joining the queue. A violation
can still prevent the group from merging after the PR checks pass.

## The ledgers

### Receipts — `policy/no-panic-allowlist.toml`

A receipt identifies one occurrence in one source file. Its identity includes
the path, panic family, kind of call, enclosing container, callee and both
optional fingerprints. Line and column changes leave the identity intact.

- `receiver_fingerprint` records the receiver of a method or indexed expression.
- `call_fingerprint` records the complete tokens of a macro, qualified call,
  index, slice or method with arguments or explicit generic parameters.
  A plain `x.unwrap()` needs only its receiver and method name.

Both use the Rust token printer. Formatting between tokens can change, while
spaces inside string literals remain significant. For expressions longer
than 80 characters or containing control characters, the checker writes
`sha256:` followed by the digest of the complete token text. An absent
fingerprint matches only another absent fingerprint.

A changed call leaves its previous receipt stale. When the full selector
matches multiple occurrences in one file, the checker reports each occurrence
as unreceipted and includes `selector_occurrences` in the JSON findings.
The proposal command skips those calls. The replay command also checks the
whole file before it can associate a receipt with a reported location.
Make the calls distinguishable or remove the panic before proposing an
exception. The separate per-file and per-family ceiling still counts all
unreceipted production findings.

An executed panic header can identify the exact column of two nested
indexes. In that case the replay lists both candidates without assigning
a receipt. The scanner also requires each source path to round-trip through
its UTF-8 spelling with slash separators. For example, a literal backslash
in a Unix filename fails scan integrity because it can alias another file.

The checker rejects duplicate or blank receipt IDs, unknown classifications,
and missing review details. Replace the generated owner and explanation
placeholders before copying an entry into the allowlist. The checker cannot
verify who approved an exception.

Here is an example receipt with an illustrative expiry date.

```toml
[[allow]]
id = "panic-0001"
path = "crates/example/src/parser.rs"
family = "unwrap"
classification = "test_helper"
owner = "parser"
explanation = "Migrate fixture setup to a fallible builder."
expires = "2026-07-01"

[allow.selector]
kind = "method_call"
container = "parses_boundary_fixture"
callee = "unwrap"
receiver_fingerprint = "std::fs::read_to_string(path)"

[allow.last_seen]
line = 42
column = 17
```

`last_seen` helps locate a call. Update the line and column when reviewing a
receipt. They do not affect matching.

### Debt ceiling — `policy/no-panic-production-ceiling.toml`

The ceiling records the unreceipted production findings that existed at an exact
audited source head, per `(path, family)`. The checker requires a hexadecimal Git commit ID in
`audited_head` and rejects a future `audited_at`. Reviewers must verify the
source identity and review the ledger before `expires`. The ledger grants
no exceptions.

Commit the source changes first. Generate the ledger in a clean Git checkout
and review the printed changes.

```bash
just policy-no-panic-generate-ceiling
```

The generator refuses incomplete scans and uncommitted changes outside the
generated ledger. It compares selected Rust files with the Git tree so that
an ignored source file or an incomplete checkout cannot silently change the
audit. An active ledger with identical counts stays unchanged.
If it has expired, regeneration records a fresh audit even when the counts
are identical. Review the source ID, counts and dates before committing the
ledger separately. The checker can validate a commit ID's format without
access to Git history. It cannot establish that a reviewer inspected it.

Each increase prints candidate call sites and requires a policy decision.
Reductions are allowed and remain visible until the next regeneration.
The generator leaves the allowlist untouched.

## Workflow

1. **Inspect debt**
   ```bash
   just policy-no-panic
   ```
   The checker reports unallowlisted findings, expired/stale receipts, and — in
   `blocking-ceiling` — the ceiling comparison. The same data is written to
   `target/policy/no-panic.md` and `target/policy/no-panic.json`.

2. **Propose receipts for intentional exceptions**
   ```bash
   just policy-no-panic-propose
   ```
   This writes `target/policy/no-panic-proposed.toml`. **It never edits
   `policy/no-panic-allowlist.toml` automatically.** Review the proposal, set
   owner/reason/expires, and copy entries in by hand.

3. **Burn down.** Replace the panic-family call with a `Result`-returning
   equivalent, delete the now-stale receipt, and (optionally) regenerate the
   ceiling to tighten it.

4. **Record a reviewed increase.** If the increase is the intended outcome of
   the change, regenerate the ceiling, review every `+` line and candidate call
   site, and commit the ledger with the code change.

## Classifications

| Classification      | Meaning                                                         |
| ------------------- | --------------------------------------------------------------- |
| `test_helper`       | Setup/teardown plumbing inside a test module.                   |
| `fixture_setup`     | Deterministic fixture construction, e.g. `Path::new`.           |
| `invariant`         | Genuinely unreachable; documented invariant nearby.             |
| `external_contract` | Forced by an external API that does not return `Result`.        |
| `legacy`            | Pre-existing debt; must have an `expires` date.                 |
| `placeholder`       | `todo!` / `unimplemented!` for in-flight work.                  |
| `governance`        | Required by a policy framework or proc macro contract.          |

`legacy` entries must expire within 6 calendar months of review and
`placeholder` entries within 3. The ledger has no structured review date.
The checker can flag a date farther than a full window from today (UTC).
Reviewers still need to verify the interval from the actual review date.
The last day is inclusive. Expired receipts and dates beyond the window fail
`blocking-strict` and `blocking-ceiling`. Other modes report both conditions.

## What the checker does

`cargo run -q -p xtask -- check-no-panic-family --mode <mode>` walks the
workspace, parses Rust source with `syn`, finds panic-family calls, builds a
selector for each, and matches against the allowlist. It emits Markdown + JSON
reports in `target/policy/`:

- `target/policy/no-panic.md` — human-readable summary.
- `target/policy/no-panic.json` — machine-readable findings, including the
  ceiling comparison in `blocking-ceiling` mode.

Every mode requires a readable, parseable scan and at least one production
Rust file under each published production package prefix. A partial scan
names missing paths under `failed_details`. If the entire production set is
empty, the checker reports an empty denominator. Both
`generate-no-panic-ceiling` and `no-panic-propose` check coverage before
writing, including proposals created with `--baseline`.

Directory traversal errors (an unreadable directory, a missing scan root, a
filesystem loop) are included in the failed-file report as
`traversal_error: ...` and fail scan integrity in every mode, like unreadable
or unparseable selected files. A scan whose walker could not visit part of the
selected tree therefore cannot report a successful complete scan.

Production prefixes come from published packages marked `production_use` in
`policy/package-boundary.toml`. The production file count uses paths. It
excludes `tests/`, `benches/`, `examples/`, `tests.rs`, `*_test.rs` and
`*_tests.rs`. Files outside the published prefixes stay `out_of_scope`.
A package nested below a production package, such as `runtime/fuzz`, has its
own `Cargo.toml`. Its files stay `out_of_scope` unless the ledger marks that
nested path as a published production package too.

The checker reads the arguments of function-like macros as ordinary Rust
where they parse that way. It first tries a comma-separated expression list
(`format!`, `assert_eq!`, `write!`), then statements (`vec![value; len]`,
`thread_local!`), and otherwise keeps each top-level `,` or `;` segment that
is an expression (`matches!(value, Pattern if guard)`). A call such as
`println!("{}", items[0])` therefore counts in the enclosing function. The
checker skips `quote!`, `quote_spanned!`, `parse_quote!`,
`parse_quote_spanned!`, `stringify!` and `macro_rules!` bodies, because
those tokens are not evaluated at the call site.

Within a production file, the checker marks findings as `test_only` when
`#![cfg(test)]` gates the file or an enclosing item requires `test`. This
includes inline modules, functions, and associated items. A panic in
`#[cfg(test)] mod tests { ... }` remains in the report. A panic in an
ordinary function beside the module counts against the production ceiling.
The two scopes use the same selectors and receipt matching rules.

The checker evaluates `all`, `any`, and `not` with unknown features and
targets. For example, `#[cfg(all(test, feature = "extra"))]` requires tests.
`#[cfg(any(test, feature = "extra"))]`, `#[cfg(not(test))]`, and
`#[cfg(not(feature = "extra"))]` can apply in production. The checker keeps
ambiguous predicates, unsupported syntax, and `cfg_attr` in the enclosing
scope.

Return-context classification is syntactic. An explicit function or closure
return type mentioning `Result` selects `unwrap_in_result`; a closure never
inherits its enclosing function's return type. Inferred closure results are
unknown and remain ordinary `unwrap` findings. The scanner does not resolve
types or prove that replacing any particular call with `?` would compile.

## Exit modes

| Mode | Description |
| --- | --- |
| `advisory` | Report debt; fail only on scan-integrity errors. |
| `blocking-allowlist` | Also fail on unallowlisted findings; freshness is reported only. |
| `blocking-strict` | Also fail on stale or expired entries. Requires complete allowlist coverage, which the workspace does not have. |
| `blocking-ceiling` | Also fail when unreceipted production findings exceed the audited ceiling, and on stale/expired receipts. Test-only debt stays advisory. |

The mode is chosen via `--mode` on the command line. `just policy-no-panic`
defaults to `blocking-ceiling`.

## Linking an executed panic to the ledgers

The scan is static. When a replay, fuzz or test run does panic, pass its log
to the classifier.

```bash
cargo run -q -p xtask -- no-panic-classify-log "$work/campaign/replay.log"
```

It reads each `panicked at path:line:column` report, scans that source file
and writes `target/policy/no-panic-sites.json`. Use a separate input file.
The classifier clears the previous output before reading a new log.
Each distinct location has its count, scope, matching findings and one
ledger state. Site columns use the compiler's one-based display positions.
The nested findings keep the scanner's one-based character positions.
Tabs, combining marks and wide characters can make those numbers differ.
The classifier matches at the reported position and uses the same package
and conditional compilation boundaries as the scanner. For example, a
receipt for an adjacent `unwrap` cannot cover a failed assertion.
Several indexes in one expression can start at the same column. When the
log cannot identify which operation failed, the report lists the candidates
and leaves the receipt unset. The static scan still checks each operation.
Invalid UTF-8 in a panic header makes that report malformed. The classifier
accepts Windows separators on Unix only when the path with literal
backslashes can be ruled out.

| State | Meaning |
| --- | --- |
| `receipted` | A reviewed exception in the allowlist covers this call. |
| `ambiguous_location` | Multiple findings share a position. No individual receipt or debt can be inferred. |
| `ceiling_debt` | An unreceipted production finding counted by the ceiling. |
| `advisory` | A finding in test-only or development-only code. |
| `unscanned_family` | No finding at that position, as can happen with `assert!` or overflow. |
| `external` | A Rust standard-library source path or a package in the Cargo registry or Git checkout layout under `.cargo` or the current `CARGO_HOME`. Read the backtrace for the caller. |
| `unresolved_source` | A missing or invalid location, a parent traversal, a symlink or an absolute path from another checkout. |

The command fails when any location is in published production code. A
receipt or a ceiling row records known debt and does not excuse a panic that
executed. Repair the call and keep the input as a regression test
(#879). The command also fails on `unresolved_source`, because a log from
another revision or another checkout root cannot be classified. Run the
classifier in the checkout that produced the log. An incomplete panic header
also fails and increments `malformed_reports`, even alongside valid locations.
The total `panic_reports` includes those malformed reports. A log without panic reports exits 0
and says so. That is no evidence that the run completed or was clean, so
check the runner's own result first.

## Coverage limits

The gate proves the scanned classes did not regress against the audited
ceiling. It does not prove panic-freedom. Known limits:

- **Ceiling granularity.** Counts are per `(path, family)`. A change that
  removes one call and adds an identical-family call in the same file does not
  change the count and is not detected; the mode proves "production
  panic-family debt did not grow", not "the exact call sites are unchanged".
- **Detection is syntactic.** Method/qualified detection is name-based
  (`syn` has no type information). `serde_json::Value` indexing is reported as
  `indexing` even though a missing key yields `Null`; classify such findings
  explicitly instead of suppressing them.
- **Not covered at all.** `assert!` oracles, `unsafe` code, integer overflow,
  resource exhaustion, allocation failure, and panics inside dependencies.
- **Item boundaries.** The checker keeps the enclosing scope for individual
  statements, expressions, fields, and enum variants. A `#[test]` attribute
  alone does not change scope. This can overcount test code.
- **Source boundaries.** The checker scans each file independently. It does
  not follow out-of-line module declarations or `include!` calls, expand
  macros, follow symlinks, or inspect generated code under `target/`. Macro
  arguments are read only where they parse as Rust expressions or
  statements. Arguments in a macro's own grammar, the code a macro expands
  to and quoted tokens for generated code are not scanned. Each
  source file takes its own path and gates. A `build.rs` under a production
  prefix counts as production by default.
- **Static only.** Passing this gate is not runtime evidence. Scoped executed
  evidence is tracked separately (#879/#1071).
  [The classifier](#linking-an-executed-panic-to-the-ledgers) connects a
  panic from such a run to this ledger.
