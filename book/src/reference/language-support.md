# Language Support

Adze generates a parser from the grammar you supply. To start a small
language, try the [arithmetic tutorial](../getting-started/quickstart.md)
or the [configuration language](https://github.com/EffortlessMetrics/adze-swarm/tree/main/samples/config-dsl).
The latter has comments, lists, optional settings and an exercise that
changes the grammar.

## Find a relevant example

The [grammar directories](https://github.com/EffortlessMetrics/adze-swarm/blob/main/grammars/README.md) contain integration
fixtures. Choose one for the behavior you want to study.

| Interest | Example | What to check |
| --- | --- | --- |
| Indentation | [Python](https://github.com/EffortlessMetrics/adze-swarm/blob/main/grammars/python/README.md#tested-syntax) | How a scanner turns indentation into tokens, and how to compare trees with CPython |
| A smaller language | [Simple Python](https://github.com/EffortlessMetrics/adze-swarm/tree/main/grammars/python-simple) | Which rules the subset actually defines |
| JavaScript statements and expressions | [JavaScript](https://github.com/EffortlessMetrics/adze-swarm/blob/main/grammars/javascript/README.md#tested-syntax) | How `let a=10,b,c=30;` preserves initializers and `a = b = 2;` groups to the right |
| Ambiguity | [GLR example](../advanced/visualization.md#which-interpretation-did-this-input-get) | Which interpretation the parser selects for `1 + 2 + 3` |
| Statements that end at a line break | [Go](https://github.com/EffortlessMetrics/adze-swarm/tree/main/grammars/go) | The [tested syntax and its limits](https://github.com/EffortlessMetrics/adze-swarm/blob/main/grammars/go/STATUS.md) |
| Grammar initialization | [Vector wrapper](https://github.com/EffortlessMetrics/adze-swarm/tree/main/grammars/test-vec-wrapper) | The [limits of the construction check](https://github.com/EffortlessMetrics/adze-swarm/blob/main/grammars/test-vec-wrapper/SMOKE_STATUS.md) |

Before adopting a grammar, test a representative set of your own files,
including malformed input. Check the exact values, diagnostics and source
ranges your integration needs. These examples carry no guarantee of full
language coverage.

## Working with Tree-sitter

To traverse the selected tree, check the
[compatibility guide](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/tree-sitter-compatibility.md).
The experimental bridge extracts tables from a compiled grammar. Its smoke
checks are advisory. See [language support](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/language-support.md)
and [known limitations](known-limitations.md) before planning a port.
