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
    assert_eq!(Profile::ALL.len(), 6);
    for p in Profile::ALL {
        assert!(!p.name().is_empty());
        // profiles parse back
        assert_eq!(Profile::parse(p.name()).unwrap(), *p);
    }
}

// Actual rustdoc JSON omits many local members from paths. Their owning
// type, inherent impl and trait still hold the relevant index references.
fn owner_fixture(offset: usize) -> serde_json::Value {
    use serde_json::json;
    let mut doc: serde_json::Value = serde_json::from_str(&rustdoc_with_method("u32")).unwrap();
    doc["paths"] = json!({});
    let owner = offset + 100;
    let field = owner + 1;
    let implementation = owner + 2;
    let trait_id = owner + 3;
    let assoc = owner + 4;
    let module = doc["index"]["0"]["inner"]["module"]["items"]
        .as_array_mut()
        .unwrap();
    module.extend([json!(owner), json!(trait_id)]);
    let index = &mut doc["index"];
    index[owner.to_string()] = json!({
        "name":"S","visibility":"public","inner":{"struct":{
            "kind":{"tuple":[field,null]}, "impls":[implementation]
        }}
    });
    index[field.to_string()] = json!({
        "name": "0", "visibility":"public", "inner":{"struct_field":{"primitive":"u8"}}
    });
    index[implementation.to_string()] = json!({
        "inner":{"impl":{"trait":null, "items":[99]}}
    });
    index[trait_id.to_string()] = json!({
        "name":"Trait", "visibility":"public",
        "inner":{"trait":{"items":[assoc],"implementations":[implementation]}}
    });
    index[assoc.to_string()] = json!({
        "name":"Output", "visibility":"default", "inner":{"assoc_type":{"bounds":[],"type":null}}
    });
    doc
}

#[test]
fn test_api_snapshot_owner_members_survive_missing_paths_and_renumbering() {
    let (_, original) = items_from_rustdoc_json(&owner_fixture(0).to_string()).unwrap();
    let (_, renumbered) = items_from_rustdoc_json(&owner_fixture(400).to_string()).unwrap();
    for prefix in [
        "struct_field adze::S::0 ",
        "function adze::S::method ",
        "assoc_type adze::Trait::Output ",
    ] {
        assert_eq!(
            original
                .iter()
                .filter(|line| line.starts_with(prefix))
                .count(),
            1,
            "{prefix}"
        );
    }
    assert_eq!(original, renumbered);
}

#[test]
fn test_api_snapshot_missing_owner_references_refuse_partial_extraction() {
    for key in ["99", "101", "102", "104"] {
        let mut broken = owner_fixture(0);
        broken["index"].as_object_mut().unwrap().remove(key);
        assert!(
            items_from_rustdoc_json(&broken.to_string()).is_err(),
            "missing {key}"
        );
    }
}

#[test]
fn test_api_snapshot_excludes_nonpublic_extractions_and_rejects_member_cycles() {
    let mut doc = owner_fixture(0);
    doc["includes_private"] = true.into();
    assert!(items_from_rustdoc_json(&doc.to_string()).is_err());
    doc["includes_private"] = false.into();
    doc["index"]["99"]["crate_id"] = 0.into();
    doc["index"]["99"]["attrs"] = serde_json::json!([{"other":"#[doc(hidden)]"}]);
    assert!(items_from_rustdoc_json(&doc.to_string()).is_err());
    let mut doc = owner_fixture(0);
    doc["index"]["103"]["inner"]["trait"]["items"] = serde_json::json!([103]);
    assert!(items_from_rustdoc_json(&doc.to_string()).is_err());
}

#[test]
fn test_api_snapshot_recursive_reexport_is_emitted_once() {
    let mut doc = owner_fixture(0);
    doc["index"]["0"]["crate_id"] = 0.into();
    doc["index"]["0"]["inner"]["module"]["items"]
        .as_array_mut()
        .unwrap()
        .push(105.into());
    doc["index"]["105"] = serde_json::json!({
        "visibility":"public", "inner":{"use":{"name":"alias", "source":"crate", "id":0, "is_glob":false}}
    });
    let (_, lines) = items_from_rustdoc_json(&doc.to_string()).unwrap();
    assert_eq!(
        lines
            .iter()
            .filter(|s| s.starts_with("reexport "))
            .collect::<Vec<_>>(),
        vec!["reexport adze::alias -> crate"]
    );
}

