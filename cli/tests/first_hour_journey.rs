//! Checkout-built first-hour journey for #874 (Gate A3/B7).
//!
//! BOUNDARY — what this test does NOT claim. The installed-binary and
//! package-first half of the first-hour proof belongs to #880
//! (isolated-registry artifacts, published-version installs, Linux/Windows
//! install receipts), and the upgrade path belongs to #1139. This test owns
//! ONLY the checkout-built journey: the `adze` binary compiled from this
//! checkout initializes a fresh temp project whose manifest points back at
//! this checkout through path dependencies, so every assertion below is
//! source-built evidence, never package-install evidence.
//!
//! API-choice path covered here (matching the generated starter README):
//! `grammar::parse` is the typed-value path, `grammar::parse_document` is
//! the diagnostics/tooling/projection path (its document also carries the
//! typed AST via `document.ast()`), and the CLI `--output tree-json` /
//! `sexp` projections are the machine-readable tree-query path. No step
//! imports parser-engine, ABI, arena, forest, or macro-hygiene internals.
//!
//! The seven stages run in order on one fresh temp project:
//! init -> build -> test -> parse -> query -> diagnostics -> edit and rebuild.
//!
//! Run with exactly one command (the binary under test is built by Cargo):
//! ```sh
//! cargo test -p adze-cli --test first_hour_journey checkout_first_hour_journey_init_build_test_parse_query_diagnostics -- --exact --nocapture
//! ```
//! The `--exact` filter selects the single test by its full name:
//! `checkout_first_hour_journey_init_build_test_parse_query_diagnostics`.
//! `--nocapture` surfaces the receipt block printed at the end.

use assert_cmd::cargo::cargo_bin_cmd;
use std::path::{Path, PathBuf};
use std::process::Command;

const PROJECT_NAME: &str = "calc";
const CLEAN_INPUT: &str = "1 + 2 * 3";
const BAD_INPUT: &str = "1 + @";
const EXPECTED_TYPED_AST: &str = "Add(Number(1), (), Mul(Number(2), (), Number(3)))";

const GENERATED_STARTER_TESTS: &[&str] = &[
    "test_generated_parser_respects_precedence",
    "test_bad_input_reports_diagnostics",
    "test_parse_document_exposes_recovered_document",
];

const JOURNEY_QUERY_TESTS: &[&str] = &[
    "journey_parse_and_parse_document_agree_on_clean_input",
    "journey_tree_query_finds_every_number_literal_in_order",
];

/// Compiler-override variables the doctor child must not inherit. The
/// machine-level Cargo config in this environment sets a `rustc-wrapper`,
/// which correctly makes `uses_path_tools` refuse the PATH-only version
/// probe. The established doctor-test pattern (see `doctor_cli.rs`)
/// isolates the child with a clean `CARGO_HOME` and drops these overrides
/// so ambient developer configuration cannot leak into the setup receipt.
const DOCTOR_OVERRIDE_ENV: [&str; 6] = [
    "RUSTC",
    "CARGO_BUILD_RUSTC",
    "RUSTC_WRAPPER",
    "CARGO_BUILD_RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
];

/// Journey-owned additive query checks. Written into the temp project AFTER
/// the pristine `cargo test` already passed unedited, so the generated
/// starter files stay unchanged until the final edit. Uses only the public
/// generated API (`parse`, `parse_document`, `document.ast`, tree cursor)
///
/// no query-feature or engine-internals imports.
const JOURNEY_QUERY_TEST_SOURCE: &str = r#"//! Journey-owned tree-query checks for the #874 first-hour walkthrough.
//! This file is written by the journey test AFTER the pristine `cargo test`
//! passed unedited; it is not part of the `adze init` starter template.

use calc::grammar::{self, Expr};

#[test]
fn journey_parse_and_parse_document_agree_on_clean_input() {
    let source = "1 + 2 * 3";
    let typed = grammar::parse(source).expect("clean input parses to a typed value");
    let document = grammar::parse_document(source).expect("clean input yields a document");
    assert!(
        document.diagnostics().is_empty(),
        "clean input must carry no diagnostics"
    );
    let from_document: Expr = document
        .ast()
        .expect("document AST extracts the typed value");
    assert_eq!(
        typed, from_document,
        "parse() and parse_document().ast() must agree on clean input"
    );
}

