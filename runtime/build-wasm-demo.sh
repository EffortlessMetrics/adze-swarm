#!/usr/bin/env bash
# Keep the old entry point without a separate build, installer or cleanup step.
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
if [[ "${PWD##*/}" != runtime || "${BASH_SOURCE[0]##*/}" != build-wasm-demo.sh ]]; then
    echo "Expected runtime/build-wasm-demo.sh in the Adze checkout." >&2
    exit 1
fi
cd -P -- ..
# A linked child may not run the checkout's own build checks.
if [[ -L wasm-demo || -L wasm-demo/build.sh ]]; then
    echo "Run the demo with the checkout's own wasm-demo/build.sh." >&2
    exit 1
fi
exec bash wasm-demo/build.sh "$@"
