#!/usr/bin/env python3
"""Check the cookbook's Cargo commands, named tests and example output."""

import json
import os
from pathlib import Path
import re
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
    "test_nullable_list_empty_and_missing_entries",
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
    Suite("standalone", "external scanner example",
          [*STANDALONE, "--features", "external-scanner", "--example", "external_scanner"], [
        "tests::cookbook_external_scanner_continues_after_a_syntax_error",
        "tests::cookbook_external_scanner_finds_nested_comments_and_their_ranges",
        "tests::cookbook_external_scanner_keeps_exact_ranges_on_one_long_line",
        "tests::cookbook_external_scanner_reports_an_unterminated_comment",
        "tests::cookbook_external_scanner_respects_valid_symbols_and_marks_the_token_end",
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
    stdout: str
    error: str | None = None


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
                  "unexpected token \"@\", expected one of: identifier at 1:7 (bytes 6..7)\nblue, @\n      ^\n")
SCANNER = Example("standalone", ["--quiet", *STANDALONE, "--example", "external_scanner"],
                  "words: a b\n2..31 /* one /* two */ still one */\n34..45 /* three */\n")
UNTERMINATED = Example("standalone", [*SCANNER.args, "--", "ok /* open /* closed */"], "",
                       "unexpected token \"/*\", expected one of: end of input, identifier at 1:4 (bytes 3..5)\n"
                       "ok /* open /* closed */\n   ^^\n")
# The index prints a plan and times nothing. The guide quotes its heading.
RECEIPT = Example("runtime", ["--quiet", "-p", "xtask", "--", "perf-receipt", "--profile", "product-smoke"], """\
perf-receipt profile: product-smoke
status: advisory
blocking: false
runner policy: local/manual/scheduled evidence only
""")
RECEIPT_PARTS = [
    "\nsurfaces:\n- ",
    "\nproof commands:\n- ",
    "\nmeasurement plan (#869 product paths):\n- ",
    ": planned with --run (",
    ": deferred: ",
    "\nrun measured receipt:\n  command: ",
    " --run --output <receipt.json> --runner-class <class>\n  compare: ",
    "\nnon-claims:\n- ",
]
DIAGNOSTICS = Example("runtime", ["--quiet", *RUNTIME, "--features", "pure-rust,glr,serialization",
                                  "--example", "diagnostics_recovery"], """\
generated bad input:
unexpected end of input, expected one of: number at 1:4 (bytes 3..3)
1 +
   ^
  json diagnostic bytes: 3..3
multibyte bad input:
unexpected token "λ", expected one of: number at 1:5 (bytes 4..6)
1 + λ
    ^
GLR bad input:
unexpected token "@", expected one of: number at 1:5 (bytes 4..5)
1 + @
    ^
""")
AMBIGUITY = Example("runtime", ["--quiet", *RUNTIME, "--features", "pure-rust,glr",
                                "--example", "glr_ambiguity"], """\
source: 1 + 2 + 3
selected typed AST: Binary(Number(1), "+", Binary(Number(2), "+", Number(3)))
selected document root: kind=Some("source_file") bytes=0..9
ambiguity summary: span=0..9 alternatives=2 selected=Some(0) reason=StableStructuralTieBreak
  alternative #0: root=SymbolId(N) span=0..9 nodes=10 cost=0 error=false
  alternative #1: root=SymbolId(N) span=0..9 nodes=10 cost=0 error=false
valid syntax, integer out of range:
leaf conversion failed: number too large for `i32` (-2147483648 to 2147483647) at 1:5 (bytes 4..14)
2 * 2147483648 + 3
    ^^^^^^^^^^
syntax error:
unexpected token "@", expected one of: number at 1:5 (bytes 4..5)
1 + @
    ^
The Tree-sitter adapter exposes the selected tree. AdzeDocument retains the ambiguity summary.
""")
EXAMPLES = [DEFAULTS, EXPLICIT, REJECTED, REPAIRED, QUERY, NO_MATCH, BAD_ROW, SCANNER, UNTERMINATED,
            RECEIPT, DIAGNOSTICS, AMBIGUITY]


def environment(workspace):
    # Resolve Cargo's config files and environment aliases before separating
    # workspaces. Both final and intermediate artifacts can include libadze.
    manifests = {"runtime": [], "standalone": STANDALONE, "policy": POLICY}
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--offline", "--locked", "--no-deps", "--format-version=1", *manifests[workspace]],
        cwd=ROOT,
    ))
    env = dict(os.environ, PYTHONIOENCODING="utf-8")
    for key, field in [("CARGO_TARGET_DIR", "target_directory"), ("CARGO_BUILD_BUILD_DIR", "build_directory")]:
        env[key] = str(Path(metadata[field]) / "adze-cookbook" / workspace)
    return env


