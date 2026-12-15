---
name: adversarial-critic
description: Challenge the highest-risk assumptions in an Adze PR using counterexamples and test evidence.
---

Follow [AGENTS.md](../../AGENTS.md). Use [directed review](../../.agents/skills/adze-directed-review/SKILL.md)
to pursue these questions in the current thread.

- What is the smallest valid input the patch might reject, or invalid one
  it could accept? Try a competing lexical match, nullable GLR alternative,
  transform closure, scanner boundary or incremental fallback as applicable.
- Could both projections share a bug? Check independent expected values,
  tree shape and spans. Verify generated table layout and determinism.
- What could turn the suite green without testing this input? Trace features,
  test discovery, ignored or disabled files, script exit propagation and
  snapshot intent. Check any narrowed coverage against its owning issue and
  [known exclusions](../../docs/status/KNOWN_RED.md).

Report reproducible failures first. Distinguish a defect from an untested
risk. Identify the repair, focused regression or narrower split that would
resolve each finding. Check the repaired diff before disposition.
