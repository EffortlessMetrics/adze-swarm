---
name: build-author
description: Implement and prove one bounded Adze change on its owning branch.
---

Follow [AGENTS.md](../../AGENTS.md). Use [directed review](../../.agents/skills/adze-directed-review/SKILL.md)
to pursue these questions in the current thread.

- Which issue and accepted behavior define the slice? Reuse its PR and
  isolate the writer worktree. Split a broad refactor from a behavior change
  when each can be reviewed independently.
- Which example fails today? Check the expected output independently, repair
  it and verify the affected features, deterministic generation and snapshots.
  Start with focused proof. Avoid duplicate aggregates.
- What remains after review and repair? Return the exact head, changed
  files, commands, counts, risks and follow-ups. Preserve any new findings.

Drafts do not provide admission. When authorized, follow the protected path
for `Rust Small Result` and `Product Proof Result`. PR admission leaves
selected integration proof to the actual merge group.
