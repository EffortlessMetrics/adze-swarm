#!/usr/bin/env bash
# Build only the local demo. Never install or update tools on the caller's behalf.
set -euo pipefail
unset CDPATH
export RUSTUP_AUTO_INSTALL=0
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

if ! command -v cargo >/dev/null; then
    echo "Install Rust and Cargo before building the demo." >&2
    exit 1
fi
if ! python3 -c 'import tomllib' 2>/dev/null; then
    echo "Use Python 3.11 or newer (python3) to read Cargo.lock." >&2
    exit 1
fi

version=$(python3 - <<'PY'
import tomllib
with open("Cargo.lock", "rb") as lock:
    packages = tomllib.load(lock)["package"]
versions = [p["version"] for p in packages if p["name"] == "wasm-bindgen"]
if len(versions) != 1:
    raise SystemExit("Expected exactly one wasm-bindgen version in Cargo.lock.")
print(versions[0])
PY
)
actual=$(wasm-bindgen --version 2>/dev/null || true)
if [[ "$actual" != "wasm-bindgen $version" ]]; then
    echo "Cargo.lock needs wasm-bindgen $version. Found ${actual:-no CLI}." >&2
    echo "Install the matching CLI with this command" >&2
    echo "  cargo install wasm-bindgen-cli --version '=$version' --locked" >&2
    exit 1
fi

target=wasm32-unknown-unknown
if ! cargo build --locked --release --target "$target" -p adze-wasm-demo; then
    echo "If the Rust target is missing, run rustup target add $target and try again." >&2
    exit 1
fi
# Follow Cargo's resolved output directory, including any local target-dir override.
output=$(cargo metadata --format-version 1 --locked --no-deps |
    python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')
wasm-bindgen --target web --no-typescript --out-dir wasm-demo/pkg \
    "$output/$target/release/adze_wasm_demo.wasm"

printf 'Serve the demo at http://127.0.0.1:8000/ with\n'
printf '  python3 -m http.server 8000 --bind 127.0.0.1 --directory %q\n' "$PWD/wasm-demo"
