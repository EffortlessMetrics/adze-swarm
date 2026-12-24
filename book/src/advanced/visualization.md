# Visualization Tools

A conflict report explains where a grammar permits more than one parser
action. A syntax document shows which interpretation the parser selected
for one input. Start with the view that answers your question.

## Why does the grammar have a conflict?

From the checkout root, run the [visualizer tests](https://github.com/EffortlessMetrics/adze-swarm/blob/main/glr-core/tests/conflict_visualizer_tests.rs).

```sh
cargo test --locked -p adze-glr-core --test conflict_visualizer_tests
```

Read the assertions in `test_report_single_shift_reduce`. In state 3 the
parser can shift the next token and move to state 5 or reduce by rule 0.
The test checks the report in memory. To solve a similar conflict in your
grammar, find the lookahead symbol and the competing rules in the report.
If your language defines a grouping rule, try
[setting precedence](../guide/glr-precedence-resolution.md) and check
the resulting tree.

In `test_dot_graph_conflict_state_colored_red`, the fixture puts a conflict
in state 3. The [graph generator](https://github.com/EffortlessMetrics/adze-swarm/blob/main/glr-core/src/conflict_visualizer.rs)
marks that state in red in the DOT text it returns. To render a graph,
save the returned string as `parse_automaton.dot`. With Graphviz installed,
run the following command in the same directory.

```sh
dot -Tsvg parse_automaton.dot -o parse_automaton.svg
```

Those nodes represent automaton states. The test compares text in memory
and leaves no graph file behind.

## Which interpretation did this input get?

Run the [ambiguity example](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime/examples/glr_ambiguity.rs) from
the checkout.

```sh
cargo run --locked --quiet -p adze --features pure-rust,glr --example glr_ambiguity
```

For `1 + 2 + 3`, find this line in the output.

```text
ambiguity summary: span=0..9 alternatives=2 selected=Some(0) reason=StableStructuralTieBreak
```

Both alternatives cover all nine bytes. The parser chose the first one.
The example checks that extraction from the document yields the same
typed value as a direct parse. See [GLR parsing](glr-parsing.md) for
what the tooling can inspect.
