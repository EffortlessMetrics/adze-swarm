//! Normative requirement-block checker (#917).
//!
//! Validates fenced ```toml cargo-allow-requirements blocks inside
//! `docs/specs/ADZE-SPEC-*.md` with parity to the legacy ledger:
//! - schema `1.0`: `[[requirement]]` with exactly `id`, `generation`,
//!   `status`, `statement`, `claim_class`;
//! - qualified ID `ADZE-SPEC-NNNN/<id>` derived from the containing spec,
//!   unique across the repo; local `id` unique within its spec;
//! - the containing spec is registered in legacy `policy/doc-artifacts.toml`
//!   as `kind = "spec"` at the same path (legacy parity, no retirement:
//!   `check-doc-artifacts` remains enforced alongside this check);
//! - `accepted` requirements only in ledger-`accepted`/`implemented` specs;
//! - no mutable Git/PR/worker/session/queue/CI fields anywhere in a block.
//!
//! Requirement status is normative only: it is never implementation,
//! evidence, support-tier, or release state. The external `cargo-allow`
//! current-v2 tool (#916, PR #1312) is not invoked; this is the interim
//! xtask structural proof stacked conceptually on that bootstrap.

use anyhow::{Context, Result};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

use super::{SimpleCheckMode, workspace_root};

const SPECS_DIR: &str = "docs/specs";
const LEGACY_LEDGER_PATH: &str = "policy/doc-artifacts.toml";
const FENCE: &str = "```toml cargo-allow-requirements";
const VALID_STATUSES: &[&str] = &["proposed", "accepted", "deprecated", "superseded"];
const VALID_CLAIM_CLASSES: &[&str] = &[
    "runtime_behavior",
    "compiler_behavior",
    "projection_behavior",
    "extraction_behavior",
    "package_behavior",
    "release_behavior",
];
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
    artifacts: Vec<LedgerEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct LedgerEntry {
    id: String,
    kind: String,
    path: String,
    status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requirement {
    pub qualified_id: String,
    pub id: String,
    pub generation: i64,
    pub status: String,
    pub claim_class: String,
}

pub fn run(mode: &str) -> Result<()> {
    let mode = SimpleCheckMode::parse(mode)?;
    let root = workspace_root()?;
    let ledger_raw = std::fs::read_to_string(root.join(LEGACY_LEDGER_PATH))
        .with_context(|| format!("reading {LEGACY_LEDGER_PATH}"))?;
    let ledger: LedgerFile =
        toml::from_str(&ledger_raw).with_context(|| format!("parsing {LEGACY_LEDGER_PATH}"))?;
    let by_path: BTreeMap<&str, &LedgerEntry> = ledger
        .artifacts
        .iter()
        .map(|a| (a.path.as_str(), a))
        .collect();

    let mut spec_files: Vec<_> = std::fs::read_dir(root.join(SPECS_DIR))
        .with_context(|| format!("reading {SPECS_DIR}"))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("ADZE-SPEC-") && n.ends_with(".md"))
        })
        .collect();
    spec_files.sort();

    let mut errors: Vec<String> = Vec::new();
    let mut all: Vec<Requirement> = Vec::new();
    let mut qualified_seen: BTreeSet<String> = BTreeSet::new();
    for path in &spec_files {
        let rel = path
            .strip_prefix(&root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        let content =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let (reqs, errs) = validate_document(&rel, &content, by_path.get(rel.as_str()).copied());
        errors.extend(errs);
        for r in reqs {
            if !qualified_seen.insert(r.qualified_id.clone()) {
                errors.push(format!(
                    "duplicate qualified requirement ID: {}",
                    r.qualified_id
                ));
            }
            all.push(r);
        }
    }
    if all.is_empty() && errors.is_empty() {
        errors.push("no cargo-allow-requirements blocks found in docs/specs".into());
    }
    println!(
        "requirements: {} requirements across {} spec files, {} errors",
        all.len(),
        spec_files.len(),
        errors.len()
    );
    for r in &all {
        println!(
            "  {} gen={} status={} claim_class={}",
            r.qualified_id, r.generation, r.status, r.claim_class
        );
    }
    for e in &errors {
        eprintln!("  error: {e}");
    }
    if errors.is_empty() {
        println!("requirements: all checks passed");
        Ok(())
    } else if mode == SimpleCheckMode::Advisory {
        eprintln!(
            "requirements: advisory mode reported {} errors",
            errors.len()
        );
        Ok(())
    } else {
        anyhow::bail!("requirements: {} errors found", errors.len())
    }
}

