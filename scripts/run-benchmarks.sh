#!/usr/bin/env bash
# Run this from any directory. Cargo owns the reports in its target directory.
set -euo pipefail

usage() {
    cat <<'USAGE'
Usage: scripts/run-benchmarks.sh [--test | --no-run | --workspace | --help]

No arguments   Measure all nine adze runtime Criterion targets.
--test         Exercise each runtime case once and check the case names.
--no-run       Compile the runtime benchmarks without executing them.
--workspace    Run the whole workspace with its default features.
USAGE
}

# libtest can report success with zero benchmarks. Require every named
# Criterion case once in its own target, including a matching success line.
check_target() {
    local target=$1
    shift
    "${runtime[@]}" --bench "$target" -- --test |
        awk -v target="$target" -v names="$*" '
            BEGIN {
                expected = split(names, cases, " ")
                for (i = 1; i <= expected; i++) required[cases[i]] = 1
            }
            { sub(/\r$/, ""); print }
            /^Testing / {
                name = substr($0, 9)
                if (waiting || !(name in required) || seen[name]++) {
                    printf "%s unexpected or repeated case %s\n", target, name > "/dev/stderr"
                    bad = 1
                }
                waiting = 1
            }
            /^Success$/ {
                if (!waiting) bad = 1
                waiting = 0
                passed++
            }
            END {
                for (name in required) {
                    if (!seen[name]) {
                        printf "%s missing case %s\n", target, name > "/dev/stderr"
                        bad = 1
                    }
                }
                if (bad || waiting || passed != expected) {
                    printf "%s expected %d named cases, saw %d successes\n", target, expected, passed > "/dev/stderr"
                    exit 1
                }
            }'
}

if (( $# > 1 )); then
    usage >&2
    exit 2
fi

# Resolve a directory link before climbing to the checkout. Command
# substitution would silently strip trailing newlines from its name.
if [[ -L "${BASH_SOURCE[0]}" ]]; then
    echo "Run scripts/run-benchmarks.sh directly from its checkout." >&2
    exit 2
fi
unset CDPATH
script_dir=.
if [[ "${BASH_SOURCE[0]}" == */* ]]; then
    script_dir="${BASH_SOURCE[0]%/*}"
fi
cd -P -- "$script_dir/.."
runtime=(cargo bench --locked -p adze --features unstable-benches)
case "${1-}" in
    -h|--help) usage ;;
    --no-run) exec "${runtime[@]}" --no-run ;;
    --workspace) exec cargo bench --locked --workspace ;;
    "") exec "${runtime[@]}" --bench '*' ;;
    --test)
        check_target simple_bench \
            lexer_arithmetic_expression lexer_long_expression lexer_nested_expression \
            lexer_simple_program lexer_complex_program lexer_long_identifier lexer_many_tokens
        check_target glr_parser_bench \
            parse_simple_expression parse_deeply_nested parse_five_alternatives \
            parse_highly_ambiguous parse_mixed_forks
        check_target pure_rust_bench runtime_v4/{parse_tree,parse_document}
        check_target runtime_parse_serialize_bench \
            rt_parse_{small,medium,large}_input rt_serialize_{json,sexpr} \
            rt_visitor_traversal rt_tree_construction
        check_target parser_benchmark \
            runtime_expression/parse_{simple_expr,complex_expr,deeply_nested,large_expr}
        check_target parser_bench \
            lexer_simple lexer_complex lexer_with_errors parser_simple parser_expression
        check_target incremental_simple \
            runtime_letters/{initial,replace_reuse,delete_fallback}/{10,50,100}
        check_target incremental_parsing \
            runtime_spaced_letters/{initial_parse,delete_fallback}/{10,50,100,500} \
            runtime_delete_location/delete_fallback/{start,middle,end}
        check_target incremental_benchmark \
            runtime_arithmetic/{initial_parse,widen_fallback}/{10,50,100} \
            runtime_arithmetic_location/widen_fallback/{start,middle,end}
        ;;
    *) usage >&2; exit 2 ;;
esac
