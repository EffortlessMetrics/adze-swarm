---
name: adze-repo-boundaries
description: Check the Adze repository and authority boundary when reviewing a release candidate, promotion, external contribution, sync or migration.
---

# Adze repository boundaries

Read [AGENTS.md](../../../AGENTS.md) and the
[operating model](../../../docs/reference/adze-swarm-operating-model.md).
In a [directed review](../../../.agents/skills/adze-directed-review/SKILL.md),
ask these questions in the current thread.

1. **Where does this change belong?** Ordinary development, tests and candidate
   proof target `EffortlessMetrics/adze-swarm` and its protected `main`.
   Public `EffortlessMetrics/adze` owns external intake, promotion and releases.
   A public sync or work in `adze-dev` needs explicit direction.
2. **Which source was proved?** Record repository, commit, tree, release graph,
   package hashes and platform. Distinguish a source run, a local registry
   install and a public install. Reconcile any delta before carrying evidence
   across a boundary.
3. **Which action was authorized?** Read the latest decision in
   [#325](https://github.com/EffortlessMetrics/adze-swarm/issues/325).
   The [November 28 decision](https://github.com/EffortlessMetrics/adze-swarm/issues/325#issuecomment-7245948984)
   permits a pre-release audit only. The tracker itself grants no authority.
   Without a superseding decision, keep promotion, tags, publishing, signing,
   token use and public install claims out of scope.

For an explicitly authorized transfer, preserve history in a dedicated
promotion or sync PR. Verify source and destination refs and destination
protection. Keep release credentials on the public release surface. Never
copy swarm runner access or secrets across repositories.
