#!/usr/bin/env bash
set -euo pipefail

# The pins were recorded with CRLF. Git can check the same headers out
# with LF, including the copies used when compiling the vendored runtime.
python3 - <<'PY'
import hashlib
from pathlib import Path

ci = Path("tools/ts-bridge/ci")
vendor = ci / "vendor/tree_sitter"
for name in ("api.h", "parser.h"):
    expected = (ci / f"pinned.{name}.sha").read_text().strip()
    for directory in (vendor, vendor / "lib/include/tree_sitter"):
        path = directory / name
        data = path.read_bytes().replace(b"\r\n", b"\n").replace(b"\n", b"\r\n")
        actual = hashlib.sha256(data).hexdigest()
        if actual != expected:
            raise SystemExit(f"Header hash mismatch (ABI drift) in {path}, expected {expected}, got {actual}")
print("Header hashes match ✓")
PY

# Runtime ABI (v15) check using shim. ts-bridge is intentionally outside the
# main workspace member set, so use its manifest path explicitly.
cargo run -q --manifest-path tools/ts-bridge/Cargo.toml --bin tsb-abi-check

echo "ABI verification complete ✓"
