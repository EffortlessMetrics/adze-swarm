//! Current-v2 spec-system bootstrap parity checker (#916).
//!
//! Validates the cargo-allow current-v2 bootstrap under `.allow/` against the
//! legacy `policy/doc-artifacts.toml` registry without replacing it:
//! - `.allow/profiles/spec-system.toml` declares `generation = "current-v2"`;
//! - no live goal root, `active_goal_required`, or `active.toml` goal file;
//! - `.allow/artifacts/doc-artifacts.toml` preserves every legacy artifact
//!   identity (id/kind/path/status/owner) exactly;
//! - artifact paths exist and no mutable Git/session/CI state is stored.
//!
//! #920 retired `check-active-goal` and its live manifest. The native
//! `check-doc-artifacts` registry check stays enforced until #919 moves its
//! retained structural contract.

use anyhow::{Context, Result};
use serde::Deserialize;
use std::collections::BTreeMap;

use super::{SimpleCheckMode, workspace_root};

const PROFILE_PATH: &str = ".allow/profiles/spec-system.toml";
const NEW_LEDGER_PATH: &str = ".allow/artifacts/doc-artifacts.toml";
const LEGACY_LEDGER_PATH: &str = "policy/doc-artifacts.toml";

const FORBIDDEN_KEYS: &[&str] = &[
    "branch",
    "head",
    "base",
    "worktree",
    "worker",
    "session",
    "queue",
    "progress",
    "reviewer",
    "ci_status",
];

