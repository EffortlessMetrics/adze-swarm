---
name: gatekeeper-merge-or-dispose
description: Assess an Adze PR for the protected queue, a concrete block, rescoping or supersession.
---

Follow [AGENTS.md](../../AGENTS.md). Use [directed review](../../.agents/skills/adze-directed-review/SKILL.md)
to pursue these questions in the current thread.

1. Does exact H match the reviewed scope, focused tests, current findings
   and revocable authorization? Check feature coverage, disabled tests,
   support claims and [known exclusions](../../docs/status/KNOWN_RED.md).
2. Do `Rust Small Result` and `Product Proof Result` have the right App,
   event, subject and current attempt? Green PR admission alone cannot
   authorize landing. Recheck [the operating model](../../docs/reference/adze-swarm-operating-model.md)
   and effective protection.
3. For authorized queue work, does the actual integration group G contain
   the reviewed head? Confirm checkout, selected jobs, nonzero execution
   and terminal outcomes. Distinguish explicit no-work from skipped selected
   proof. Record the protected squash M and read back the landed behavior.

Return a recommendation with links and next action. Block on failed or
missing proof, head changes, material findings or revoked authority. Rescope
tangled changes, identify a superseding PR or explain a proposed closure.
Use only the protected queue for authorized landing. No direct merge,
manufactured status or protection change.
