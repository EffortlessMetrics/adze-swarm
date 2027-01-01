# Add Adze to a crate

Use Rust 1.95.0 or newer. To start with a complete project instead, run
`cargo install adze-cli --locked` and `adze init calc`. The
[crates.io install receipt for 0.10.0](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/published.txt)
covers Linux x86_64. Windows and macOS were not tested.

## Add the dependencies

Merge the entries into your existing `Cargo.toml` tables. If your crate already
lists default features, add `"pure-rust"` without removing them. To use
unreleased changes, see [how to use a checkout](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/tutorials/quickstart-10-minutes.md#use-the-checkout-in-your-own-crate).

```toml
[dependencies]
adze = "0.11.0"

[build-dependencies]
adze-tool = "0.11.0"

[features]
default = ["pure-rust"]
pure-rust = ["adze/pure-rust"]
```

## Build configuration

Create `build.rs` in the project root:

```rust
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo::rustc-check-cfg=cfg(adze_unsafe_attrs)");
    adze_tool::try_build_parsers(&PathBuf::from("src/lib.rs"))?;
    Ok(())
}
```

The path passed to `try_build_parsers` should point to the file with the grammar module.
For a binary crate with its grammar in the entry point, use `src/main.rs`.

Follow [Quick Start](quickstart.md) to add a grammar and run the parser tests.
Check [Support tiers](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/status/SUPPORT_TIERS.md)
before enabling features outside the typed pure-Rust path.
