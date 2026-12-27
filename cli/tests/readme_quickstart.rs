use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const CHECKOUT_RUNTIME_DEP: &str =
    r#"adze = { path = "../adze-swarm/runtime", default-features = false }"#;
const CHECKOUT_TOOL_DEP: &str = r#"adze-tool = { path = "../adze-swarm/tool" }"#;

const PRODUCT_PROOF_STABLE_SURFACES: &[&str] = &[
    "README.md",
    "FAQ.md",
    "QUICK_START.md",
    "cli/README.md",
    "book/src/getting-started.md",
    "book/src/getting-started/quickstart.md",
    "book/src/getting-started/installation.md",
    "book/src/getting-started/migration.md",
    "book/src/appendix/faq.md",
    "book/src/advanced/optimizer-usage.md",
    "book/src/guide/dynamic-loading.md",
    "book/src/guide/troubleshooting.md",
    "book/src/guide/migration.md",
    "book/src/reference/cli-reference.md",
    "book/book/**",
    "docs/how-to/use-playground.md",
    "docs/product/ACCEPTANCE_MATRIX.md",
    "docs/reference/diagnostics-and-recovery.md",
    "docs/reference/PUBLISH_CHECKLIST.md",
    "docs/tutorials/quickstart-10-minutes.md",
    "docs/tutorials/getting-started.md",
    "docs/tutorials/json-tutorial.md",
    "docs/how-to/optimize-performance.md",
    "docs/status/SUPPORT_TIERS.md",
    "docs/status/NOW_NEXT_LATER.md",
    "docs/README.md",
    "docs/explanations/arena-allocator.md",
    "docs/explanations/direct-forest-splicing.md",
    "docs/explanations/glr-incremental-architecture.md",
    "docs/guides/ARENA_ALLOCATOR_GUIDE.md",
    "docs/status/PRODUCT_OBJECTIVE_AUDIT.md",
    "docs/status/PRODUCT_PROOF_MAP.md",
    "docs/status/KNOWN_RED.md",
    "docs/specs/ADZE-SPEC-0011-product-proof-and-support-tiers.md",
    "docs/specs/ADZE-SPEC-0012-glr-toolkit-product-contract.md",
    "cli/tests/readme_quickstart.rs",
    "samples/downstream-demo/**",
    "scripts/ci-product.sh",
    "scripts/ci-product-stable.sh",
    ".github/workflows/product-proof.yml",
];

fn write_quickstart_project(project_dir: &Path, package: &str) {
    fs::create_dir_all(project_dir.join("src")).expect("create src");
    fs::create_dir_all(project_dir.join("tests")).expect("create tests");

    let repo_root = repo_root();
    let runtime_path = toml_path(repo_root.join("runtime"));
    let tool_path = toml_path(repo_root.join("tool"));
    let readme = include_str!("../../README.md");
    let manifest_snippet = fenced_block_after(readme, "## Use Adze in an existing crate", "toml")
        .expect("README should include a local TOML dependency block");
    let build_rs = fenced_block_after(readme, "Add a `build.rs`", "rust")
        .expect("README should include a build.rs block");
    fs::write(
        project_dir.join("Cargo.toml"),
        checkout_downstream_manifest(package, manifest_snippet, &runtime_path, &tool_path),
    )
    .expect("write Cargo.toml");

    fs::write(project_dir.join("build.rs"), build_rs).expect("write build.rs");
}

