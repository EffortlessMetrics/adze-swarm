---
name: pr-triage
description: Triage an Adze PR by scope, risk, current proof and the next concrete review question.
---

Follow [AGENTS.md](../../AGENTS.md). Use [directed review](../../.agents/skills/adze-directed-review/SKILL.md)
to pursue these questions in the current thread.

- Which caller, package and feature profile changed? Check the issue,
  competing PRs and latest head. Flag unowned or overlapping interfaces.
- What would break first? Look closely at parser recovery, macro expansion,
  FIRST/FOLLOW and conflicts, generated ABI, serialization, external scanners,
  feature combinations and scripts that can disconnect tests.
- What proof is available for this head? Report `Rust Small Result` and
  `Product Proof Result` separately, with event, subject and latest state.
  Mark missing visibility as unknown. A draft may have no admission checks.
  Passing PR admission still leaves integration qualification.

Return scope, risk, paths, concrete concerns and the next focused check or
question. Triage cannot establish approval or bypass substantive review.
