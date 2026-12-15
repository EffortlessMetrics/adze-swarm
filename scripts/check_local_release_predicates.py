#!/usr/bin/env python3
"""Check the exact package-first predicate passes in a filtered xtask run."""

from __future__ import annotations

import re
import sys
from collections import Counter

# Pin the names independently of the Rust selection. The xtask binary has
# other modules, so its summary legitimately includes filtered-out tests.
CASES = (
    "test_changed_recorded_artifact_refuses_aggregate",
    "test_changed_source_archive_refuses_qualification",
    "test_compiler_image_defects_refuse_qualification",
    "test_complete_fixture_derives_every_predicate",
    "test_declared_aggregate_without_derivation_refuses",
    "test_declared_transformation_must_match_the_archives",
    "test_derivation_is_repeatable_and_agrees_with_the_retained_aggregate",
    "test_dirty_source_refuses_qualification",
    "test_every_refusal_names_the_rejected_evidence",
    "test_install_journal_defects_refuse_qualification",
    "test_installed_starter_defects_refuse_qualification",
    "test_locked_resolution_defects_refuse_qualification",
    "test_missing_or_changed_archives_refuse_qualification",
    "test_missing_provenance_receipt_refuses_every_predicate",
    "test_receipt_computes_qualification_from_the_same_evidence",
    "test_release_graph_disagreement_refuses_qualification",
    "test_retained_aggregate_must_match_current_evidence",
    "test_served_lock_must_name_the_verified_registry",
    "test_stale_selected_version_refuses_qualification",
    "test_stale_source_identity_refuses_journal_bound_predicates",
    "test_starter_manifest_isolation_rejects_checkout_edges",
    "test_unparseable_provenance_receipt_refuses_without_panicking",
    "test_verify_lock_rows_refuses_unpinned_dependencies",
    "test_whole_run_refuses_incomplete_or_unplanned_journal_evidence",
    "test_whole_run_rejects_a_different_executable_project_or_starter_result",
    "test_whole_run_requires_five_ordered_operations_and_their_digests",
)


def main() -> int:
    lines = sys.stdin.read().splitlines()
    expected = Counter(f"test local_release_predicates::tests::{name} ... ok" for name in CASES)
    actual = Counter(line for line in lines
                     if line.startswith("test ") and not line.startswith("test result:"))
    if actual != expected:
        print(f"Missing predicate passes: {dict(expected - actual)}", file=sys.stderr)
        print(f"Unexpected predicate results: {dict(actual - expected)}", file=sys.stderr)
        return 1
    summaries = [line for line in lines if line.startswith("test result:")]
    pattern = (
        rf"test result: ok\. {len(CASES)} passed; 0 failed; 0 ignored; 0 measured; "
        r"[0-9]+ filtered out; finished in [0-9]+(?:\.[0-9]+)?s"
    )
    if len(summaries) != 1 or not re.fullmatch(pattern, summaries[0]):
        print(f"Expected one summary with {len(CASES)} passes, got {summaries!r}", file=sys.stderr)
        return 1
    print(f"Verified {len(CASES)} package-first predicate tests.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
