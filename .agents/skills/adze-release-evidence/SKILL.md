---
name: adze-release-evidence
description: Audit an Adze local registry, installation, starter or release receipt. Separate command completion, artifact identity, package qualification and promotion authority.
---

# Review a package journey

Stay in the [current review](../adze-directed-review/SKILL.md). Use
[AGENTS.md](../../../AGENTS.md), the
[candidate plan](../../../docs/release/candidate-receipt-plan-0.10.0.md)
and the [verification guide](../../../docs/reference/verification.md).
Check live authority before any action. A local trial grants no signing,
registry publication or public promotion authority.

**What was supposed to run?** Pin the version, source, OS and selected
release graph. Determine the dependency set for each operation from its
original inputs. Follow the packaged CLI lock and the generated starter
manifest separately. Identify build dependencies and target-specific
conditions. Ask which package would be missed by checking only the CLI.

**Which bytes did it use?** Trace original archives through served archives,
index and locks to Cargo's metadata and build messages. Compare the retained
command output with the files the reader consumes. Match the executable from
the compiler to the installed binary actually invoked. Check working directories,
Cargo configuration and paths for checkout dependencies or a preinstalled CLI.

**Can the reader distinguish success from a false claim?** Replay an authentic
positive case. On a disposable copy, change one meaningful fact, update its
immediate digest and test that the expected predicate rejects the contradiction.
Check that the reader still accepts the unmodified original. Keep the receipt
and raw outputs intact.

**Would a partial journey pass?** Check the complete error stream and
natural exit for each expected rejection. Remove the second diagnostic,
append an unrelated failure or restore stale output on a copy. Would the
reader notice? Then compare the live result with a fresh read of the saved
files and the exported workflow artifact. Check each reader separately.
See [install checks](../../../docs/reference/verification.md#check-an-install-receipt).

**What remains unproved?** Report the terminal status of each command,
the individual predicate verdicts and the aggregate for that candidate.
Keep Linux and Windows observations separate. Return missing evidence and
the next permissible check to the same thread. A green workflow can still
have produced an unqualified install receipt.