#[test]
fn macro_reference_grammars_build_and_parse() {
    let temp = tempfile::tempdir().expect("tempdir");
    let project_dir = temp.path().join("adze_attribute_examples");
    write_quickstart_project(&project_dir, "adze_attribute_examples");

    // Rustdoc cannot run the grammar generator. Compile the public examples
    // with the same build script and dependencies as the README quickstart.
    let docs = include_str!("../../macro/src/lib.rs")
        .lines()
        .filter_map(|line| line.strip_prefix("///"))
        .map(|line| line.strip_prefix(' ').unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");
    let mut grammars = fenced_blocks(&docs, "rust,ignore");
    // An example can also show one attribute without a grammar around it.
    grammars.retain(|example| example.contains("#[adze::grammar("));
    assert_eq!(
        grammars.len(),
        5,
        "expected the five macro reference grammars"
    );
    fs::write(project_dir.join("src/lib.rs"), grammars.join("\n\n")).expect("write examples");

    fs::write(
        project_dir.join("tests/attributes.rs"),
        r#"use adze_attribute_examples::{condition, lines, operators, readings, statements};

#[test]
fn operators_group_operands_and_check_the_number() {
    use operators::Expr::{Invert, Number, Pi, Pow, Sub};
    let n = |value| Box::new(Number(value));
    assert_eq!(
        operators::parse("8 - 3 - 1").unwrap(),
        Sub(Box::new(Sub(n(8), (), n(3))), (), n(1))
    );
    assert_eq!(
        operators::parse("2^3^4").unwrap(),
        Pow(n(2), (), Box::new(Pow(n(3), (), n(4))))
    );
    assert_eq!(
        operators::parse("~pi^2 - 1").unwrap(),
        Sub(
            Box::new(Pow(Box::new(Invert((), Box::new(Pi))), (), n(2))),
            (),
            n(1)
        )
    );
    assert_eq!(operators::parse("65535").unwrap(), Number(65535));
    let errors = operators::parse("1 - 65536").unwrap_err();
    let message = errors[0].display_with_source("1 - 65536").to_string();
    assert!(message.contains("leaf conversion failed") && message.contains("bytes 4..9"));
}

#[test]
fn list_requires_a_number_and_preserves_order() {
    let series = readings::parse("9,0,42").unwrap();
    assert_eq!(series.numbers, [9, 0, 42]);
    assert!(!series.visited);
    assert_eq!(readings::parse("7").unwrap().numbers, [7]);
    assert!(readings::parse("").is_err());
    assert!(readings::parse("1,").is_err());
}

#[test]
fn scored_statement_grammar_parses() {
    use statements::Statement::{Declare, Multiply};
    // Only a consumer with the `glr` feature selects a reading by its score.
    assert!(matches!(
        statements::parse("a * b;").unwrap(),
        Declare(..) | Multiply(..)
    ));
    assert!(statements::parse("a * b").is_err());
}

#[test]
fn keyword_requires_a_word_boundary() {
    assert_eq!(condition::parse("if iffy").unwrap().name, "iffy");
    assert!(condition::parse("ififfy").is_err());
    assert!(condition::parse("if HELLO").is_err());
}

#[test]
fn scanner_ends_each_line() {
    let words = |source: &str| {
        let lines = lines::parse(source).unwrap().lines;
        lines.into_iter().map(|line| line.word).collect::<Vec<_>>()
    };
    assert_eq!(words("one\ntwo"), ["one", "two"]);
    assert_eq!(words("one\n"), ["one"]);
    assert!(lines::parse("one two").is_err());
}
"#,
    )
    .expect("write macro reference tests");

    run_quickstart_tests(
        &project_dir,
        "Macro reference",
        &[
            "operators_group_operands_and_check_the_number",
            "list_requires_a_number_and_preserves_order",
            "scored_statement_grammar_parses",
            "keyword_requires_a_word_boundary",
            "scanner_ends_each_line",
        ],
    );
}

#[test]
fn readme_arithmetic_quickstart_builds_and_runs() {
    let temp = tempfile::tempdir().expect("tempdir");
    let project_dir = temp.path().join("adze_readme_quickstart");
    write_quickstart_project(&project_dir, "adze_readme_quickstart");
    let readme = include_str!("../../README.md");
    let grammar_snippet = fenced_block_starting_with(readme, "rust", "#[adze::grammar")
        .expect("README should include the arithmetic grammar quickstart block");
    let parser_call = fenced_block_after(readme, "Call the generated parser", "rust")
        .expect("README should show how to call the generated parser");

    fs::write(project_dir.join("src/lib.rs"), grammar_snippet).expect("write lib.rs");

    fs::write(
        project_dir.join("tests/readme_quickstart.rs"),
        r#"use adze_readme_quickstart::grammar::{self, Expr};

#[test]
fn readme_expression_respects_precedence() {
    // README parser call

    assert_eq!(
        expr,
        Expr::Add(
            Box::new(Expr::Number(1)),
            (),
            Box::new(Expr::Mul(
                Box::new(Expr::Number(2)),
                (),
                Box::new(Expr::Number(3)),
            )),
        )
    );
}

#[test]
fn readme_bad_input_reports_useful_diagnostic() {
    let source = "1 + @";
    let errors = grammar::parse(source).expect_err("bad README input should fail clearly");
    let first = errors
        .first()
        .expect("bad README input should produce at least one parse error");

    assert_eq!(
        first.byte_span(),
        4..5,
        "diagnostic should point at the invalid token"
    );
    assert!(
        !first.expected.is_empty(),
        "diagnostic should report expected tokens"
    );
    assert!(
        first.expected.iter().any(|name| name == "number"),
        "diagnostic should name the expected number token, got {:?}",
        first.expected
    );

    let rendered = first.display_with_source(source).to_string();
    assert!(
        rendered.contains("bytes 4..5"),
        "rendered diagnostic should include the byte span: {rendered}"
    );
    assert!(
        rendered.contains("expected one of:"),
        "rendered diagnostic should include expected-token context: {rendered}"
    );
    assert!(
        rendered.contains("    ^"),
        "rendered diagnostic should place a caret under the invalid token: {rendered}"
    );
}
"#
        .replace("// README parser call", parser_call),
    )
    .expect("write quickstart test");

    run_quickstart_tests(
        &project_dir,
        "README",
        &[
            "readme_expression_respects_precedence",
            "readme_bad_input_reports_useful_diagnostic",
        ],
    );
}

#[test]
fn getting_started_quickstart_builds_parses_and_reports_diagnostics() {
    let temp = tempfile::tempdir().expect("tempdir");
    let project_dir = temp.path().join("adze_getting_started_quickstart");
    fs::create_dir_all(project_dir.join("src")).expect("create src");
    fs::create_dir_all(project_dir.join("tests")).expect("create tests");

    let repo_root = repo_root();
    let runtime_path = toml_path(repo_root.join("runtime"));
    let tool_path = toml_path(repo_root.join("tool"));
    let tutorial = include_str!("../../docs/tutorials/getting-started.md");
    let manifest_snippet = fenced_block_after(tutorial, "### Installation", "toml")
        .expect("Getting Started tutorial should include a TOML dependency block");
    assert_eq!(
        fenced_block_after(
            include_str!("../../FAQ.md"),
            "### How do I use Adze from a checkout?",
            "toml"
        ),
        Some(manifest_snippet),
        "FAQ setup must match the tested downstream dependencies and feature forwarding"
    );
    let build_rs = fenced_block_after(tutorial, "Create `build.rs`", "rust")
        .expect("Getting Started tutorial should include a build.rs block");
    let lib_rs = fenced_block_after(tutorial, "Create `src/lib.rs`", "rust")
        .expect("Getting Started tutorial should include a src/lib.rs block");
    let services = fenced_block_after(tutorial, "## Parse a list of services", "rust")
        .expect("Getting Started should include the complete service grammar and tests");

    fs::write(
        project_dir.join("Cargo.toml"),
        checkout_downstream_manifest(
            "adze_getting_started_quickstart",
            manifest_snippet,
            &runtime_path,
            &tool_path,
        ),
    )
    .expect("write Cargo.toml");

    fs::write(project_dir.join("build.rs"), build_rs).expect("write build.rs");
    // Follow the documented append step in the same downstream crate.
    fs::write(
        project_dir.join("src/lib.rs"),
        format!("{lib_rs}\n{services}"),
    )
    .expect("write lib.rs");
    fs::write(
        project_dir.join("tests/getting_started_quickstart.rs"),
        r#"use adze_getting_started_quickstart::grammar;

#[test]
fn getting_started_expression_parses_into_typed_value() {
    let program = grammar::parse("42").expect("documented tutorial expression should parse");

    assert_eq!(program.number, "42");
}

#[test]
fn getting_started_bad_input_reports_useful_diagnostic() {
    let source = "@";
    let errors = match grammar::parse(source) {
        Ok(_) => panic!("bad tutorial input should fail clearly"),
        Err(errors) => errors,
    };
    let first = errors
        .first()
        .expect("bad tutorial input should produce at least one parse error");

    assert_eq!(
        first.byte_span(),
        0..1,
        "diagnostic should point at the invalid token"
    );
    assert!(
        !first.expected.is_empty(),
        "diagnostic should report expected tokens"
    );
    assert!(
        first.expected.iter().any(|name| name == "number"),
        "diagnostic should name the expected number token, got {:?}",
        first.expected
    );

    let rendered = first.display_with_source(source).to_string();
    assert!(
        rendered.contains("bytes 0..1"),
        "rendered diagnostic should include the byte span: {rendered}"
    );
    assert!(
        rendered.contains("expected one of:"),
        "rendered diagnostic should include expected-token context: {rendered}"
    );
    assert!(
        rendered.contains("^"),
        "rendered diagnostic should place a caret under the invalid token: {rendered}"
    );
}
"#,
    )
    .expect("write Getting Started quickstart tests");

    run_quickstart_tests(
        &project_dir,
        "Getting Started",
        &[
            "tests::test_parse",
            "service_tests::parses_services",
            "service_tests::rejects_missing_separators",
            "service_tests::reports_port_overflow",
            "getting_started_expression_parses_into_typed_value",
            "getting_started_bad_input_reports_useful_diagnostic",
        ],
    );
}

#[test]
fn book_quickstart_builds_parses_and_reports_diagnostics() {
    let temp = tempfile::tempdir().expect("tempdir");
    let project_dir = temp.path().join("adze_book_quickstart");
    fs::create_dir_all(project_dir.join("src")).expect("create src");
    fs::create_dir_all(project_dir.join("tests")).expect("create tests");

    let repo_root = repo_root();
    let runtime_path = toml_path(repo_root.join("runtime"));
    let tool_path = toml_path(repo_root.join("tool"));
    let quickstart = include_str!("../../book/src/getting-started/quickstart.md");
    let manifest_snippet = fenced_block_after(quickstart, "## Installation", "toml")
        .expect("Book quickstart should include a TOML dependency block");
    let build_rs = fenced_block_after(quickstart, "Create `build.rs`", "rust")
        .expect("Book quickstart should include a build.rs block");
    let lib_rs = fenced_block_after(quickstart, "Create `src/lib.rs`", "rust")
        .expect("Book quickstart should include a src/lib.rs block");
    let diagnostic_rs = fenced_block_after(quickstart, "## Parse Errors", "rust")
        .expect("Book quickstart should include the bad-input test");
    let installation = include_str!("../../book/src/getting-started/installation.md");
    assert_eq!(
        fenced_block_after(installation, "## Add the dependencies", "toml"),
        Some(manifest_snippet),
        "Book installation and quickstart should use the same checkout dependencies"
    );
    assert_eq!(
        fenced_block_after(installation, "## Build configuration", "rust"),
        Some(build_rs),
        "Book installation and quickstart should show the same build script"
    );

    fs::write(
        project_dir.join("Cargo.toml"),
        checkout_downstream_manifest(
            "adze_book_quickstart",
            manifest_snippet,
            &runtime_path,
            &tool_path,
        ),
    )
    .expect("write Cargo.toml");

    fs::write(project_dir.join("build.rs"), build_rs).expect("write build.rs");
    fs::write(
        project_dir.join("src/lib.rs"),
        format!("{lib_rs}\n\n{diagnostic_rs}\n"),
    )
    .expect("write lib.rs and the documented bad-input test");
    fs::write(
        project_dir.join("tests/book_quickstart.rs"),
        r#"use adze_book_quickstart::grammar::{self, Expr};

#[test]
fn book_expression_respects_precedence() {
    let expr = grammar::parse("1 + 2 * 3").expect("book expression should parse");

    assert_eq!(
        expr,
        Expr::Add(
            Box::new(Expr::Number(1)),
            (),
            Box::new(Expr::Mul(
                Box::new(Expr::Number(2)),
                (),
                Box::new(Expr::Number(3)),
            )),
        )
    );
}

#[test]
fn book_bad_input_reports_useful_diagnostic() {
    let source = "1 + @";
    let errors = grammar::parse(source).expect_err("bad book input should fail clearly");
    let first = errors
        .first()
        .expect("bad book input should produce at least one parse error");

    assert_eq!(
        first.byte_span(),
        4..5,
        "diagnostic should point at the invalid token"
    );
    assert!(
        first.expected.iter().any(|name| name == "number"),
        "diagnostic should name the expected number token, got {:?}",
        first.expected
    );

    let rendered = first.display_with_source(source).to_string();
    assert!(
        rendered.contains("bytes 4..5"),
        "rendered diagnostic should include the byte span: {rendered}"
    );
    assert!(
        rendered.contains("expected one of:"),
        "rendered diagnostic should include expected-token context: {rendered}"
    );
    assert!(
        rendered.contains("    ^"),
        "rendered diagnostic should place a caret under the invalid token: {rendered}"
    );
}
"#,
    )
    .expect("write book quickstart tests");

    run_quickstart_tests(
        &project_dir,
        "Book",
        &[
            "tests::parses_typed_ast_with_precedence",
            "reports_expected_tokens_for_bad_input",
            "book_expression_respects_precedence",
            "book_bad_input_reports_useful_diagnostic",
        ],
    );
}

#[test]
fn quick_start_md_builds_runs_and_reports_errors() {
    let temp = tempfile::tempdir().expect("tempdir");
    let project_dir = temp.path().join("calc");
    fs::create_dir_all(project_dir.join("src")).expect("create src");
    fs::create_dir_all(project_dir.join("examples")).expect("create examples");

    let repo_root = repo_root();
    let runtime_path = toml_path(repo_root.join("runtime"));
    let tool_path = toml_path(repo_root.join("tool"));
    let quick_start = include_str!("../../QUICK_START.md");

    assert!(
        !quick_start.contains("being refreshed"),
        "QUICK_START.md must not carry the stale being-refreshed banner"
    );
    assert!(
        !quick_start.contains("Err(e) =>"),
        "QUICK_START.md error arms must bind the Vec<ParseError>, not a single error"
    );
    assert!(
        quick_start.contains("cargo run -p adze-cli -- init calc"),
        "QUICK_START.md must follow the canonical adze-init first-hour path"
    );

    let build_rs = fenced_block_starting_with(quick_start, "rust", "use std::path::PathBuf;")
        .expect("QUICK_START should include the generated build.rs block");
    let lib_rs = fenced_block_starting_with(quick_start, "rust", "#[path = \"grammar.rs\"]")
        .expect("QUICK_START should include the generated src/lib.rs block");
    let grammar_rs = fenced_block_starting_with(quick_start, "rust", "//! calc grammar definition")
        .expect("QUICK_START should include the generated src/grammar.rs block");
    let example_rs = fenced_block_starting_with(quick_start, "rust", "use calc::grammar;")
        .expect("QUICK_START should include the generated examples/parse.rs block");
    assert!(
        example_rs.contains("Err(errors)")
            && example_rs.contains("error.display_with_source(&source)"),
        "QUICK_START parse example must render each ParseError in the Vec with its source"
    );

    fs::write(
        project_dir.join("Cargo.toml"),
        format!(
            r#"[package]
name = "calc"
version = "0.1.0"
edition = "2024"

[dependencies]
adze = {{ path = "{runtime_path}", default-features = false }}

[build-dependencies]
adze-tool = {{ path = "{tool_path}" }}

[features]
default = ["pure-rust"]
pure-rust = ["adze/pure-rust"]

[workspace]
"#
        ),
    )
    .expect("write Cargo.toml");
    fs::write(project_dir.join("build.rs"), build_rs).expect("write build.rs");
    fs::write(project_dir.join("src/lib.rs"), lib_rs).expect("write lib.rs");
    fs::write(project_dir.join("src/grammar.rs"), grammar_rs).expect("write grammar.rs");
    fs::write(project_dir.join("examples/parse.rs"), example_rs).expect("write parse example");

    let ok_output = quickstart_cargo(&project_dir)
        .args(["run", "--quiet", "--example", "parse", "--", "1 + 2 * 3"])
        .output()
        .expect("run QUICK_START parse example on valid input");
    assert!(
        ok_output.status.success(),
        "QUICK_START parse example should run on valid input\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&ok_output.stdout),
        String::from_utf8_lossy(&ok_output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&ok_output.stdout)
            .contains("Add(Number(1), (), Mul(Number(2), (), Number(3)))"),
        "QUICK_START parse example should print the typed AST, got: {}",
        String::from_utf8_lossy(&ok_output.stdout)
    );

    let err_output = quickstart_cargo(&project_dir)
        .args(["run", "--quiet", "--example", "parse", "--", "1 + @"])
        .output()
        .expect("run QUICK_START parse example on invalid input");
    assert!(
        !err_output.status.success(),
        "QUICK_START parse example should exit nonzero on invalid input"
    );
    let stderr = String::from_utf8_lossy(&err_output.stderr);
    assert!(
        stderr.contains("bytes 4..5") && stderr.contains("expected one of:"),
        "QUICK_START error arm should render the Vec<ParseError> with source context, got: {stderr}"
    );

    // The runtime README calls the generated API. Build both examples here,
    // where Cargo runs calc's build script and supplies its parser tables.
    let runtime = include_str!("../../runtime/README.md");
    let examples = fenced_blocks(runtime, "rust");
    assert_eq!(
        examples.len(),
        2,
        "expected the two runtime README programs"
    );
    for (source, (name, expected)) in examples
        .into_iter()
        .zip([("inspect", "Number(42)"), ("language", "calc")])
    {
        fs::write(project_dir.join(format!("examples/{name}.rs")), source)
            .expect("write runtime README example");
        let output = quickstart_cargo(&project_dir)
            .args(["run", "--quiet", "--locked", "--example", name])
            .output()
            .expect("run runtime README example");
        assert!(
            output.status.success(),
            "runtime README example {name} failed\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), expected);
    }
}

#[test]
fn readme_stable_claims_are_in_stable_product_lane() {
    let readme = include_str!("../../README.md");
    let support_tiers = include_str!("../../docs/status/SUPPORT_TIERS.md");
    let stable_lane = include_str!("../../scripts/ci-product-stable.sh");
    let stable_rows = readme_stable_capability_rows(readme);

    assert_eq!(
        stable_rows
            .iter()
            .map(|row| row.surface.as_str())
            .collect::<Vec<_>>(),
        [
            "Typed extraction",
            "Pure-Rust parser",
            "Operator precedence",
            "Serialization (core tables)",
        ],
        "README must keep the four Stable capabilities and their proof commands"
    );

    let tiers = stable_support_proofs(support_tiers);
    assert_eq!(
        tiers.len(),
        stable_rows.len(),
        "Stable surface count drifted"
    );
    for row in stable_rows {
        let proof = tiers.get(row.surface.as_str()).unwrap_or_else(|| {
            panic!("missing Stable row for {} in SUPPORT_TIERS.md", row.surface)
        });
        for command in row.proof_commands {
            assert!(
                proof
                    .split('`')
                    .skip(1)
                    .step_by(2)
                    .any(|item| item == command),
                "missing proof in the Stable row for {}: {command}",
                row.surface
            );

            if is_required_gate(&command) {
                continue;
            }

            assert!(
                stable_lane.contains(&command),
                "README Stable proof command must be present in scripts/ci-product-stable.sh:\n{command}"
            );
        }
    }
}

#[test]
fn product_proof_workflow_routes_stable_claim_surfaces() {
    let workflow = include_str!("../../.github/workflows/product-proof.yml");

    assert!(
        workflow.contains("name: Detect Product Proof Paths"),
        "Product Proof workflow must have an always-on path detector"
    );
    assert!(
        workflow.contains("name: Product Proof Result"),
        "Product Proof workflow must expose an aggregate result check"
    );
    assert!(
        workflow.contains("run_stable=false")
            && workflow.contains("no_stable_product_surface_changed"),
        "Product Proof result must be able to pass cheaply when Stable product surfaces did not change"
    );

    for path in PRODUCT_PROOF_STABLE_SURFACES {
        assert!(
            workflow_path_filter_contains(workflow, path),
            "Product Proof workflow must select stable product canaries when `{path}` changes"
        );
    }
}

#[test]
fn product_proof_stable_canaries_execute_exactly_once() {
    let script = include_str!("../../scripts/ci-product-stable.sh");
    let declared = parse_ci_product_stable_canary_labels(script);

    assert!(
        !script.contains("STABLE_CANARIES"),
        "scripts/ci-product-stable.sh must use one authoritative CANARIES collection; \
         do not append canaries to a separate array that the execution loop skips"
    );
    assert!(
        script.contains(r#"for entry in "${CANARIES[@]}""#),
        "scripts/ci-product-stable.sh must execute the authoritative CANARIES collection"
    );

    let dry_run_labels = simulate_ci_product_stable_dry_run_labels(script);

    assert_eq!(
        declared, dry_run_labels,
        "dry-run plan must list every declared stable canary exactly once"
    );
    assert_eq!(
        declared.len(),
        declared
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        "declared stable canary labels must be unique"
    );

    for required in [
        "deterministic generated lexer contract",
        "downstream acceptance tests",
        "downstream edge case tests",
        "downstream document projection tests",
    ] {
        assert!(
            declared.iter().any(|label| label == required),
            "missing required stable canary: {required}"
        );
    }

    #[cfg(unix)]
    {
        let dry_run = run_ci_product_stable_dry_run();
        let bash_labels = parse_ci_product_stable_dry_run_labels(&dry_run);
        assert_eq!(
            declared, bash_labels,
            "bash --dry-run output must match the authoritative CANARIES collection"
        );
    }
}

#[test]
fn cargo_install_adze_cli_claims_stay_release_surface_bounded() {
    let docs = [
        ("README.md", include_str!("../../README.md")),
        ("cli/README.md", include_str!("../README.md")),
        (
            "docs/tutorials/quickstart-10-minutes.md",
            include_str!("../../docs/tutorials/quickstart-10-minutes.md"),
        ),
        (
            "docs/tutorials/getting-started.md",
            include_str!("../../docs/tutorials/getting-started.md"),
        ),
        (
            "book/src/getting-started/quickstart.md",
            include_str!("../../book/src/getting-started/quickstart.md"),
        ),
        (
            "book/src/reference/cli-reference.md",
            include_str!("../../book/src/reference/cli-reference.md"),
        ),
        (
            "docs/reference/PUBLISH_CHECKLIST.md",
            include_str!("../../docs/reference/PUBLISH_CHECKLIST.md"),
        ),
        (
            "book/src/guide/dynamic-loading.md",
            include_str!("../../book/src/guide/dynamic-loading.md"),
        ),
        (
            "docs/product/ACCEPTANCE_MATRIX.md",
            include_str!("../../docs/product/ACCEPTANCE_MATRIX.md"),
        ),
        (
            "docs/specs/ADZE-SPEC-0012-glr-toolkit-product-contract.md",
            include_str!("../../docs/specs/ADZE-SPEC-0012-glr-toolkit-product-contract.md"),
        ),
        (
            "docs/status/KNOWN_RED.md",
            include_str!("../../docs/status/KNOWN_RED.md"),
        ),
        (
            "docs/status/PRODUCT_OBJECTIVE_AUDIT.md",
            include_str!("../../docs/status/PRODUCT_OBJECTIVE_AUDIT.md"),
        ),
        (
            "docs/status/PRODUCT_PROOF_MAP.md",
            include_str!("../../docs/status/PRODUCT_PROOF_MAP.md"),
        ),
    ];

    for (path, text) in docs {
        for (idx, line) in text.lines().enumerate() {
            if !line.contains("cargo install adze-cli") {
                continue;
            }

            let context = surrounding_context(text, idx, 6).to_ascii_lowercase();
            assert!(
                install_claim_context_is_bounded(&context),
                "`cargo install adze-cli` must stay explicitly bounded as a release-surface claim until a crates.io receipt exists.\nfile: {path}\nline: {}\ncontext:\n{}",
                idx + 1,
                surrounding_context(text, idx, 6)
            );
        }
    }
}

#[test]
fn dynamic_loading_docs_quote_the_refusal_and_never_describe_a_loader() {
    // Checkout-only: these files are not part of the packaged crate. The
    // packaged cli_test suite checks the binary against the same literal.
    let refusal = "Dynamic parse mode is unavailable: `adze parse --dynamic` is not implemented and no grammar library was loaded. Parse statically with `adze parse <grammar.rs> <input>` instead.";
    let guide = include_str!("../../book/src/guide/dynamic-loading.md");
    assert_eq!(
        fenced_blocks(guide, "text"),
        [refusal],
        "the guide must quote exactly the one refusal the CLI prints"
    );

    // Earlier text described a loader that opened a library and then stopped.
    // No profile does that, and no document may say it until an end-to-end
    // dynamic parse canary exists.
    let docs = [
        ("book/src/guide/dynamic-loading.md", guide),
        (
            "book/src/reference/cli-reference.md",
            include_str!("../../book/src/reference/cli-reference.md"),
        ),
        ("cli/README.md", include_str!("../README.md")),
    ];
    for (path, text) in docs {
        let lower = text.to_ascii_lowercase();
        for stale in [
            "currently unimplemented",
            "requires building adze-cli with --features dynamic",
            "dynamic grammar not found",
            "opens the library",
            "attempt to load a shared-library symbol",
            "dynamic library load: experimental",
        ] {
            assert!(!lower.contains(stale), "{path} still says: {stale}");
        }
        for (index, line) in text.lines().enumerate() {
            if !line.contains("--dynamic") {
                continue;
            }
            // An options table can sit a few paragraphs above its explanation.
            let context = surrounding_context(text, index, 20).to_ascii_lowercase();
            assert!(
                ["unavailable", "refuses", "rejected", "nonzero"]
                    .iter()
                    .any(|word| context.contains(word)),
                "{path}:{} mentions --dynamic without saying it is unavailable",
                index + 1
            );
        }
    }

    // The feature that used to gate a loader no longer brings one in.
    let manifest: toml::Table = include_str!("../Cargo.toml").parse().expect("CLI manifest");
    // `libloading` was an implicit feature of the removed optional dependency;
    // the name stays so existing Cargo commands resolve, and it enables nothing.
    for feature in ["dynamic", "libloading"] {
        assert_eq!(
            manifest["features"][feature].as_array().map(Vec::len),
            Some(0),
            "feature `{feature}` must exist and enable nothing"
        );
    }
    for table in ["dependencies", "dev-dependencies", "build-dependencies"] {
        assert!(
            manifest
                .get(table)
                .and_then(toml::Value::as_table)
                .is_none_or(|deps| !deps.contains_key("libloading")),
            "{table} must not bring a library loader back"
        );
    }
}

#[test]
fn cli_readme_adze_init_commands_stay_release_surface_bounded() {
    let readme = include_str!("../README.md");
    let mut saw_init_command = false;

    for (idx, line) in readme.lines().enumerate() {
        if !line.contains("adze init") {
            continue;
        }

        saw_init_command = true;
        let context = surrounding_context(readme, idx, 6).to_ascii_lowercase();
        assert!(
            adze_init_context_is_bounded(&context),
            "`adze init` first-use snippets must stay bounded to checkout-built/local CLI proof until the crates.io install receipt exists.\nline: {}\ncontext:\n{}",
            idx + 1,
            surrounding_context(readme, idx, 6)
        );
    }

    assert!(
        saw_init_command,
        "cli/README.md should keep documenting the `adze init` first-use command"
    );
}

#[test]
fn co_release_dependency_snippets_stay_release_surface_bounded() {
    let docs = [
        ("README.md", include_str!("../../README.md")),
        ("FAQ.md", include_str!("../../FAQ.md")),
        ("QUICK_START.md", include_str!("../../QUICK_START.md")),
        (
            "docs/how-to/use-playground.md",
            include_str!("../../docs/how-to/use-playground.md"),
        ),
        (
            "docs/tutorials/getting-started.md",
            include_str!("../../docs/tutorials/getting-started.md"),
        ),
        (
            "docs/tutorials/json-tutorial.md",
            include_str!("../../docs/tutorials/json-tutorial.md"),
        ),
        (
            "book/src/getting-started.md",
            include_str!("../../book/src/getting-started.md"),
        ),
        (
            "book/src/getting-started/quickstart.md",
            include_str!("../../book/src/getting-started/quickstart.md"),
        ),
        (
            "book/src/getting-started/installation.md",
            include_str!("../../book/src/getting-started/installation.md"),
        ),
        (
            "book/src/getting-started/migration.md",
            include_str!("../../book/src/getting-started/migration.md"),
        ),
        (
            "book/src/appendix/faq.md",
            include_str!("../../book/src/appendix/faq.md"),
        ),
        (
            "book/src/advanced/optimizer-usage.md",
            include_str!("../../book/src/advanced/optimizer-usage.md"),
        ),
        (
            "book/src/guide/troubleshooting.md",
            include_str!("../../book/src/guide/troubleshooting.md"),
        ),
        (
            "book/src/guide/migration.md",
            include_str!("../../book/src/guide/migration.md"),
        ),
    ];

    for (path, text) in docs {
        for (idx, line) in text.lines().enumerate() {
            if !line.contains("adze-tool =") && !line.contains("cargo add --build adze-tool") {
                continue;
            }
            // The exact checkout-only form has no registry version to qualify.
            if line.trim() == CHECKOUT_TOOL_DEP {
                continue;
            }

            let context = surrounding_context(text, idx, 14).to_ascii_lowercase();
            assert!(
                dependency_claim_context_is_bounded(&context),
                "versioned or registry-shaped `adze-tool` dependency snippets must stay release-surface bounded until co-release crates have crates.io receipts.\nfile: {path}\nline: {}\ncontext:\n{}",
                idx + 1,
                surrounding_context(text, idx, 14)
            );
        }
    }
}

#[test]
fn generated_book_output_stays_claim_bounded() {
    let repo_root = repo_root();
    let generated_pages = [
        "book/book/getting-started/migration.html",
        "book/book/guide/incremental-parsing.html",
        "book/book/guide/parser-generation.html",
        "book/book/print.html",
    ];
    let forbidden = [
        "Production Ready",
        "production-ready",
        "production ready",
        "16x",
        "16×",
    ];

    for path in generated_pages {
        let text = fs::read_to_string(repo_root.join(path)).unwrap_or_else(|error| {
            panic!("generated book page should be readable: {path}: {error}")
        });
        for needle in forbidden {
            assert!(
                !text.contains(needle),
                "generated book output must not carry stale unproven product wording: {path}: {needle}"
            );
        }
    }
}

#[test]
fn incremental_source_docs_stay_claim_bounded() {
    let docs = [
        ("docs/README.md", include_str!("../../docs/README.md")),
        (
            "docs/explanations/direct-forest-splicing.md",
            include_str!("../../docs/explanations/direct-forest-splicing.md"),
        ),
        (
            "docs/explanations/glr-incremental-architecture.md",
            include_str!("../../docs/explanations/glr-incremental-architecture.md"),
        ),
        (
            "docs/explanations/incremental-parsing-theory.md",
            include_str!("../../docs/explanations/incremental-parsing-theory.md"),
        ),
    ];
    let forbidden = [
        "Production Ready",
        "production-ready",
        "production ready",
        "16x",
        "16×",
        "unprecedented",
        "revolutionary",
        "sub-millisecond",
        "215μs",
        "215us",
    ];

    for (path, text) in docs {
        for needle in forbidden {
            assert!(
                !text.contains(needle),
                "incremental source docs must not carry unproven product wording: {path}: {needle}"
            );
        }
    }
}

#[test]
fn arena_allocator_docs_stay_claim_bounded() {
    let docs = [
        (
            "docs/explanations/arena-allocator.md",
            include_str!("../../docs/explanations/arena-allocator.md"),
        ),
        (
            "docs/guides/ARENA_ALLOCATOR_GUIDE.md",
            include_str!("../../docs/guides/ARENA_ALLOCATOR_GUIDE.md"),
        ),
        (
            "docs/how-to/optimize-performance.md",
            include_str!("../../docs/how-to/optimize-performance.md"),
        ),
    ];
    let forbidden = [
        "3.7x",
        "5.0x",
        "99%+",
        "80.7 µs",
        "401 µs",
        "Default in v0.9.0",
        "benchmarks/results/arena_vs_box_summary.md",
    ];

    for (path, text) in docs {
        for needle in forbidden {
            assert!(
                !text.contains(needle),
                "arena allocator docs must not carry unreceipted product performance wording or dead benchmark links: {path}: {needle}"
            );
        }
    }
}

#[derive(Debug)]
struct StableCapabilityRow {
    surface: String,
    proof_commands: Vec<String>,
}

fn stable_support_proofs(text: &str) -> std::collections::BTreeMap<&str, &str> {
    let mut rows = std::collections::BTreeMap::new();
    for line in text.lines().filter(|l| l.starts_with('|')) {
        let mut cells = line.trim_matches('|').split('|').map(str::trim);
        let Some(surface) = cells.next() else {
            continue;
        };
        if cells.next() != Some("Stable") {
            continue;
        }
        let claim = cells.next().expect("claim column");
        let proof = cells.next().expect("proof column");
        assert!(!claim.is_empty() && !proof.is_empty(), "{line}");
        assert!(
            rows.insert(surface, proof).is_none(),
            "duplicate Stable surface {surface}"
        );
    }
    rows
}

#[test]
fn stable_support_proofs_match_the_exact_tier_and_keep_surface_qualifiers() {
    let map = stable_support_proofs(
        "| Foo | Stabilizing | Stable | `wrong` |\n\
         | Foo | Experimental | Test | **Stable** |\n\
         | Foo (core) | Stable | Core only | `right` |",
    );
    assert_eq!(map.len(), 1);
    assert_eq!(map["Foo (core)"], "`right`");
    assert!(!map.contains_key("Foo"));
}

fn workflow_path_filter_contains(workflow: &str, path: &str) -> bool {
    let expected = format!("- {path}");
    workflow.lines().any(|line| {
        let trimmed = line.trim().trim_matches('"').trim_matches('\'');
        trimmed == path || trimmed == expected
    })
}

fn readme_stable_capability_rows(readme: &str) -> Vec<StableCapabilityRow> {
    let mut rows = Vec::new();
    let mut in_proof_list = false;

    for line in readme.lines() {
        if line == "### Stable proof commands" {
            in_proof_list = true;
            continue;
        }
        if !in_proof_list {
            continue;
        }
        if line.starts_with("##") || line == "</details>" {
            break;
        }
        if line.is_empty() {
            continue;
        }

        let (surface, proof) = line
            .strip_prefix("- ")
            .and_then(|entry| entry.split_once(": "))
            .unwrap_or_else(|| panic!("expected a Stable surface and proof commands: {line}"));
        let proof_commands = inline_code_spans(proof);
        assert!(
            !proof_commands.is_empty(),
            "README Stable capability should name at least one proof command: {line}"
        );
        rows.push(StableCapabilityRow {
            surface: surface.to_string(),
            proof_commands,
        });
    }

    rows
}

fn checkout_downstream_manifest(
    package: &str,
    manifest_snippet: &str,
    runtime_path: &str,
    tool_path: &str,
) -> String {
    assert!(
        manifest_snippet
            .lines()
            .any(|line| line == CHECKOUT_RUNTIME_DEP),
        "checkout example must point the runtime dependency at the local checkout"
    );
    assert!(
        manifest_snippet
            .lines()
            .any(|line| line == CHECKOUT_TOOL_DEP),
        "checkout example must point the build dependency at the local checkout"
    );

    // The test project is in a temporary directory, not a sibling of this checkout.
    let dependencies = manifest_snippet
        .replace("../adze-swarm/runtime", runtime_path)
        .replace("../adze-swarm/tool", tool_path);
    format!(
        r#"[package]
name = "{package}"
version = "0.1.0"
edition = "2024"

{dependencies}
"#
    )
}

fn inline_code_spans(text: &str) -> Vec<String> {
    let mut spans = Vec::new();
    let mut rest = text;

    while let Some(start) = rest.find('`') {
        let after_start = &rest[start + 1..];
        let Some(end) = after_start.find('`') else {
            break;
        };

        spans.push(after_start[..end].to_string());
        rest = &after_start[end + 1..];
    }

    spans
}

fn is_required_gate(command: &str) -> bool {
    matches!(command, "just ci-supported" | "CI / ci-supported")
}

fn install_claim_context_is_bounded(context: &str) -> bool {
    [
        "intended published",
        "only after",
        "until `adze-cli` is published",
        "until adze-cli is published",
        "crates.io install receipt",
        "post-publish receipt",
        "before publishing",
        "release-surface",
        "not prove crates.io",
        "not a crates.io install claim",
        "not a stable cli",
    ]
    .iter()
    .any(|marker| context.contains(marker))
}

fn dependency_claim_context_is_bounded(context: &str) -> bool {
    [
        "release-surface",
        "coordinated publish",
        "crates.io receipts",
        "publish/install receipt",
        "metadata/install receipts",
        "local/path dependencies",
        "not, by itself, a crates.io install",
    ]
    .iter()
    .any(|marker| context.contains(marker))
}

fn adze_init_context_is_bounded(context: &str) -> bool {
    let local_boundary = [
        "built from this checkout",
        "local package",
        "repo-built",
        "current proof",
    ]
    .iter()
    .any(|marker| context.contains(marker));
    let release_boundary = [
        "#325",
        "release-surface",
        "crates.io install",
        "post-publish install receipt",
    ]
    .iter()
    .any(|marker| context.contains(marker));

    local_boundary && release_boundary
}

fn surrounding_context(text: &str, line_idx: usize, radius: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = line_idx.saturating_sub(radius);
    let end = (line_idx + radius + 1).min(lines.len());
    lines[start..end].join("\n")
}

fn fenced_block_after<'a>(text: &'a str, marker: &str, language: &str) -> Option<&'a str> {
    let start = text.find(marker)?;
    fenced_blocks(&text[start..], language).into_iter().next()
}

fn fenced_block_starting_with<'a>(text: &'a str, language: &str, prefix: &str) -> Option<&'a str> {
    fenced_blocks(text, language)
        .into_iter()
        .find(|block| block.trim_start().starts_with(prefix))
}

