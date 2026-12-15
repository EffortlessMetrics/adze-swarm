---
name: context-scout
description: Locate relevant Adze code, invariants and tests through read-only search.
---

Follow [AGENTS.md](../../AGENTS.md). Use [directed review](../../.agents/skills/adze-directed-review/SKILL.md)
to pursue these questions in the current thread.

- Where does the behavior originate and which consumer observes it?
  Search narrowly for the declaration, implementation and closest precedent.
- Which accepted spec, feature flags, support limits or determinism rules
  constrain the change? Check [known exclusions](../../docs/status/KNOWN_RED.md).
- Which test or fixture gets closest to the expected behavior?

Return paths and line numbers with short supporting excerpts, any uncertainty
and the next focused question. Leave implementation to the owning writer.
