#!/usr/bin/env python3
"""Check the cookbook's Cargo commands, named tests and example output."""

import os
from pathlib import Path
import re
import shlex
import subprocess
import sys
from typing import NamedTuple

ROOT = Path(__file__).resolve().parents[1]
GUIDE = ROOT / "docs/reference/parser-cookbook.md"
BOOK = ROOT / "book/src/cookbook.md"
STANDALONE = ["--manifest-path", "examples/cookbook/Cargo.toml"]
RUNTIME = ["-p", "adze"]
POLICY = ["--manifest-path", "samples/config-dsl/Cargo.toml"]

# A new passing test is fine. Removing or ignoring a recipe needs review.
LIBRARY = [
    "arithmetic_tests::cookbook_arithmetic_bad_input_reports_span",
    "arithmetic_tests::cookbook_arithmetic_evaluates_typed_values",
    "arithmetic_tests::cookbook_arithmetic_parse_and_document_agree",
    "arithmetic_tests::cookbook_arithmetic_precedence_is_exact",
    "config_tests::cookbook_config_bad_value_fails",
    "config_tests::cookbook_config_comments_are_ignored_at_token_boundaries",
    "config_tests::cookbook_config_empty_tag_list_is_empty",
    "config_tests::cookbook_config_false_keyword_parses",
    "config_tests::cookbook_config_full_object_is_exact",
    "config_tests::cookbook_config_keywords_survive_as_identifiers",
    "config_tests::cookbook_config_multiline_whitespace_is_ignored",
    "config_tests::cookbook_config_omission_cannot_hide_a_missing_value",
    "config_tests::cookbook_config_optional_flag_preserves_the_following_list",
    "csv_tests::cookbook_csv_multi_item_row_is_exact",
    "csv_tests::cookbook_csv_single_item_and_empty_input",
    "csv_tests::cookbook_csv_whitespace_extra_is_ignored",
    "fallible_tests::cookbook_fallible_document_keeps_syntax_outcome_but_ast_fails",
    "fallible_tests::cookbook_fallible_overflow_is_structured_not_panic",
    "fallible_tests::cookbook_fallible_valid_values_keep_exact_shape",
]
DOCUMENTS = [
    "cookbook_document_and_diagnostic_recipes_cover_tooling_path",
    "cookbook_document_status_range_and_slice_recipe_distinguishes_clean_and_recovered_input",
    "cookbook_glr_and_ts_compat_recipes_cover_selected_tree_and_ambiguity",
    "cookbook_query_capture_recipe_matches_identifier_nodes",
    "cookbook_typed_cst_fields_stay_on_document_recipe",
    "cookbook_typed_parser_recipes_cover_common_grammar_shapes",
]

MATRIX = [
    "test_delimited_nonempty_repetition_exact_values",
    "test_extras_whitespace_skipped_exact_value",
    "test_fallible_transform_overflow_structured_error",
    "test_keyword_boundary_word_token_exact_values",
    "test_named_fields_precedence_levels_exact_shape",
    "test_optional_fields_exact_values_and_overflow",
    "test_parse_and_document_when_clean_input_ast_agrees",
    "test_prec_right_power_exact_shape",
    "test_regex_leaf_transform_valid_number_exact_value",
    "test_tuple_variant_box_recursion_prec_left_exact_shape",
    "test_undelimited_repetition_exact_values",
    "test_word_leaf_byte_spans",
]
CONTRACT = [
    "policy_has_exact_application_values",
    "absence_and_numeric_boundaries_keep_their_meaning",
    "comments_and_line_endings_do_not_change_values",
    "overflow_is_structured_and_points_at_the_token",
    "optional_numeric_field_is_fallible_too",
    "malformed_inputs_never_become_successful_default_policies",
    "cli_success_is_exact",
    "cli_parse_failure_has_no_success_output",
    "cli_usage_and_io_failures_are_distinct_from_parse_failure",
]


class Suite(NamedTuple):
    workspace: str
    label: str
    args: list[str]
    names: list[str]


SUITES = [
    Suite("standalone", "cookbook library", [*STANDALONE, "--lib"], LIBRARY),
    Suite("standalone", "cookbook library with JSON", [*STANDALONE, "--lib", "--features", "serialization"],
          [*LIBRARY, "arithmetic_tests::cookbook_arithmetic_document_json_has_pinned_schema"]),
    Suite("standalone", "settings example", [*STANDALONE, "--example", "config"], [
        "tests::cookbook_config_points_to_the_missing_tag",
        "tests::cookbook_config_reports_missing_and_explicit_values",
    ]),
    Suite("standalone", "document query example", [*STANDALONE, "--features", "query", "--example", "query"], [
        "tests::cookbook_document_query_selects_whole_cells_and_their_ranges",
        "tests::cookbook_document_query_reports_bad_input_before_matching",
    ]),
    Suite("runtime", "runtime cookbook",
          [*RUNTIME, "--features", "pure-rust,glr,ts-compat", "--test", "cookbook"], DOCUMENTS),
    Suite("runtime", "runtime cookbook with JSON",
          [*RUNTIME, "--features", "pure-rust,glr,ts-compat,serialization", "--test", "cookbook"],
          [*DOCUMENTS, "cookbook_document_json_projection_uses_pinned_schema_recipe"]),
    Suite("runtime", "generated grammar matrix",
          [*RUNTIME, "--features", "pure-rust", "--test", "generated_grammar_matrix"], MATRIX),
    Suite("policy", "retry policy", [*POLICY, "--test", "contract"], CONTRACT),
]


class Example(NamedTuple):
    workspace: str
    args: list[str]
    stdout: str | None = None
    error: str | None = None
    facts: tuple[str, ...] = ()


