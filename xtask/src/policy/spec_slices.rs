//! Concurrent PR-local implementation slices (#918).
//!
//! Validates `.allow/spec-system/slices/*.toml` (schema 2.0) without the
//! pinned cargo-allow binary, which remains the #916 follow-up: slices carry
//! scope/requirements/claims only, never mutable Git/session/progress state;
//! `owned_seams` must not overlap across slices (shared seams are explicit);
//! current evidence requires a receipt reference; support cannot move unless
//! implementation and evidence are both closed.

use anyhow::{Context, Result};
use serde::Deserialize;

use super::{SimpleCheckMode, workspace_root};

pub const SLICES_DIR: &str = ".allow/spec-system/slices";

const FORBIDDEN_KEYS: &[&str] = &[
    "branch",
    "head",
    "base",
    "worktree",
    "worker",
    "agent",
    "session",
    "reviewer",
    "assignee",
    "queue",
    "progress",
    "ci",
    "ci_status",
];

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Slice {
    pub schema_version: String,
    pub id: String,
    pub generation: u64,
    pub source_issue: String,
    pub design_reference: String,
    pub change_class: String,
    pub claim_boundary: String,
    #[serde(default)]
    pub non_goals: Vec<String>,
    #[serde(default)]
    pub return_conditions: Vec<String>,
    #[serde(default)]
    pub owned_seams: Vec<String>,
    #[serde(default)]
    pub shared_seams: Vec<String>,
    #[serde(default)]
    pub forbidden_seams: Vec<String>,
    #[serde(default)]
    pub requirement_delta: Vec<RequirementDelta>,
    pub implementation_claim: Claim,
    pub evidence: Evidence,
    pub support_claim: SupportClaim,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct RequirementDelta {
    pub requirement_id: String,
    pub requirement_generation: u64,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Claim {
    pub status: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Evidence {
    pub state: String,
    #[serde(default)]
    pub receipt_ref: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct SupportClaim {
    pub state: String,
}

pub fn run(mode: &str) -> Result<()> {
    let mode = SimpleCheckMode::parse(mode)?;
    let root = workspace_root()?;
    let dir = root.join(SLICES_DIR);
    let mut slices: Vec<(String, Slice, String)> = Vec::new();
    let mut errors = Vec::new();
    let mut entries: Vec<_> = std::fs::read_dir(&dir)
        .with_context(|| format!("reading {SLICES_DIR}"))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .filter(|p| {
            !p.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .starts_with('_')
        })
        .collect();
    entries.sort();
    for path in entries {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let raw = std::fs::read_to_string(&path).with_context(|| format!("reading {name}"))?;
        match toml::from_str::<Slice>(&raw) {
            Ok(s) => slices.push((name, s, raw)),
            Err(e) => errors.push(format!("{name}: slice does not parse: {e}")),
        }
    }
    let specs_dir = root.join("docs/specs");
    let parsed: Vec<Slice> = slices.iter().map(|(_, s, _)| s.clone()).collect();
    errors.extend(validate_slices(&parsed, &|spec: &str| {
        std::fs::read_dir(&specs_dir).is_ok_and(|mut rd| {
            rd.any(|e| e.is_ok_and(|e| e.file_name().to_string_lossy().starts_with(spec)))
        })
    }));
    for (name, _, raw) in &slices {
        errors.extend(
            find_mutable_keys(raw)
                .into_iter()
                .map(|k| format!("{name}: forbidden mutable-state key `{k}` in slice")),
        );
    }
    println!(
        "spec-slices: {} slices, {} errors",
        slices.len(),
        errors.len()
    );
    for e in &errors {
        eprintln!("  error: {e}");
    }
    if errors.is_empty() {
        println!("spec-slices: all checks passed");
        Ok(())
    } else if mode == SimpleCheckMode::Advisory {
        Ok(())
    } else {
        anyhow::bail!("spec-slices: {} errors found", errors.len())
    }
}

fn find_mutable_keys(raw: &str) -> Vec<String> {
    let mut found = Vec::new();
    if let Ok(value) = raw.parse::<toml::Value>() {
        collect_keys(&value, &mut found);
    }
    found.sort();
    found.dedup();
    found
}

fn collect_keys(value: &toml::Value, found: &mut Vec<String>) {
    match value {
        toml::Value::Table(t) => {
            for (k, v) in t {
                let norm = k.to_ascii_lowercase();
                if norm
                    .split(['_', '-'])
                    .any(|seg| FORBIDDEN_KEYS.contains(&seg))
                {
                    found.push(k.clone());
                }
                collect_keys(v, found);
            }
        }
        toml::Value::Array(items) => {
            for v in items {
                collect_keys(v, found);
            }
        }
        _ => {}
    }
}

fn seams_overlap(a: &str, b: &str) -> bool {
    a == b
        || a.strip_prefix(b).is_some_and(|r| r.starts_with('/'))
        || b.strip_prefix(a).is_some_and(|r| r.starts_with('/'))
}

/// Pure validation over parsed slices; `spec_exists` resolves `ADZE-SPEC-NNNN`.
pub fn validate_slices(slices: &[Slice], spec_exists: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut errors = Vec::new();
    for s in slices {
        if s.schema_version != "2.0" {
            errors.push(format!(
                "{}: schema_version must be \"2.0\", got {:?}",
                s.id, s.schema_version
            ));
        }
        if !s.id.starts_with("adze.slice.") || !s.id.ends_with(".v1") {
            errors.push(format!(
                "{}: id must look like adze.slice.<issue>.<slug>.v1",
                s.id
            ));
        }
        if s.generation == 0 {
            errors.push(format!("{}: generation must be >= 1", s.id));
        }
        if !s.source_issue.starts_with("issue:") {
            errors.push(format!("{}: source_issue must be issue:<number>", s.id));
        }
        if s.claim_boundary.trim().is_empty() {
            errors.push(format!("{}: claim_boundary must not be empty", s.id));
        }
        let spec = s.design_reference.split('#').next().unwrap_or("");
        if !spec.starts_with("ADZE-SPEC-") || !spec_exists(spec) {
            errors.push(format!(
                "{}: design_reference spec {spec:?} does not resolve to a docs/specs artifact",
                s.id
            ));
        }
        for d in &s.requirement_delta {
            if d.requirement_generation == 0 {
                errors.push(format!(
                    "{}: requirement {} generation must be >= 1",
                    s.id, d.requirement_id
                ));
            }
            let rspec = d.requirement_id.split('#').next().unwrap_or("");
            if !rspec.starts_with("ADZE-SPEC-") || !spec_exists(rspec) {
                errors.push(format!(
                    "{}: requirement {} spec does not resolve",
                    s.id, d.requirement_id
                ));
            }
        }
        if s.requirement_delta.is_empty() {
            errors.push(format!(
                "{}: at least one requirement_delta is required",
                s.id
            ));
        }
        if !matches!(
            s.implementation_claim.status.as_str(),
            "outstanding" | "in_progress" | "implemented"
        ) {
            errors.push(format!(
                "{}: unknown implementation_claim.status {:?}",
                s.id, s.implementation_claim.status
            ));
        }
        if !matches!(s.evidence.state.as_str(), "outstanding" | "current") {
            errors.push(format!(
                "{}: unknown evidence.state {:?}",
                s.id, s.evidence.state
            ));
        }
        if s.evidence.state == "current"
            && s.evidence
                .receipt_ref
                .as_deref()
                .is_none_or(|r| r.trim().is_empty())
        {
            errors.push(format!(
                "{}: evidence.state=current requires a non-empty evidence.receipt_ref accepted by the receipt contract",
                s.id
            ));
        }
        if !matches!(s.support_claim.state.as_str(), "unchanged" | "promoted") {
            errors.push(format!(
                "{}: unknown support_claim.state {:?}",
                s.id, s.support_claim.state
            ));
        }
        if s.support_claim.state == "promoted"
            && !(s.implementation_claim.status == "implemented" && s.evidence.state == "current")
        {
            errors.push(format!(
                "{}: support_claim.state=promoted requires implementation_claim=implemented and evidence=current",
                s.id
            ));
        }
        for seam in s.owned_seams.iter().filter(|o| s.shared_seams.contains(o)) {
            errors.push(format!(
                "{}: seam {seam} is listed as both owned and shared",
                s.id
            ));
        }
    }
    for (i, a) in slices.iter().enumerate() {
        for b in &slices[i + 1..] {
            if a.id == b.id {
                errors.push(format!("duplicate slice id {}", a.id));
            }
            for oa in &a.owned_seams {
                for ob in &b.owned_seams {
                    if seams_overlap(oa, ob) {
                        errors.push(format!(
                            "owned_seams conflict: {} and {} both own {oa} (overlapping {ob}); move the seam to shared_seams with coordination or split ownership",
                            a.id, b.id
                        ));
                    }
                }
            }
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slice(id: &str, owned: &[&str]) -> Slice {
        Slice {
            schema_version: "2.0".into(),
            id: id.into(),
            generation: 1,
            source_issue: "issue:918".into(),
            design_reference: "ADZE-SPEC-0010#generated-language-identity".into(),
            change_class: "runtime_behavior_change".into(),
            claim_boundary: "scope only".into(),
            non_goals: vec![],
            return_conditions: vec![],
            owned_seams: owned.iter().map(|s| s.to_string()).collect(),
            shared_seams: vec![
                "docs/specs/ADZE-SPEC-0010-language-metadata-and-node-types.md".into(),
            ],
            forbidden_seams: vec!["docs/status/SUPPORT_TIERS.md".into()],
            requirement_delta: vec![RequirementDelta {
                requirement_id: "ADZE-SPEC-0010#generated-language-identity".into(),
                requirement_generation: 1,
            }],
            implementation_claim: Claim {
                status: "outstanding".into(),
            },
            evidence: Evidence {
                state: "outstanding".into(),
                receipt_ref: None,
            },
            support_claim: SupportClaim {
                state: "unchanged".into(),
            },
        }
    }

    #[test]
    fn test_two_nonoverlapping_slices_share_requirement_ok() {
        let a = slice("adze.slice.918.lexer.v1", &["glr-core/src/ts_lexer.rs"]);
        let b = slice(
            "adze.slice.918.start.v1",
            &["glr-core/src/grammar_start.rs"],
        );
        assert!(validate_slices(&[a, b], &|_| true).is_empty());
    }

    #[test]
    fn test_owned_overlap_is_actionable() {
        let a = slice("adze.slice.918.lexer.v1", &["glr-core/src/ts_lexer.rs"]);
        let b = slice("adze.slice.999.other.v1", &["glr-core/src/ts_lexer.rs"]);
        let errs = validate_slices(&[a, b], &|_| true);
        assert!(
            errs.iter()
                .any(|e| e.contains("owned_seams") && e.contains("ts_lexer")),
            "{errs:?}"
        );
    }

    #[test]
    fn test_mutable_key_rejected() {
        assert!(find_mutable_keys("branch_name = \"x\"\n").contains(&"branch_name".to_string()));
        assert!(find_mutable_keys("title = \"x\"\n").is_empty());
    }

    #[test]
    fn test_current_evidence_requires_receipt() {
        let mut a = slice("adze.slice.918.lexer.v1", &["glr-core/src/ts_lexer.rs"]);
        a.evidence.state = "current".into();
        assert!(!validate_slices(&[a], &|_| true).is_empty());
    }

    #[test]
    fn test_support_promotion_requires_closure() {
        let mut a = slice("adze.slice.918.lexer.v1", &["glr-core/src/ts_lexer.rs"]);
        a.support_claim.state = "promoted".into();
        assert!(!validate_slices(&[a], &|_| true).is_empty());
    }

    #[test]
    fn test_unknown_spec_rejected() {
        let a = slice("adze.slice.918.lexer.v1", &["glr-core/src/ts_lexer.rs"]);
        assert!(!validate_slices(&[a], &|_| false).is_empty());
    }
}
