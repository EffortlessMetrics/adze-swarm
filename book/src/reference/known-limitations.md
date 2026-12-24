# Known Limitations

For a first project, start with the [pure-Rust tutorial](../getting-started/quickstart.md).
Typed extraction for supported generated grammars is Stable. Other uses
reach different parts of Adze with different guarantees.

## What to check before you integrate

| Task | Current boundary | Try this |
| --- | --- | --- |
| Evaluate input | A syntactically valid token can fail to convert to a Rust value. | Use `try_transform` and [test overflow](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/usage-examples.md#error-handling). |
| Show syntax errors | `parse_document` can return an error or a document with diagnostics. The document API is Stabilizing. | Check [both outcomes](../guide/error-recovery.md) before using the tree. |
| Interpret ambiguous syntax | GLR conflict routing is Stabilizing for documented conflict classes. | Inspect the [selected tree and ambiguity summaries](../advanced/glr-parsing.md). |
| Port an editor integration | The Tree-sitter adapter covers selected-tree operations. Query matching covers a subset. Both are Stabilizing. | [Test a real query](../guide/query-patterns.md) against the source you will display. |
| Apply edits | Incremental parsing is experimental and can reparse the entire file. | Check [fallback metadata](../guide/incremental-parsing.md). |
| Use a scanner | External scanner integration is experimental. | Check [valid symbols and token lengths](../advanced/external-scanners.md) in each parser state. |
| Start a language server | The prototype emits files to inspect. | Read [what it generates](../guide/lsp-generation.md) before planning editor integration. |

The [CLI reference](cli-reference.md) explains which commands build and
run project code. Only work with a project you trust. For a new language,
check [the role of the example grammars](language-support.md) before
depending on them.

See the [support tiers](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/status/SUPPORT_TIERS.md) for the full
list, the tests behind each entry and the limits of the available evidence.
