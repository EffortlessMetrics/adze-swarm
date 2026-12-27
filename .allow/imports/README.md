# Imports

Legacy `.adze/goals/` files are historical import evidence only. They do not
authorize implementation, mutation, proof, support, or release state (#916).
The live coordination surface is GitHub issues. #920 removed
`.adze/goals/active.toml` and its checker; `check-spec-system` rejects a new
one in either layout. The native `policy/doc-artifacts.toml` registry remains
enforced by `cargo run -p xtask -- check-doc-artifacts` until #919 moves its
retained structural contract.
