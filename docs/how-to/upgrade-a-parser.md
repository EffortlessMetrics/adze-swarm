# Upgrade an existing Adze parser

Keep your grammar, `build.rs`, application and tests. Change the **runtime and
build tool together**. This guide uses two source checkouts with Rust 1.95.0.
It makes no assumption about which versions are available on crates.io.

## 1. Save a working baseline

If your application has no lockfile, run `cargo test` to create one. Run
`cargo test --locked` in your application and keep the output. Save
`Cargo.toml`, `Cargo.lock` and the Git revision of your current Adze checkout.
If you inherit dependencies, save the workspace `Cargo.toml` too.

Include a valid expression with a known result and a syntax error with a
known location. Check your hand-written `Extract` implementations too.

## 2. Change only the dependencies

For example, put your application next to two Adze checkouts named `adze-old`
and `adze-candidate`. In the application's manifest, change the path prefix
on **both** dependencies. Keep the features you already use.

```diff
 [dependencies]
-adze = { path = "../adze-old/runtime", default-features = false }
+adze = { path = "../adze-candidate/runtime", default-features = false }

 [build-dependencies]
-adze-tool = { path = "../adze-old/tool" }
+adze-tool = { path = "../adze-candidate/tool" }

 [features]
 default = ["pure-rust"]
 pure-rust = ["adze/pure-rust"]
```

If you also name `adze` in dev-dependencies, point that entry at the same
runtime. Update matching version requirements if you pin both paths and versions.
For inherited dependencies, edit the workspace declaration.

Run these commands in your application. The first run lets Cargo update the
lockfile for the new dependency graph. Review that diff before keeping it.

```sh
cargo test
cargo tree --locked --depth 1
cargo test --locked
```

Check the paths and versions for both `adze` and `adze-tool`. Compare the same
test names, values, byte ranges and error cases with the baseline. If a build
fails, keep its first error and check for mixed dependency sources before
changing your grammar. Generating a new starter would replace the code you
need to test.

**Rollback** by restoring the saved manifests, lockfile and prior Adze source
revision, then running `cargo test --locked` again.

## 3. Reproduce the checked example

On Linux with Rust 1.95.0, the preserved
[0.9.0 consumer](https://github.com/EffortlessMetrics/adze-swarm/tree/174f9dfb646cafb8a3df901e0629089c12cc32a5/samples/downstream-demo)
and [manual extractor](https://github.com/EffortlessMetrics/adze-swarm/blob/174f9dfb646cafb8a3df901e0629089c12cc32a5/runtime/tests/extract_open_contract.rs)
needed **no source edits** with
[0.10.0 source `1267c17c`](https://github.com/EffortlessMetrics/adze-swarm/commit/1267c17cbce023966930ef5665d40f2504c09cc9).
The rollback pin for this example is `174f9dfb646cafb8a3df901e0629089c12cc32a5`.

Run the [upgrade test](../../xtask/tests/consumer_upgrade.rs) from an Adze
checkout to compare that baseline with your **committed HEAD**. A shallow
clone may need `git fetch --no-tags --depth=1 origin 174f9dfb646cafb8a3df901e0629089c12cc32a5`
first. Cargo may download dependencies for both lockfiles.

```sh
cargo test --locked -p xtask --test consumer_upgrade -- --ignored --exact preserved_consumer_upgrade --nocapture
```

The test builds two private copies with the same consumer files and relative
paths. Each uses its own Adze sources, workspace manifest and lockfile, without
the checkout's local Cargo patch or warning suppression.

The unchanged consumer manifest inherits its `serde_json` dev-dependency from
the workspace. In the pinned example, `174f9dfb` declared `1.0` and locked
`1.0.149`. At `1267c17c`, the workspace declared `1.0.157` and locked
`1.0.157`. Both enabled `preserve_order`.

The pure-Rust application prints the following on both runs.

```text
input: 1 + 2 * 3
typed AST: Add(Number(1), (), Mul(Number(2), (), Number(3)))
```

Each copy must pass the same 25 library tests and three
[open-trait](../adr/ADZE-ADR-0008-extract-is-an-open-trait.md) tests. The
library tests also enable the consumer's original `ts-compat` dev-dependency.
They check, among other things, that `1 + @` reports `number` at bytes `4..5`.
Finally the test deliberately changes an `Extract` default in the temporary
candidate. Only the test for that default should fail. The outer test passes
when it sees the expected failure.

The printed directory under `target/consumer-upgrade/` contains the source
and fixture identities, application output, test names, counts and logs.
The temporary copies include the historical consumer, so their proof receipts
report a modified tree. The corresponding `source.txt` records its Git tree ID.

This checks one source upgrade. The historical grammar still unwraps its numeric
conversion and does not cover overflow. For user input, use the
[fallible conversion recipe](../reference/parser-cookbook.md#fallible-numeric-conversion).
Other profiles, registry installation and general compatibility need separate
[verification](../status/SUPPORT_TIERS.md).