/// Extract the spec ID (`ADZE-SPEC-NNNN`) from a spec relative path.
fn spec_id_from_path(rel: &str) -> Option<String> {
    let stem = rel.rsplit('/').next()?.strip_suffix(".md")?;
    let mut parts = stem.split('-');
    let id = format!("{}-{}-{}", parts.next()?, parts.next()?, parts.next()?);
    let number = id.strip_prefix("ADZE-SPEC-")?;
    // `ADZE-SPEC-NNNN` with exactly four digits; a `-<slug>` suffix is
    // optional, so both `ADZE-SPEC-0003.md` and `ADZE-SPEC-0003-x.md` qualify.
    if number.len() == 4 && number.bytes().all(|b| b.is_ascii_digit()) {
        Some(id)
    } else {
        None
    }
}

fn extract_blocks(content: &str) -> (Vec<String>, Vec<String>) {
    let mut blocks = Vec::new();
    let mut errors = Vec::new();
    let mut current: Option<Vec<String>> = None;
    for line in content.lines() {
        match &mut current {
            None if line.trim() == FENCE => current = Some(Vec::new()),
            Some(buf) if line.trim() == "```" => {
                blocks.push(buf.join("\n"));
                current = None;
            }
            Some(buf) => buf.push(line.to_string()),
            _ => {}
        }
    }
    if current.is_some() {
        errors.push("unterminated cargo-allow-requirements block".into());
    }
    (blocks, errors)
}

