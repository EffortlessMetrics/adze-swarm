//! Tests for the #1072 machine-readable API snapshot/diff tool.
use xtask::api_snapshot::{
    Profile, Snapshot, diff_snapshots, items_from_rustdoc_json, parse_snapshot, render_snapshot,
};

fn snap(profile: Profile, items: &[&str]) -> Snapshot {
    // Pad with shared fillers so Snapshot::new's MIN_ITEMS guard passes;
    // identical fillers in both snapshots never appear in diffs.
    let mut all: Vec<String> = items.iter().map(|s| s.to_string()).collect();
    for i in 0..20 {
        all.push(format!("module adze::filler{i}"));
    }
    Snapshot::new(profile, "test", 61, all).unwrap()
}

#[test]
fn test_api_snapshot_seeded_addition_is_diff() {
    let base = snap(
        Profile::Default,
        &["module adze::document", "struct adze::Extract"],
    );
    let mut items = base.items.clone();
    items.push("function adze::seeded_public_addition () -> ()".into());
    let new = Snapshot::new(Profile::Default, "test", 61, items).unwrap();
    let d = diff_snapshots(&base, &new);
    assert!(!d.is_empty());
    assert_eq!(d.added.len(), 1);
    assert!(d.added[0].contains("seeded_public_addition"));
    assert!(d.removed.is_empty());
}

#[test]
fn test_api_snapshot_seeded_removal_and_signature_change_are_diff() {
    let base = snap(
        Profile::Default,
        &[
            "function adze::f (u32) -> bool",
            "struct adze::S",
            "struct adze::Keep",
        ],
    );
    let new = snap(
        Profile::Default,
        &["function adze::f (u64) -> bool", "struct adze::Keep"],
    );
    let d = diff_snapshots(&base, &new);
    // signature change = one removed + one added at same path; removal of S also.
    assert_eq!(d.added.len(), 1);
    assert_eq!(d.removed.len(), 2);
    assert!(d.to_string().contains("adze::f"));
}

#[test]
fn test_api_snapshot_private_edit_no_churn_and_ordering_deterministic() {
    let a = snap(
        Profile::Default,
        &["struct adze::S", "module adze::document"],
    );
    let b = snap(
        Profile::Default,
        &["module adze::document", "struct adze::S"],
    );
    assert!(diff_snapshots(&a, &b).is_empty());
    assert_eq!(a.items, b.items, "items must be sorted/deduped");
    let rendered1 = render_snapshot(&a).unwrap();
    let rendered2 = render_snapshot(&b).unwrap();
    assert_eq!(rendered1, rendered2);
    let parsed = parse_snapshot(&rendered1).unwrap();
    assert_eq!(parsed, a);
}

#[test]
fn test_api_snapshot_empty_snapshot_rejected() {
    assert!(Snapshot::new(Profile::Default, "test", 61, vec![]).is_err());
    assert!(Snapshot::new(Profile::Default, "test", 61, vec!["module adze".into()]).is_err());
}

#[test]
fn test_api_snapshot_profile_mismatch_is_diff() {
    let a = snap(
        Profile::Default,
        &["module adze::document", "struct adze::S"],
    );
    let b = snap(
        Profile::NativeGlr,
        &["module adze::document", "struct adze::S"],
    );
    assert!(!diff_snapshots(&a, &b).is_empty());
}

#[test]
fn test_api_snapshot_format_version_mismatch_is_diff() {
    let a = snap(Profile::Default, &["struct adze::S"]);
    let mut b = a.clone();
    b.format_version = 62;
    assert!(!diff_snapshots(&a, &b).is_empty());
    let mut small = a.clone();
    small.items.truncate(3);
    assert!(parse_snapshot(&render_snapshot(&small).unwrap()).is_err());
}

#[test]
fn test_api_snapshot_extractor_drift_is_a_diff_even_with_identical_items() {
    let baseline = snap(Profile::Default, &[]);
    let mut candidate = baseline.clone();
    candidate.extractor = "another nightly with the same rustdoc format".into();
    let diff = diff_snapshots(&baseline, &candidate);
    assert!(!diff.is_empty());
    assert!(diff.to_string().contains("extractor mismatch"));
}

fn rustdoc_with_method(input_ty: &str) -> String {
    let mut index = String::from(
        "\"0\":{\"name\":\"adze\",\"visibility\":\"public\",\"inner\":{\"module\":{\"is_stripped\":false,\"items\":[",
    );
    for i in 1..=20 {
        if i > 1 {
            index.push(',');
        }
        index.push_str(&i.to_string());
    }
    index.push_str("]}}}");
    for i in 1..=20 {
        index.push_str(&format!(
            ",\"{i}\":{{\"name\":\"f{i}\",\"visibility\":\"public\",\"inner\":{{\"function\":{{\"sig\":{{\"inputs\":[],\"output\":{{\"primitive\":\"u32\"}}}}}}}}}}"
        ));
    }
    index.push_str(&format!(
        ",\"99\":{{\"name\":\"method\",\"visibility\":\"public\",\"inner\":{{\"function\":{{\"sig\":{{\"inputs\":[[\"x\",{{\"primitive\":\"{input_ty}\"}}]],\"output\":{{\"primitive\":\"bool\"}}}}}}}}}}"
    ));
    format!(
        "{{\"root\":0,\"format_version\":61,\"index\":{{{index}}},\"paths\":{{\"99\":{{\"crate_id\":0,\"path\":[\"adze\",\"S\",\"method\"],\"kind\":\"function\"}}}}}}"
    )
}

#[test]
fn test_api_snapshot_associated_method_signature_change_is_captured() {
    let (_, a) = items_from_rustdoc_json(&rustdoc_with_method("u32")).unwrap();
    let (_, b) = items_from_rustdoc_json(&rustdoc_with_method("u64")).unwrap();
    assert!(
        a.iter()
            .any(|i| i.starts_with("function adze::S::method {")),
        "{a:?}"
    );
    assert_ne!(a, b, "method signature change must change extracted items");
}

#[test]
fn test_api_snapshot_rejects_unidentified_or_foreign_rustdoc() {
    let doc: serde_json::Value = serde_json::from_str(&rustdoc_with_method("u32")).unwrap();
    for name in [serde_json::Value::Null, "other_crate".into()] {
        let mut foreign = doc.clone();
        foreign["index"]["0"]["name"] = name;
        assert!(items_from_rustdoc_json(&foreign.to_string()).is_err());
    }
    let mut no_version = doc;
    no_version.as_object_mut().unwrap().remove("format_version");
    assert!(items_from_rustdoc_json(&no_version.to_string()).is_err());
}

#[test]
fn test_api_snapshot_profiles_have_distinct_cargo_args() {
    let def = Profile::Default.cargo_args();
    let std = Profile::TreeSitterStandard.cargo_args();
    assert_ne!(def, std);
    assert!(std.iter().any(|a| a == "--no-default-features"));
    assert!(Profile::ALL.len() >= 4);
    for p in Profile::ALL {
        assert!(!p.name().is_empty());
        // profiles parse back
        assert_eq!(Profile::parse(p.name()).unwrap(), *p);
    }
}
