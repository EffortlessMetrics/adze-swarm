# ts-bridge: Tree-sitter to GLR Runtime Bridge

This advisory tool experiments with extracting parse tables from compiled
Tree-sitter grammars and converting them into data that Adze runtime experiments
can inspect.

> **Support status:** `tools/ts-bridge/` is outside the stable Adze parser
> product contract. The current proof is smoke-level and advisory. It should not
> be described as a production bridge, full imported-grammar compatibility, or a
> stable Tree-sitter interop surface until support tiers promote a narrower
> slice with proof.

## Features

- **Table extraction experiments**: parse-table data can be extracted from a
  compiled grammar for inspection and follow-on runtime work.
- **ABI guards**: pinned Tree-sitter v15 checks and header hash verification
  catch obvious drift.
- **Advisory parity work**: optional tests and fixtures provide signal, not a
  full Tree-sitter compatibility guarantee.

## Building

### Advisory Build
```bash
# Build with the vendored shim/runtime used by the advisory smoke path.
cargo build --manifest-path tools/ts-bridge/Cargo.toml

# Run the ABI verification
cargo run --manifest-path tools/ts-bridge/Cargo.toml --bin tsb-abi-check

# Optional: link a system libtree-sitter instead of the vendored runtime.
# pkg-config must find `tree-sitter`, for example from libtree-sitter-dev.
cargo build --manifest-path tools/ts-bridge/Cargo.toml --no-default-features --features link-system-ts
```


## Usage

### Extract Parse Tables (dynamic loading)

Load only trusted Tree-sitter grammar libraries. Their native code runs in the
current process. For the experimental Rust API, raw entry points require
`unsafe { ts_bridge::extract(entry) }` and the library must stay loaded through
the call. With `with-grammars`, use `ts_bridge::json_language()` followed by
`ts_bridge::extract_language(&language)` for the linked JSON grammar.

```bash
# Extract from a compiled Tree-sitter grammar library.
cargo run --manifest-path tools/ts-bridge/Cargo.toml -- path/to/libtree-sitter-json.so output.json tree_sitter_json

# The output will be a JSON file containing:
# - Symbol names and counts
# - Parse rules with deterministic IDs for this extraction
# - Action table (for terminals) 
# - Goto table (for non-terminals)
# - Start symbol detection

# Or extract the linked JSON grammar directly to stdout.
cargo run --manifest-path tools/ts-bridge/Cargo.toml --features with-grammars --bin extract-json > output.json
```

### Verify ABI Stability
```bash
# Check header hashes and runtime ABI version
./tools/ts-bridge/scripts/abi-hash.sh
```

## Testing

### Basic Tests (always run)
```bash
cargo test --manifest-path tools/ts-bridge/Cargo.toml --test basic
```

### Parity Tests (requires tree-sitter-json)
```bash
# Enable with-grammars feature for optional grammar-linked tests.
cargo test --manifest-path tools/ts-bridge/Cargo.toml --features with-grammars -- --nocapture

# Exercise the extracted tables through Adze's batch and streaming GLR drivers.
./scripts/test-glr-parity.sh
```

The script requires all five tests across the four GLR targets to pass. The
`json-parity` tests run the standalone bridge against the pinned JSON grammar
and read its output directly. No pre-generated grammar file is required.

## Architecture

The bridge works by:
1. Loading a compiled Tree-sitter grammar (`.so`/`.dll`/`.dylib`)
2. Using FFI shim to call Tree-sitter's table access functions
3. Extracting parse table data with checked type conversions
4. Serializing to JSON for consumption by GLR runtime or static generation

### Key Components

- `ffi/shim.c`: C shim that interfaces with Tree-sitter API
- `src/extract.rs`: Core extraction logic with width checks and buffer safety
- `src/schema.rs`: Data structures for parse table representation
- Optional system-linked builds use `link-system-ts`; the default smoke path
  uses vendored Tree-sitter runtime sources.

### Safety Features

- **Width checks**: Unrepresentable symbol, state and rule IDs fail extraction in both debug and release builds.
- **Dynamic buffer allocation**: Action buffers expand as needed (no truncation)
- **ABI guards**: Runtime version checks prevent silent breakage

## ABI Stability

We pin to Tree-sitter language version 15 and use multiple layers of protection:
- System library integration with libtree-sitter-dev
- Runtime ABI version checks via `tsb_language_version()`
- SHA-256 hash verification of critical headers

## Buffer Management

The extractor reuses a buffer across cells and grows it to the action count in
each header. An incomplete read fails extraction.

## Important Notes

- **Incremental parsing**: Not supported.
- **External scanners**: The output counts the external tokens. It holds no
  scanner, so a grammar that needs one cannot be parsed from the JSON alone.
- **Field names**: The output holds each rule's production ID, not the names of
  its fields.

## Advisory Checklist

✅ Run `tsb-abi-check` to verify ABI compatibility
✅ Execute `abi-hash.sh` to verify header integrity
✅ Run optional parity tests with actual grammars when available
✅ Verify extracted JSON contains plausible data for the targeted grammar

Passing this checklist is useful interop evidence, not a Stable product claim.
