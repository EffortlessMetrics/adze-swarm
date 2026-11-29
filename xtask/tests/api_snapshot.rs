//! Tests for the #1072 machine-readable API snapshot/diff tool.
use xtask::api_snapshot::{Profile, Snapshot, diff_snapshots, parse_snapshot, render_snapshot};

fn snap(profile: Profile, items: &[&str]) -> Snapshot {
    Snapshot::new(
        profile,
        "test",
        61,
        items.iter().map(|s| s.to_string()).collect(),
    )
    .unwrap()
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
