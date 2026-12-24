# Support

## Public Adze Users

For a suspected security vulnerability, follow the
[private reporting instructions](SECURITY.md#reporting-a-vulnerability).

Use public `EffortlessMetrics/adze` for other released-user support requests.

- **Bug reports**: [Open a public Adze issue](https://github.com/EffortlessMetrics/adze/issues/new?template=bug_report.yml)
- For questions, check the [FAQ](./FAQ.md) and [search public issues](https://github.com/EffortlessMetrics/adze/issues). If you still need help, [open a public issue](https://github.com/EffortlessMetrics/adze/issues/new).
- **Feature requests**: [Open a public Adze feature request](https://github.com/EffortlessMetrics/adze/issues/new?template=feature_request.yml)

## adze-swarm Work

Use `EffortlessMetrics/adze-swarm` for development, research, proof, CI
experiments, issue management, and release-candidate preparation.

Before opening swarm work, check the current research board and operating model:

- [research board #617](https://github.com/EffortlessMetrics/adze-swarm/issues/617)
- [release authorization #325](https://github.com/EffortlessMetrics/adze-swarm/issues/325)
- [adze-swarm operating model](docs/reference/adze-swarm-operating-model.md)

Swarm issues and PRs should link to a source-of-truth work item, state the
claim boundary, and include proof commands or the next evidence needed.

## Before Opening An Issue

1. Search the matching repository's existing issues to avoid duplicates.
2. Check the support tiers and proof commands in [`docs/status/SUPPORT_TIERS.md`](docs/status/SUPPORT_TIERS.md).
3. Try to create a minimal reproduction or a concrete research question.

For setup problems, run `adze doctor --path <package> --format json` if the
CLI is available. See [Troubleshooting](book/src/guide/troubleshooting.md)
for the next step. Include the exit code and relevant check after removing
private package names and paths. Omit credentials and environment dumps.

## Release And Install Claims

`adze-swarm` does not authorize release, publish, signing, Cargo-token use, or
crates.io install claims. Those decisions are explicit human release decisions
tracked through #325 or its successor.

## Security Issues

Report security issues [privately by email](SECURITY.md#reporting-a-vulnerability).
Keep reproduction steps and logs out of public issues.
