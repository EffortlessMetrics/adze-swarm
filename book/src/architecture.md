# Architecture

One set of Rust types describes the grammar and the values your program
uses. A build script generates a parser from those types. The compiler
combines that parser with code from an attribute macro.

```text
                         Rust types and attributes
                                 /       \
                                /         \
                 build script reads        compiler expands
                 the grammar source        the grammar macro
                             |                     |
                             v                     |
               grammar, lexer, parse tables        |
                             |                     |
                             v                     v
                  Rust file in OUT_DIR ----> grammar module
                                                   |
                                                   v
                                           application + adze
```

## Crate organization

| Crate | Responsibility |
| --- | --- |
| [`adze-tool`](https://github.com/EffortlessMetrics/adze-swarm/tree/main/tool) | Reads grammar source in the build script and writes generated files. |
| [`adze-common`](https://github.com/EffortlessMetrics/adze-swarm/tree/main/common) | Shares grammar processing code between the build tool and macro. |
| [`adze-ir`](https://github.com/EffortlessMetrics/adze-swarm/tree/main/ir) | Represents symbols, rules and their relationships. |
| [`adze-glr-core`](https://github.com/EffortlessMetrics/adze-swarm/tree/main/glr-core) | Computes grammar facts and constructs parse tables. It also provides GLR parsing machinery. |
| [`adze-tablegen`](https://github.com/EffortlessMetrics/adze-swarm/tree/main/tablegen) | Generates lexer, table and node metadata code. |
| [`adze-macro`](https://github.com/EffortlessMetrics/adze-swarm/tree/main/macro) | Includes generated Rust and implements typed extraction. |
| [`adze`](https://github.com/EffortlessMetrics/adze-swarm/tree/main/runtime) | Runs the parser and provides the document and extraction APIs. |

Use [the package guide](microcrates.md) for the other crates. The
[`runtime2` experiments](https://github.com/EffortlessMetrics/adze-swarm/tree/main/runtime2) are separate from the application
dependency `adze`.

## Build pipeline

Use [the user guide](guide/architecture.md) to trace an arithmetic
grammar. The [parser generation walkthrough](guide/parser-generation.md)
shows how to inspect the resulting Rust and JSON files. If an edit
fails to reach the parser, look at the inputs the build script tracks
before changing runtime code.

## Runtime

For a typed value, call `grammar::parse(source)`. The generated code uses
the `Extract` trait to build your types. For syntax or tooling, call
`grammar::parse_document(source)` and handle the returned result.

```text
source
  ├─ parse           → typed value or errors
  └─ parse_document  → document or errors
                         ├─ selected syntax, ranges, diagnostics
                         ├─ ambiguity summaries
                         └─ ast::<Root>() → typed value or errors
```

Each initial call starts a parse. If you already have a document,
extract the value from that same snapshot. The
[API reference](reference/api.md) explains how syntax and conversion
errors differ.

## Key design decisions

- A grammar change can affect both the generated table and value
  extraction. Check an input that distinguishes the old and new versions.
- A table can still have multiple actions after precedence resolution.
  See [GLR parsing](advanced/glr-parsing.md) for how features and lexer
  capabilities affect the engine choice.
- Editor-facing ranges belong to one source snapshot. Check the new
  document after [an edit](guide/incremental-parsing.md).

## Further reading

- [Track a change through the implementation](development/architecture.md).
- [Measure a build or a parse](guide/performance.md).
- [Check the support level of an integration](reference/known-limitations.md).
