//! A panic header identifies a source location. Several operations can share it.
use super::*;

#[test]
fn repeated_inner_indexes_do_not_inherit_an_outer_receipt() {
    let dir = fixture_root("nested-receipts");
    let path = "runtime/src/lib.rs";
    let source = "fn f(a: &[&[usize]]) { let _ = a[0][1]; let _ = a[0][2]; }";
    write_file(&dir, path, source);
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("no-panic-propose")
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", combined(&output));
    let mut proposed: toml::Value =
        std::fs::read_to_string(dir.join("target/policy/no-panic-proposed.toml"))
            .unwrap()
            .parse()
            .unwrap();
    let entries = proposed["allow"].as_array_mut().unwrap();
    assert_eq!(entries.len(), 2); // Only the two distinct outer indexes.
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
    assert_eq!(site["ledger"], "ceiling_debt");
    assert!(site.get("receipt").is_none());
}