#[test]
fn journey_tree_query_finds_every_number_literal_in_order() {
    let source = "1 + 2 * 3";
    let document = grammar::parse_document(source).expect("clean input yields a document");
    let mut numbers = Vec::new();
    let mut stack = vec![document.tree().root()];
    while let Some(node) = stack.pop() {
        if node.child_count() == 0 && !node.is_extra() {
            let text = &source[node.byte_range()];
            if text.parse::<i32>().is_ok() {
                numbers.push(text.to_string());
            }
        }
        for index in (0..node.child_count()).rev() {
            if let Some(child) = node.child(index) {
                stack.push(child);
            }
        }
    }
    assert_eq!(
        numbers,
        vec!["1".to_string(), "2".to_string(), "3".to_string()],
        "tree query must find every number literal in source order"
    );
}
"#;

fn run_cargo(project: &Path, args: &[&str]) -> std::process::Output {
    Command::new("cargo")
        .args(args)
        .current_dir(project)
        .output()
        .unwrap_or_else(|error| panic!("failed to spawn cargo {}: {error}", args.join(" ")))
}

fn run_adze(args: &[PathBuf], extra: &[&str]) -> std::process::Output {
    let mut cmd = cargo_bin_cmd!("adze");
    cmd.arg("parse");
    for arg in args {
        cmd.arg(arg);
    }
    for arg in extra {
        cmd.arg(arg);
    }
    cmd.output()
        .unwrap_or_else(|error| panic!("failed to spawn adze CLI: {error}"))
}

fn stdout_text(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr_text(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn find_json_node_by_kind<'v>(
    value: &'v serde_json::Value,
    kind: &str,
) -> Vec<&'v serde_json::Value> {
    let mut hits = Vec::new();
    let mut stack = vec![value];
    while let Some(node) = stack.pop() {
        if node.get("kind").and_then(|name| name.as_str()) == Some(kind) {
            hits.push(node);
        }
        if let Some(children) = node.get("children").and_then(|list| list.as_array()) {
            for edge in children {
                if let Some(child) = edge.get("node") {
                    stack.push(child);
                }
            }
        }
    }
    hits
}

// Exercise the instructions shipped in the starter. Keep the same target
// directory so a stale parser would still reject the new operator.
fn follow_readme_edit(project: &Path, readme: &str) {
    let example = ["run", "--quiet", "--example", "parse", "--", "9 - 3 - 1"];
    let before = run_cargo(project, &example);
    assert_eq!(before.status.code(), Some(1), "{}", stderr_text(&before));
    assert!(
        stderr_text(&before).contains("bytes 2..3"),
        "{}",
        stderr_text(&before)
    );

    let (_, section) = readme
        .split_once("## Add subtraction")
        .expect("starter edit walkthrough");
    let mut snippets = section
        .split("```rust\n")
        .skip(1)
        .map(|block| block.split_once("```").expect("complete Rust code fence").0);
    let variant = snippets.next().expect("subtraction variant");
    let test = snippets.next().expect("subtraction test");
    let grammar_path = project.join("src/grammar.rs");
    let grammar = std::fs::read_to_string(&grammar_path).unwrap();
    let marker = "        #[adze::prec_left(2)]";
    assert_eq!(grammar.matches(marker).count(), 1, "one Mul variant");
    std::fs::write(
        grammar_path,
        grammar.replace(marker, &format!("{variant}\n{marker}")),
    )
    .unwrap();
    let test_path = project.join("tests/parse.rs");
    let tests = std::fs::read_to_string(&test_path).unwrap();
    std::fs::write(test_path, format!("{tests}\n{test}")).unwrap();

    let edited = run_cargo(
        project,
        &["test", "--test", "parse", "--", "--format", "pretty"],
    );
    let output = stdout_text(&edited);
    assert!(
        edited.status.success(),
        "{output}\n{}",
        stderr_text(&edited)
    );
    for name in GENERATED_STARTER_TESTS
        .iter()
        .copied()
        .chain(["subtraction_groups_from_the_left"])
    {
        assert!(
            output
                .lines()
                .any(|line| line == format!("test {name} ... ok")),
            "{output}"
        );
    }
    assert!(output.contains("4 passed; 0 failed; 0 ignored"), "{output}");
    let after = run_cargo(project, &example);
    assert!(after.status.success(), "{}", stderr_text(&after));
    let expected = "Sub(Sub(Number(9), (), Number(3)), (), Number(1))";
    assert!(section.contains(expected));
    assert_eq!(stdout_text(&after).trim(), expected);
}

