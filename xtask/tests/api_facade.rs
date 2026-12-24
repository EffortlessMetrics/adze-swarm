//! Tests for the checked `adze` facade classification (#871, #1072).
use std::path::Path;
use xtask::api_facade::{
    Class, Desired, classify_snapshots, item_path, manifest_path, parse_manifest,
};
use xtask::api_snapshot::{Profile, Snapshot, baseline_path, parse_snapshot};

const HEADER: &str = "schema_version = 1\nkrate = \"adze\"\n";

fn entry(path: &str, class: &str, desired: &str, owner: &str) -> String {
    format!(
        "\n[[surface]]\npath = \"{path}\"\nclass = \"{class}\"\ndesired = \"{desired}\"\n\
         owner = \"{owner}\"\nnote = \"reviewed\"\n"
    )
}

fn small_manifest() -> String {
    let mut text = HEADER.to_owned();
    text += &entry("adze", "intended", "intended", "#871");
    text += &entry("adze::errors", "intended", "intended", "#871");
    text += &entry("adze::document", "experimental", "intended", "#859");
    text += &entry(
        "adze::document::storage",
        "accidental",
        "not-public",
        "#901",
    );
    text
}

fn snap(profile: Profile, items: &[&str]) -> Snapshot {
    // Snapshot::new refuses fewer than 20 lines.
    let mut all: Vec<String> = items.iter().map(|s| s.to_string()).collect();
    for i in 0..20 {
        all.push(format!("function adze::errors::filler{i} {{}}"));
    }
    Snapshot::new(profile, "test", 61, all).unwrap()
}

const CLASSIFIED: &[&str] = &[
    "module adze",
    "reexport adze -> adze_macro::*",
    "struct adze::document::Document {}",
    "function adze::document::storage::Arena::alloc {}",
];

fn workspace_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}

#[test]
fn item_path_is_the_second_word_of_every_line_shape() {
    assert_eq!(item_path("module adze").unwrap(), "adze");
    assert_eq!(
        item_path("reexport adze::linecol -> adze_linecol_core::*").unwrap(),
        "adze::linecol"
    );
    assert_eq!(
        item_path("function adze::Extract::extract {\"function\":{}}").unwrap(),
        "adze::Extract::extract"
    );
    assert!(item_path("module").is_err());
    assert!(item_path("module ").is_err());
}

#[test]
fn longest_rule_decides_and_counts_follow_it() {
    let manifest = parse_manifest(&small_manifest()).unwrap();
    let nested = manifest
        .classify("adze::document::storage::Arena::alloc")
        .unwrap();
    assert_eq!(nested.class, Class::Accidental);
    assert_eq!(nested.desired, Desired::NotPublic);
    assert_eq!(nested.owner, "#901");
    assert_eq!(
        manifest.classify("adze::document::Document").unwrap().class,
        Class::Experimental
    );
    // A name that merely starts with a classified name is a different item.
    assert!(manifest.classify("adze::document_v2").is_none());
    assert!(manifest.classify("adze::errorsx::E").is_none());

    let report = classify_snapshots(&manifest, &[snap(Profile::Default, CLASSIFIED)]).unwrap();
    assert!(report.is_clean(), "{report}");
    let counts = &report.counts["default"];
    assert_eq!(counts[&Class::Intended], 22);
    assert_eq!(counts[&Class::Experimental], 1);
    assert_eq!(counts[&Class::Accidental], 1);
}

#[test]
fn new_root_module_and_root_item_are_unclassified() {
    let manifest = parse_manifest(&small_manifest()).unwrap();
    let mut items = CLASSIFIED.to_vec();
    items.push("module adze::seeded_engine");
    items.push("function adze::seeded_engine::run {}");
    items.push("reexport adze::SeededHandle -> seeded_engine::SeededHandle");
    let report = classify_snapshots(
        &manifest,
        &[
            snap(Profile::Default, CLASSIFIED),
            snap(Profile::NativeGlr, &items),
        ],
    )
    .unwrap();
    assert!(!report.is_clean());
    // The crate root rule does not swallow new root paths, and a module is
    // one finding that names the profile exposing it.
    let found: Vec<_> = report.unclassified.keys().map(String::as_str).collect();
    assert_eq!(found, ["adze::SeededHandle", "adze::seeded_engine"]);
    let profiles: Vec<_> = report.unclassified["adze::seeded_engine"].iter().collect();
    assert_eq!(profiles, ["native-glr"]);
    let text = report.to_string();
    assert!(text.contains("unclassified `adze::seeded_engine` (profiles: native-glr)"));
}

#[test]
fn rule_that_decides_no_item_is_reported() {
    let manifest = parse_manifest(&small_manifest()).unwrap();
    // The module is gone from every profile, so its two rules are stale.
    let report =
        classify_snapshots(&manifest, &[snap(Profile::Default, &["module adze"])]).unwrap();
    assert!(!report.is_clean());
    assert_eq!(report.unused, ["adze::document", "adze::document::storage"]);
    assert!(report.unclassified.is_empty());
}

#[test]
fn rule_used_in_one_profile_alone_is_live() {
    let manifest = parse_manifest(&small_manifest()).unwrap();
    let report = classify_snapshots(
        &manifest,
        &[
            snap(Profile::TreeSitterC2rust, &["module adze"]),
            snap(Profile::Default, CLASSIFIED),
        ],
    )
    .unwrap();
    assert!(report.is_clean(), "{report}");
    assert!(!report.counts["tree-sitter-c2rust"].contains_key(&Class::Experimental));
}

fn rejected(manifest: &str) -> String {
    format!("{:#}", parse_manifest(manifest).unwrap_err())
}

