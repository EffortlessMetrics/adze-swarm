#!/usr/bin/env bash
# Compile the runtime alone. The generated arithmetic demo has its own bindings.
set -euo pipefail
unset CDPATH
export RUSTUP_AUTO_INSTALL=0
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

cargo build --locked -p adze --target wasm32-unknown-unknown \
    --no-default-features --features wasm

echo "Built the Adze runtime for wasm32-unknown-unknown."
echo "For the browser example, run ./wasm-demo/build.sh from the repository root."