#[derive(Debug, Default, Deserialize)]
struct LedgerFile {
    #[serde(default, rename = "artifact")]
    artifacts: Vec<ArtifactEntry>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
struct ArtifactEntry {
    id: String,
    kind: String,
    path: String,
    status: String,
    owner: String,
}

pub fn run(mode: &str) -> Result<()> {
    let mode = SimpleCheckMode::parse(mode)?;
    let root = workspace_root()?;
    let mut errors: Vec<String> = Vec::new();

    let profile_raw = std::fs::read_to_string(root.join(PROFILE_PATH))
        .with_context(|| format!("reading {PROFILE_PATH}"))?;
    errors.extend(validate_profile(&profile_raw));

    errors.extend(live_goal_files(&root));

    let legacy_raw = std::fs::read_to_string(root.join(LEGACY_LEDGER_PATH))
        .with_context(|| format!("reading {LEGACY_LEDGER_PATH}"))?;
    let legacy: LedgerFile =
        toml::from_str(&legacy_raw).with_context(|| format!("parsing {LEGACY_LEDGER_PATH}"))?;
    let new_raw = std::fs::read_to_string(root.join(NEW_LEDGER_PATH))
        .with_context(|| format!("reading {NEW_LEDGER_PATH}"))?;
    let new: LedgerFile =
        toml::from_str(&new_raw).with_context(|| format!("parsing {NEW_LEDGER_PATH}"))?;
    errors.extend(validate_parity(&legacy.artifacts, &new.artifacts));
    errors.extend(validate_full_parity(&legacy_raw, &new_raw));
    errors.extend(find_mutable_keys(&new_raw));

    for art in &new.artifacts {
        if !root.join(&art.path).exists() {
            errors.push(format!(
                "artifact {} path does not exist: {}",
                art.id, art.path
            ));
        }
    }

    println!(
        "spec-system: {} artifacts in parity view, {} errors",
        new.artifacts.len(),
        errors.len()
    );
    for e in &errors {
        eprintln!("  error: {e}");
    }
    if errors.is_empty() {
        println!("spec-system: all checks passed");
        Ok(())
    } else if mode == SimpleCheckMode::Advisory {
        eprintln!(
            "spec-system: advisory mode reported {} errors",
            errors.len()
        );
        Ok(())
    } else {
        anyhow::bail!("spec-system: {} errors found", errors.len())
    }
}

/// #920 retired the repository-global manifest. Neither the legacy location
/// nor the cargo-allow layout may hold one again.
const LIVE_GOAL_PATHS: &[&str] = &[".adze/goals/active.toml", ".allow/goals/active.toml"];

fn live_goal_files(root: &std::path::Path) -> Vec<String> {
    LIVE_GOAL_PATHS
        .iter()
        // A dangling symlink is still a checked-in live goal entry.
        .filter(|path| root.join(path).symlink_metadata().is_ok())
        .map(|path| format!("live goal file {path} must not exist"))
        .collect()
}

fn validate_profile(raw: &str) -> Vec<String> {
    let mut errors = Vec::new();
    let value: toml::Value = match raw.parse() {
        Ok(v) => v,
        Err(e) => return vec![format!("profile does not parse: {e}")],
    };
    if value.get("generation").and_then(|v| v.as_str()) != Some("current-v2") {
        errors.push("profile generation must be \"current-v2\"".into());
    }
    if let Some(roots) = value.get("roots").and_then(|v| v.as_table()) {
        if roots.contains_key("goals") {
            errors.push("profile must not configure roots.goals".into());
        }
        for required in [
            "proposals",
            "specs",
            "adrs",
            "plans",
            "support_tiers",
            "artifact_ledger",
        ] {
            if !roots.contains_key(required) {
                errors.push(format!("profile roots missing {required}"));
            }
        }
        // A root may not be smuggled to a goals directory under another name.
        for (name, root_value) in roots {
            if let Some(path) = root_value.as_str()
                && path.split(['/', '\\']).any(|seg| seg == "goals")
            {
                errors.push(format!(
                    "profile root {name} must not point at a goals directory"
                ));
            }
        }
    } else {
        errors.push("profile missing [roots]".into());
    }
    if requires_active_goal(&value) {
        errors.push("profile must not require an active goal".into());
    }
    errors.extend(find_mutable_keys(raw));
    errors
}

fn validate_parity(legacy: &[ArtifactEntry], new: &[ArtifactEntry]) -> Vec<String> {
    let mut errors = Vec::new();
    let legacy_map: BTreeMap<&str, &ArtifactEntry> =
        legacy.iter().map(|a| (a.id.as_str(), a)).collect();
    let new_map: BTreeMap<&str, &ArtifactEntry> = new.iter().map(|a| (a.id.as_str(), a)).collect();
    if legacy_map.len() != legacy.len() {
        errors.push("legacy ledger has duplicate artifact IDs".into());
    }
    if new_map.len() != new.len() {
        errors.push("current-v2 ledger has duplicate artifact IDs".into());
    }
    for (id, old) in &legacy_map {
        match new_map.get(id) {
            None => errors.push(format!("artifact {id} missing from current-v2 ledger")),
            Some(cur) if *cur != *old => errors.push(format!(
                "artifact {id} identity changed in current-v2 ledger"
            )),
            _ => {}
        }
    }
    for id in new_map.keys() {
        if !legacy_map.contains_key(id) {
            errors.push(format!("artifact {id} added without legacy counterpart"));
        }
    }
    errors
}

fn requires_active_goal(value: &toml::Value) -> bool {
    match value {
        toml::Value::Table(table) => table.iter().any(|(key, val)| {
            (key == "active_goal_required" && val.as_bool() == Some(true))
                || requires_active_goal(val)
        }),
        toml::Value::Array(items) => items.iter().any(requires_active_goal),
        _ => false,
    }
}

/// Full per-artifact parity: fields beyond the five identity fields
/// (`links_to`, `milestone`, …) must not drift in the imported ledger either.
fn validate_full_parity(legacy_raw: &str, new_raw: &str) -> Vec<String> {
    let tables = |raw: &str| -> BTreeMap<String, toml::Value> {
        let value: toml::Value = raw
            .parse()
            .unwrap_or(toml::Value::Table(Default::default()));
        value
            .get("artifact")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|a| Some((a.get("id")?.as_str()?.to_owned(), a.clone())))
                    .collect()
            })
            .unwrap_or_default()
    };
    let legacy = tables(legacy_raw);
    let new = tables(new_raw);
    let mut errors = Vec::new();
    for (id, old) in &legacy {
        if let Some(cur) = new.get(id)
            && cur != old
            && {
                // Identity drift is already reported by validate_parity;
                // report only drift in the remaining fields here.
                let strip = |v: &toml::Value| {
                    let mut t = v.as_table().cloned().unwrap_or_default();
                    for k in ["id", "kind", "path", "status", "owner"] {
                        t.remove(k);
                    }
                    toml::Value::Table(t)
                };
                strip(cur) != strip(old)
            }
        {
            errors.push(format!(
                "artifact {id} non-identity fields changed in current-v2 ledger"
            ));
        }
    }
    errors
}

fn is_mutable_key(key: &str) -> bool {
    let normalized = key.to_ascii_lowercase();
    if FORBIDDEN_KEYS.contains(&normalized.as_str()) || normalized.contains("ci_status") {
        return true;
    }
    // Suffixed spellings (`head_sha`, `worker_id`, `branch_name`) carry the
    // same mutable state; `base` stays exact-only to avoid flagging
    // legitimate `base_*` configuration.
    const STEMS: &[&str] = &[
        "branch", "head", "worktree", "worker", "session", "queue", "progress", "reviewer",
    ];
    normalized
        .split(['_', '-'])
        .any(|token| STEMS.contains(&token))
}