#[test]
fn manifest_rejects_entries_that_cannot_be_reviewed() {
    let base = small_manifest();
    assert!(rejected(&base.replace("schema_version = 1", "schema_version = 2")).contains("schema"));
    assert!(rejected(HEADER).contains("no surface entries"));
    assert!(
        rejected(&(base.clone() + &entry("adze::errors", "intended", "intended", "#871")))
            .contains("more than once")
    );
    assert!(
        rejected(&(base.clone() + &entry("other::thing", "intended", "intended", "#871")))
            .contains("outside crate")
    );
    assert!(
        rejected(&(base.clone() + &entry("adze::a::", "intended", "intended", "#871")))
            .contains("not a `::`-separated path")
    );
    for owner in ["", "871", "#", "#87a", "someone"] {
        assert!(
            rejected(&(base.clone() + &entry("adze::x", "intended", "intended", owner)))
                .contains("name the owning issue"),
            "owner {owner:?}"
        );
    }
    // Unknown vocabulary and unknown keys fail in the parser.
    assert!(
        parse_manifest(&(base.clone() + &entry("adze::x", "stable", "intended", "#1"))).is_err()
    );
    assert!(parse_manifest(&(base.clone() + &entry("adze::x", "compat", "kept", "#1"))).is_err());
    assert!(parse_manifest(&base.replace("note = \"reviewed\"", "tier = \"stable\"")).is_err());
}

#[test]
fn desired_disposition_must_follow_from_the_class() {
    let base = small_manifest();
    let ok = [
        ("experimental", "intended"),
        ("experimental", "not-public"),
        ("compat", "compat"),
        ("compat", "not-public"),
        ("macro-only", "macro-only"),
        ("accidental", "intended"),
        ("accidental", "macro-only"),
        ("accidental", "not-public"),
    ];
    for (class, desired) in ok {
        parse_manifest(&(base.clone() + &entry("adze::x", class, desired, "#871")))
            .unwrap_or_else(|e| panic!("{class} -> {desired}: {e:#}"));
    }
    let bad = [
        // An intended item cannot be scheduled to disappear silently.
        ("intended", "not-public"),
        ("intended", "experimental"),
        // Compatibility and macro glue are never promoted by a table edit.
        ("compat", "intended"),
        ("macro-only", "intended"),
        ("macro-only", "not-public"),
        // An accidental exposure has no compatibility promise to keep.
        ("accidental", "compat"),
    ];
    for (class, desired) in bad {
        assert!(
            rejected(&(base.clone() + &entry("adze::x", class, desired, "#871")))
                .contains("at the freeze"),
            "{class} -> {desired}"
        );
    }
}

#[test]
fn class_other_than_intended_needs_a_note() {
    let silent = small_manifest().replacen(
        "class = \"experimental\"\ndesired = \"intended\"\nowner = \"#859\"\nnote = \"reviewed\"\n",
        "class = \"experimental\"\ndesired = \"intended\"\nowner = \"#859\"\n",
        1,
    );
    assert!(rejected(&silent).contains("needs a note"));
    let intended = small_manifest().replacen(
        "owner = \"#871\"\nnote = \"reviewed\"\n",
        "owner = \"#871\"\n",
        1,
    );
    parse_manifest(&intended).unwrap();
}

#[test]
fn snapshot_of_another_crate_is_refused() {
    let other = "schema_version = 1\nkrate = \"adze_ir\"\n".to_owned()
        + &entry("adze_ir", "intended", "intended", "#871");
    let manifest = parse_manifest(&other).unwrap();
    let error = classify_snapshots(&manifest, &[snap(Profile::Default, CLASSIFIED)]).unwrap_err();
    assert!(format!("{error:#}").contains("cannot be classified"));
}

/// The checked-in manifest classifies every line of all six checked-in
/// baselines and holds no stale rule.
#[test]
fn checked_in_manifest_classifies_all_six_baselines() {
    let root = workspace_root();
    let manifest = parse_manifest(&std::fs::read_to_string(manifest_path(root)).unwrap()).unwrap();
    let snapshots: Vec<Snapshot> = Profile::ALL
        .iter()
        .map(|&p| {
            parse_snapshot(&std::fs::read_to_string(baseline_path(root, p)).unwrap()).unwrap()
        })
        .collect();
    let report = classify_snapshots(&manifest, &snapshots).unwrap();
    assert!(report.is_clean(), "{report}");
    assert_eq!(report.counts.len(), 6);
    for (snapshot, counts) in snapshots.iter().zip(Profile::ALL) {
        let classified: usize = report.counts[counts.name()].values().sum();
        assert_eq!(classified, snapshot.items.len(), "{}", counts.name());
    }
    // The backend profiles do not expose the document layer.
    assert!(manifest.classify("adze::document::AdzeDocument").is_some());
    let c2rust = &snapshots[Profile::ALL
        .iter()
        .position(|&p| p == Profile::TreeSitterC2rust)
        .unwrap()];
    assert!(
        !c2rust
            .items
            .iter()
            .any(|line| item_path(line).unwrap().starts_with("adze::document"))
    );
}

/// A seeded root module in a real baseline fails closed.
#[test]
fn checked_in_manifest_rejects_a_seeded_root_module() {
    let root = workspace_root();
    let manifest = parse_manifest(&std::fs::read_to_string(manifest_path(root)).unwrap()).unwrap();
    let mut snapshot =
        parse_snapshot(&std::fs::read_to_string(baseline_path(root, Profile::Default)).unwrap())
            .unwrap();
    snapshot
        .items
        .push("module adze::seeded_internal_engine".to_owned());
    let report = classify_snapshots(&manifest, &[snapshot]).unwrap();
    let found: Vec<_> = report.unclassified.keys().map(String::as_str).collect();
    assert_eq!(found, ["adze::seeded_internal_engine"]);
}