CONFIG = ["--quiet", *STANDALONE, "--example", "config"]
INVALID = "{ host: web, port: 80, tags: [x,] }"
DEFAULTS = Example("standalone", CONFIG, "host=api port=8080 debug=unset tags=[]\n")
EXPLICIT = Example("standalone", [*CONFIG, "--", "{ host: web, port: 80, debug: false, tags: [a, b] }"],
                   "host=web port=80 debug=false tags=[a, b]\n")
REJECTED = Example("standalone", [*CONFIG, "--", INVALID], "",
                   'unexpected token "]", expected one of: identifier at 1:33 (bytes 32..33)\n'
                   f"{INVALID}\n{' ' * 32}^\n")
REPAIRED = Example("standalone", [*CONFIG, "--", INVALID.replace("[x,]", "[x]")],
                   "host=web port=80 debug=unset tags=[x]\n")
QUERY = Example("standalone", ["--quiet", *STANDALONE, "--features", "query", "--example", "query"],
                "0..4 blue\n13..17 blue\n2 matches\n")
NO_MATCH = Example("standalone", [*QUERY.args, "--", "blueberry, red"], "0 matches\n")
BAD_ROW = Example("standalone", [*QUERY.args, "--", "blue, @"], "",
                  "@; expected one of: identifier at 1:7 (bytes 6..7)\nblue, @\n      ^\n")
# The runtime examples assert semantics internally. Check the visible facts
# without freezing every line of Debug output or internal symbol IDs.
DIAGNOSTICS = Example("runtime", [*RUNTIME, "--features", "pure-rust,glr,serialization",
                                  "--example", "diagnostics_recovery"], facts=(
    "json diagnostic bytes: 3..3\n", "bytes 4..6)\n1 + λ\n    ^", "GLR bad input:\n", "bytes 4..5)\n1 + @\n    ^",
))
AMBIGUITY = Example("runtime", [*RUNTIME, "--features", "pure-rust,glr", "--example", "glr_ambiguity"], facts=(
    "selected typed AST: Binary(", "selected document root:", "ambiguity summary: span=0..9 alternatives=2 ",
    "alternative #0: root=", "alternative #1: root=", "bytes 4..14)\n2 * 2147483648 + 3", "bytes 4..5)\n1 + @",
))
EXAMPLES = [DEFAULTS, EXPLICIT, REJECTED, REPAIRED, QUERY, NO_MATCH, BAD_ROW, DIAGNOSTICS, AMBIGUITY]


def environment(workspace):
    # A shared deps/libadze.rlib can belong to a different feature set.
    env = os.environ.copy()
    for key in ("CARGO_TARGET_DIR", "CARGO_BUILD_BUILD_DIR"):
        if env.get(key):
            env[key] = str(Path(env[key]) / "adze-cookbook" / workspace)
    return env


def check_guide(path, suites, examples):
    # Compare the copyable lines as arguments, but never execute Markdown.
    expected = {("cargo", "test", "--locked", *s.args): None for s in suites}
    for example in examples:
        expected[("cargo", "run", "--locked", *example.args)] = example.error or example.stdout

    guide = path.read_text(encoding="utf-8")
    blocks = re.findall(r"^```([^\n]*)\n(.*?)^```[ \t]*$", guide, re.M | re.S)
    for index, (kind, block) in enumerate(blocks):
        if kind != "bash":
            continue
        output = ""
        for line in block.splitlines():
            if not line.strip() or line.startswith("#"):
                continue
            argv = tuple(shlex.split(line))
            if argv not in expected:
                raise ValueError(f"{path.name}: unchecked or changed command: {line}")
            output += expected.pop(argv) or ""
        if output and blocks[index + 1:index + 2] != [("text", output)]:
            raise ValueError(f"{path.name}: expected the following output after {block.strip()}:\n{output}")
    if expected:
        raise ValueError(f"{path.name}: missing command: {shlex.join(next(iter(expected)))}")


def suite_command(suite):
    required = [arg for name in suite.names for arg in ("--require", name)]
    return [sys.executable, "scripts/check-matrix-row.py", "--no-ignored", *required,
            suite.label, "--locked", *suite.args]


def run_example(example):
    argv = ["cargo", "run", "--locked", *example.args]
    print("+", shlex.join(argv), flush=True)
    run = subprocess.run(argv, cwd=ROOT, env=environment(example.workspace),
                         capture_output=True, encoding="utf-8")
    status = 1 if example.error is not None else 0
    if run.returncode != status:
        raise ValueError(f"expected exit {status}, got {run.returncode}\n{run.stdout}{run.stderr}")
    if example.error is None:
        print(run.stderr, file=sys.stderr, end="")
    elif run.stderr != example.error:
        raise ValueError(f"expected stderr {example.error!r}, got {run.stderr!r}")
    if example.stdout is not None and run.stdout != example.stdout:
        raise ValueError(f"expected stdout {example.stdout!r}, got {run.stdout!r}")
    for fact in example.facts:
        if fact not in run.stdout:
            raise ValueError(f"missing {fact!r} in example output:\n{run.stdout}")
    if example.error:
        print("[cookbook] Expected rejection (exit 1)")
        print(run.stderr, end="")
    else:
        print(run.stdout, end="")


def main():
    check_guide(GUIDE, SUITES, EXAMPLES)
    check_guide(BOOK, [s for s in SUITES if s.workspace == "standalone"], [DEFAULTS, EXPLICIT])
    for suite in SUITES:
        subprocess.run(suite_command(suite), cwd=ROOT, env=environment(suite.workspace), check=True)
    for example in EXAMPLES:
        run_example(example)
    print("[cookbook] All named suites and runnable examples passed.")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as exc:
        sys.exit(f"Cookbook check failed: {exc}")
