//! Tests for the checked `adze` facade classification (#871, #1072).
use std::path::Path;
use xtask::api_facade::{
    Class, Desired, classify_snapshots, item_path, manifest_path, parse_manifest, signature_paths,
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
        .classify(Profile::Default, "adze::document::storage::Arena::alloc")
        .unwrap();
    assert_eq!(nested.class, Class::Accidental);
    assert_eq!(nested.desired, Desired::NotPublic);
    assert_eq!(nested.owner, "#901");
    assert_eq!(
        manifest
            .classify(Profile::Default, "adze::document::Document")
            .unwrap()
            .class,
        Class::Experimental
    );
    // A name that merely starts with a classified name is a different item.
    assert!(
        manifest
            .classify(Profile::Default, "adze::document_v2")
            .is_none()
    );
    assert!(
        manifest
            .classify(Profile::Default, "adze::errorsx::E")
            .is_none()
    );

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
    for target in ["", "types::", "other value"] {
        let invalid = format!("{base}reexport_target = \"{target}\"\n");
        assert!(rejected(&invalid).contains("re-export target"));
    }
    for profiles in [r#"[]"#, r#"["default", "default"]"#, r#"["not-a-profile"]"#] {
        let invalid = format!("{base}profiles = {profiles}\n");
        assert!(rejected(&invalid).contains("profile"));
    }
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

#[test]
fn node_facade_requires_the_profile_to_expose_the_root_alias() {
    let manifest =
        parse_manifest(&std::fs::read_to_string(manifest_path(workspace_root())).unwrap()).unwrap();
    for &profile in Profile::ALL {
        for ty in ["ParsedNode", "ParsedNodeBuilder"] {
            let root = manifest.classify(profile, &format!("adze::{ty}"));
            let definition = manifest
                .classify(profile, &format!("adze::pure_parser::types::{ty}"))
                .unwrap();
            if matches!(
                profile,
                Profile::TreeSitterStandard | Profile::TreeSitterC2rust
            ) {
                assert!(root.is_none());
                assert_eq!(definition.class, Class::MacroOnly);
                assert_eq!(definition.desired, Desired::MacroOnly);
            } else {
                assert_eq!(root.unwrap().class, Class::Intended);
                assert_eq!(definition.class, Class::Intended);
            }
        }
    }
}

#[test]
fn node_alias_must_reach_its_definition_in_each_profile() {
    let root = workspace_root();
    let manifest = parse_manifest(&std::fs::read_to_string(manifest_path(root)).unwrap()).unwrap();
    let snapshots = Profile::ALL
        .iter()
        .map(|&p| {
            parse_snapshot(&std::fs::read_to_string(baseline_path(root, p)).unwrap()).unwrap()
        })
        .collect::<Vec<_>>();
    assert!(
        classify_snapshots(&manifest, &snapshots)
            .unwrap()
            .is_clean()
    );
    // Keep the other five real snapshots intact. Their rules cannot
    // compensate for a missing export in this profile.
    let index = snapshots
        .iter()
        .position(|s| s.profile == Profile::NativeGlr)
        .unwrap();
    for ty in ["ParsedNode", "ParsedNodeBuilder"] {
        for (path, target) in [
            (format!("adze::{ty}"), format!("pure_parser::{ty}")),
            (format!("adze::pure_parser::{ty}"), format!("types::{ty}")),
        ] {
            let expected = format!("reexport {path} -> {target}");
            let slot = snapshots[index]
                .items
                .iter()
                .position(|l| l == &expected)
                .unwrap();
            for action in ["remove", "redirect", "second target"] {
                let mut changed = snapshots.clone();
                let items = &mut changed[index].items;
                let wrong = format!("reexport {path} -> pure_parser::Parser");
                match action {
                    "remove" => {
                        items.remove(slot);
                    }
                    "redirect" => items[slot] = wrong,
                    _ => items.push(wrong),
                }
                let error = classify_snapshots(&manifest, &changed)
                    .unwrap_err()
                    .to_string();
                assert!(
                    error.contains("native-glr") && error.contains(&path),
                    "{action} {error}"
                );
            }
        }
        let path = format!("adze::pure_parser::types::{ty}");
        let mut changed = snapshots.clone();
        changed[index]
            .items
            .retain(|line| !line.starts_with(&format!("struct {path} ")));
        let error = classify_snapshots(&manifest, &changed)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("native-glr") && error.contains(&path),
            "{error}"
        );
    }
}