#[test]
fn checkout_first_hour_journey_init_build_test_parse_query_diagnostics() {
    let temp = tempfile::tempdir().expect("fresh temp dir for the first-hour journey");
    let project_dir = temp.path().join(PROJECT_NAME);

    // ---- Stage 1: init ----------------------------------------------------
    let mut init = cargo_bin_cmd!("adze");
    init.arg("init")
        .arg(PROJECT_NAME)
        .arg("--output")
        .arg(temp.path())
        .assert()
        .success();
    for relative in [
        "Cargo.toml",
        "build.rs",
        "src/grammar.rs",
        "src/lib.rs",
        "tests/parse.rs",
        "examples/parse.rs",
        "README.md",
    ] {
        assert!(
            project_dir.join(relative).is_file(),
            "init must generate {relative}"
        );
    }
    let manifest =
        std::fs::read_to_string(project_dir.join("Cargo.toml")).expect("read generated Cargo.toml");
    assert!(
        manifest.contains("adze = { path"),
        "checkout-built journey must use path deps back at the checkout: {manifest}"
    );
    assert!(
        !manifest.contains(r"\\?\"),
        "generated manifest must not leak verbatim path prefixes: {manifest}"
    );
    let readme =
        std::fs::read_to_string(project_dir.join("README.md")).expect("read generated README");
    assert!(
        readme.contains("Which API Should I Use?"),
        "generated README must keep the API-choice explanation"
    );

    // ---- Stage 2: build ---------------------------------------------------
    let format = run_cargo(&project_dir, &["fmt", "--check"]);
    assert!(
        format.status.success(),
        "the untouched starter must pass cargo fmt --check\n{}\n{}",
        stdout_text(&format),
        stderr_text(&format)
    );
    let build = run_cargo(&project_dir, &["build"]);
    assert!(
        build.status.success(),
        "cargo build must succeed\nstdout:\n{}\nstderr:\n{}",
        stdout_text(&build),
        stderr_text(&build)
    );

    // ---- Stage 3: test (unedited generated project) -----------------------
    let test = run_cargo(&project_dir, &["test"]);
    assert!(
        test.status.success(),
        "cargo test must succeed without editing generated files\nstdout:\n{}\nstderr:\n{}",
        stdout_text(&test),
        stderr_text(&test)
    );
    let test_stdout = stdout_text(&test) + &stderr_text(&test);
    for name in GENERATED_STARTER_TESTS {
        assert!(
            test_stdout.contains(&format!("{name} ... ok")),
            "pristine suite must pass {name}\n{test_stdout}"
        );
    }
    assert!(
        test_stdout.contains("3 passed"),
        "pristine suite must report exactly 3 passed tests\n{test_stdout}"
    );

    // ---- Stage 4: parse ---------------------------------------------------
    let example = run_cargo(
        &project_dir,
        &["run", "--quiet", "--example", "parse", "--", CLEAN_INPUT],
    );
    assert!(
        example.status.success(),
        "parse example must run on valid input\nstdout:\n{}\nstderr:\n{}",
        stdout_text(&example),
        stderr_text(&example)
    );
    assert_eq!(
        stdout_text(&example).trim(),
        EXPECTED_TYPED_AST,
        "typed parse must print the exact precedence AST"
    );

    let valid_input = temp.path().join("valid.txt");
    std::fs::write(&valid_input, CLEAN_INPUT).expect("write valid input");
    let grammar = project_dir.join("src/grammar.rs");
    let tree = run_adze(&[grammar.clone(), valid_input.clone()], &[]);
    assert!(
        tree.status.success(),
        "adze parse (tree) must succeed\n{}",
        stderr_text(&tree)
    );
    let tree_stdout = stdout_text(&tree);
    for needle in ["source_file", "Expr_Add", "Expr_Mul"] {
        assert!(
            tree_stdout.contains(needle),
            "tree output must contain {needle}\n{tree_stdout}"
        );
    }

    let document_json = run_adze(
        &[grammar.clone(), valid_input.clone()],
        &["--output", "document-json"],
    );
    assert!(
        document_json.status.success(),
        "document-json projection must succeed\n{}",
        stderr_text(&document_json)
    );
    let document: serde_json::Value =
        serde_json::from_slice(&document_json.stdout).expect("document-json output must be JSON");
    assert_eq!(
        document["schema"].as_str(),
        Some("adze.document.v1"),
        "document projection schema"
    );
    assert_eq!(
        document["language"]["name"].as_str(),
        Some(PROJECT_NAME),
        "document language name"
    );
    assert_eq!(
        document["source"]["byte_len"].as_u64(),
        Some(9),
        "source byte length for {CLEAN_INPUT:?}"
    );
    assert_eq!(
        document["metadata"]["outcome"].as_str(),
        Some("complete"),
        "clean input outcome"
    );
    assert_eq!(
        document["metadata"]["error_count"].as_u64(),
        Some(0),
        "clean input error count"
    );
    assert_eq!(
        document["diagnostics"],
        serde_json::Value::Array(Vec::new()),
        "clean input carries an empty diagnostic set"
    );
    assert_eq!(
        document["tree"]["root"]["kind"].as_str(),
        Some("source_file"),
        "nondegenerate document root"
    );
    assert_eq!(
        document["tree"]["root"]["range"]["start_byte"].as_u64(),
        Some(0),
        "root range start"
    );
    assert_eq!(
        document["tree"]["root"]["range"]["end_byte"].as_u64(),
        Some(9),
        "root range end"
    );
    assert_eq!(
        document["tree"]["root"]["flags"]["has_error"].as_bool(),
        Some(false),
        "clean root has no error flag"
    );

    let sexp = run_adze(
        &[grammar.clone(), valid_input.clone()],
        &["--output", "sexp"],
    );
    assert!(
        sexp.status.success(),
        "sexp projection must succeed\n{}",
        stderr_text(&sexp)
    );
    let sexp_stdout = stdout_text(&sexp);
    assert!(
        sexp_stdout.starts_with("(source_file"),
        "sexp output must start at the source_file root\n{sexp_stdout}"
    );
    assert!(
        sexp_stdout.contains("Expr"),
        "sexp output must name expression nodes\n{sexp_stdout}"
    );

    // ---- Stage 5: query ---------------------------------------------------
    let tree_json = run_adze(
        &[grammar.clone(), valid_input.clone()],
        &["--output", "tree-json"],
    );
    assert!(
        tree_json.status.success(),
        "tree-json projection must succeed\n{}",
        stderr_text(&tree_json)
    );
    let tree_projection: serde_json::Value =
        serde_json::from_slice(&tree_json.stdout).expect("tree-json output must be JSON");
    assert_eq!(
        tree_projection["schema"].as_str(),
        Some("adze.tree.v1"),
        "tree projection schema"
    );
    let additions = find_json_node_by_kind(&tree_projection["tree"]["root"], "Expr_Add");
    assert_eq!(
        additions.len(),
        1,
        "tree query must find exactly one Expr_Add node: {}",
        stdout_text(&tree_json)
    );
    assert_eq!(
        additions[0]["range"]["start_byte"].as_u64(),
        Some(0),
        "queried Expr_Add starts at byte 0"
    );
    assert_eq!(
        additions[0]["range"]["end_byte"].as_u64(),
        Some(9),
        "queried Expr_Add spans the full input"
    );

    std::fs::write(
        project_dir.join("tests/journey_tree_query.rs"),
        JOURNEY_QUERY_TEST_SOURCE,
    )
    .expect("write journey-owned query tests (generated files stay untouched)");
    let query_test = run_cargo(&project_dir, &["test"]);
    assert!(
        query_test.status.success(),
        "journey query tests must pass\nstdout:\n{}\nstderr:\n{}",
        stdout_text(&query_test),
        stderr_text(&query_test)
    );
    let query_stdout = stdout_text(&query_test) + &stderr_text(&query_test);
    for name in JOURNEY_QUERY_TESTS {
        assert!(
            query_stdout.contains(&format!("{name} ... ok")),
            "journey suite must pass {name}\n{query_stdout}"
        );
    }

    // ---- Stage 6: diagnostics ---------------------------------------------
    let bad_example = run_cargo(
        &project_dir,
        &["run", "--quiet", "--example", "parse", "--", BAD_INPUT],
    );
    assert!(
        !bad_example.status.success(),
        "parse example must exit nonzero on invalid input"
    );
    let bad_stderr = stderr_text(&bad_example);
    for needle in ["bytes 4..5", "expected one of:"] {
        assert!(
            bad_stderr.contains(needle),
            "rendered diagnostic must contain {needle:?}\n{bad_stderr}"
        );
    }

    let bad_input = temp.path().join("bad.txt");
    std::fs::write(&bad_input, BAD_INPUT).expect("write invalid input");
    let diagnostics_json = run_adze(
        &[grammar.clone(), bad_input.clone()],
        &["--output", "diagnostics-json"],
    );
    assert!(
        diagnostics_json.status.success(),
        "diagnostics-json projection must succeed\n{}",
        stderr_text(&diagnostics_json)
    );
    let diagnostics: serde_json::Value = serde_json::from_slice(&diagnostics_json.stdout)
        .expect("diagnostics-json output must be JSON");
    assert_eq!(
        diagnostics["schema"].as_str(),
        Some("adze.diagnostics.v1"),
        "diagnostics projection schema"
    );
    let first = &diagnostics["diagnostics"][0];
    assert!(
        !first.is_null(),
        "invalid input must produce at least one structured diagnostic"
    );
    assert_eq!(
        first["start_byte"].as_u64(),
        Some(4),
        "diagnostic span start"
    );
    assert_eq!(first["end_byte"].as_u64(), Some(5), "diagnostic span end");
    assert!(
        first["expected"].as_array().is_some_and(|expected| expected
            .iter()
            .any(|token| token.as_str() == Some("number"))),
        "diagnostic must name the expected number token: {first:?}"
    );
    assert!(
        first["message"]
            .as_str()
            .is_some_and(|message| message.contains("expected one of:")),
        "diagnostic must carry expected-token context: {first:?}"
    );

    // Doctor accepts stable toolchains only. The project is outside the checkout,
    // so without a pin it would report on whatever this machine defaults to.
    let toolchain_pin = project_dir.join("rust-toolchain.toml");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../rust-toolchain.toml"),
        &toolchain_pin,
    )
    .expect("pin the checkout's toolchain for doctor");
    let doctor_home = tempfile::tempdir().expect("clean cargo home for the doctor child");
    let mut doctor = cargo_bin_cmd!("adze");
    doctor.env("CARGO_HOME", doctor_home.path());
    for key in DOCTOR_OVERRIDE_ENV {
        doctor.env_remove(key);
    }
    // Cargo passes on the toolchain that runs this test. Let the pin decide.
    doctor.env_remove("RUSTUP_TOOLCHAIN");
    let doctor_output = doctor
        .arg("doctor")
        .arg("--path")
        .arg(&project_dir)
        .assert()
        .success()
        .get_output()
        .clone();
    let doctor_stdout = String::from_utf8_lossy(&doctor_output.stdout).into_owned();
    assert!(
        doctor_stdout.contains("Adze doctor: checks_passed"),
        "doctor must report passing setup checks\n{doctor_stdout}"
    );
    for check in ["project", "toolchain", "dependencies", "features"] {
        assert!(
            doctor_stdout.contains(check),
            "doctor report must include the {check} check\n{doctor_stdout}"
        );
    }

    std::fs::remove_file(&toolchain_pin).expect("remove the doctor toolchain pin");

    // ---- Stage 7: edit and rebuild ----------------------------------------
    follow_readme_edit(&project_dir, &readme);

    // ---- Receipt (visible with --nocapture) --------------------------------
    println!("first-hour journey receipt (checkout-built; #880/#1139 out of scope):");
    println!("  init: adze init {PROJECT_NAME} -> exit 0, 7 generated files");
    println!("  build: cargo fmt --check and cargo build -> exit 0");
    println!("  test: cargo test -> exit 0, 3 passed (unedited starter)");
    println!("  parse: example stdout == {EXPECTED_TYPED_AST:?}");
    println!(
        "  parse: document-json schema=adze.document.v1 language={PROJECT_NAME} outcome=complete diagnostics=0 root=source_file 0..9"
    );
    println!(
        "  query: tree-json finds 1 Expr_Add spanning 0..9; journey suite 2 passed (parse==ast, numbers==[1,2,3])"
    );
    println!(
        "  diagnostics: example exit 1, stderr has 'bytes 4..5' + 'expected one of:'; diagnostics-json span 4..5 expected=number"
    );
    println!(
        "  diagnostics: adze doctor -> exit 0, checks_passed (project/toolchain/dependencies/features)"
    );
    println!(
        "  edit: subtraction rejected at 2..3 before edit, 4 parser tests passed after edit, left-associative result"
    );
}
