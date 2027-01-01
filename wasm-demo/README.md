# Explore the generated arithmetic parser

Edit an expression, select a tree node to highlight its source, or copy the
complete [versioned document](../docs/specs/ADZE-SPEC-0008-json-cli-wasm-projections.md)
as JSON. The [arithmetic grammar](../example/src/arithmetic.rs) runs in your
browser. No application server or JavaScript package manager is needed.

**Support is [Advisory](../docs/status/SUPPORT_TIERS.md).** Merge checks
build it and run its parser under Node.js. This unpublished example provides a local browser exercise.
It makes no stable browser, package or JavaScript API promise. For an application,
start with the [Rust quickstart](../QUICK_START.md).

## Build and run

Start at the repository root with Rust, Bash and Python 3.11 or later.
Install the Rust target and a `wasm-bindgen` CLI matching the version in
[Cargo.lock](../Cargo.lock). The build script checks the version and prints the
required installation command if your CLI is missing or out of date.

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version '=0.2.121' --locked
```

After setup, build and serve in one command. The `&&` keeps the server
from starting with an older parser if the build fails.

```bash
./wasm-demo/build.sh &&
  python3 -m http.server 8000 --bind 127.0.0.1 --directory wasm-demo
```

Visit [the playground](http://127.0.0.1:8000/) while the server is running.
Use HTTP because opening the HTML from disk can block JavaScript modules and
WebAssembly. The server exposes only the demo directory on the loopback
interface. Stop it with Ctrl+C.

The script runs a locked release build and writes the web bindings to
`wasm-demo/pkg/`. From another directory, use the path to the script in
your checkout. Run the build scripts directly and keep the scripts and
their directories free of symlinks. The scripts set
`RUSTUP_AUTO_INSTALL=0` so recent rustup versions fail if the pinned compiler
is missing. Install that compiler first. Cargo may fetch locked dependencies.
Rebuild after changing Rust or the grammar, then reload the page.
Each build clears only the generated `adze_wasm_demo.js` and
`adze_wasm_demo_bg.wasm` files in `pkg/`. If a rebuild fails while a server is
running, reload to see the setup instructions. An already open page keeps its
loaded parser until you reload it.

If the page says it cannot load WebAssembly, check the build finished and
that the server can read both generated files in `pkg/`.

### Older runtime commands

From the checkout root, `./runtime/build-wasm-demo.sh` delegates to this
same build. Serve `wasm-demo/`, even when using the older command. The
wrapper no longer cleans either `pkg/` directory or creates an npm package.

For a runtime-only build, use `bash runtime/build-wasm.sh`. This compiles
the `adze` library with its `wasm` feature. It does not install a Rust target
or generate JavaScript bindings. The old page expected a `WasmParser`
constructor that the runtime library does not export.

On a POSIX host, run `python3 -B scripts/test_wasm_entry_points.py` to check
command selection, failure handling and preservation of unrelated files
without installing any tools or starting a build.

## What to try

| Input | Expected result |
| --- | --- |
| `8 - 3 * 2` | Subtract at the root. Selecting Multiply highlights `3 * 2` at bytes `4..9`. |
| `8 - 3 - 1` | The first subtraction is the left child of the second. |
| `8 + 3` | The unsupported `+` is reported at bytes `2..3`. |
| `2147483648` | A digit token was recognized, but conversion to `i32` failed. |

This grammar accepts whole numbers from 0 through 2147483647, whitespace,
`-` and `*`. It has no unary minus, parentheses or addition. The example
limits input to 128 UTF-8 bytes to bound synchronous work. Ranges are
zero-based byte offsets and exclude the end. A character can span multiple
bytes.

JavaScript handles empty and over-limit input. For each other edit it calls
`parse_arithmetic_document` once. Rust requires `ParseOutcome::Complete` and
checks `document.ast::<Expression>()` on that document. Success returns the
existing `adze.document.v1` JSON. The diagram hides grammar wrappers, whitespace
and punctuation, and uses a vertical outline for longer expressions. JSON
includes the original concrete tree. An error clears the previous result
and shows the Rust diagnostic.

The separate `parse_arithmetic` text preview remains available. The demo
no longer exports the `parse_python` and `get_parser_stats` placeholders.
The optional `console_error_panic_hook` feature enables the startup hook.

## Verify a change

Run the native assertions and the advisory target checks from the root.

```bash
cargo test --locked -p adze-wasm-demo
cargo check --locked --manifest-path wasm-demo/Cargo.toml --target wasm32-unknown-unknown
cargo test --locked --manifest-path wasm-demo/Cargo.toml --target wasm32-unknown-unknown --no-run
```

Run the built parser without a browser, as the merge checks do. This needs
Node.js and was tried with version 22.

```bash
./wasm-demo/build.sh && node wasm-demo/check.mjs
```

With the freshly built demo served as above, open
[the browser checks](http://127.0.0.1:8000/check.html).
Look for ten checks and **All checks passed.** They exercise the real module,
including both precedence trees, source selection, JSON, UTF-8 diagnostics,
overflow, size limits and recovery. Only they cover
the page itself. For keyboard testing, Tab to a node and press Enter or Space
to select it. Copy JSON uses the clipboard when available and otherwise
selects the text for manual copying.
