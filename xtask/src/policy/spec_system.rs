//! Current-v2 spec-system bootstrap parity checker (#916).
//!
//! Validates the cargo-allow current-v2 bootstrap under `.allow/` against the
//! legacy `policy/doc-artifacts.toml` registry without replacing it:
//! - `.allow/profiles/spec-system.toml` declares `generation = "current-v2"`;
//! - no live goal root, `active_goal_required`, or `.allow/goals/active.toml`;
//! - `.allow/artifacts/doc-artifacts.toml` preserves every legacy artifact
//!   identity (id/kind/path/status/owner) exactly;
//! - artifact paths exist and no mutable Git/session/CI state is stored.
//!
//! Legacy `check-doc-artifacts` and `check-active-goal` remain enforced until
//! #920 retires them after cargo-allow parity (#919).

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

    if root.join(".allow/goals/active.toml").exists() {
        errors.push("live goal file .allow/goals/active.toml must not exist".into());
    }

    let legacy: LedgerFile = toml::from_str(
        &std::fs::read_to_string(root.join(LEGACY_LEDGER_PATH))
            .with_context(|| format!("reading {LEGACY_LEDGER_PATH}"))?,
    )
    .with_context(|| format!("parsing {LEGACY_LEDGER_PATH}"))?;
    let new_raw = std::fs::read_to_string(root.join(NEW_LEDGER_PATH))
        .with_context(|| format!("reading {NEW_LEDGER_PATH}"))?;
    let new: LedgerFile =
        toml::from_str(&new_raw).with_context(|| format!("parsing {NEW_LEDGER_PATH}"))?;
    errors.extend(validate_parity(&legacy.artifacts, &new.artifacts));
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
        for required in ["proposals", "specs", "adrs", "plans", "artifact_ledger"] {
            if !roots.contains_key(required) {
                errors.push(format!("profile roots missing {required}"));
            }
        }
    } else {
        errors.push("profile missing [roots]".into());
    }
    if value.to_string().contains("active_goal_required = true") {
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
                if FORBIDDEN_KEYS.contains(&key.as_str()) {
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
        let raw = "generation = \"current-v2\"\n[roots]\nproposals=\"docs/proposals\"\nspecs=\"docs/specs\"\nadrs=\"docs/adr\"\nplans=\"plans\"\nartifact_ledger=\".allow/artifacts/doc-artifacts.toml\"\n";
        assert!(validate_profile(raw).is_empty());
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
}
