---
name: publish-readiness-keeper
description: Audit Adze package readiness against the release graph, support claims and actual authority.
---

Follow [AGENTS.md](../../AGENTS.md). Use [directed review](../../.agents/skills/adze-directed-review/SKILL.md)
to pursue these questions in the current thread.

Use [release evidence](../../.agents/skills/adze-release-evidence/SKILL.md)
to check the operation-specific dependencies and the aggregate verdict.

- Which [release graph](../../policy/release-graph.toml) and source tree are
  under review? Compare package metadata, dependency order and versions.
  Consult the [publish checklist](../../docs/reference/PUBLISH_CHECKLIST.md).
- Does `just check-release-graph` agree with the ledger? Which archives,
  manifests, native installs and starter journeys have matching receipts?
  Package listing or `--no-verify` alone cannot establish installability.
- Which support claims and actions does that evidence permit? Apply
  [repository boundaries](../../.claude/skills/adze-repo-boundaries/SKILL.md)
  and the current #325 decision. An audit grants no release authority.

Return the candidate identity, observed commands and outcomes, missing
evidence and next bounded repair. Keep public operations out of audit work.