def blocks(path):
    # Keep the two cookbooks to a small, explicit set of fence types.
    kind = None
    lines = []
    for line in path.read_text(encoding="utf-8").splitlines(keepends=True):
        # A fence inside a quote or list is still copyable on GitHub.
        if "```" in line or "~~~" in line:
            fence = line.rstrip()
            if kind is None and fence in ("```bash", "```text", "```rust"):
                kind = fence[3:]
            elif kind and fence == "```":
                yield kind, "".join(lines)
                kind, lines = None, []
            else:
                raise ValueError(f"{path.name}: unsupported fence {fence!r}")
        elif kind != "bash" and re.search(r"\bcargo\s+\S", line):
            raise ValueError(f"{path.name}: put Cargo commands in a bash fence")
        elif kind:
            lines.append(line)
    if kind:
        raise ValueError(f"{path.name}: unclosed {kind} fence")


def command(argv):
    # Only these fixed arguments are run. Match the whole copyable command,
    # including the quotes that protect the settings record from Bash.
    return " ".join(f'"{arg}"' if " " in arg else arg for arg in argv)


def check_guide(path, suites, examples):
    expected = {command(["cargo", "test", "--locked", *s.args]): "" for s in suites}
    for example in examples:
        output = example.error or example.stdout
        expected[command(["cargo", "run", "--locked", *example.args])] = output if example != AMBIGUITY else ""

    pending = ""
    for kind, block in blocks(path):
        if pending and (kind, block) != ("text", pending):
            raise ValueError(f"{path.name}: expected the following output:\n{pending}")
        pending = ""
        if kind == "bash":
            for line in block.splitlines():
                if line not in expected:
                    raise ValueError(f"{path.name}: unchecked or changed command: {line}")
                pending += expected.pop(line)
    if pending:
        raise ValueError(f"{path.name}: missing output:\n{pending}")
    if expected:
        raise ValueError(f"{path.name}: missing command: {next(iter(expected))}")


def suite_command(suite):
    required = [arg for name in suite.names for arg in ("--require", name)]
    return [sys.executable, "scripts/check-matrix-row.py", "--no-ignored", *required,
            suite.label, "--locked", *suite.args]


def run_example(example, env):
    argv = ["cargo", "run", "--locked", *example.args]
    print("+", command(argv), flush=True)
    run = subprocess.run(argv, cwd=ROOT, env=env, capture_output=True, encoding="utf-8")
    status = 1 if example.error is not None else 0
    if run.returncode != status:
        raise ValueError(f"expected exit {status}, got {run.returncode}\n{run.stdout}{run.stderr}")
    if run.stderr != (example.error or ""):
        raise ValueError(f"expected stderr {example.error or ''!r}, got {run.stderr!r}")
    stdout = run.stdout
    if example == AMBIGUITY:
        # Internal symbol IDs may change. Both alternatives need the same root.
        roots = re.findall(r"SymbolId\([0-9]+\)", stdout)
        if len(roots) != 2 or roots[0] != roots[1]:
            raise ValueError(f"expected two alternatives with the same root:\n{stdout}")
        stdout = stdout.replace(roots[0], "SymbolId(N)")
    if example == RECEIPT:
        # The entries change with the measured surfaces. Require the five
        # sections the guide describes, in order, and both kinds of plan entry.
        at = 0
        for part in RECEIPT_PARTS:
            at = stdout.find(part, at)
            if at < 0:
                raise ValueError(f"expected {part!r} in the receipt index, in order:\n{stdout}")
            at += len(part)
        if not stdout.endswith("- no release-blocking regression threshold\n"):
            raise ValueError(f"expected the receipt index to end with its non-claims:\n{stdout}")
        stdout = stdout[:len(example.stdout)]
    if stdout != example.stdout:
        raise ValueError(f"expected stdout {example.stdout!r}, got {run.stdout!r}")
    if example.error:
        print("[cookbook] Expected rejection (exit 1)")
        print(run.stderr, end="")
    else:
        print(run.stdout, end="")


def main():
    check_guide(GUIDE, SUITES, EXAMPLES)
    check_guide(BOOK, [s for s in SUITES if s.workspace == "standalone"], [DEFAULTS, EXPLICIT])
    envs = {name: environment(name) for name in ("standalone", "runtime", "policy")}
    for suite in SUITES:
        subprocess.run(suite_command(suite), cwd=ROOT, env=envs[suite.workspace], check=True)
    for example in EXAMPLES:
        run_example(example, envs[example.workspace])
    print("[cookbook] All named suites and runnable examples passed.")


if __name__ == "__main__":
    # Redirected Windows streams may otherwise be unable to render λ.
    sys.stdout.reconfigure(encoding="utf-8")
    sys.stderr.reconfigure(encoding="utf-8")
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as exc:
        sys.exit(f"Cookbook check failed: {exc}")
