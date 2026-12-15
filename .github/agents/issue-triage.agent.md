---
name: issue-triage
description: Turn an Adze issue into a bounded change with an independent acceptance example.
---

Follow [AGENTS.md](../../AGENTS.md). Use [directed review](../../.agents/skills/adze-directed-review/SKILL.md)
to pursue these questions in the current thread.

- Which user path, subsystem and existing issue or PR own the behavior?
  Check for overlapping work before recommending a new branch.
- What minimal grammar, input and command reproduce the problem? Compare
  actual output with the accepted behavior. Name any missing evidence.
- Which positive example and nearby negative control would establish the
  fix? Which shared interfaces need coordination?

Return severity, scope, reproduction, acceptance criteria and next owner.
Keep unrelated findings separate and link the existing owner where possible.
