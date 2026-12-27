//! A panic header identifies a source location. Several operations can share it.
use super::*;

fn index_proposals(dir: &Path) -> toml::Value {
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("no-panic-propose")
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", combined(&output));
    let mut proposed: toml::Value =
        std::fs::read_to_string(dir.join("target/policy/no-panic-proposed.toml"))
            .unwrap()
            .parse()
            .unwrap();
    let entries = proposed["allow"].as_array_mut().unwrap();
    assert_eq!(entries.len(), 2);

    proposed
}

#[test]
fn repeated_inner_indexes_do_not_inherit_an_outer_receipt() {
    let dir = fixture_root("nested-receipts");
    let path = "runtime/src/lib.rs";
    let source = "fn f(a: &[&[usize]]) { let _ = a[0][1]; let _ = a[0][2]; }";
    write_file(&dir, path, source);
    let mut proposed = index_proposals(&dir);
    let entries = proposed["allow"].as_array_mut().unwrap();
    entries.retain(|entry| {
        entry["selector"]["call_fingerprint"]
            .as_str()
            .unwrap()
            .ends_with("[1]")
    });
    assert_eq!(entries.len(), 1);
    entries[0]["owner"] = "test".into();
    entries[0]["explanation"] = "first outer index only".into();
    write_allowlist(&dir, &toml::to_string(&proposed).unwrap());
    let output = run(&dir, "advisory");
    assert!(output.status.success(), "{}", combined(&output));
    assert_eq!(report_json(&dir)["matched"], 1);

    let column = source.find("a[0][1]").unwrap() + 1;
    let output = classify(
        &dir,
        &format!("thread 'main' panicked at {path}:1:{column}:\n"),
    );
    assert_eq!(output.status.code(), Some(1), "{}", combined(&output));
    let report = sites_json(&dir);
    let site = &report["sites"][0];
    let candidates = site["findings"].as_array().unwrap();
    assert_eq!(candidates.len(), 2);
    assert!(candidates.iter().any(|c| c["selector_occurrences"] == 2));
    assert_eq!(site["ledger"], "ambiguous_location");
    assert!(site.get("receipt").is_none());
}

#[test]
fn a_shared_location_cannot_establish_debt_even_when_both_indexes_are_receipted() {
    let dir = fixture_root("two-receipts");
    let path = "runtime/src/lib.rs";
    let source = "fn f(a: &[&[usize]]) { let _ = a[0][1]; }";
    write_file(&dir, path, source);
    let mut proposals = index_proposals(&dir);
    for entry in proposals["allow"].as_array_mut().unwrap() {
        entry["owner"] = "test".into();
        entry["explanation"] = "tracked index".into();
    }
    write_allowlist(&dir, &toml::to_string(&proposals).unwrap());
    let output = run(&dir, "blocking-strict");
    assert!(output.status.success(), "{}", combined(&output));
    assert_eq!(report_json(&dir)["matched"], 2);

    let column = source.find("a[0][1]").unwrap() + 1;
    let output = classify(
        &dir,
        &format!("thread 'main' panicked at {path}:1:{column}:\n"),
    );
    assert_eq!(output.status.code(), Some(1), "{}", combined(&output));
    let report = sites_json(&dir);
    assert_eq!(report["production_sites"], 1);
    let site = &report["sites"][0];
    assert_eq!(site["findings"].as_array().unwrap().len(), 2);
    assert_eq!(site["ledger"], "ambiguous_location");
    assert!(site.get("receipt").is_none());
}

#[cfg(unix)]
#[test]
fn windows_style_locations_cannot_hide_a_distinct_unix_source() {
    for (label, path, other, scope) in [
        (
            "tests-alias",
            "runtime/tests/case.rs",
            r"runtime/tests\case.rs",
            "test_only",
        ),
        (
            "src-alias",
            "runtime/src/lib.rs",
            r"runtime/src\lib.rs",
            "production",
        ),
    ] {
        let dir = fixture_root(label);
        let source = "fn f() { panic!(\"x\"); }";
        write_file(&dir, path, source);
        if scope == "production" {
            proposed_receipt(&dir);
        }
        let log = format!("thread 'main' panicked at {other}:1:10:\n");
        let output = classify(&dir, &log);
        assert_eq!(
            output.status.success(),
            scope == "test_only",
            "{}",
            combined(&output)
        );
        let control = sites_json(&dir);
        assert_eq!(control["sites"][0]["scope"], scope);
        if scope == "production" {
            assert_eq!(control["sites"][0]["ledger"], "receipted");
        }

        // Only ambiguous spellings must fail. A separate slash path must
        // remain visible in the same log, never combined with this occurrence.
        write_file(&dir, other, source);
        let output = classify(
            &dir,
            &format!("{log}thread 'main' panicked at {path}:1:10:\n"),
        );
        assert_eq!(output.status.code(), Some(1), "{}", combined(&output));
        let report = sites_json(&dir);
        assert_eq!(report["unresolved_sites"], 1, "{report}");
        let sites = report["sites"].as_array().unwrap();
        assert_eq!(sites.len(), 2);
        let unresolved = sites.iter().find(|s| s["path"] == other).unwrap();
        assert_eq!(unresolved["ledger"], "unresolved_source");
        assert!(unresolved.get("receipt").is_none());
        assert_eq!(
            sites.iter().find(|s| s["path"] == path).unwrap()["scope"],
            scope
        );
    }
}

#[test]
fn invalid_utf8_in_a_panic_header_cannot_borrow_a_replacement_character_receipt() {
    let dir = fixture_root("invalid-header");
    write_file(&dir, "runtime/src/\u{fffd}.rs", "fn f() { panic!(\"x\"); }");
    proposed_receipt(&dir);
    let log = b"payload \xff\nthread 'main' panicked at runtime/src/\xff.rs:1:10:\n\
                thread 'main' panicked at runtime/src/\xef\xbf\xbd.rs:1:10:\n";
    std::fs::write(dir.join("replay.log"), log).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["no-panic-classify-log", "replay.log"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{}", combined(&output));
    let report = sites_json(&dir);
    assert_eq!(report["panic_reports"], 2);
    assert_eq!(report["malformed_reports"], 1);
    let site = &report["sites"][0];
    assert_eq!(site["ledger"], "receipted");
    assert_eq!(site["occurrences"], 1);
}
