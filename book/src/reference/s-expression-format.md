# S-expression format

The language tests in [the golden harness](https://github.com/EffortlessMetrics/adze-swarm/blob/main/golden-tests/src/lib.rs)
serialize one view of the native parse tree for comparison. The helper
`tree_to_sexp` is private to those tests. Applications that need source
ranges or diagnostics can [parse a document](api.md).

## Read a saved tree

The [JavaScript example](../development/golden-tests.md) parses a semicolon
followed by a newline. Its [saved projection](https://github.com/EffortlessMetrics/adze-swarm/blob/main/golden-tests/javascript/expected/canary_expression.sexp)
is small enough to read in full.

```text
(Program
  (StatementList
    (StatementList_Statements_statements_vec_contents
      (Statement
        (Statement_Empty
          (EmptyStatement
            ";"
          )
        )
      )
    )
    ""
  )
)
```

Read from the outside in. `Program` is the root. The collection and enum
wrappers come from the bundled grammar. The quoted semicolon is an anonymous
token. The empty string stands for an optional last statement that is absent
from this input. A different spelling, order or level of nesting changes the serialized
bytes, even when the input parses successfully.

## Formatting rules

| Input in the native tree | Representation in the harness |
| --- | --- |
| Named node with children | Parenthesized kind followed by its projected children, indented two spaces per level |
| Named leaf | Kind and escaped, quoted source text, such as `(Module "")` for the empty Python fixture |
| Anonymous node | Quoted source text |
| Anonymous lexical whitespace extra | Omitted only when the child is a nonempty whitespace leaf with no error or missing flag |

The formatter escapes quotes, backslashes, newlines, carriage returns and
tabs. It writes other control characters with a Unicode escape. A space
inside a string, a named extra or a comment can carry meaning. Removing all
whitespace before comparison would hide changes to those inputs.

## What the text leaves out

No field labels, source positions or diagnostic flags appear as metadata in
this format. For example, the semicolon spans bytes `0..1` while the root
covers `0..2`. The final newline spans `1..2` and advances from point `(0, 1)` to
`(1, 0)`.
Only a separate assertion on the original tree can check those ranges.

The checked-in hash is over the UTF-8 bytes produced by the formatter.
Adding a final newline to the saved text changes its digest. Tree-sitter CLI
output can also include positions and different node names. Keep it separate
when [reviewing a reference](../guide/golden-tests-maintenance.md).
