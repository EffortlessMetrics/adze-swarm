//! Hidden definitions in intended signatures (#871). Rustdoc records no
//! canonical path for them, so the documented snapshots keep the source
//! spelling and the facade check has to resolve or report it.
use xtask::api_facade::{classify_snapshots, parse_manifest, signature_paths};
use xtask::api_snapshot::{Profile, Snapshot};

const MANIFEST: &str = r##"
schema_version = 1
krate = "adze"

[[surface]]
path = "adze::errors"
class = "intended"
desired = "intended"
owner = "#871"

[[surface]]
path = "adze::document"
class = "experimental"
desired = "intended"
owner = "#859"
note = "reviewed"
"##;

fn leaks(items: &[&str]) -> Vec<String> {
    // Snapshot::new refuses fewer than 20 lines.
    let mut all: Vec<String> = items.iter().map(|s| s.to_string()).collect();
    all.push("module adze::document".to_owned());
    all.extend((0..20).map(|i| format!("function adze::errors::filler{i} {{}}")));
    let snapshot = Snapshot::new(Profile::Default, "test", 61, all).unwrap();
    let manifest = parse_manifest(MANIFEST).unwrap();
    let report = classify_snapshots(&manifest, &[snapshot]).unwrap();
    assert_eq!(report.is_clean(), report.leaks.is_empty(), "{report}");
    report.leaks.into_keys().collect()
}

const CRATE_PATH: &str = r#"function adze::errors::peek {"path":"crate::engine::Thing"}"#;
const BARE_NAME: &str = r#"function adze::errors::poke {"path":"Arena"}"#;

#[test]
fn hidden_spellings_are_resolved_or_kept() {
    assert_eq!(signature_paths("adze", CRATE_PATH), ["adze::engine::Thing"]);
    assert_eq!(signature_paths("adze", BARE_NAME), ["Arena"]);
}

#[test]
fn intended_item_naming_a_hidden_definition_is_reported() {
    assert_eq!(
        leaks(&[CRATE_PATH, BARE_NAME]),
        [
            "adze::errors::peek -> adze::engine::Thing (unclassified)",
            "adze::errors::poke -> Arena (unclassified)",
        ]
    );
}

#[test]
fn only_an_intended_reexport_gives_a_hidden_definition_a_public_path() {
    let experimental = "reexport adze::document::Thing -> crate::engine::Thing";
    assert_eq!(leaks(&[CRATE_PATH, experimental]).len(), 1);
    let other = "reexport adze::errors::Other -> crate::engine::Other";
    assert_eq!(leaks(&[CRATE_PATH, other]).len(), 1);
    let intended = "reexport adze::errors::Thing -> crate::engine::Thing";
    assert!(leaks(&[CRATE_PATH, intended]).is_empty());
}
