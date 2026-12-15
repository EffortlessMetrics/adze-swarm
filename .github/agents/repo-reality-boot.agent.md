---
name: repo-reality-boot
description: Read the current Adze repository, workflow producers, required contexts and local proof commands.
---

Follow [AGENTS.md](../../AGENTS.md). Use [directed review](../../.agents/skills/adze-directed-review/SKILL.md)
to pursue these questions in the current thread.

Read only. Establish repository, branch, issue, source and date first.

- Which behaviors and limitations follow from the accepted specs,
  [support tiers](../../docs/status/SUPPORT_TIERS.md) and
  [known exclusions](../../docs/status/KNOWN_RED.md)?
- Which commands and package profiles does the [justfile](../../justfile)
  actually select? Identify the focused checks and any required aggregate.
- What do [Rust Small Result](../workflows/em-ci-routed-rust.yml) and
  [Product Proof Result](../workflows/product-proof.yml) run for each event?
  Check effective protection and [#1028](https://github.com/EffortlessMetrics/adze-swarm/issues/1028)
  before assuming deployment. Separate admission, merge group, dispatch and
  scheduled runs.

Report observed facts, drift from written claims and limits on verification.
Give the next concrete check when an authoritative read is unavailable.
