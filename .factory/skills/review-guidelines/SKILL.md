---
name: review-guidelines
description: Review Adze pull requests with Factory Droid. Apply directed review and report prioritized, reproducible findings with clear evidence limits.
---

# Adze Droid review

Read [AGENTS.md](../../../AGENTS.md) and use
[directed review](../../../.agents/skills/adze-directed-review/SKILL.md).
Stay in this thread. Follow each answer with a narrower question about the
actual change. For a grammar change, trace one declaration through expansion,
table generation and the caller. For a snapshot, determine the expected
behavior independently before inspecting the replacement. For unsafe code,
check the documented invariant against bounds, lifetime and ownership.

## Report findings

- Put the highest impact first. Include [P0], [P1] or [P2], a short title,
  file and line, trigger, failure mode, why it happens here, smallest fix,
  validation and confidence. Skip incidental style comments and extra mentions.
- Separate **Observed** facts from code or execution, **Reported** claims
  in the PR and **Not verified** items. Give the command and receipt for a
  run. A source inspection alone cannot establish a test passed.
- When clean, name the surfaces inspected, checks performed, reasons for
  confidence and residual risk. Avoid bare approvals.
- Return the assessment to the caller. Post externally only when authorized.
  Follow [Droid review rules](../../rules/droid-review.md) for artifact safety.