#[test]
fn test_api_snapshot_type_resolution_tracks_targets_without_id_churn() {
    use serde_json::json;
    let signature = |id: u32, spelling: &str, module: &str| {
        let mut doc = owner_fixture(0);
        doc["paths"][id.to_string()] = json!({
            "crate_id": 1, "kind": "struct", "path": ["dep", module, "Item"]
        });
        doc["index"]["101"]["inner"]["struct_field"] = json!({
            "resolved_path": { "id": id, "path": spelling, "args": null }
        });
        items_from_rustdoc_json(&doc.to_string()).unwrap().1
    };
    let original = signature(301, "Item", "first");
    assert_eq!(original, signature(409, "LocalAlias", "first"));
    let changed = signature(301, "Item", "second");
    assert_ne!(original, changed);
    assert!(
        changed
            .iter()
            .any(|s| s.starts_with("struct_field adze::S::0 ") && s.contains("dep::second::Item"))
    );
}

#[test]
fn advertised_profiles_cover_each_checked_in_baseline_once() {
    use std::path::Path;

    let path = Path::new("../docs/status/api-snapshot");
    let mut files = std::fs::read_dir(path)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with("adze-") && name.ends_with(".json"))
        .collect::<Vec<_>>();
    let mut advertised = Profile::ALL
        .iter()
        .map(|p| format!("adze-{}.json", p.name()))
        .collect::<Vec<_>>();
    files.sort();
    advertised.sort();
    assert_eq!(advertised, files);
    for &profile in Profile::ALL {
        let file = path.join(format!("adze-{}.json", profile.name()));
        let baseline = parse_snapshot(&std::fs::read_to_string(file).unwrap()).unwrap();
        assert_eq!(baseline.profile, profile);
    }
}

#[test]
fn all_profiles_is_exclusively_a_read_only_check() {
    let root = tempfile::tempdir().unwrap();
    for (args, reason) in [
        (vec!["--all-profiles"], "--check"),
        (
            vec!["--all-profiles", "--check", "--profile", "default"],
            "--profile",
        ),
        (
            vec!["--all-profiles", "--check", "--output", "new.json"],
            "--output",
        ),
    ] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_xtask"))
            .current_dir(root.path())
            .arg("api-snapshot")
            .args(args)
            .output()
            .unwrap();
        let message = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(2), "{message}");
        assert!(
            message.contains("--all-profiles") && message.contains(reason),
            "{message}"
        );
        assert!(root.path().read_dir().unwrap().next().is_none());
    }
}

#[test]
fn missing_toolchain_cannot_pass_or_replace_a_profile() {
    use std::fs;

    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("Cargo.toml"), "[workspace]\n").unwrap();
    let path = root.path().join("docs/status/api-snapshot");
    fs::create_dir_all(&path).unwrap();
    let sentinel = path.join("adze-default.json");
    fs::write(&sentinel, "preserve me").unwrap();

    let out = std::process::Command::new(env!("CARGO_BIN_EXE_xtask"))
        .current_dir(root.path())
        .env("PATH", root.path())
        .env("RUSTUP_HOME", root.path().join("empty"))
        .args(["api-snapshot", "--check", "--all-profiles"])
        .output()
        .unwrap();
    let message = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(1), "{message}");
    assert_eq!(
        message.matches("rustup toolchain install").count(),
        1,
        "{message}"
    );
    let names = Profile::ALL
        .iter()
        .map(|p| p.name())
        .collect::<Vec<_>>()
        .join(", ");
    assert!(message.contains(&names), "{message}");
    assert!(String::from_utf8(out.stdout).unwrap().is_empty());
    assert_eq!(fs::read(&sentinel).unwrap(), b"preserve me");
    assert_eq!(path.read_dir().unwrap().count(), 1);
}
