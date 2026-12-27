"""Synthetic controls for generated profile selection, separate from native proof."""

from __future__ import annotations

import json
import unittest

if __package__:
    from .test_run_required_test import PASS, WRAPPER, synthetic
else:
    from test_run_required_test import PASS, WRAPPER, synthetic


def output(names: list[str], filtered: int = 0) -> bytes:
    rows = [f"running {len(names)} tests", *(f"test {name} ... ok" for name in names)]
    summary = PASS.replace(b"1 passed", f"{len(names)} passed".encode())
    return ("\n".join(rows) + "\n").encode() + summary.replace(
        b"0 filtered", f"{filtered} filtered".encode()
    )


class GeneratedSelection(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cases = json.loads(WRAPPER.with_name("required-test-suites.json").read_bytes())
        cls.suites = {
            "generated-lr": cases["generated-engines"] + cases["generated-lr-only"],
            "generated-glr": cases["generated-engines"] + cases["generated-glr-only"],
            "streaming-depth": cases["streaming-depth"],
            "streaming-failures": cases["streaming-failures"],
            "document-projections": cases["document-projections"],
            "generated-compat": cases["generated-compat"],
            "field-consumers": cases["field-consumers"],
            "document-storage": cases["document-storage"],
        }

    def test_another_profile_cannot_stand_in(self) -> None:
        for required, observed in [
            ("generated-lr", "generated-glr"),
            ("generated-glr", "generated-lr"),
            ("streaming-failures", "streaming-depth"),
            ("document-projections", "generated-compat"),
            ("generated-compat", "document-projections"),
            ("field-consumers", "generated-compat"),
            ("document-storage", "field-consumers"),
            ("field-consumers", "document-storage"),
        ]:
            with self.subTest(required=required, observed=observed):
                result = synthetic(output(self.suites[observed]), suite=required)
                self.assertEqual(1, result.returncode, result.stdout)
                self.assertIn(b"missing:", result.stdout)

    def test_both_profiles_require_lr_callback_refusal(self) -> None:
        case = "test_lr_generated_lexer_success_requires_a_valid_terminal_range"
        for suite in ("generated-lr", "generated-glr"):
            with self.subTest(suite=suite):
                names = [name for name in self.suites[suite] if name != case]
                result = synthetic(output(names), suite=suite)
                self.assertEqual(1, result.returncode, result.stdout)
                self.assertIn(case.encode(), result.stdout)

    def test_selected_tree_profiles_require_trivia_glr_and_annotated_fields(self) -> None:
        for suite, case in [
            ("document-projections", "trivia::ordered_fields_across_trivia_match_queries_typed_nodes_and_compat"),
            ("document-projections", "trivia::recovered_list_refuses_typed_fields_and_retains_the_multibyte_error"),
            ("generated-compat", "selected_glr_path_matches_the_native_winner_without_exposing_the_forest"),
            ("field-consumers", "generated::declared_optional_and_repeated_payloads_reach_checked_queries"),
            ("field-consumers", "generated::mandatory_and_optional_item_keep_the_selected_slot"),
            ("field-consumers", "generated::repeated_alternatives_select_only_their_own_targets"),
            ("document-storage", "counter_sees_this_thread_allocate_and_free"),
            ("document-storage", "clones_share_one_snapshot_in_every_outcome"),
            ("document-storage", "views_reach_every_record_in_every_outcome"),
            ("document-storage", "ts_compat_view_allocation_is_independent_of_size"),
            ("document-storage", "deep_complete_query_captures_are_document_ids"),
        ]:
            with self.subTest(suite=suite, case=case):
                names = [name for name in self.suites[suite] if name != case]
                result = synthetic(output([*names, "replacement"]), suite=suite)
                self.assertEqual(1, result.returncode, result.stdout)
                self.assertIn(case.encode(), result.stdout)

    def test_require_named_passes_and_allow_growth(self) -> None:
        for suite, names in self.suites.items():
            with self.subTest(suite=suite):
                result = synthetic(output([*reversed(names), "new_case"]), suite=suite)
                self.assertEqual(0, result.returncode, result.stdout)
                for missing in (output([]), output(names, 1), output([*names[1:], "renamed"])):
                    result = synthetic(missing, suite=suite)
                    self.assertEqual(1, result.returncode, result.stdout)


if __name__ == "__main__":
    unittest.main(verbosity=2)