#[test]
fn repeated_lines_cannot_inflate_counts_but_distinct_same_path_items_survive() {
    let manifest = parse_manifest(&small_manifest()).unwrap();
    let mut items = CLASSIFIED.to_vec();
    let line = "function adze::errors::Info::children {}";
    items.extend([line, "struct_field adze::errors::Info::children {}"]);
    let mut snapshot = snap(Profile::NativeGlr, &items);
    assert!(
        classify_snapshots(&manifest, std::slice::from_ref(&snapshot))
            .unwrap()
            .is_clean()
    );
    snapshot.items.push(line.to_owned());
    let rendered = xtask::api_snapshot::render_snapshot(&snapshot).unwrap();
    for error in [
        parse_snapshot(&rendered).unwrap_err(),
        classify_snapshots(&manifest, &[snapshot]).unwrap_err(),
    ] {
        let detail = error.to_string();
        assert!(
            detail.contains("duplicate")
                && detail.contains("native-glr")
                && detail.contains("children"),
            "{detail}"
        );
    }
}

#[test]
fn standalone_classifier_refuses_a_swapped_profile_file() {
    let root = workspace_root();
    let fixture = tempfile::tempdir().unwrap();
    let copy = |source: &Path, target: &Path| {
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::copy(source, target).unwrap();
    };
    copy(&manifest_path(root), &manifest_path(fixture.path()));
    for &profile in Profile::ALL {
        copy(
            &baseline_path(root, profile),
            &baseline_path(fixture.path(), profile),
        );
    }
    xtask::api_facade::check(fixture.path()).unwrap();
    copy(
        &baseline_path(root, Profile::TsCompat),
        &baseline_path(fixture.path(), Profile::Default),
    );
    let error = xtask::api_facade::check(fixture.path())
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("adze-default.json") && error.contains("ts-compat"),
        "{error}"
    );
}

#[test]
fn repeated_profile_is_not_another_baseline() {
    let manifest = parse_manifest(&small_manifest()).unwrap();
    let snapshots = [
        snap(Profile::Default, CLASSIFIED),
        snap(Profile::Default, CLASSIFIED),
    ];
    let error = classify_snapshots(&manifest, &snapshots)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("default") && error.contains("duplicate"),
        "{error}"
    );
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
    assert!(
        manifest
            .classify(Profile::Default, "adze::document::AdzeDocument")
            .is_some()
    );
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

fn exception(item: &str, names: &str, owner: &str, note: &str) -> String {
    format!(
        "\n[[signature_exception]]\nitem = \"{item}\"\nnames = \"{names}\"\n\
         owner = \"{owner}\"\nnote = \"{note}\"\n"
    )
}

const LEAKING: &str = "function adze::errors::collect {\"sig\":{\"inputs\":[[\"node\",\
    {\"resolved_path\":{\"path\":\"adze::document::storage::Arena\",\"args\":null}}],\
    [\"doc\",{\"resolved_path\":{\"path\":\"adze::document::Document\",\"args\":null}}],\
    [\"s\",{\"resolved_path\":{\"path\":\"alloc::string::String\",\"args\":null}}],\
    [\"e\",{\"resolved_path\":{\"path\":\"adze::errors::ParseError\",\"args\":null}}]]}}";

#[test]
fn signature_paths_lists_crate_local_definitions_once() {
    assert_eq!(
        signature_paths("adze", LEAKING),
        [
            "adze::document::Document",
            "adze::document::storage::Arena",
            "adze::errors::ParseError"
        ]
    );
    // A re-export target is a source spelling and carries no signature.
    assert!(signature_paths("adze", "reexport adze::Edit -> glr_incremental::Edit").is_empty());
    assert!(signature_paths("adze", "module adze::errors").is_empty());
    // Another crate with the same prefix is not this crate.
    assert!(
        signature_paths(
            "adze",
            "struct_field adze::errors::E::ir {\"path\":\"adze_ir::SymbolId\"}"
        )
        .is_empty()
    );
}

