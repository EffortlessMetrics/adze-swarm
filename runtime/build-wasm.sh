#!/usr/bin/env bash
# Compile the runtime alone. The generated arithmetic demo has its own bindings.
set -euo pipefail
unset CDPATH
export RUSTUP_AUTO_INSTALL=0
# Preserve directory names ending in a newline.
script_dir=.
if [[ "${BASH_SOURCE[0]}" == */* ]]; then
    script_dir=${BASH_SOURCE[0]%/*}
fi
if [[ -L "${BASH_SOURCE[0]}" || -L "$script_dir" ]]; then
    echo "Run the build script directly from its checkout." >&2
    exit 1
fi
cd -P -- "$script_dir"
if [[ "${PWD##*/}" != runtime || "${BASH_SOURCE[0]##*/}" != build-wasm.sh ]]; then
    echo "Expected runtime/build-wasm.sh in the Adze checkout." >&2
    exit 1
fi
cd -P -- ..

cargo build --locked -p adze --target wasm32-unknown-unknown \
    --no-default-features --features wasm

echo "Built the Adze runtime for wasm32-unknown-unknown."
echo "For the browser example, run ./wasm-demo/build.sh from the repository root."
