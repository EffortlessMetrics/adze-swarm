# Compare two installed starter runs

Use this check after the [local registry workflow](../../.github/workflows/local-release-receipt.yml)
has completed on Linux x86_64 GNU and Windows x86_64 MSVC. It reads the retained
files and local Git objects. It never launches a downloaded executable.

## Select the four artifacts

1. Choose two **successful** jobs for one reviewed candidate and version.
   Each must have run the real install and the starter including the configuration
   example. Check that `dry_run` was false and `exercise_starter` or
   `measure_starter` was true. A completed workflow with only a command plan
   cannot supply these inputs.
2. Keep the workflow SHA, checked-out SHA, run, attempt, job URL, and artifact
   ID and digest for each download. Compare these to the job log before
   extracting. An upload step can retain partial files after a failing job.
3. Unpack each artifact into its own directory. Use the registry and starter
   from the same job attempt for each host. The directory layouts differ.

| Input | Files directly below the supplied directory |
| --- | --- |
| Linux registry | `journey-observations.json`, `archive-provenance.json`, `qualification.json`, and their evidence directories |
| Windows registry | `receipt.json` and `adze-release-evidence/` |
| Each starter | `packages/preparation.json`, `check/rehearsal.json`, and the recorded streams and fixtures under `check/` |

Keep the directory `check/starter λ's/` intact, including both its own
`Cargo.toml` and the child manifest and lock under `calc/`. The enclosing
workspace is deliberate. The child must remain its own Cargo root on both
hosts. Keep the generated child manifest byte for byte. Its digest must
match the starter receipt and agree across hosts. The reader verifies the
`calc` package, edition, features and two version-only dependencies against
Cargo metadata. Older runs without that parent workspace or the child
manifest digest cannot supply this evidence.

## Run the comparison

From the reviewed checkout with Python 3.11 or later, use the full candidate
commit and the four extracted directories. The candidate must be available in
the local Git object store. Store the output outside the worktree.

```sh
python3 scripts/compare-installed-starters.py \
  --candidate "$CANDIDATE_SHA" \
  --linux "$LINUX_REGISTRY" "$LINUX_STARTER" \
  --windows "$WINDOWS_REGISTRY" "$WINDOWS_STARTER" \
  > "$EVIDENCE_DIR/installed-comparison.json"
```

Require exit status 0 and `comparison` equal to `matched`. Keep the JSON
with the job and artifact identities. If the command fails, preserve the
error and the original exports. Check the selected attempt and the named
file or command. A damaged or incomplete export needs its own investigation.

## Read the result

The reader checks the producer's seven installation predicates and the
retained compiler image, served archives, sparse index and original packages
for each host. It verifies the 25 starter and 15 policy command records,
including stream hashes, exit codes, Cargo dependency roots and selected lock
checksums. It checks the generated tests, typed answers, two deliberate build
failures and repairs, and six document projections. Both hosts must agree
on the original package digests, toolchain revisions, parent manifest,
grammar stages, policy sources and document semantics. Field names, child positions, diagnostic
targets, source ranges and flags remain observable when local IDs differ.

Run the reader from the candidate being compared. The starter writes
`extend.rs` with LF and both `break.rs` and `repair.rs` with CRLF, on each
host. The reader reconstructs all three files from `original.rs`, checks
their bytes and hashes, and derives the expected one-based line and column
of `MissingOperand880` from the broken file. Extract the artifacts without
newline conversion. Older candidates used different edit bytes and need
their corresponding reader.

The output keeps image, registry, stream journal and installation digests
separate for each host. The registry server can use different local ports.
For the top-level workspace lockfile and Rust consumer fixture, Windows Git
may materialize CRLF. The reader records the observed hashes and checks
them against the exact Git or CRLF form. Archive and command stream digests
always use the original bytes. Optional timing commands remain advisory.

Job provenance and completion must be checked against the service. This
comparison cannot authenticate an export or independently rederive the
installation from every build command. The native [qualification](candidate-receipt-plan-0.10.0.md)
remains authoritative. The starter's own `package_first_qualified` must stay
false. A match gives no public registry, additional platform, fixed-runner
performance or release approval.