#[test]
fn intended_item_naming_a_type_outside_the_facade_is_reported() {
    let manifest = parse_manifest(&small_manifest()).unwrap();
    let mut items = CLASSIFIED.to_vec();
    items.push(LEAKING);
    // The same signature on an item that is not intended makes no promise.
    let quiet = LEAKING.replace("adze::errors::collect", "adze::document::collect");
    items.push(&quiet);
    let report = classify_snapshots(&manifest, &[snap(Profile::NativeGlr, &items)]).unwrap();
    assert!(!report.is_clean());
    let leaks: Vec<_> = report.leaks.keys().map(String::as_str).collect();
    assert_eq!(
        leaks,
        [
            "adze::errors::collect -> adze::document::Document (experimental)",
            "adze::errors::collect -> adze::document::storage::Arena (accidental)",
        ]
    );
    assert!(report.to_string().contains("(profiles: native-glr)"));
}

#[test]
fn intended_item_naming_an_unclassified_definition_is_reported() {
    let manifest = parse_manifest(&small_manifest()).unwrap();
    let mut items = CLASSIFIED.to_vec();
    let line = "function adze::errors::peek {\"path\":\"adze::hidden_impl::Thing\"}";
    items.push(line);
    let report = classify_snapshots(&manifest, &[snap(Profile::Default, &items)]).unwrap();
    let leaks: Vec<_> = report.leaks.keys().map(String::as_str).collect();
    assert_eq!(
        leaks,
        ["adze::errors::peek -> adze::hidden_impl::Thing (unclassified)"]
    );
}

/// A hidden definition loses its canonical path in the documented snapshots.
#[test]
fn intended_item_naming_a_hidden_definition_is_reported() {
    let manifest = parse_manifest(&small_manifest()).unwrap();
    let mut items = CLASSIFIED.to_vec();
    items.push("function adze::errors::peek {\"path\":\"crate::engine::Thing\"}");
    items.push("function adze::errors::poke {\"path\":\"Arena\"}");
    let report = classify_snapshots(&manifest, &[snap(Profile::Default, &items)]).unwrap();
    let leaks: Vec<_> = report.leaks.keys().map(String::as_str).collect();
    assert_eq!(
        leaks,
        [
            "adze::errors::peek -> adze::engine::Thing (unclassified)",
            "adze::errors::poke -> Arena (unclassified)",
        ]
    );
    // An intended re-export gives the first one a facade path. A re-export
    // from an experimental module does not.
    items.push("reexport adze::document::Thing -> crate::engine::Thing");
    let report = classify_snapshots(&manifest, &[snap(Profile::Default, &items)]).unwrap();
    assert_eq!(report.leaks.len(), 2);
    items.push("reexport adze::errors::Thing -> crate::engine::Thing");
    let report = classify_snapshots(&manifest, &[snap(Profile::Default, &items)]).unwrap();
    let leaks: Vec<_> = report.leaks.keys().map(String::as_str).collect();
    assert_eq!(leaks, ["adze::errors::poke -> Arena (unclassified)"]);
}

#[test]
fn signature_exception_excuses_its_pair_and_nothing_else() {
    let mut text = small_manifest();
    text += &exception(
        "adze::errors::collect",
        "adze::document::storage",
        "#901",
        "storage type in an error helper",
    );
    let manifest = parse_manifest(&text).unwrap();
    let mut items = CLASSIFIED.to_vec();
    items.push(LEAKING);
    let report = classify_snapshots(&manifest, &[snap(Profile::Default, &items)]).unwrap();
    let leaks: Vec<_> = report.leaks.keys().map(String::as_str).collect();
    assert_eq!(
        leaks,
        ["adze::errors::collect -> adze::document::Document (experimental)"]
    );
    assert_eq!(report.exceptions_used, 1);
    assert!(report.unused_exceptions.is_empty());
}

