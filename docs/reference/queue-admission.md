# Merge-queue admission (#1026)

Cheap, validate-before-spend admission for the merge queue. Enqueue is the
authorized decision this record produces; live queue enablement is owned by
#1027/#1028. Implemented as `cargo xtask queue-admission` in `xtask`.

## H / G / M lifecycle

- **H** — exact PR source head (full SHA) that was reviewed and locally
  validated. The admission record binds H. Nothing infers H from
  `github.sha`, a queue-ref suffix, commit dates, or commit counts.
- **G** — actual GitHub integration composition being qualified. G may
  differ from H while H is unchanged; the record stores G separately
  (`integration_sha`) when provided. Multi-PR compositions (a group listing
  more than one PR) are initially **refused** with an actionable reason.
- **M** — actual protected squash commit subsequently landed. M is produced
  by landing, not by this record; passing G conditionally authorizes landing
  under the pre-queue decision, with no routine second manual approval.

## Issuing admission

```sh
cargo xtask queue-admission emit \
  --repository EffortlessMetrics/adze-swarm --pr 42 \
  --head <full-40-hex-H> --scope-issue 1026 --acceptance-ref issue-1026 \
  --proof-command "cargo test -p xtask --bin xtask queue_admission" \
  --proof-summary "17 passed" --proof-ref target/receipt.json \
  --reviewer <reviewer> --verdict approved --findings-ref <review-ref> \
  --requester <maintainer> --out target/queue-admission/pr-42.json
```

Use `--proof-file <path>` to record the receipt file's SHA-256 digest, and
`--integration-sha <G>` / `--group-pr <n>` when G is known. The JSON record
is deterministic (canonical field order); the volatile `decided_at`
timestamp is excluded from `record_digest`.

## Validate before spending

```sh
cargo xtask queue-admission validate \
  --record target/queue-admission/pr-42.json --live target/live-pr-42.json
```

`--live` is a fixture/seam JSON (`repository`, `pr_number`, `head_sha`,
`is_draft`, `state`, `is_fork`, `labels`). Tests run offline against
fixtures — they never call the network or `gh`. For a real pull request, use
the `live-state.json` from [an observation](#observe-a-merge-group). Labels are observed only
and are never authorization. Validation fails closed and prints typed
refusals (`head_mismatch`, `pr_draft`, `pr_closed`, `fork_refused`,
`proof_missing`, `review_missing`, `scope_missing`,
`multi_pr_composition_unsupported`, `record_digest_mismatch`, …), each with
the next permitted action.

## Observe a merge group

The `Queue Admission (observed)` job in PR Gate runs
`scripts/observe_queue_admission.py` for every merge group. It takes the
checker from main, not from the candidate.

1. G and its base come from the event. The pull request number comes from the
   queue ref. The SHA in that ref can be read as a base or a head, so it is
   ignored.
2. H is the live pull request head at the time of the run.
3. Git merges H into the base again. The result must be the exact tree of G,
   and G must be a single commit on that base. A backdated commit or a
   head with other content cannot pass, and neither can a merge conflict.
   GitHub does not record which head it built G from, so a match proves the
   same content, not the same commit. A head that changed only its commit
   messages still matches.
4. The run refuses a closed, draft or fork pull request, one with an
   unresolved review thread, and one where a reviewer with write access
   requests changes. A new finding therefore counts even when H is unchanged.
5. Unreadable or partial state is refused.

Queue entries build on each other, so the base can be another entry's
integration commit. That is supported, since each G adds one pull request.
A group whose commit adds more than one is refused.

Download `queue-admission` from the run. `observation.json` holds H, G, the
trees, the decision and each refusal with its next step. `live-state.json`
is the input for `validate --live`.

**What this does not do.** A refusal turns this job red and blocks nothing,
because the job is not a required check. It reads the review state once, when
the group starts. A finding posted later needs the entry to be removed from
the queue. It does not check local test receipts or who approved the landing.
To make it a required condition, first collect refusals and matches from real
groups, then put it in front of `Rust Small Result` in a separate change.

## Revoking

```sh
cargo xtask queue-admission revoke --record <record> \
  --reason "new blocking finding at unchanged H" [--withdraw]
```

Revocation updates the decision state and digest; a prior clean review
never suppresses it — validation of a revoked/withdrawn record refuses.
Repair, re-review, and emit a new record to re-enter.

## Boundaries

No candidate-script execution, no token handling, and no live queue/worker
state stored in the record. Policy is passed as data, never interpolated
into a shell. This tool does not enable the live queue — that is #1028.