fn is_slug(s: &str) -> bool {
    !s.is_empty()
        && s.split('-').all(|seg| {
            !seg.is_empty()
                && seg
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
}

fn is_mutable_key(key: &str) -> bool {
    let normalized = key.to_ascii_lowercase();
    if FORBIDDEN_KEYS.contains(&normalized.as_str()) || normalized.contains("ci_status") {
        return true;
    }
    const STEMS: &[&str] = &[
        "branch", "head", "worktree", "worker", "session", "queue", "progress", "reviewer", "pr",
        "pull", "sha", "commit", "ci",
    ];
    normalized.split(['_', '-']).any(|t| STEMS.contains(&t))
}

fn collect_mutable(value: &toml::Value, prefix: &str, errors: &mut Vec<String>) {
    match value {
        toml::Value::Table(t) => {
            for (k, v) in t {
                let path = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                if is_mutable_key(k) {
                    errors.push(format!("mutable state key forbidden: {path}"));
                }
                collect_mutable(v, &path, errors);
            }
        }
        toml::Value::Array(items) => {
            for i in items {
                collect_mutable(i, prefix, errors);
            }
        }
        _ => {}
    }
}

/// Validate one spec document; returns its requirements and errors.
pub fn validate_document(
    rel: &str,
    content: &str,
    ledger: Option<&LedgerEntry>,
) -> (Vec<Requirement>, Vec<String>) {
    let mut errors = Vec::new();
    let mut reqs = Vec::new();
    let Some(spec_id) = spec_id_from_path(rel) else {
        return (
            reqs,
            vec![format!("{rel}: cannot derive ADZE-SPEC id from path")],
        );
    };
    if !content.lines().next().is_some_and(|l| l.contains(&spec_id)) {
        errors.push(format!("{rel}: heading does not name {spec_id}"));
    }
    let (blocks, extract_errors) = extract_blocks(content);
    errors.extend(extract_errors.iter().map(|e| format!("{rel}: {e}")));
    if blocks.is_empty() {
        return (reqs, errors);
    }
    // Legacy parity applies only to specs carrying normative blocks.
    match ledger {
        None => errors.push(format!(
            "{rel}: spec {spec_id} not registered in {LEGACY_LEDGER_PATH}"
        )),
        Some(entry) => {
            if entry.id != spec_id {
                errors.push(format!("{rel}: ledger id {} != {spec_id}", entry.id));
            }
            if entry.kind != "spec" {
                errors.push(format!("{rel}: ledger kind {} != spec", entry.kind));
            }
        }
    }
    let mut local_seen: BTreeSet<String> = BTreeSet::new();
    for block in &blocks {
        let value: toml::Value = match block.parse() {
            Ok(v) => v,
            Err(e) => {
                errors.push(format!("{rel}: requirement block does not parse: {e}"));
                continue;
            }
        };
        collect_mutable(&value, "", &mut errors);
        let Some(table) = value.as_table() else {
            errors.push(format!("{rel}: requirement block is not a table"));
            continue;
        };
        for key in table.keys() {
            if key != "schema_version" && key != "requirement" {
                errors.push(format!("{rel}: unknown top-level key {key}"));
            }
        }
        if table.get("schema_version").and_then(|v| v.as_str()) != Some("1.0") {
            errors.push(format!("{rel}: schema_version must be \"1.0\""));
        }
        let Some(items) = table.get("requirement").and_then(|v| v.as_array()) else {
            errors.push(format!("{rel}: block has no [[requirement]] entries"));
            continue;
        };
        if items.is_empty() {
            errors.push(format!("{rel}: block has no [[requirement]] entries"));
        }
        for item in items {
            let Some(r) = item.as_table() else {
                errors.push(format!("{rel}: requirement is not a table"));
                continue;
            };
            for key in r.keys() {
                if !["id", "generation", "status", "statement", "claim_class"]
                    .contains(&key.as_str())
                {
                    errors.push(format!("{rel}: unknown requirement key {key}"));
                }
            }
            let id = r.get("id").and_then(|v| v.as_str()).unwrap_or("");
            if !is_slug(id) {
                errors.push(format!(
                    "{rel}: requirement id {id:?} is not a lowercase kebab slug"
                ));
                continue;
            }
            if !local_seen.insert(id.to_string()) {
                errors.push(format!("{rel}: duplicate requirement id {id} in {spec_id}"));
            }
            let generation = r
                .get("generation")
                .and_then(|v| v.as_integer())
                .unwrap_or(0);
            if generation < 1 {
                errors.push(format!("{rel}: requirement {id} generation must be >= 1"));
            }
            let status = r.get("status").and_then(|v| v.as_str()).unwrap_or("");
            if !VALID_STATUSES.contains(&status) {
                errors.push(format!("{rel}: requirement {id} invalid status {status:?}"));
            }
            if status == "accepted"
                && !ledger.is_some_and(|e| e.status == "accepted" || e.status == "implemented")
            {
                errors.push(format!(
                    "{rel}: accepted requirement {id} in non-accepted spec (ledger parity)"
                ));
            }
            let statement = r.get("statement").and_then(|v| v.as_str()).unwrap_or("");
            if statement.trim().is_empty() {
                errors.push(format!("{rel}: requirement {id} has empty statement"));
            }
            let claim_class = r.get("claim_class").and_then(|v| v.as_str()).unwrap_or("");
            if !VALID_CLAIM_CLASSES.contains(&claim_class) {
                errors.push(format!(
                    "{rel}: requirement {id} invalid claim_class {claim_class:?}"
                ));
            }
            reqs.push(Requirement {
                qualified_id: format!("{spec_id}/{id}"),
                id: id.to_string(),
                generation,
                status: status.to_string(),
                claim_class: claim_class.to_string(),
            });
        }
    }
    (reqs, errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ledger(status: &str) -> LedgerEntry {
        LedgerEntry {
            id: "ADZE-SPEC-0003".into(),
            kind: "spec".into(),
            path: "docs/specs/ADZE-SPEC-0003-x.md".into(),
            status: status.into(),
        }
    }
    const REL: &str = "docs/specs/ADZE-SPEC-0003-x.md";
    fn doc(block: &str) -> String {
        format!("# ADZE-SPEC-0003: X\n\n```toml cargo-allow-requirements\n{block}\n```\n")
    }
    fn valid() -> String {
        doc(
            "schema_version = \"1.0\"\n[[requirement]]\nid = \"canonical-document\"\ngeneration = 1\nstatus = \"accepted\"\nstatement = \"AdzeDocument is canonical.\"\nclaim_class = \"runtime_behavior\"",
        )
    }

    #[test]
    fn test_valid_block_qualifies_id() {
        let (reqs, errs) = validate_document(REL, &valid(), Some(&ledger("accepted")));
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].qualified_id, "ADZE-SPEC-0003/canonical-document");
    }

    #[test]
    fn test_no_block_is_not_an_error() {
        let (reqs, errs) = validate_document(REL, "# ADZE-SPEC-0003: X\n", None);
        assert!(reqs.is_empty() && errs.is_empty(), "{errs:?}");
    }

    #[test]
    fn test_mutable_and_unknown_keys_rejected() {
        let bad = doc(
            "schema_version = \"1.0\"\n[[requirement]]\nid = \"x\"\ngeneration = 1\nstatus = \"accepted\"\nstatement = \"S.\"\nclaim_class = \"runtime_behavior\"\nbranch = \"main\"",
        );
        let (_, errs) = validate_document(REL, &bad, Some(&ledger("accepted")));
        assert!(errs.iter().any(|e| e.contains("mutable")), "{errs:?}");
        assert!(
            errs.iter().any(|e| e.contains("unknown requirement key")),
            "{errs:?}"
        );
    }

    #[test]
    fn test_bad_generation_status_claim_and_slug_rejected() {
        let bad = doc(
            "schema_version = \"1.0\"\n[[requirement]]\nid = \"Bad_Slug\"\ngeneration = 0\nstatus = \"done\"\nstatement = \"\"\nclaim_class = \"proof\"",
        );
        let (_, errs) = validate_document(REL, &bad, Some(&ledger("accepted")));
        assert_eq!(errs.len(), 1, "{errs:?}"); // slug fails first, entry skipped
        let bad2 = doc(
            "schema_version = \"1.0\"\n[[requirement]]\nid = \"ok-slug\"\ngeneration = 0\nstatus = \"done\"\nstatement = \"\"\nclaim_class = \"proof\"",
        );
        let (_, errs2) = validate_document(REL, &bad2, Some(&ledger("accepted")));
        assert_eq!(errs2.len(), 4, "{errs2:?}");
    }

    #[test]
    fn test_duplicate_local_id_and_unregistered_parity_rejected() {
        let dup = doc(
            "schema_version = \"1.0\"\n[[requirement]]\nid = \"x\"\ngeneration = 1\nstatus = \"proposed\"\nstatement = \"S.\"\nclaim_class = \"runtime_behavior\"\n[[requirement]]\nid = \"x\"\ngeneration = 1\nstatus = \"proposed\"\nstatement = \"S.\"\nclaim_class = \"runtime_behavior\"",
        );
        let (_, errs) = validate_document(REL, &dup, Some(&ledger("accepted")));
        assert!(
            errs.iter().any(|e| e.contains("duplicate requirement id")),
            "{errs:?}"
        );
        let (_, errs2) = validate_document(REL, &valid(), None);
        assert!(
            errs2.iter().any(|e| e.contains("not registered")),
            "{errs2:?}"
        );
    }

    #[test]
    fn test_accepted_requirement_requires_accepted_ledger_spec() {
        let (_, errs) = validate_document(REL, &valid(), Some(&ledger("proposed")));
        assert!(
            errs.iter().any(|e| e.contains("non-accepted spec")),
            "{errs:?}"
        );
    }

    #[test]
    fn test_spec_id_requires_four_digits_and_allows_bare_filename() {
        assert_eq!(
            spec_id_from_path("docs/specs/ADZE-SPEC-0003.md").as_deref(),
            Some("ADZE-SPEC-0003")
        );
        assert_eq!(spec_id_from_path(REL).as_deref(), Some("ADZE-SPEC-0003"));
        assert_eq!(spec_id_from_path("docs/specs/ADZE-SPEC-foo-x.md"), None);
        assert_eq!(spec_id_from_path("docs/specs/ADZE-SPEC-003-x.md"), None);
        assert_eq!(spec_id_from_path("docs/specs/ADZE-SPEC-00033-x.md"), None);
        let (reqs, errs) = validate_document(
            "docs/specs/ADZE-SPEC-0003.md",
            &valid().replace(REL, "ADZE-SPEC-0003.md"),
            Some(&ledger("accepted")),
        );
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(reqs[0].qualified_id, "ADZE-SPEC-0003/canonical-document");
    }

    #[test]
    fn test_mutable_pr_and_commit_keys_rejected() {
        for key in ["pr_number", "commit_sha", "pull_request", "ci"] {
            let bad = doc(&format!(
                "schema_version = \"1.0\"\n[[requirement]]\nid = \"x\"\ngeneration = 1\nstatus = \"proposed\"\nstatement = \"S.\"\nclaim_class = \"runtime_behavior\"\n{key} = \"v\""
            ));
            let (_, errs) = validate_document(REL, &bad, Some(&ledger("accepted")));
            assert!(
                errs.iter().any(|e| e.contains("mutable")),
                "{key}: {errs:?}"
            );
        }
    }

    #[test]
    fn test_unterminated_block_rejected() {
        let bad =
            "# ADZE-SPEC-0003: X\n\n```toml cargo-allow-requirements\nschema_version = \"1.0\"\n";
        let (_, errs) = validate_document(REL, bad, Some(&ledger("accepted")));
        assert!(errs.iter().any(|e| e.contains("unterminated")), "{errs:?}");
    }
}