fn find_mutable_keys(raw: &str) -> Vec<String> {
    let value: toml::Value = match raw.parse() {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let mut errors = Vec::new();
    collect_mutable(&value, "", &mut errors);
    errors
}

fn collect_mutable(value: &toml::Value, prefix: &str, errors: &mut Vec<String>) {
    match value {
        toml::Value::Table(table) => {
            for (key, val) in table {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                if is_mutable_key(key) {
                    errors.push(format!("mutable state key forbidden: {path}"));
                }
                collect_mutable(val, &path, errors);
            }
        }
        toml::Value::Array(items) => {
            for item in items {
                collect_mutable(item, prefix, errors);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str) -> ArtifactEntry {
        ArtifactEntry {
            id: id.into(),
            kind: "spec".into(),
            path: "docs/specs/x.md".into(),
            status: "accepted".into(),
            owner: "runtime/api".into(),
        }
    }

    #[test]
    fn test_profile_current_v2_without_goal_root_passes() {
        let raw = "generation = \"current-v2\"\n[roots]\nproposals=\"docs/proposals\"\nspecs=\"docs/specs\"\nadrs=\"docs/adr\"\nplans=\"plans\"\nsupport_tiers=\"docs/status/SUPPORT_TIERS.md\"\nartifact_ledger=\".allow/artifacts/doc-artifacts.toml\"\n";
        assert!(validate_profile(raw).is_empty());
    }

    #[test]
    fn test_full_parity_detects_non_identity_drift() {
        let legacy = "[[artifact]]\nid=\"A\"\nkind=\"spec\"\npath=\"docs/specs/x.md\"\nstatus=\"accepted\"\nowner=\"runtime/api\"\nlinks_to=[\"B\"]\n";
        let drifted = "[[artifact]]\nid=\"A\"\nkind=\"spec\"\npath=\"docs/specs/x.md\"\nstatus=\"accepted\"\nowner=\"runtime/api\"\nlinks_to=[\"C\"]\n";
        assert_eq!(validate_full_parity(legacy, drifted).len(), 1);
        assert!(validate_full_parity(legacy, legacy).is_empty());
    }

    #[test]
    fn test_live_goal_file_rejected_in_either_layout() {
        let dir = tempfile::tempdir().unwrap();
        assert!(live_goal_files(dir.path()).is_empty());
        for path in LIVE_GOAL_PATHS {
            let file = dir.path().join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, "status = \"active\"\n").unwrap();
            assert_eq!(
                live_goal_files(dir.path()),
                vec![format!("live goal file {path} must not exist")]
            );
            std::fs::remove_file(&file).unwrap();
        }
        // Historical records beside the retired path stay permitted.
        std::fs::write(dir.path().join(".adze/goals/archived.toml"), "").unwrap();
        assert!(live_goal_files(dir.path()).is_empty());
    }

    #[test]
    fn test_profile_legacy_goal_root_rejected() {
        let raw = "generation = \"current-v2\"\n[roots]\nproposals=\"docs/proposals\"\nspecs=\"docs/specs\"\nadrs=\"docs/adr\"\nplans=\"plans\"\nartifact_ledger=\".allow/artifacts/doc-artifacts.toml\"\ngoals=\".allow/goals\"\n";
        assert!(!validate_profile(raw).is_empty());
    }

    #[test]
    fn test_parity_detects_missing_and_changed() {
        let legacy = vec![entry("ADZE-SPEC-0001"), entry("ADZE-SPEC-0002")];
        let mut changed = entry("ADZE-SPEC-0001");
        changed.status = "proposed".into();
        let new = vec![changed];
        let errors = validate_parity(&legacy, &new);
        assert_eq!(errors.len(), 2, "{errors:?}");
    }

    #[test]
    fn test_mutable_keys_rejected() {
        let raw = "id=\"x\"\nbranch=\"main\"\n";
        assert_eq!(find_mutable_keys(raw).len(), 1);
    }

    #[test]
    fn test_mutable_key_variants_rejected() {
        // Suffixed / cased spellings carry the same mutable state.
        let raw = "head_sha=\"abc\"\nworker_id=\"w1\"\nBranch=\"main\"\nsession_id=\"s1\"\n";
        assert_eq!(
            find_mutable_keys(raw).len(),
            4,
            "{:?}",
            find_mutable_keys(raw)
        );
    }

    #[test]
    fn test_profile_missing_support_tiers_root_rejected() {
        let raw = "generation = \"current-v2\"\n[roots]\nproposals=\"docs/proposals\"\nspecs=\"docs/specs\"\nadrs=\"docs/adr\"\nplans=\"plans\"\nartifact_ledger=\".allow/artifacts/doc-artifacts.toml\"\n";
        assert!(!validate_profile(raw).is_empty());
    }

    #[test]
    fn test_profile_root_value_pointing_at_goals_rejected() {
        let raw = "generation = \"current-v2\"\n[roots]\nproposals=\"docs/proposals\"\nspecs=\".allow/goals\"\nadrs=\"docs/adr\"\nplans=\"plans\"\nsupport_tiers=\"docs/status/SUPPORT_TIERS.md\"\nartifact_ledger=\".allow/artifacts/doc-artifacts.toml\"\n";
        assert!(!validate_profile(raw).is_empty());
    }
}
