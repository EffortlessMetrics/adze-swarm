//! Scanner-repair fixtures for #867 (defects 1–6).
//!
//! Drives the real `xtask` binary against minimal fixture workspaces so the
//! counting, scope-derivation, full-key matching, and mode-contract behavior
//! is exercised end to end — not just as unit-level selection.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BOUNDARY: &str = r#"schema_version = "1.0"
policy = "package-boundary"
owner = "test"
status = "advisory"
updated = "2026-11-02"

[[package]]
name = "prod"
path = "runtime"
category = "published"
production_use = true

[[package]]
name = "dev"
path = "tooling"
category = "dev-only"
production_use = false
"#;

const EMPTY_ALLOWLIST: &str = "schema_version = \"0.3\"\n";

fn fixture_root(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("adze-no-panic-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("policy")).unwrap();
    std::fs::write(dir.join("Cargo.toml"), "[workspace]\n").unwrap();
    std::fs::write(dir.join("policy/package-boundary.toml"), BOUNDARY).unwrap();
    std::fs::write(dir.join("policy/no-panic-allowlist.toml"), EMPTY_ALLOWLIST).unwrap();
    dir
}

fn write_file(dir: &Path, rel: &str, contents: &str) {
    let path = dir.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

fn write_allowlist(dir: &Path, body: &str) {
    std::fs::write(dir.join("policy/no-panic-allowlist.toml"), body).unwrap();
}

fn run(dir: &Path, mode: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["check-no-panic-family", "--mode", mode])
        .current_dir(dir)
        .output()
        .expect("run xtask binary")
}

fn combined(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn report_json(dir: &Path) -> serde_json::Value {
    let text = std::fs::read_to_string(dir.join("target/policy/no-panic.json"))
        .expect("report must always be written");
    serde_json::from_str(&text).unwrap()
}

fn allow_entry(id: &str, container: &str, fingerprint: &str, expires: &str) -> String {
    format!(
        r#"[[allow]]
id = "{id}"
path = "runtime/src/lib.rs"
family = "unwrap"
classification = "legacy"
owner = "test"
explanation = "fixture"
expires = "{expires}"

[allow.selector]
kind = "method_call"
container = "{container}"
callee = "unwrap"
receiver_fingerprint = "{fingerprint}"
"#
    )
}

#[test]
fn test_advisory_reports_counts_scopes_and_all_families() {
    let dir = fixture_root("counts");
    write_file(
        &dir,
        "runtime/src/lib.rs",
        r#"#![allow(dead_code)]
use std::collections::HashMap;
pub fn shapes(m: &HashMap<String, i32>, v: &[i32], s: &str, x: Option<i32>) -> i32 {
    let a = x.unwrap();
    let b = Option::unwrap(Some(1));
    let c = v[0];
    let d = &s[1..2];
    let e = m.get("k").unwrap();
    let f = x.expect("boom");
    if v.is_empty() { panic!("empty"); }
    let g: i32 = todo!();
    let h: i32 = unimplemented!();
    let i: i32 = unreachable!();
    let _ = d;
    a + b + c + e + f + g + h + i
}
pub fn fallible(x: Option<i32>) -> Result<i32, String> { Ok(x.unwrap()) }
"#,
    );
    write_file(
        &dir,
        "runtime/tests/it.rs",
        "#[test]\nfn test_fixture() { let x: Option<i32> = None; let _ = x.unwrap(); }\n",
    );
    write_file(
        &dir,
        "tooling/src/main.rs",
        "fn main() { let x: Option<i32> = None; let _ = x.expect(\"dev\"); }\n",
    );

    let output = run(&dir, "advisory");
    let text = combined(&output);
    assert!(output.status.success(), "advisory must pass: {text}");
    for needle in [
        "selected files: 3",
        "scanned files: 3",
        "excluded files: 2",
        "failed files: 0",
        "production files: 1",
    ] {
        assert!(text.contains(needle), "missing `{needle}` in:\n{text}");
    }

    let report = report_json(&dir);
    assert_eq!(report["selected_files"], 3);
    assert_eq!(report["scanned_files"], 3);
    assert_eq!(report["excluded_files"], 2);
    assert_eq!(report["failed_files"], 0);
    assert_eq!(report["production_files"], 1);
    assert_eq!(report["test_only_findings"], 1);
    assert_eq!(report["out_of_scope_findings"], 1);

    let families: std::collections::BTreeSet<String> = report["unallowlisted"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["scope"] == "production")
        .map(|f| f["family"].as_str().unwrap().to_string())
        .collect();
    for family in [
        "unwrap",
        "unwrap_in_result",
        "expect",
        "panic_macro",
        "todo",
        "unimplemented",
        "unreachable",
        "indexing",
        "string_slice",
        "get_unwrap",
    ] {
        assert!(
            families.contains(family),
            "family {family} missing: {families:?}"
        );
    }
    let kinds: std::collections::BTreeSet<String> = report["unallowlisted"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["selector"]["kind"].as_str().unwrap().to_string())
        .collect();
    assert!(
        kinds.contains("qualified_call"),
        "qualified calls missing: {kinds:?}"
    );
}

#[test]
fn test_unparseable_file_fails_every_mode() {
    let dir = fixture_root("unparseable");
    write_file(
        &dir,
        "runtime/src/lib.rs",
        "pub fn f(x: Option<i32>) -> i32 { x.unwrap() }\n",
    );
    write_file(&dir, "runtime/src/broken.rs", "fn broken( {\n");

    for mode in ["advisory", "blocking-allowlist", "blocking-strict"] {
        let output = run(&dir, mode);
        let text = combined(&output);
        assert!(
            !output.status.success(),
            "{mode} must fail on parse error: {text}"
        );
        assert!(text.contains("unreadable/unparseable"), "{mode}: {text}");
    }
    let report = report_json(&dir);
    assert_eq!(report["failed_files"], 1);
    assert_eq!(report["failed_details"].as_array().unwrap().len(), 1);
}

#[test]
fn test_empty_production_denominator_fails() {
    let dir = fixture_root("empty-denominator");
    write_file(&dir, "tooling/src/main.rs", "fn main() {}\n");

    let output = run(&dir, "advisory");
    let text = combined(&output);
    assert!(
        !output.status.success(),
        "empty denominator must fail: {text}"
    );
    assert!(text.contains("empty production denominator"), "{text}");
    assert_eq!(report_json(&dir)["production_files"], 0);
}

#[test]
fn test_blocking_allowlist_enforces_full_key_and_second_call() {
    let dir = fixture_root("full-key");
    write_file(
        &dir,
        "runtime/src/lib.rs",
        "pub fn first(x: Option<i32>) -> i32 { x.unwrap() }\npub fn second(y: Option<i32>) -> i32 { y.unwrap() }\n",
    );

    // No receipts: both findings unallowlisted.
    let output = run(&dir, "blocking-allowlist");
    assert!(!output.status.success(), "must fail without receipts");
    assert_eq!(
        report_json(&dir)["unallowlisted"].as_array().unwrap().len(),
        2
    );

    // Receipt for `first` only: `second` (different container + fingerprint)
    // must NOT inherit it.
    write_allowlist(
        &dir,
        &format!(
            "schema_version = \"0.3\"\n{}",
            allow_entry("panic-0001", "first", "x", "2099-01-01")
        ),
    );
    let output = run(&dir, "blocking-allowlist");
    assert!(
        !output.status.success(),
        "second call must stay unallowlisted"
    );
    assert_eq!(
        report_json(&dir)["unallowlisted"].as_array().unwrap().len(),
        1
    );

    // Wrong fingerprint alone must not match either.
    write_allowlist(
        &dir,
        &format!(
            "schema_version = \"0.3\"\n{}",
            allow_entry("panic-0001", "first", "WRONG", "2099-01-01")
        ),
    );
    let output = run(&dir, "blocking-allowlist");
    assert!(!output.status.success(), "wrong fingerprint must not match");

    // Both receipts: green.
    write_allowlist(
        &dir,
        &format!(
            "schema_version = \"0.3\"\n{}{}",
            allow_entry("panic-0001", "first", "x", "2099-01-01"),
            allow_entry("panic-0002", "second", "y", "2099-01-01"),
        ),
    );
    let output = run(&dir, "blocking-allowlist");
    assert!(
        output.status.success(),
        "full receipts must pass: {}",
        combined(&output)
    );
}

#[test]
fn test_stale_and_expired_reported_but_not_enforced_in_allowlist_mode() {
    let dir = fixture_root("freshness");
    write_file(
        &dir,
        "runtime/src/lib.rs",
        "pub fn f(x: Option<i32>) -> i32 { x.unwrap() }\n",
    );
    write_allowlist(
        &dir,
        &format!(
            "schema_version = \"0.3\"\n{}{}",
            allow_entry("panic-0001", "f", "x", "2000-01-01"),
            allow_entry("panic-0009", "gone", "z", "2099-01-01")
                .replace("runtime/src/lib.rs", "runtime/src/gone.rs"),
        ),
    );

    // blocking-allowlist: reported, not enforced.
    let output = run(&dir, "blocking-allowlist");
    assert!(
        output.status.success(),
        "allowlist mode must not enforce freshness: {}",
        combined(&output)
    );
    let report = report_json(&dir);
    assert!(
        report["stale_entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s == "panic-0009")
    );
    assert_eq!(report["expired_entries"].as_array().unwrap().len(), 1);

    // blocking-strict: enforced.
    let output = run(&dir, "blocking-strict");
    assert!(
        !output.status.success(),
        "strict must fail on stale+expired"
    );
}

#[test]
fn test_proposal_refuses_invalid_scan_and_empty_production_denominator() {
    for (name, source, diagnostic) in [
        (
            "proposal-broken",
            Some("pub fn broken( {"),
            "unreadable/unparseable",
        ),
        ("proposal-empty", None, "empty production denominator"),
    ] {
        let dir = fixture_root(name);
        if let Some(source) = source {
            write_file(&dir, "runtime/src/lib.rs", source);
        }
        for args in [
            vec!["no-panic-propose"],
            vec!["no-panic-propose", "--baseline"],
        ] {
            let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
                .args(&args)
                .current_dir(&dir)
                .output()
                .unwrap();
            assert!(!output.status.success(), "{args:?}: {}", combined(&output));
            assert!(
                combined(&output).contains(diagnostic),
                "{}",
                combined(&output)
            );
            assert!(!dir.join("target/policy/no-panic-proposed.toml").exists());
        }
    }
    let dir = fixture_root("proposal-complete");
    write_file(
        &dir,
        "runtime/src/lib.rs",
        "pub fn plain(x: Option<i32>) -> i32 { x.unwrap() }",
    );
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("no-panic-propose")
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", combined(&output));
    let proposal =
        std::fs::read_to_string(dir.join("target/policy/no-panic-proposed.toml")).unwrap();
    assert_eq!(proposal.matches("[[allow]]").count(), 1);
    assert_eq!(
        std::fs::read_to_string(dir.join("policy/no-panic-allowlist.toml")).unwrap(),
        EMPTY_ALLOWLIST
    );
}

#[test]
fn test_closure_return_context_does_not_inherit_outer_function() {
    let dir = fixture_root("closures");
    write_file(
        &dir,
        "runtime/src/lib.rs",
        r#"
pub fn fallible(x: Option<i32>) -> Result<i32, ()> {
    let explicit = || -> i32 { x.unwrap() };
    let inferred = || { x.unwrap() };
    Ok(x.unwrap() + explicit() + inferred())
}
pub fn plain(x: Option<i32>) -> i32 {
    let explicit = || -> Result<i32, ()> { Ok(x.unwrap()) };
    1
}
"#,
    );
    let output = run(&dir, "advisory");
    assert!(output.status.success(), "{}", combined(&output));
    let report = report_json(&dir);
    let findings = report["unallowlisted"].as_array().unwrap();
    assert_eq!(findings.len(), 4);
    let counts = |container: &str, family: &str| {
        findings
            .iter()
            .filter(|finding| {
                finding["selector"]["container"] == container && finding["family"] == family
            })
            .count()
    };
    assert_eq!(counts("fallible", "unwrap"), 2);
    assert_eq!(counts("fallible", "unwrap_in_result"), 1);
    assert_eq!(counts("plain", "unwrap_in_result"), 1);
}

#[test]
fn test_reviewed_legacy_build_receipt_still_matches_its_actual_source() {
    let dir = fixture_root("reviewed-build-receipt");
    let ledger: toml::Value = include_str!("../../policy/no-panic-allowlist.toml")
        .parse()
        .unwrap();
    let entry = ledger["allow"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"].as_str() == Some("panic-3452"))
        .unwrap()
        .clone();
    let mut selected = toml::map::Map::new();
    selected.insert("schema_version".into(), toml::Value::String("0.3".into()));
    selected.insert("allow".into(), toml::Value::Array(vec![entry]));
    write_allowlist(&dir, &toml::to_string(&selected).unwrap());
    // Preserve both the reviewed source path and the full selector identity.
    write_file(
        &dir,
        "tool/src/build_parsers/mod.rs",
        include_str!("../../tool/src/build_parsers/mod.rs"),
    );
    write_file(
        &dir,
        "runtime/src/lib.rs",
        "pub fn production_denominator() {}",
    );
    let output = run(&dir, "advisory");
    assert!(output.status.success(), "{}", combined(&output));
    let report = report_json(&dir);
    assert_eq!(report["allowlist_size"], 1);
    assert_eq!(report["matched"], 1);
    assert_eq!(report["stale_entries"].as_array().unwrap().len(), 0);
}

// ---------- production debt ceiling (#867) ----------

/// Minimal valid ceiling ledger for fixtures.
fn ceiling_ledger(
    expires: &str,
    total: usize,
    files: usize,
    by_family: &str,
    rows: &str,
) -> String {
    format!(
        "schema_version = \"1.0\"\n\
         policy = \"no-panic-production-ceiling\"\n\
         owner = \"test\"\n\
         audited_at = \"2026-01-01\"\n\
         audited_head = \"0123456789ab\"\n\
         expires = \"{expires}\"\n\
         \n[baseline]\n\
         total = {total}\n\
         files = {files}\n\
         by_family = {{ {by_family} }}\n\
         \n{rows}"
    )
}

fn ceiling_row(path: &str, counts: &str) -> String {
    format!("[[file]]\npath = \"{path}\"\ncounts = {{ {counts} }}\n\n")
}

fn write_ceiling(dir: &Path, body: &str) {
    std::fs::write(dir.join("policy/no-panic-production-ceiling.toml"), body).unwrap();
}

#[test]
fn test_ceiling_mode_passes_at_the_audited_baseline() {
    let dir = fixture_root("ceiling-baseline");
    write_file(
        &dir,
        "runtime/src/lib.rs",
        "pub fn f(x: Option<i32>) -> i32 { x.unwrap() }\n",
    );
    write_ceiling(
        &dir,
        &ceiling_ledger(
            "2099-01-01",
            1,
            1,
            "unwrap = 1",
            &ceiling_row("runtime/src/lib.rs", "unwrap = 1"),
        ),
    );

    let output = run(&dir, "blocking-ceiling");
    let text = combined(&output);
    assert!(output.status.success(), "baseline must pass: {text}");
    let report = report_json(&dir);
    assert_eq!(report["ceiling"]["ceiling_total"], 1);
    assert_eq!(report["ceiling"]["observed_total"], 1);
    assert_eq!(report["ceiling"]["reductions"], 0);
    assert_eq!(
        report["ceiling"]["over_ceiling"].as_array().unwrap().len(),
        0
    );
}

#[test]
fn test_ceiling_mode_fails_on_new_production_finding_in_an_existing_file() {
    let dir = fixture_root("ceiling-increase");
    write_file(
        &dir,
        "runtime/src/lib.rs",
        "pub fn first(x: Option<i32>) -> i32 { x.unwrap() }\npub fn second(y: Option<i32>) -> i32 { y.unwrap() }\n",
    );
    write_ceiling(
        &dir,
        &ceiling_ledger(
            "2099-01-01",
            1,
            1,
            "unwrap = 1",
            &ceiling_row("runtime/src/lib.rs", "unwrap = 1"),
        ),
    );

    let output = run(&dir, "blocking-ceiling");
    let text = combined(&output);
    assert!(!output.status.success(), "increase must fail: {text}");
    assert!(
        text.contains("above the audited ceiling"),
        "failure must name the ceiling: {text}"
    );
    assert!(
        text.contains("runtime/src/lib.rs [unwrap]: 1 -> 2"),
        "{text}"
    );
    // The breach lists candidate call sites for review.
    assert!(text.contains("candidate line"), "{text}");

    let report = report_json(&dir);
    let breaches = report["ceiling"]["over_ceiling"].as_array().unwrap();
    assert_eq!(breaches.len(), 1);
    assert_eq!(breaches[0]["ceiling"], 1);
    assert_eq!(breaches[0]["observed"], 2);
    assert_eq!(breaches[0]["candidates"].as_array().unwrap().len(), 2);
}

#[test]
fn test_ceiling_mode_fails_on_new_production_file() {
    let dir = fixture_root("ceiling-new-file");
    write_file(
        &dir,
        "runtime/src/lib.rs",
        "pub fn f(x: Option<i32>) -> i32 { x.unwrap() }\n",
    );
    write_file(
        &dir,
        "runtime/src/added.rs",
        "pub fn g(y: Option<i32>) -> i32 { y.unwrap() }\n",
    );
    write_ceiling(
        &dir,
        &ceiling_ledger(
            "2099-01-01",
            1,
            1,
            "unwrap = 1",
            &ceiling_row("runtime/src/lib.rs", "unwrap = 1"),
        ),
    );

    let output = run(&dir, "blocking-ceiling");
    assert!(!output.status.success(), "new file must fail");
    let report = report_json(&dir);
    let breaches = report["ceiling"]["over_ceiling"].as_array().unwrap();
    assert_eq!(breaches.len(), 1);
    assert_eq!(breaches[0]["path"], "runtime/src/added.rs");
    assert_eq!(breaches[0]["ceiling"], 0);
}

#[test]
fn test_ceiling_mode_allows_and_reports_reductions() {
    let dir = fixture_root("ceiling-reduction");
    write_file(
        &dir,
        "runtime/src/lib.rs",
        "pub fn f(x: Option<i32>) -> i32 { x.unwrap() }\n",
    );
    write_ceiling(
        &dir,
        &ceiling_ledger(
            "2099-01-01",
            3,
            1,
            "unwrap = 3",
            &ceiling_row("runtime/src/lib.rs", "unwrap = 3"),
        ),
    );

    let output = run(&dir, "blocking-ceiling");
    let text = combined(&output);
    assert!(output.status.success(), "burn-down must pass: {text}");
    let report = report_json(&dir);
    assert_eq!(report["ceiling"]["observed_total"], 1);
    assert_eq!(report["ceiling"]["reductions"], 1);
}

#[test]
fn test_ceiling_mode_ignores_test_only_and_dev_only_debt() {
    let dir = fixture_root("ceiling-scopes");
    write_file(
        &dir,
        "runtime/src/lib.rs",
        "pub fn f(x: Option<i32>) -> i32 { x.unwrap() }\n",
    );
    write_file(
        &dir,
        "runtime/tests/it.rs",
        "fn a(x: Option<i32>) { let _ = x.unwrap(); }\nfn b(y: Option<i32>) { let _ = y.unwrap(); }\n",
    );
    write_file(
        &dir,
        "tooling/src/main.rs",
        "fn main() { let x: Option<i32> = None; let _ = x.unwrap(); }\n",
    );
    write_ceiling(
        &dir,
        &ceiling_ledger(
            "2099-01-01",
            1,
            1,
            "unwrap = 1",
            &ceiling_row("runtime/src/lib.rs", "unwrap = 1"),
        ),
    );

    let output = run(&dir, "blocking-ceiling");
    let text = combined(&output);
    assert!(
        output.status.success(),
        "test-only and dev-only debt must stay advisory: {text}"
    );
    let report = report_json(&dir);
    assert_eq!(report["ceiling"]["observed_total"], 1);
    assert_eq!(report["test_only_findings"], 2);
    assert_eq!(report["out_of_scope_findings"], 1);
}

#[test]
fn test_inline_test_items_stay_visible_without_consuming_the_production_ceiling() {
    let dir = fixture_root("inline-test-items");
    let path = "runtime/src/lib.rs";
    let helpers = r#"
#[cfg(test)]
mod tests {
    fn helper() { panic!("test helper"); }
    mod nested {
        fn check(x: Option<i32>) -> Result<i32, ()> { Ok(x.unwrap()) }
    }
}
#[cfg(all(feature = "x", test))]
fn extra() { unreachable!() }
struct Parser;
impl Parser {
    #[cfg(test)]
    fn fixture() { todo!() }
}
"#;
    write_file(&dir, path, helpers);
    write_file(
        &dir,
        "tooling/src/lib.rs",
        "#[cfg(test)] fn dev() { panic!() }",
    );
    write_ceiling(&dir, &ceiling_ledger("2099-01-01", 0, 0, "", ""));

    let output = run(&dir, "blocking-ceiling");
    assert!(output.status.success(), "{}", combined(&output));
    let report = report_json(&dir);
    assert_eq!(report["production_files"], 1);
    assert_eq!(report["test_only_findings"], 4);
    assert_eq!(report["out_of_scope_findings"], 1);
    assert_eq!(report["ceiling"]["observed_total"], 0);
    let nested = report["unallowlisted"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["selector"]["container"] == "tests::nested::check")
        .expect("nested helper stays in the report");
    assert_eq!(nested["scope"], "test_only");
    assert_eq!(nested["family"], "unwrap_in_result");
    assert_eq!(nested["selector"]["receiver_fingerprint"], "x");

    write_file(
        &dir,
        path,
        &format!("{helpers}\nfn shipped() {{ panic!() }}"),
    );
    let output = run(&dir, "blocking-ceiling");
    assert!(!output.status.success(), "{}", combined(&output));
    let report = report_json(&dir);
    assert_eq!(report["test_only_findings"], 4);
    assert_eq!(report["ceiling"]["observed_total"], 1);
    let excess = &report["ceiling"]["over_ceiling"];
    assert_eq!(excess.as_array().unwrap().len(), 1);
    assert_eq!(excess[0]["path"], path);
    assert_eq!(excess[0]["family"], "panic_macro");
}

#[test]
fn test_cfg_that_can_compile_outside_tests_still_blocks() {
    let dir = fixture_root("mixed-cfg");
    write_file(
        &dir,
        "runtime/src/lib.rs",
        r#"
#[cfg(any(test, feature = "enabled"))] fn mixed() { panic!() }
#[cfg(not(test))] fn shipped() { panic!() }
#[cfg(not(feature = "enabled"))] fn fallback() { panic!() }
#[cfg_attr(test, cfg(test))] fn conditional() { panic!() }
#[cfg(all(test, not(feature = "enabled")))] fn only_tests() { panic!() }
"#,
    );
    write_ceiling(&dir, &ceiling_ledger("2099-01-01", 0, 0, "", ""));
    let output = run(&dir, "blocking-ceiling");
    assert!(!output.status.success(), "{}", combined(&output));
    let report = report_json(&dir);
    assert_eq!(report["ceiling"]["observed_total"], 4);
    assert_eq!(report["test_only_findings"], 1);
    let findings = report["unallowlisted"].as_array().unwrap();
    assert_eq!(findings.len(), 5);
    for finding in findings {
        let expected = if finding["selector"]["container"] == "only_tests" {
            "test_only"
        } else {
            "production"
        };
        assert_eq!(finding["scope"], expected, "{finding}");
    }
}

#[test]
fn test_ceiling_mode_missing_ledger_fails_closed() {
    let dir = fixture_root("ceiling-missing");
    write_file(
        &dir,
        "runtime/src/lib.rs",
        "pub fn f(x: Option<i32>) -> i32 { x.unwrap() }\n",
    );

    let output = run(&dir, "blocking-ceiling");
    let text = combined(&output);
    assert!(!output.status.success(), "missing ledger must fail: {text}");
    assert!(
        text.contains("missing audited production ceiling ledger"),
        "{text}"
    );
    assert!(
        report_json(&dir)["ceiling_error"]
            .as_str()
            .unwrap()
            .contains("missing audited production ceiling ledger")
    );
}

#[test]
fn test_ceiling_mode_expired_ledger_fails() {
    let dir = fixture_root("ceiling-expired");
    write_file(
        &dir,
        "runtime/src/lib.rs",
        "pub fn f(x: Option<i32>) -> i32 { x.unwrap() }\n",
    );
    write_ceiling(
        &dir,
        &ceiling_ledger(
            "2026-02-01",
            1,
            1,
            "unwrap = 1",
            &ceiling_row("runtime/src/lib.rs", "unwrap = 1"),
        ),
    );

    let output = run(&dir, "blocking-ceiling");
    let text = combined(&output);
    assert!(!output.status.success(), "expired ledger must fail: {text}");
    assert!(text.contains("expired on 2026-02-01"), "{text}");
}

#[test]
fn test_ceiling_mode_rejects_an_inconsistent_total() {
    let dir = fixture_root("ceiling-inconsistent");
    write_file(
        &dir,
        "runtime/src/lib.rs",
        "pub fn f(x: Option<i32>) -> i32 { x.unwrap() }\n",
    );
    write_ceiling(
        &dir,
        &ceiling_ledger(
            "2099-01-01",
            5,
            1,
            "unwrap = 1",
            &ceiling_row("runtime/src/lib.rs", "unwrap = 1"),
        ),
    );

    let output = run(&dir, "blocking-ceiling");
    let text = combined(&output);
    assert!(
        !output.status.success(),
        "inconsistent ledger must fail: {text}"
    );
    assert!(text.contains("does not match the row sum"), "{text}");
}

#[test]
fn test_ceiling_mode_enforces_receipt_freshness() {
    let dir = fixture_root("ceiling-receipt-freshness");
    write_file(
        &dir,
        "runtime/src/lib.rs",
        "pub fn covered(x: Option<i32>) -> i32 { x.unwrap() }\npub fn open(y: Option<i32>) -> i32 { y.unwrap() }\n",
    );
    write_allowlist(
        &dir,
        &format!(
            "schema_version = \"0.3\"\n{}",
            allow_entry("panic-0001", "covered", "x", "2000-01-01")
        ),
    );
    write_ceiling(
        &dir,
        &ceiling_ledger(
            "2099-01-01",
            1,
            1,
            "unwrap = 1",
            &ceiling_row("runtime/src/lib.rs", "unwrap = 1"),
        ),
    );

    let output = run(&dir, "blocking-ceiling");
    let text = combined(&output);
    assert!(
        !output.status.success(),
        "expired receipt must fail ceiling mode: {text}"
    );
    assert!(text.contains("expired receipt(s)"), "{text}");
}

#[path = "no_panic_scanner/receipt_replay.rs"]
mod receipt_replay;

#[cfg(unix)]
#[test]
fn two_physical_sources_cannot_share_a_receipt_path() {
    use std::os::unix::ffi::OsStrExt;
    for (label, normal, ambiguous) in [
        (
            "literal-backslash",
            "runtime/src/lib.rs",
            &b"runtime/src\\lib.rs"[..],
        ),
        (
            "lossy-unicode",
            "runtime/src/\u{fffd}.rs",
            &b"runtime/src/\xff.rs"[..],
        ),
    ] {
        let dir = fixture_root(label);
        let source = "fn f(x: Option<u8>) { x.unwrap(); }";
        write_file(&dir, normal, source);
        write_ceiling(&dir, &ceiling_ledger("2099-01-01", 0, 0, "", ""));
        proposed_receipt(&dir);
        assert!(run(&dir, "blocking-ceiling").status.success());
        std::fs::write(dir.join(std::ffi::OsStr::from_bytes(ambiguous)), source).unwrap();
        for mode in ["blocking-ceiling", "blocking-strict", "advisory"] {
            let result = run(&dir, mode);
            assert!(!result.status.success(), "{label} passed {mode}");
            let report = report_json(&dir);
            assert_eq!(report["matched"], 1);
            assert_eq!(report["selected_files"], 2);
            assert_eq!(report["scanned_files"], 1);
            assert_eq!(report["failed_files"], 1);
            assert!(
                report["failed_details"][0]["reason"]
                    .as_str()
                    .unwrap()
                    .contains("receipt path")
            );
        }
        let proposal = Command::new(env!("CARGO_BIN_EXE_xtask"))
            .arg("no-panic-propose")
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(!proposal.status.success(), "{label} reached the proposal");
    }
}

fn proposed_receipt(dir: &Path) {
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("no-panic-propose")
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", combined(&output));
    let text = std::fs::read_to_string(dir.join("target/policy/no-panic-proposed.toml")).unwrap();
    let mut proposed: toml::Value = text.parse().unwrap();
    let entries = proposed["allow"].as_array_mut().unwrap();
    assert_eq!(entries.len(), 1);
    entries[0]["owner"] = "test".into();
    entries[0]["explanation"] = "only the reviewed fixture call".into();
    write_allowlist(dir, &toml::to_string(&proposed).unwrap());
}

fn check_call_receipt(label: &str, original: &str, changed: &str) {
    let dir = fixture_root(label);
    let path = "runtime/src/lib.rs";
    let source = |call: &str| format!("fn f(x: Option<usize>, a: &[usize]) {{ {call} }}");
    write_ceiling(&dir, &ceiling_ledger("2099-01-01", 0, 0, "", ""));
    write_file(&dir, path, &source(original));
    proposed_receipt(&dir);
    write_file(&dir, path, &format!("\n\n{}", source(original)));
    let clean = run(&dir, "blocking-ceiling");
    assert!(clean.status.success(), "{}", combined(&clean));
    assert_eq!(report_json(&dir)["matched"], 1);

    for (calls, matched) in [
        (changed.to_owned(), 0),
        (format!("{original} {changed}"), 1),
    ] {
        write_file(&dir, path, &source(&calls));
        for mode in ["blocking-ceiling", "blocking-strict"] {
            let output = run(&dir, mode);
            assert!(!output.status.success(), "{mode} accepted {calls}");
            let report = report_json(&dir);
            assert_eq!(report["matched"], matched, "{calls}");
            assert_eq!(report["unallowlisted"].as_array().unwrap().len(), 1);
            assert_eq!(
                report["stale_entries"].as_array().unwrap().is_empty(),
                matched == 1
            );
        }
    }
}

#[test]
fn receipt_distinguishes_panic_arguments() {
    check_call_receipt("panic-args", r#"panic!("a b");"#, r#"panic!("a  b");"#);
}

#[test]
fn receipt_distinguishes_macro_expressions() {
    check_call_receipt(
        "expr-args",
        r#"let _ = panic!("x");"#,
        r#"let _ = panic!("y");"#,
    );
}

#[test]
fn receipt_distinguishes_expect_arguments() {
    check_call_receipt("expect-args", r#"x.expect("old");"#, r#"x.expect("new");"#);
}

#[test]
fn receipt_distinguishes_qualified_arguments() {
    check_call_receipt(
        "qualified-args",
        "Option::unwrap(x);",
        "Option::unwrap(None::<u8>);",
    );
}

#[test]
fn receipt_distinguishes_index_arguments() {
    check_call_receipt("index-args", "let _ = a[0];", "let _ = a[1];");
}

#[test]
fn receipt_cannot_cover_two_indistinguishable_occurrences() {
    let dir = fixture_root("ambiguous-receipt");
    let path = "runtime/src/lib.rs";
    // A reduction elsewhere in this file and family must not mask the
    // re-use of a legacy exception for another occurrence.
    write_ceiling(
        &dir,
        &ceiling_ledger(
            "2099-01-01",
            2,
            1,
            "unwrap = 2",
            &ceiling_row(path, "unwrap = 2"),
        ),
    );
    write_file(&dir, path, "fn f(x: Option<u8>) { x.unwrap(); }");
    proposed_receipt(&dir);
    assert!(run(&dir, "blocking-ceiling").status.success());
    write_file(
        &dir,
        path,
        "fn f(x: Option<u8>) { x.unwrap(); x.unwrap(); }",
    );
    for mode in ["blocking-ceiling", "blocking-strict"] {
        let result = run(&dir, mode);
        assert!(
            !result.status.success(),
            "{mode} accepted a non-unique selector"
        );
        let report = report_json(&dir);
        assert_eq!(report["matched"], 0);
        assert_eq!(report["unallowlisted"].as_array().unwrap().len(), 2);
        assert_eq!(report["stale_entries"].as_array().unwrap().len(), 1);
        for finding in report["unallowlisted"].as_array().unwrap() {
            assert_eq!(finding["selector_occurrences"], 2);
        }
    }

    let source = std::fs::read_to_string(dir.join(path)).unwrap();
    for (index, _) in source.match_indices("unwrap") {
        let output = classify(
            &dir,
            &format!("thread 'main' panicked at {path}:1:{}:\n", index + 1),
        );
        assert_eq!(output.status.code(), Some(1), "{}", combined(&output));
        let report = sites_json(&dir);
        assert_eq!(report["sites"][0]["ledger"], "ceiling_debt");
        assert!(report["sites"][0].get("receipt").is_none());
        assert_eq!(report["sites"][0]["findings"][0]["selector_occurrences"], 2);
    }
    write_allowlist(&dir, EMPTY_ALLOWLIST);
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("no-panic-propose")
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", combined(&output));
    assert!(combined(&output).contains("skipped 2 calls with non-unique selectors"));
    let proposed: toml::Value =
        std::fs::read_to_string(dir.join("target/policy/no-panic-proposed.toml"))
            .unwrap()
            .parse()
            .unwrap();
    assert!(proposed.get("allow").is_none());
}

#[test]
fn receipt_normalizes_spacing_but_binds_long_macro_arguments_and_slice_bounds() {
    let dir = fixture_root("normalized-call");
    let path = "runtime/src/lib.rs";
    write_ceiling(&dir, &ceiling_ledger("2099-01-01", 0, 0, "", ""));
    write_file(&dir, path, r#"fn f() { std::panic!("a b"); }"#);
    proposed_receipt(&dir);
    write_file(&dir, path, "fn f() {\n    std :: panic ! ( \"a b\" );\n}");
    let output = run(&dir, "blocking-strict");
    assert!(output.status.success(), "{}", combined(&output));
    write_file(&dir, path, r#"fn f() { panic!("a b"); }"#);
    assert!(!run(&dir, "blocking-ceiling").status.success());
    let prefix = "π".repeat(1024);
    check_call_receipt(
        "long-panic",
        &format!("panic!(\"{prefix}a\");"),
        &format!("panic!(\"{prefix}b\");"),
    );
    check_call_receipt("index-slice", "let _ = &a[..2];", "let _ = &a[..3];");
}

#[test]
fn test_one_receipt_cannot_cover_a_distinct_long_or_literal_receiver() {
    let dir = fixture_root("receiver-fingerprints");
    write_ceiling(&dir, &ceiling_ledger("2099-01-01", 0, 0, "", ""));
    let prefix = "α".repeat(100);
    for (left, right) in [
        ("x".to_owned(), "y".to_owned()),
        (format!("{prefix}x"), format!("{prefix}y")),
        (
            r#"lookup("a b")"#.to_owned(),
            r#"lookup("a  b")"#.to_owned(),
        ),
    ] {
        write_allowlist(&dir, EMPTY_ALLOWLIST);
        let src = format!(
            "fn lookup(_: &str) -> Option<u8> {{ None }}
             fn f(x: Option<u8>, y: Option<u8>, {prefix}x: Option<u8>, {prefix}y: Option<u8>) {{
                 {left}.unwrap();
                 {right}.unwrap();
             }}"
        );
        write_file(&dir, "runtime/src/lib.rs", &src);
        let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
            .arg("no-panic-propose")
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", combined(&output));
        let proposal =
            std::fs::read_to_string(dir.join("target/policy/no-panic-proposed.toml")).unwrap();
        let mut proposed: toml::Value = proposal.parse().unwrap();
        let entries = proposed["allow"].as_array_mut().unwrap();
        assert_eq!(entries.len(), 2, "merged different receivers in {src}");
        let first = &entries[0]["selector"]["receiver_fingerprint"];
        let second = &entries[1]["selector"]["receiver_fingerprint"];
        assert_ne!(first, second, "{src}");
        if left == "x" {
            assert_eq!(first.as_str(), Some("x"));
            assert_eq!(second.as_str(), Some("y"));
        }

        entries.truncate(1);
        entries[0]["owner"] = "test".into();
        entries[0]["explanation"] = "only the first fixture receiver".into();
        write_allowlist(&dir, &toml::to_string(&proposed).unwrap());
        for mode in ["blocking-strict", "blocking-ceiling"] {
            let output = run(&dir, mode);
            assert!(
                !output.status.success(),
                "{mode} accepted both receivers in {src}"
            );
            let report = report_json(&dir);
            assert_eq!(report["matched"], 1);
            assert_eq!(report["unallowlisted"].as_array().unwrap().len(), 1);
        }
    }
}

#[test]
fn test_receipt_ids_and_review_fields_must_be_valid_before_matching() {
    let dir = fixture_root("receipt-review");
    write_file(
        &dir,
        "runtime/src/lib.rs",
        "fn f(x: Option<u8>) { x.unwrap(); }",
    );
    write_ceiling(&dir, &ceiling_ledger("2099-01-01", 0, 0, "", ""));
    let today = jiff::tz::Offset::UTC
        .to_datetime(jiff::Timestamp::now())
        .date()
        .to_string();
    let receipt = allow_entry("panic-0001", "f", "x", &today);
    let stale = allow_entry("panic-0001", "gone", "y", &today);
    for (body, reason) in [
        (format!("{receipt}{stale}"), "duplicate receipt id"),
        (receipt.replace("panic-0001", "  "), "id"),
        (receipt.replace("\"test\"", "\"  \""), "owner"),
        (receipt.replace("\"test\"", "\"TODO\""), "owner"),
        (receipt.replace("\"fixture\"", "\"\""), "explanation"),
        (
            receipt.replace(
                "\"fixture\"",
                "\"TODO: replace with fallible alternative.\"",
            ),
            "explanation",
        ),
        (
            receipt.replace("\"legacy\"", "\"unknown\""),
            "classification",
        ),
    ] {
        write_allowlist(&dir, &format!("{EMPTY_ALLOWLIST}{body}"));
        let output = run(&dir, "blocking-ceiling");
        let text = combined(&output);
        assert!(
            !output.status.success(),
            "accepted invalid {reason}: {text}"
        );
        assert!(text.contains(reason), "missing {reason} in {text}");
        assert!(text.contains("no-panic-allowlist.toml"), "{text}");
    }

    write_allowlist(&dir, &format!("{EMPTY_ALLOWLIST}{receipt}"));
    let output = run(&dir, "blocking-ceiling");
    assert!(output.status.success(), "{}", combined(&output));
    assert_eq!(report_json(&dir)["matched"], 1);
}

#[test]
fn test_receipt_review_windows_follow_the_freshness_mode() {
    let dir = fixture_root("receipt-expiry-limit");
    write_file(
        &dir,
        "runtime/src/lib.rs",
        "fn f(x: Option<u8>) { x.unwrap(); }",
    );
    write_ceiling(&dir, &ceiling_ledger("2099-01-01", 0, 0, "", ""));
    for class in ["legacy", "placeholder"] {
        let body = allow_entry("panic-0001", "f", "x", "2099-01-01").replace("legacy", class);
        write_allowlist(&dir, &format!("{EMPTY_ALLOWLIST}{body}"));
        for mode in [
            "blocking-ceiling",
            "blocking-strict",
            "blocking-allowlist",
            "advisory",
        ] {
            let output = run(&dir, mode);
            assert_eq!(
                output.status.success(),
                matches!(mode, "blocking-allowlist" | "advisory"),
                "{mode} {class}: {}",
                combined(&output)
            );
            let report = report_json(&dir);
            assert_eq!(report["overlong_entries"][0]["id"], "panic-0001");
            assert_eq!(report["overlong_entries"][0]["expires"], "2099-01-01");
            assert_eq!(report["expired_entries"].as_array().unwrap().len(), 0);
        }
    }
}

fn fixture_commit(dir: &Path) -> String {
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .expect("run Git in the test fixture");
        assert!(output.status.success(), "{args:?} {}", combined(&output));
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "--quiet"]);
    git(&["add", "Cargo.toml", "policy", "runtime"]);
    git(&[
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "commit",
        "--quiet",
        "-m",
        "Record the fixture source",
    ]);
    git(&["rev-parse", "--short=12", "HEAD"])
}

fn generate_ceiling(dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("generate-no-panic-ceiling")
        .current_dir(dir)
        .output()
        .unwrap()
}

#[test]
fn test_generate_ceiling_refuses_unidentified_or_dirty_sources() {
    let dir = fixture_root("ceiling-source");
    write_file(&dir, "runtime/src/lib.rs", "pub fn f() {}\n");
    let path = dir.join("policy/no-panic-production-ceiling.toml");
    let output = generate_ceiling(&dir);
    assert!(!output.status.success(), "{}", combined(&output));
    assert!(combined(&output).contains("Git"), "{}", combined(&output));
    assert!(!path.exists());

    fixture_commit(&dir);
    for file in ["runtime/src/new.rs", "runtime/src/lib.rs"] {
        write_file(&dir, file, "pub fn changed() { panic!() }\n");
        let output = generate_ceiling(&dir);
        assert!(!output.status.success(), "{file}: {}", combined(&output));
        assert!(combined(&output).contains("clean"), "{}", combined(&output));
        assert!(!path.exists());
        if file.ends_with("new.rs") {
            std::fs::remove_file(dir.join(file)).unwrap();
        }
    }
}

#[test]
fn test_generate_ceiling_refuses_ignored_rust_source_in_the_scan() {
    let dir = fixture_root("ignored-source");
    write_file(&dir, "runtime/.gitignore", "generated/\n");
    write_file(&dir, "runtime/src/lib.rs", "pub fn f() {}\n");
    fixture_commit(&dir);
    let path = "runtime/src/generated/addition.rs";
    write_file(&dir, path, "pub fn extra() { panic!() }\n");
    let output = generate_ceiling(&dir);
    assert!(!output.status.success(), "{}", combined(&output));
    assert!(combined(&output).contains(path), "{}", combined(&output));
    assert!(!dir.join("policy/no-panic-production-ceiling.toml").exists());
}

#[test]
fn test_generate_ceiling_reaudits_expired_counts_and_keeps_fresh_ledger_stable() {
    let dir = fixture_root("ceiling-renewal");
    write_file(&dir, "runtime/src/lib.rs", "pub fn f() {}\n");
    write_ceiling(&dir, &ceiling_ledger("2026-01-02", 0, 0, "", ""));
    let head = fixture_commit(&dir);
    let path = dir.join("policy/no-panic-production-ceiling.toml");
    let output = generate_ceiling(&dir);
    assert!(output.status.success(), "{}", combined(&output));
    let ledger = std::fs::read_to_string(&path).unwrap();
    assert!(
        ledger.contains(&format!("audited_head = \"{head}\"")),
        "{ledger}"
    );
    let output = generate_ceiling(&dir);
    assert!(output.status.success(), "{}", combined(&output));
    assert!(
        combined(&output).contains("unchanged"),
        "{}",
        combined(&output)
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), ledger);
    let checked = run(&dir, "blocking-ceiling");
    assert!(checked.status.success(), "{}", combined(&checked));
}

#[test]
fn test_generate_ceiling_writes_a_verified_ledger_and_refuses_broken_scans() {
    let dir = fixture_root("ceiling-generate");
    write_file(
        &dir,
        "runtime/src/lib.rs",
        "pub fn f(x: Option<i32>) -> i32 { x.unwrap() }\n",
    );

    fixture_commit(&dir);
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("generate-no-panic-ceiling")
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", combined(&output));
    let ledger = std::fs::read_to_string(dir.join("policy/no-panic-production-ceiling.toml"))
        .expect("ledger must be written");
    assert!(ledger.contains("total = 1"), "{ledger}");
    assert!(ledger.contains("policy = \"no-panic-production-ceiling\""));

    let output = run(&dir, "blocking-ceiling");
    assert!(
        output.status.success(),
        "generated ledger must verify: {}",
        combined(&output)
    );

    // A broken scan must not authorize a ledger.
    std::fs::remove_file(dir.join("policy/no-panic-production-ceiling.toml")).unwrap();
    write_file(&dir, "runtime/src/broken.rs", "fn broken( {\n");
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("generate-no-panic-ceiling")
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(!output.status.success(), "{}", combined(&output));
    assert!(
        combined(&output).contains("unreadable/unparseable"),
        "{}",
        combined(&output)
    );
    assert!(!dir.join("policy/no-panic-production-ceiling.toml").exists());
}

#[test]
fn test_ceiling_mode_accepts_a_zero_debt_ledger_and_fails_on_the_first_new_finding() {
    let dir = fixture_root("ceiling-zero");
    write_file(&dir, "runtime/src/lib.rs", "pub fn clean() {}\n");
    write_ceiling(&dir, &ceiling_ledger("2099-01-01", 0, 0, "", ""));

    let output = run(&dir, "blocking-ceiling");
    let text = combined(&output);
    assert!(
        output.status.success(),
        "a fully burned-down ceiling must stay valid: {text}"
    );

    write_file(
        &dir,
        "runtime/src/lib.rs",
        "pub fn f(x: Option<i32>) -> i32 { x.unwrap() }\n",
    );
    let output = run(&dir, "blocking-ceiling");
    assert!(
        !output.status.success(),
        "the first production finding must exceed a zero ceiling"
    );
    assert_eq!(report_json(&dir)["ceiling"]["observed_total"], 1);
}

#[test]
fn test_one_production_package_cannot_hide_a_missing_peer() {
    let dir = fixture_root("partial-denominator");
    let boundary = format!(
        r#"{BOUNDARY}
[[package]]
name = "peer"
path = "peer"
category = "published"
production_use = true
"#
    );
    write_file(&dir, "policy/package-boundary.toml", &boundary);
    write_file(&dir, "runtime/src/lib.rs", "pub fn shipped() {}");
    write_file(&dir, "peer-extra/src/lib.rs", "pub fn unrelated() {}");
    let ledger = ceiling_ledger("2099-01-01", 0, 0, "", "");
    write_ceiling(&dir, &ledger);
    for mode in [
        "advisory",
        "blocking-allowlist",
        "blocking-strict",
        "blocking-ceiling",
    ] {
        let output = run(&dir, mode);
        let text = combined(&output);
        assert!(
            !output.status.success(),
            "{mode} accepted a partial scan: {text}"
        );
        assert!(
            text.contains("peer") && text.contains("missing_production_source"),
            "{text}"
        );
        let report = report_json(&dir);
        assert_eq!(report["production_files"], 1);
        assert_eq!(report["failed_files"], 1);
        assert_eq!(report["failed_details"][0]["path"], "peer");
    }

    // A test fixture alone cannot stand in for a second package's source.
    write_file(&dir, "peer/tests/unit.rs", "fn test_only() { panic!() }");
    for command in ["no-panic-propose", "generate-no-panic-ceiling"] {
        let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
            .arg(command)
            .current_dir(&dir)
            .output()
            .unwrap();
        let text = combined(&output);
        assert!(
            !output.status.success(),
            "{command} accepted a partial scan: {text}"
        );
        assert!(text.contains("missing_production_source"), "{text}");
    }
    assert_eq!(
        std::fs::read_to_string(dir.join("policy/no-panic-production-ceiling.toml")).unwrap(),
        ledger
    );
    assert!(!dir.join("target/policy/no-panic-proposed.toml").exists());
    write_file(&dir, "peer/src/lib.rs", "pub fn production() {}");
    let output = run(&dir, "blocking-ceiling");
    assert!(output.status.success(), "{}", combined(&output));
    let report = report_json(&dir);
    assert_eq!(report["production_files"], 2);
    assert_eq!(report["test_only_findings"], 1);
}

#[test]
fn test_ceiling_requires_an_audited_head_and_rejects_future_audits() {
    let dir = fixture_root("audit-identity");
    write_file(&dir, "runtime/src/lib.rs", "pub fn production() {}");
    let ledger = ceiling_ledger("2099-01-01", 0, 0, "", "");
    for (bad, field) in [
        (ledger.replace("0123456789ab", "  "), "audited_head"),
        (ledger.replace("0123456789ab", "unknown"), "audited_head"),
        (ledger.replace("2026-01-01", "2098-01-01"), "audited_at"),
    ] {
        write_ceiling(&dir, &bad);
        let output = run(&dir, "blocking-ceiling");
        let text = combined(&output);
        assert!(!output.status.success(), "accepted invalid {field}: {text}");
        assert!(text.contains(field), "{text}");
        let report = report_json(&dir);
        assert!(report["ceiling_error"].as_str().unwrap().contains(field));
    }
}

fn classify(dir: &Path, log: &str) -> Output {
    std::fs::write(dir.join("replay.log"), log).unwrap();
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["no-panic-classify-log", "replay.log"])
        .current_dir(dir)
        .output()
        .expect("run xtask binary")
}

fn sites_json(dir: &Path) -> serde_json::Value {
    let text = std::fs::read_to_string(dir.join("target/policy/no-panic-sites.json"))
        .expect("site report must always be written");
    serde_json::from_str(&text).unwrap()
}

const PANIC_SITES: &str = "pub fn first(v: &[i32]) -> i32 {\n    v[0]\n}\npub fn legacy(x: Option<i32>) -> i32 {\n    x.unwrap()\n}\npub fn checked(a: u8) -> u8 {\n    assert!(a < 9);\n    a\n}\n#[cfg(test)]\nmod tests {\n    fn helper(x: Option<i32>) -> i32 { x.unwrap() }\n}\n";

#[test]
fn test_replay_panic_in_production_code_is_linked_to_the_ledger_and_fails() {
    let dir = fixture_root("classify-production");
    write_file(&dir, "runtime/src/lib.rs", PANIC_SITES);
    write_allowlist(
        &dir,
        &format!(
            "schema_version = \"0.3\"\n\n{}",
            allow_entry("panic-0007", "legacy", "x", "2099-01-01")
        ),
    );
    let root = dir.display();
    let log = format!(
        "case=0 hex=31\n\
         thread 'main' (7) panicked at runtime/src/lib.rs:2:5:\n\
         index out of bounds: the len is 0 but the index is 0\n\
         case=1 hex=32\n\
         thread 'main' (8) panicked at runtime/src/lib.rs:2:5:\n\
         index out of bounds: the len is 0 but the index is 0\n\
         thread 'worker' panicked at {root}/runtime/src/lib.rs:5:7:\n\
         called `Option::unwrap()` on a `None` value\n\
         thread 'main' panicked at runtime\\src\\lib.rs:8:5:\n\
         assertion failed: a < 9\n\
         thread 'old' panicked at 'explicit message, with a comma', runtime/src/lib.rs:8:5\n"
    );
    let output = classify(&dir, &log);
    let text = combined(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(text.contains("3 production panic site(s)"), "{text}");

    let report = sites_json(&dir);
    assert_eq!(report["panic_reports"], 5);
    assert_eq!(report["production_sites"], 3);
    let sites = report["sites"].as_array().unwrap();
    assert_eq!(sites.len(), 3, "{sites:#?}");

    assert_eq!(sites[0]["path"], "runtime/src/lib.rs");
    assert_eq!(sites[0]["line"], 2);
    assert_eq!(sites[0]["occurrences"], 2);
    assert_eq!(sites[0]["scope"], "production");
    assert_eq!(sites[0]["ledger"], "ceiling_debt");
    assert_eq!(sites[0]["findings"][0]["family"], "indexing");
    assert_eq!(sites[0]["findings"][0]["selector"]["container"], "first");

    assert_eq!(sites[1]["line"], 5);
    assert_eq!(sites[1]["ledger"], "receipted");
    assert_eq!(sites[1]["receipt"], "panic-0007");

    assert_eq!(sites[2]["line"], 8);
    assert_eq!(sites[2]["occurrences"], 2);
    assert_eq!(sites[2]["ledger"], "unscanned_family");
    assert!(sites[2]["findings"].as_array().unwrap().is_empty());
}

#[test]
fn test_replay_panic_outside_production_is_classified_without_failing() {
    let dir = fixture_root("classify-other");
    write_file(&dir, "runtime/src/lib.rs", PANIC_SITES);
    write_file(
        &dir,
        "tooling/src/main.rs",
        "fn main() { let x: Option<i32> = None; x.unwrap(); }\n",
    );
    let log = "thread 'tests::helper' panicked at runtime/src/lib.rs:13:42:\nboom\n\
               thread 'main' panicked at tooling/src/main.rs:1:42:\nboom\n\
               thread 'main' panicked at /rustc/59807616e/library/core/src/option.rs:2175:5:\nboom\n\
               thread 'main' panicked at /home/u/.cargo/registry/src/index/dep-1.0/src/lib.rs:9:1:\nboom\n";
    let output = classify(&dir, log);
    let text = combined(&output);
    assert!(output.status.success(), "{text}");
    let report = sites_json(&dir);
    assert_eq!(report["production_sites"], 0);
    let by_path = |needle: &str| {
        report["sites"]
            .as_array()
            .unwrap()
            .iter()
            .find(|site| site["path"].as_str().unwrap().contains(needle))
            .unwrap_or_else(|| panic!("{needle} missing from {text}"))
            .clone()
    };
    assert_eq!(by_path("runtime/src/lib.rs")["scope"], "test_only");
    assert_eq!(by_path("tooling/")["scope"], "out_of_scope");
    assert_eq!(by_path("/rustc/")["scope"], "external");
    assert_eq!(by_path("dep-1.0")["scope"], "external");
}

#[test]
fn test_replay_macro_sites_and_nested_packages_follow_the_static_gate() {
    let dir = fixture_root("classify-macro-scope");
    let source = "pub fn show(v: &[i32]) { println!(\"{}\", v[0]); }\n";
    write_file(&dir, "runtime/src/lib.rs", source);
    write_file(
        &dir,
        "runtime/fuzz/Cargo.toml",
        "[package]\nname = \"prod-fuzz\"\nversion = \"0.0.0\"\n",
    );
    write_file(&dir, "runtime/fuzz/src/lib.rs", source);
    let advisory = classify(
        &dir,
        "thread 'main' panicked at runtime/fuzz/src/lib.rs:1:41:\n",
    );
    assert!(advisory.status.success(), "{}", combined(&advisory));
    let report = sites_json(&dir);
    assert_eq!(report["sites"][0]["scope"], "out_of_scope");
    assert_eq!(report["sites"][0]["ledger"], "advisory");
    assert_eq!(report["sites"][0]["findings"][0]["family"], "indexing");
    let production = classify(&dir, "thread 'main' panicked at runtime/src/lib.rs:1:41:\n");
    assert_eq!(
        production.status.code(),
        Some(1),
        "{}",
        combined(&production)
    );
    let report = sites_json(&dir);
    assert_eq!(report["sites"][0]["scope"], "production");
    assert_eq!(report["sites"][0]["ledger"], "ceiling_debt");
    assert_eq!(report["sites"][0]["findings"][0]["family"], "indexing");
}

#[test]
fn test_replay_workspace_relative_paths_share_one_production_site() {
    let dir = fixture_root("classify-path");
    write_file(&dir, "runtime/src/lib.rs", PANIC_SITES);
    let log = "thread 'a' panicked at ./runtime/src/lib.rs:2:5:\n\
               thread 'b' panicked at .\\runtime\\.\\src\\lib.rs:2:5:\n";
    let output = classify(&dir, log);
    assert_eq!(output.status.code(), Some(1), "{}", combined(&output));
    let report = sites_json(&dir);
    assert_eq!(report["production_sites"], 1);
    assert_eq!(report["sites"][0]["path"], "runtime/src/lib.rs");
    assert_eq!(report["sites"][0]["occurrences"], 2);
}

#[test]
fn test_replay_unknown_source_positions_require_reconciliation() {
    let dir = fixture_root("classify-bounds");
    write_file(&dir, "runtime/src/lib.rs", PANIC_SITES);
    for location in [
        "runtime/src/lib.rs:0:5",
        "runtime/src/lib.rs:2:0",
        "runtime/src/lib.rs:2:1024",
        "runtime/../runtime/src/lib.rs:2:5",
    ] {
        let output = classify(&dir, &format!("thread 'main' panicked at {location}:\n"));
        assert_eq!(output.status.code(), Some(1), "{}", combined(&output));
        assert_eq!(
            sites_json(&dir)["sites"][0]["ledger"],
            "unresolved_source",
            "{location}"
        );
    }
}

#[test]
fn test_replay_keeps_rustc_display_columns_separate_from_ledger_columns() {
    let dir = fixture_root("classify-display");
    // rustc 1.95.0 Location::caller() for each indexing expression.
    let cases = [
        (
            "pub fn aligned(v: &[i32]) -> i32 { let _ = \"🦀λ\"; v[0] }",
            51,
        ),
        ("pub fn tabbed(v: &[i32]) -> i32 {\tv[0] }", 38),
        (
            "pub fn composed(v: &[i32]) -> i32 { let _ = \"e\u{301}\"; v[0] }",
            50,
        ),
        (
            "pub fn joined(v: &[i32]) -> i32 { let _ = \"👩‍🚀\"; v[0] }",
            51,
        ),
        ("\t\t\t\tpub fn first(v: &[i32]) -> i32 { v[0] }", 50),
    ];
    for (source, column) in cases {
        write_file(&dir, "runtime/src/lib.rs", source);
        let output = classify(
            &dir,
            &format!("thread 'main' panicked at runtime/src/lib.rs:1:{column}:\n"),
        );
        assert_eq!(output.status.code(), Some(1), "{}", combined(&output));
        let site = &sites_json(&dir)["sites"][0];
        assert_eq!(site["ledger"], "ceiling_debt", "{source} {site}");
        assert_eq!(site["column"], column);
        let original = source.split_once("v[0]").unwrap().0.chars().count() + 1;
        assert_eq!(site["findings"][0]["last_seen"]["column"], original);
    }
}

#[test]
fn test_replay_does_not_attach_an_adjacent_receipt_to_an_assertion() {
    let dir = fixture_root("classify-columns");
    write_file(
        &dir,
        "runtime/src/lib.rs",
        "pub fn paired(x: Option<i32>, valid: bool) { assert!(valid); let _ = x.unwrap(); }\n",
    );
    write_allowlist(
        &dir,
        &format!(
            "schema_version = \"0.3\"\n\n{}",
            allow_entry("panic-0007", "paired", "x", "2099-01-01")
        ),
    );
    let log = "thread 'main' panicked at runtime/src/lib.rs:1:46:\n\
               thread 'main' panicked at runtime/src/lib.rs:1:72:\n";
    let output = classify(&dir, log);
    assert_eq!(output.status.code(), Some(1), "{}", combined(&output));
    let report = sites_json(&dir);
    assert_eq!(report["production_sites"], 2);
    let sites = report["sites"].as_array().unwrap();
    assert_eq!(sites[0]["ledger"], "unscanned_family");
    assert!(sites[0].get("receipt").is_none());
    assert_eq!(sites[1]["ledger"], "receipted");
    assert_eq!(sites[1]["receipt"], "panic-0007");
}

#[test]
fn test_replay_incomplete_locations_are_visible_even_among_resolved_reports() {
    let dir = fixture_root("classify-unparsed");
    let log = "thread 'main' panicked at runtime/src/lib.rs:1:\n\
               thread 'worker' panicked at runtime/src/lib.rs:two:3:\n\
               thread 'old' panicked at 'truncated message'\n";
    for external in [
        "",
        "thread 'main' panicked at /rustc/59807616e/library/src/lib.rs:1:8:\n",
    ] {
        let output = classify(&dir, &format!("{log}{external}"));
        assert_eq!(output.status.code(), Some(1), "{}", combined(&output));
        let report = sites_json(&dir);
        assert_eq!(report["malformed_reports"], 3);
        assert_eq!(
            report["panic_reports"],
            if external.is_empty() { 3 } else { 4 }
        );
        assert!(combined(&output).contains("3 malformed"));
    }
}

#[test]
fn test_unscanned_calls_use_their_own_cfg_region_on_a_shared_line() {
    let dir = fixture_root("classify-test-range");
    let cases = [
        "#[cfg(test)] fn helper() { assert!(false); } pub fn run() { assert!(false); }",
        "struct T; impl T { #[cfg(test)] fn foo() { assert!(false); } fn bar() { assert!(false); } }",
        "trait T { #[cfg(test)] fn foo() { assert!(false); } fn bar() { assert!(false); } }",
        "#[cfg(all(test, unix))] mod tests {\nfn helper(){assert!(false);} } fn run(){assert!(false);}",
    ];
    for source in cases {
        write_file(&dir, "runtime/src/lib.rs", source);
        let line = source.lines().count();
        let last = source.lines().last().unwrap();
        let run = |offset| {
            classify(
                &dir,
                &format!("thread 'main' panicked at runtime/src/lib.rs:{line}:{offset}:\n"),
            )
        };
        let test = run(last.find("assert!").unwrap() + 1);
        assert!(test.status.success(), "{}", combined(&test));
        assert_eq!(sites_json(&dir)["sites"][0]["scope"], "test_only");
        let production = run(last.rfind("assert!").unwrap() + 1);
        assert_eq!(
            production.status.code(),
            Some(1),
            "{}",
            combined(&production)
        );
        assert_eq!(sites_json(&dir)["sites"][0]["scope"], "production");
    }
}

#[test]
fn test_header_delimiter_inside_thread_name_or_legacy_message_is_data() {
    let dir = fixture_root("classify-delimiter");
    write_file(&dir, "runtime/src/lib.rs", PANIC_SITES);
    let log = "thread 'worker panicked at startup' (7) panicked at runtime/src/lib.rs:2:5:\n\
               thread 'worker's task' panicked at 'a second panicked at string', runtime/src/lib.rs:2:5\n\
               2026-12-23T09:00:00Z stderr: thread 'a' (112) panicked at runtime/src/lib.rs:2:5:\n";
    let output = classify(&dir, log);
    assert_eq!(output.status.code(), Some(1), "{}", combined(&output));
    let report = sites_json(&dir);
    assert_eq!(report["panic_reports"], 3);
    assert_eq!(report["malformed_reports"], 0);
    assert_eq!(report["sites"][0]["occurrences"], 3);
    assert_eq!(report["production_sites"], 1);
}

#[test]
fn test_quoted_header_payload_is_not_an_executed_report() {
    let dir = fixture_root("classify-payload");
    let output = classify(
        &dir,
        "  left: \"thread 'main' (7) panicked at runtime/src/lib.rs:2:5:\"\n",
    );
    assert!(output.status.success(), "{}", combined(&output));
    assert_eq!(sites_json(&dir)["panic_reports"], 0);
}

#[test]
fn test_replay_accepts_only_headers_and_reports_an_abrupt_end() {
    let dir = fixture_root("classify-headers");
    let output = classify(
        &dir,
        "assertion failed: stderr.contains(\"panicked at \")\n",
    );
    assert!(output.status.success(), "{}", combined(&output));
    assert_eq!(sites_json(&dir)["panic_reports"], 0);
    for log in [
        "thread 'main' (7) panicked at",
        "stderr: thread 'worker' panicked at\n",
        "panicked at\r\n",
    ] {
        let output = classify(&dir, log);
        assert_eq!(output.status.code(), Some(1), "{}", combined(&output));
        assert_eq!(sites_json(&dir)["malformed_reports"], 1);
    }
}

#[test]
fn test_replay_foreign_checkout_markers_are_not_dependency_roots() {
    let dir = fixture_root("classify-foreign");
    for path in [
        "/tmp/rustc/adze",
        "/tmp/rustlib/adze",
        "/tmp/git/checkouts/adze",
        "/tmp/registry/src/adze",
        "C:\\work\\rustc\\adze",
    ] {
        let log = format!("thread 'main' panicked at {path}/runtime/src/lib.rs:2:5:\n");
        let output = classify(&dir, &log);
        assert_eq!(output.status.code(), Some(1), "{}", combined(&output));
        assert_eq!(sites_json(&dir)["sites"][0]["ledger"], "unresolved_source");
    }
    for path in [
        "/home/u/.cargo/git/checkouts/lib-1234567890abcdef/1acdb81/src/lib.rs",
        "/home/u/.rustup/toolchains/stable/lib/rustlib/src/rust/library/std/src/lib.rs",
        "C:\\Users\\u\\.cargo\\registry\\src\\index\\hello-0.2.0\\src\\lib.rs",
    ] {
        let log = format!("thread 'main' panicked at {path}:2:5:\n");
        let output = classify(&dir, &log);
        assert!(output.status.success(), "{}", combined(&output));
        assert_eq!(sites_json(&dir)["sites"][0]["scope"], "external");
    }
}

#[cfg(unix)]
#[test]
fn test_replay_alias_cannot_relabel_production_as_development() {
    let dir = fixture_root("classify-relabel");
    write_file(&dir, "runtime/src/lib.rs", PANIC_SITES);
    std::fs::create_dir(dir.join("tooling")).unwrap();
    std::os::unix::fs::symlink("../runtime/src/lib.rs", dir.join("tooling/alias.rs")).unwrap();
    std::os::unix::fs::symlink("../runtime", dir.join("tooling/linked")).unwrap();
    for rel in ["tooling/alias.rs", "tooling/linked/src/lib.rs"] {
        let output = classify(&dir, &format!("thread 'main' panicked at {rel}:2:5:\n"));
        assert_eq!(output.status.code(), Some(1), "{}", combined(&output));
        assert_eq!(sites_json(&dir)["unresolved_sites"], 1);
    }
}

#[test]
fn test_replay_preserves_input_but_clears_a_stale_report_on_path_errors() {
    let dir = fixture_root("classify-input");
    let output = classify(&dir, "test result: ok.\n");
    assert!(output.status.success());
    let run = |path: &str| {
        Command::new(env!("CARGO_BIN_EXE_xtask"))
            .args(["no-panic-classify-log", path])
            .current_dir(&dir)
            .output()
            .unwrap()
    };
    let prior = sites_json(&dir);
    assert!(!run("target/policy/./no-panic-sites.json").status.success());
    assert_eq!(prior, sites_json(&dir));
    assert!(!run(&"a".repeat(1024)).status.success());
    assert!(!dir.join("target/policy/no-panic-sites.json").exists());
}

#[test]
fn test_classify_log_never_reads_a_clean_or_unresolvable_log_as_proof() {
    let dir = fixture_root("classify-edge");
    write_file(&dir, "runtime/src/lib.rs", PANIC_SITES);

    let output = classify(&dir, "test result: ok. 1 passed; 0 failed\n");
    let text = combined(&output);
    assert!(output.status.success(), "{text}");
    assert!(text.contains("no panic location"), "{text}");
    assert_eq!(sites_json(&dir)["panic_reports"], 0);

    // A location the checkout cannot resolve is not an external dependency.
    let output = classify(
        &dir,
        "thread 'main' panicked at runtime/src/gone.rs:3:9:\nboom\n",
    );
    let text = combined(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert_eq!(sites_json(&dir)["sites"][0]["ledger"], "unresolved_source");

    // A line past the end of the file means the log is from another revision.
    let output = classify(
        &dir,
        "thread 'main' panicked at runtime/src/lib.rs:999:1:\nboom\n",
    );
    assert_eq!(output.status.code(), Some(1), "{}", combined(&output));
    assert_eq!(sites_json(&dir)["sites"][0]["ledger"], "unresolved_source");

    // An absolute path under another checkout root (a CI runner, a symlinked
    // root) is not a dependency. Only toolchain and registry paths are external.
    for foreign in [
        "/home/runner/work/adze/adze/runtime/src/lib.rs:2:5",
        "D:\\a\\adze\\adze\\runtime\\src\\lib.rs:2:5",
    ] {
        let output = classify(
            &dir,
            &format!("thread 'main' panicked at {foreign}:\nboom\n"),
        );
        let text = combined(&output);
        assert_eq!(output.status.code(), Some(1), "{text}");
        let report = sites_json(&dir);
        assert_eq!(report["sites"][0]["ledger"], "unresolved_source", "{text}");
        assert_eq!(report["unresolved_sites"], 1);
    }

    let missing = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["no-panic-classify-log", "absent.log"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(!missing.status.success());
    assert!(!dir.join("target/policy/no-panic-sites.json").exists());
}

#[test]
fn test_ceiling_mode_fails_on_a_finding_written_inside_macro_arguments() {
    let dir = fixture_root("ceiling-macro-arguments");
    write_file(
        &dir,
        "runtime/src/lib.rs",
        "pub fn show(x: Option<i32>) { println!(\"{}\", x.unwrap_or(0)); }\n",
    );
    write_ceiling(&dir, &ceiling_ledger("2099-01-01", 0, 0, "", ""));
    let output = run(&dir, "blocking-ceiling");
    assert!(output.status.success(), "{}", combined(&output));

    write_file(
        &dir,
        "runtime/src/lib.rs",
        "pub fn show(x: Option<i32>, v: &[i32]) { println!(\"{} {}\", x.unwrap(), v[0]); }\n",
    );
    let output = run(&dir, "blocking-ceiling");
    let text = combined(&output);
    assert!(
        !output.status.success(),
        "panic sites inside macro arguments must reach the ceiling: {text}"
    );
    let report = report_json(&dir);
    assert_eq!(report["ceiling"]["observed_total"], 2);
    assert_eq!(report["production_findings"], 2);
}

#[test]
fn test_nested_fuzz_package_stays_visible_outside_the_production_ceiling() {
    let dir = fixture_root("ceiling-nested-package");
    write_file(&dir, "runtime/src/lib.rs", "pub fn clean() {}\n");
    write_file(
        &dir,
        "runtime/fuzz/Cargo.toml",
        "[package]\nname = \"prod-fuzz\"\nversion = \"0.0.0\"\n",
    );
    write_file(
        &dir,
        "runtime/fuzz/fuzz_targets/bytes.rs",
        "fuzz_target!(|data: &[u8]| { let _ = data[0]; });\n",
    );
    write_ceiling(&dir, &ceiling_ledger("2099-01-01", 0, 0, "", ""));

    let output = run(&dir, "blocking-ceiling");
    assert!(output.status.success(), "{}", combined(&output));
    let report = report_json(&dir);
    assert_eq!(report["production_findings"], 0);
    assert_eq!(report["out_of_scope_findings"], 1);
    assert_eq!(report["production_files"], 1);
}

fn repo_file(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Command lines of one `justfile` recipe, without comments.
fn recipe_commands(justfile: &str, name: &str) -> Vec<String> {
    let header = format!("{name}:");
    justfile
        .lines()
        .skip_while(|line| line.trim_end() != header)
        .skip(1)
        .take_while(|line| line.starts_with([' ', '\t']))
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

/// Lines of the workflow step whose `run:` is exactly `command`.
fn workflow_step<'a>(workflow: &'a str, command: &str) -> Vec<&'a str> {
    let lines: Vec<&str> = workflow.lines().collect();
    let run = format!("run: {command}");
    let at = lines
        .iter()
        .position(|line| line.trim() == run)
        .unwrap_or_else(|| panic!("no step runs `{command}`"));
    let indent = |line: &str| line.len() - line.trim_start().len();
    let start = (0..=at)
        .rev()
        .find(|&i| lines[i].trim_start().starts_with("- "))
        .expect("step start");
    let end = (at + 1..lines.len())
        .find(|&i| !lines[i].trim().is_empty() && indent(lines[i]) <= indent(lines[start]))
        .unwrap_or(lines.len());
    lines[start..end].to_vec()
}

#[test]
fn test_supported_entry_point_runs_the_blocking_gate_and_keeps_its_status() {
    // The required merge context runs `just ci-supported`. Take the gate's
    // command from that real recipe so an advisory mode, an ignored exit or
    // a reordered proof cannot keep this control green.
    let commands = recipe_commands(&repo_file("justfile"), "ci-supported");
    let gate = commands.first().expect("ci-supported has commands");
    let args = gate
        .strip_prefix("cargo run -q -p xtask -- ")
        .unwrap_or_else(|| panic!("ci-supported must start with the xtask gate, found `{gate}`"));
    assert!(
        commands.iter().any(|c| c == "./scripts/ci-supported.sh"),
        "the gate must precede the supported proof: {commands:?}"
    );
    assert!(
        repo_file("justfile")
            .lines()
            .any(|line| line.starts_with("set shell") && line.contains("\"-eu\"")),
        "recipe lines must stop at the first failing command"
    );
    for (workflow, command) in [
        (
            ".github/workflows/em-ci-routed-rust.yml",
            "just ci-supported",
        ),
        (".github/workflows/ci.yml", "just ci-supported"),
    ] {
        let text = repo_file(workflow);
        let step = workflow_step(&text, command);
        assert!(
            !step.iter().any(|line| line.contains("continue-on-error")),
            "{workflow}: the supported proof step must keep its exit status: {step:?}"
        );
    }

    let dir = fixture_root("supported-entry");
    write_file(&dir, "runtime/src/lib.rs", "pub fn clean() {}\n");
    write_ceiling(&dir, &ceiling_ledger("2099-01-01", 0, 0, "", ""));
    let gate_in = |dir: &Path| {
        Command::new(env!("CARGO_BIN_EXE_xtask"))
            .args(args.split_whitespace())
            .current_dir(dir)
            .output()
            .expect("run the recipe's gate command")
    };
    let output = gate_in(&dir);
    assert!(output.status.success(), "{}", combined(&output));

    write_file(
        &dir,
        "runtime/src/lib.rs",
        "pub fn f(x: Option<i32>) -> i32 { x.unwrap() }\n",
    );
    let output = gate_in(&dir);
    assert_eq!(
        output.status.code(),
        Some(1),
        "a deliberate production finding must fail the recipe's own command: {}",
        combined(&output)
    );
    assert_eq!(report_json(&dir)["mode"], "blocking-ceiling");

    // The same call inside a test-only item stays advisory.
    write_file(
        &dir,
        "runtime/src/lib.rs",
        "#[cfg(test)]\nmod tests { fn f(x: Option<i32>) -> i32 { x.unwrap() } }\n",
    );
    let output = gate_in(&dir);
    assert!(output.status.success(), "{}", combined(&output));
    assert_eq!(report_json(&dir)["test_only_findings"], 1);
}