fn fenced_blocks<'a>(text: &'a str, language: &str) -> Vec<&'a str> {
    let fence = format!("```{language}");
    let mut blocks = Vec::new();
    let mut rest = text;

    while let Some(idx) = rest.find(&fence) {
        let after_fence = &rest[idx + fence.len()..];
        let Some(line_end) = after_fence.find('\n') else {
            break;
        };
        let body_start = idx + fence.len() + line_end + 1;
        let body = &rest[body_start..];
        let Some(body_end) = body.find("\n```") else {
            break;
        };
        blocks.push(body[..body_end].trim_end_matches('\r'));
        rest = &body[body_end + "\n```".len()..];
    }

    blocks
}

// Keep each generated project independent of the checkout, including when
// the caller has directed Cargo builds to one shared cache.
fn quickstart_cargo(project_dir: &Path) -> Command {
    let mut cargo = Command::new("cargo");
    cargo
        .current_dir(project_dir)
        .env("CARGO_TARGET_DIR", "target")
        .env("CARGO_BUILD_BUILD_DIR", "target");
    cargo
}

fn run_quickstart_tests(project_dir: &Path, guide: &str, required: &[&str]) {
    let output = quickstart_cargo(project_dir)
        .args([
            "test",
            "--",
            "--color",
            "never",
            "--format",
            "pretty",
            "--test-threads=1",
        ])
        .output()
        .expect("run cargo test in the quickstart crate");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{guide} quickstart failed\nstdout:\n{stdout}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    // Cargo can succeed with a missing or ignored example. Require each
    // documented case and each independent assertion to have passed once.
    for name in required {
        let success = format!("test {name} ... ok");
        assert_eq!(
            stdout.lines().filter(|line| *line == success).count(),
            1,
            "{guide} quickstart expected one passing test for {name}:\n{stdout}"
        );
    }
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("cli crate has workspace parent")
        .to_path_buf()
}