#[test]
fn signature_exception_that_excuses_nothing_is_reported() {
    let mut text = small_manifest();
    text += &exception("adze::errors", "adze::document", "#859", "document types");
    text += &exception("adze::errors::gone", "adze::document", "#859", "stale");
    let manifest = parse_manifest(&text).unwrap();
    let mut items = CLASSIFIED.to_vec();
    items.push(LEAKING);
    let report = classify_snapshots(&manifest, &[snap(Profile::Default, &items)]).unwrap();
    // The first exception covers both named paths through its prefix.
    assert!(report.leaks.is_empty(), "{report}");
    assert_eq!(
        report.unused_exceptions,
        ["adze::errors::gone -> adze::document"]
    );
    assert!(!report.is_clean());
    assert!(report.to_string().contains("excuses nothing"));
}

#[test]
fn manifest_rejects_signature_exceptions_that_cannot_be_reviewed() {
    let base = small_manifest();
    let good = exception("adze::errors", "adze::document", "#859", "reason");
    parse_manifest(&(base.clone() + &good)).unwrap();
    assert!(rejected(&(base.clone() + &good + &good)).contains("more than once"));
    assert!(
        rejected(&(base.clone() + &exception("adze::errors", "adze::document", "859", "r")))
            .contains("name the owning issue")
    );
    assert!(
        rejected(&(base.clone() + &exception("adze::errors", "adze::document", "#859", " ")))
            .contains("needs a note")
    );
    // The crate root would excuse everything.
    assert!(
        rejected(&(base.clone() + &exception("adze", "adze::document", "#859", "r")))
            .contains("below the crate root")
    );
    assert!(
        rejected(&(base.clone() + &exception("adze::errors", "std::string", "#859", "r")))
            .contains("below the crate root")
    );
}

/// Removing a checked-in exception exposes the signature it excuses.
#[test]
fn checked_in_exceptions_are_each_load_bearing() {
    let root = workspace_root();
    let manifest = parse_manifest(&std::fs::read_to_string(manifest_path(root)).unwrap()).unwrap();
    let snapshots: Vec<Snapshot> = Profile::ALL
        .iter()
        .map(|&p| {
            parse_snapshot(&std::fs::read_to_string(baseline_path(root, p)).unwrap()).unwrap()
        })
        .collect();
    assert!(!manifest.signature_exception.is_empty());
    for index in 0..manifest.signature_exception.len() {
        let mut without = manifest.clone();
        let removed = without.signature_exception.remove(index);
        let report = classify_snapshots(&without, &snapshots).unwrap();
        assert!(
            report
                .leaks
                .keys()
                .any(|leak| leak.starts_with(&removed.item) && leak.contains(&removed.names)),
            "{} -> {} excuses nothing",
            removed.item,
            removed.names
        );
    }
    // The open Extract trait takes a node with a facade path, so it needs
    // no exception.
    assert!(
        !manifest
            .signature_exception
            .iter()
            .any(|e| e.item.starts_with("adze::Extract"))
    );
    let class = |path: &str| manifest.classify(Profile::Default, path).unwrap().class;
    assert_eq!(class("adze::ParsedNode"), Class::Intended);
    assert_eq!(
        class("adze::pure_parser::types::ParsedNode::kind"),
        Class::Intended
    );
    assert_eq!(class("adze::pure_parser::Parser"), Class::MacroOnly);
    // Without the definition rule, Extract names an engine type again.
    let mut without = manifest.clone();
    without
        .surface
        .retain(|e| e.path != "adze::pure_parser::types::ParsedNode");
    let report = classify_snapshots(&without, &snapshots).unwrap();
    let leak = "adze::Extract::extract -> adze::pure_parser::types::ParsedNode (macro-only)";
    let profiles: Vec<_> = report.leaks[leak].iter().map(String::as_str).collect();
    assert_eq!(
        profiles,
        ["default", "native-glr", "serialization", "ts-compat"]
    );
}
