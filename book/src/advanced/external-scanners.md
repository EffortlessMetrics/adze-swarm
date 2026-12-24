# External Scanners

A scanner can remember information between tokens. An indentation scanner,
for example, needs to remember earlier indentation levels to decide where
a block ends. Start with an [ordinary leaf rule](../guide/grammar-definition.md#leaf-nodes)
if a token depends only on the text at the current position.

External scanners are experimental. To see how the Rust runtime checks a
scanner's answer, run the [dispatch tests](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime/tests/external_scanner_valid_symbols_dispatch_test.rs)
from the Adze checkout.

```sh
cargo test --locked -p adze --test external_scanner_valid_symbols_dispatch_test
```

## Read the two cases

The test grammar has two external symbols, `10` and `11`. The second
entry is at index `1`. The runtime passes a `valid_symbols` slice to the
scanner to tell it which entries the current parser state can accept.

| Allowed symbol | Scanner behavior | Runtime result |
| --- | --- | --- |
| `10` | The scanner ignores the mask and returns index `1`. | `None` |
| `11` | The scanner checks `valid_symbols[1]` and returns index `1` with length `2`. | `Some((1, 2))` |

If a scanner returns nothing for input you expect it to accept, inspect
the mask and the reported token length first. The runtime also rejects
a match of length zero.

## Write a scanner

Read the [Rust traits](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime/src/external_scanner/types.rs) and
[scanner implementations](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime/src/external_scanner/scanners.rs).
Implement `scan`, `serialize` and `deserialize`. Check the allowed symbols
before consuming a token. Test that the scanner restores its state after
saving it and that it declines unexpected input.

The [external word fixture](https://github.com/EffortlessMetrics/adze-swarm/blob/main/example/src/external_word_example.rs)
shows how to exercise a generated grammar. The
[C interface](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime/src/external_scanner_ffi.rs) is a separate
integration path. Verify it with the scanner and platform you intend to use.