fn parse_ci_product_stable_canary_labels(script: &str) -> Vec<String> {
    let start = script
        .find("CANARIES=(")
        .expect("scripts/ci-product-stable.sh must declare CANARIES");
    let rest = &script[start + "CANARIES=(".len()..];
    let end = rest
        .find("\n)\n")
        .or_else(|| rest.find("\n)\r\n"))
        .expect("scripts/ci-product-stable.sh must close CANARIES");
    let body = &rest[..end];

    body.lines()
        .filter_map(|line| {
            let line = line.trim();
            if !line.starts_with('"') {
                return None;
            }
            let content = line.trim_start_matches('"');
            let content = content.split('"').next()?;
            let (label, _) = content.split_once('|')?;
            Some(label.to_string())
        })
        .collect()
}

fn simulate_ci_product_stable_dry_run_labels(script: &str) -> Vec<String> {
    let labels = parse_ci_product_stable_canary_labels(script);
    let loop_body = script
        .split(r#"for entry in "${CANARIES[@]}""#)
        .nth(1)
        .expect("scripts/ci-product-stable.sh must iterate CANARIES in dry-run and execute modes");
    assert!(
        loop_body.contains("printf '\\n[stable] %s\\n' \"$label\""),
        "scripts/ci-product-stable.sh must print one [stable] line per CANARIES entry before execution"
    );
    labels
}

#[cfg(unix)]
fn parse_ci_product_stable_dry_run_labels(output: &str) -> Vec<String> {
    output
        .lines()
        .filter_map(|line| line.strip_prefix("[stable] "))
        .map(str::to_string)
        .collect()
}

#[cfg(unix)]
fn run_ci_product_stable_dry_run() -> String {
    let repo_root = repo_root();
    let script = repo_root.join("scripts/ci-product-stable.sh");
    let output = Command::new("bash")
        .arg(&script)
        .arg("--dry-run")
        .current_dir(&repo_root)
        .output()
        .expect("run scripts/ci-product-stable.sh --dry-run");

    assert!(
        output.status.success(),
        "scripts/ci-product-stable.sh --dry-run must succeed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn toml_path(path: PathBuf) -> String {
    path.display().to_string().replace('\\', "/")
}
