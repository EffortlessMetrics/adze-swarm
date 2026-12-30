# A typed configuration DSL

Parse a retry policy into ordinary Rust values, then teach the parser a new
setting and see how it recovers from a broken build.

```text
retries = 3;
targets = [api, worker];
timeout = 30;
```

The grammar in [`src/lib.rs`](src/lib.rs) returns a `Policy` with three fields.
They hold a `u16`, a `Vec<String>` and an `Option<Timeout>` in that order.
Targets form a nonempty list of ASCII identifiers. The optional timeout
follows the list. A `#` comment ends at the next line ending.

## Run the sample

From the repository root, use the pinned Rust 1.95.0 toolchain. This example
has its own Cargo workspace and uses Adze from the checkout.

```sh
cargo test --locked --manifest-path samples/config-dsl/Cargo.toml
cargo run --quiet --locked --manifest-path samples/config-dsl/Cargo.toml -- samples/config-dsl/fixtures/valid.policy
```

Expect exactly these lines on standard output.

```text
retries=3
targets=api,worker
timeout_seconds=30
```

Try a file with `retries=5;targets=[api,worker,scheduler];`. The CLI prints
`timeout_seconds=unset`. Add `timeout=0;` and the result changes to
`timeout_seconds=0`. A trailing comma in the target list causes a parse error.

To see a conversion error, run the same command with
[`samples/config-dsl/fixtures/overflow.policy`](fixtures/overflow.policy).
The digits match the grammar, but `65536` exceeds `u16`. The numeric leaves use
`try_transform`, so the parser reports the offending byte range. The CLI
writes the diagnostic to standard error, leaves standard output empty and
exits with code 1. Usage and file errors exit with code 2.

The heading gives a one-based line and byte column, followed by a
zero-based byte range with an exclusive end. LF and CRLF start a new
line. A lone carriage return stays on the same line and appears as
`\r` in the excerpt. An ellipsis marks clipped text. The reported byte
range still refers to the complete input.

## Compare a syntax check with a typed conversion

Run both commands from the repository root. The first one builds the `adze`
command from this checkout.

```sh
cargo run --quiet --locked -p adze-cli -- parse samples/config-dsl/src/lib.rs samples/config-dsl/fixtures/overflow.policy --output document-json
cargo run --quiet --locked --manifest-path samples/config-dsl/Cargo.toml -- samples/config-dsl/fixtures/overflow.policy
```

The first command succeeds. In the document, `metadata.outcome` is
`complete`, `diagnostics` is empty and the token at bytes `10..15` is
`65536`. The second command runs the application and exits 1. The
application requests typed values, so converting that same token to
`u16` produces the error. Change it to `65535` in a copy to see the
largest valid value.

## Extend, break, and repair the grammar

Run this test explicitly from the repository root. The ordinary test command
skips it because it makes four Cargo calls in a temporary project.

```sh
cargo test --locked --manifest-path samples/config-dsl/Cargo.toml --test edit_debug -- --ignored --exact grammar_edit_break_repair --nocapture
```

Look for these four lines followed by one passing test.

```text
[config-edit-baseline] rejects_backoff
[config-edit-extension] parses_backoff
[config-edit-break] Cargo rejected MissingBackoffType1138 as expected
[config-edit-repair] parses_backoff_and_delay
```

The [test](tests/edit_debug.rs) copies the actual grammar and [build
script](build.rs) into a fresh crate. It reuses one target directory and the
lockfile resolved on the first build. After each step, it checks the original
files, the inputs for that step and the unrelated files in the project and
target directories. Each successful build must run its own named test. Repair
adds an alias that the previous parser rejected, so a stale parser fails the
new test.

For offline use, first run
`cargo fetch --locked --target host-tuple --manifest-path samples/config-dsl/Cargo.toml`
while connected. Set `CARGO_NET_OFFLINE=true` in your shell for the test so
the nested Cargo calls inherit the setting.

## Make the edits yourself

Create a new sibling directory, such as `samples/retry-lab`, so the relative
Adze dependency paths still resolve. Copy `Cargo.toml`, `Cargo.lock`,
`build.rs`, `src/`, `fixtures/` and `tests/contract.rs` there, preserving the
directory layout. Work in the copy and keep its `target/` directory throughout.

Leave `tests/diagnostics.rs` and `tests/edit_debug.rs` behind. They test the
original grammar and use `backoff` and `delay` as examples of unknown
settings, so they fail once your grammar accepts those words.

To work outside the checkout, copy the same files anywhere and change the two
relative paths in the copied `Cargo.toml` to point at the checkout. A copy
with the original `../../` paths stops with `failed to load manifest for
dependency 'adze'`. The lockfile still matches, so keep `--locked`. The copy
does not inherit the checkout's toolchain file. Use Rust 1.95.0 or newer there.

```toml
[dependencies]
adze = { path = "/path/to/adze-swarm/runtime", default-features = false }

[build-dependencies]
adze-tool = { path = "/path/to/adze-swarm/tool" }
```

1. **Check the baseline.** Append the following test to `tests/contract.rs`
   and run `cargo test --locked --test contract`. All ten tests should pass.
   The new test checks that the parser rejects the name `backoff`.

   ```rust
   #[test]
   fn retry_delay() {
       let source = "retries=3;targets=[api];backoff=7;";
       let errors = grammar::parse(source).expect_err("unknown backoff");
       assert_eq!(errors.first().expect("diagnostic").byte_span(), 24..31);
   }
   ```

2. **Extend.** In `src/lib.rs`, add `pub backoff: Option<Backoff>,` immediately
   after `timeout` in `Policy`. Copy the `Timeout` definition with its derive
   attribute. Name the copy `Backoff`, rename its private `_timeout` field
   `_keyword` and change the first leaf to `#[adze::leaf(text = "backoff")]`.
   Keep the `source` line in `retry_delay` and replace the next two lines
   with these assertions. Rerun the same command. All ten tests should pass.

   ```rust
   let policy = grammar::parse(source).expect("backoff");
   assert_eq!(policy.backoff.expect("present").seconds, 7);
   ```

3. **Break.** Change only the new field type to
   `Option<MissingBackoffType1138>`. Rerun the tests. Look for the missing
   type by name in the build error. A dependency download error means Cargo
   never reached this check.
4. **Repair.** Restore `Option<Backoff>`. Change the keyword attribute on
   `Backoff` to `#[adze::leaf(pattern = "backoff|delay")]`. Add these lines
   inside `retry_delay` and run the tests again.

   ```rust
   let source = "retries=3;targets=[api];timeout=30;delay=7;";
   let policy = grammar::parse(source).expect("delay alias");
   assert_eq!(policy.timeout.expect("timeout").seconds, 30);
   assert_eq!(policy.backoff.expect("delay").seconds, 7);
   ```

The [automated checks](tests/support/edit_debug_contract.rs) also distinguish
an absent backoff from zero, exercise `65535` and verify the exact conversion
error range for `65536`. The [sample CLI](src/main.rs) still prints only the
original three settings. Inspect the new field in your test.
