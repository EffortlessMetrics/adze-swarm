//! Semantic no-panic checker.
//!
//! Walks every `*.rs` file under the workspace root, parses it with `syn`,
//! and records every panic-family call shape together with its enclosing
//! container (function / impl / module path). A receipt requires exactly
//! one match on path, family, kind, container, callee and the receiver and
//! call fingerprints. Line and column are for locating a finding only.
//!
//! ## Supported syntactic shapes (honest coverage)
//!
//! | family | syntax detected |
//! |---|---|
//! | `unwrap` | `recv.unwrap()` outside `Result`-returning fns; qualified `Option::unwrap(x)` |
//! | `unwrap_in_result` | `recv.unwrap()` in a function or closure with an explicit return type mentioning `Result` |
//! | `expect` | `recv.expect(..)` and qualified `Result::expect(..)` |
//! | `panic_macro`, `todo`, `unimplemented`, `unreachable` | macro calls, matched by last path segment |
//! | `indexing` | `base[expr]` with a non-range index |
//! | `string_slice` | `base[start..end]` (range index: `str` byte slicing, panics off-boundary) |
//! | `get_unwrap` | `map.get(k).unwrap()` (fused pair; still panics when the key is absent) |
//!
//! Method/qualified detection is name-based (`syn` has no type info).
//! Deliberately NOT covered: `assert!` oracles, `unsafe` code, integer
//! overflow, resource exhaustion, dependency panics.
//!
//! ## Known false-positive class: `serde_json::Value` indexing (documented, not repaired)
//!
//! `value["missing"]` on a `serde_json::Value` never panics (missing keys
//! yield `Null`), but the scanner still reports every `[]` as `indexing`
//! because it cannot resolve types. Do not special-case this in code;
//! classify such findings explicitly (e.g. `external_contract` naming
//! `serde_json::Value` semantics).
//!
//! ## Production scope
//!
//! Scope is derived mechanically from `policy/package-boundary.toml`:
//! packages with `category = "published"` AND `production_use = true`
//! contribute their `path` as a directory prefix. Each scanned file is tagged
//! `production`, `test_only` (under `tests/`, `benches/`, `examples/`, or a
//! `tests.rs` / `*_test.rs` / `*_tests.rs` file inside a production prefix),
//! or `out_of_scope` (dev-only packages). Test-only findings stay visible
//! under their own scope and are never counted in the production denominator.
//! In production files, items gated on `cfg(test)` and their descendants
//! contribute test-only findings. The file denominator stays path-based.
//!
//! ## Exit-mode contract (blocking-allowlist does NOT enforce freshness)
//!
//! | mode | unallowlisted | stale entries | expired or overlong entries | unreadable/unparseable | empty production denominator |
//! |---|---|---|---|---|
//! | `advisory` | report | report | report | FAIL (hard) | FAIL (hard) |
//! | `blocking-allowlist` | FAIL | report only | report only | FAIL (hard) | FAIL (hard) |
//! | `blocking-strict` | FAIL | FAIL | FAIL | FAIL (hard) | FAIL (hard) |
//! | `blocking-ceiling` | FAIL above the audited production ceiling | FAIL | FAIL | FAIL (hard) | FAIL (hard) |
//!
//! Scan-integrity failures (directory-traversal errors, unreadable or
//! unparseable inputs, an empty production denominator) fail in every mode
//! so a broken scan can never report a successful complete scan. Proposal
//! generation applies the same integrity checks before writing a proposal;
//! it never adopts exceptions.
//!
//! ## Production debt ceiling (`blocking-ceiling`)
//!
//! The selected production baseline is `policy/no-panic-production-ceiling.toml`
//! — a reviewed, generated record of the unreceipted production findings that
//! existed at an exact audited source head. It is a **debt ceiling, not an
//! authorization**: no finding is approved, and the file carries the policy
//! owner and a required review expiry.
//!
//! The ceiling mode compares the current unreceipted production findings per
//! `(path, family)` against that record and fails when a pair exceeds its
//! recorded count. Reductions are allowed and reported so burn-down work does
//! not require ledger churn; increases require either a repair or a reviewed
//! allowlist receipt. Because the record counts pairs rather than identities,
//! a same-count swap inside one file and family is not distinguishable
//! statically — the mode proves "production panic-family debt did not grow",
//! not "the exact call sites are unchanged".

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use syn::spanned::Spanned as _;

use super::{ensure_report_dir, workspace_root};

/// Operating mode for the no-panic check.
///
/// Deliberately local to this module (rather than the shared `policy::Mode`)
/// because `blocking-ceiling` is specific to panic-family debt. The other
/// policy checks keep the shared three-mode contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckMode {
    /// Report findings; fail only on scan-integrity errors.
    Advisory,
    /// Fail on unallowlisted findings; report stale/expired receipts.
    BlockingAllowlist,
    /// Fail on unallowlisted, stale, or expired findings/receipts.
    BlockingStrict,
    /// Fail when unreceipted production debt exceeds the audited ceiling,
    /// and on stale or expired receipts. Test-only debt stays advisory.
    BlockingCeiling,
}

impl CheckMode {
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "advisory" => Ok(CheckMode::Advisory),
            "blocking-allowlist" => Ok(CheckMode::BlockingAllowlist),
            "blocking-strict" => Ok(CheckMode::BlockingStrict),
            "blocking-ceiling" => Ok(CheckMode::BlockingCeiling),
            other => anyhow::bail!(
                "unknown no-panic mode: {other} (expected advisory|blocking-allowlist|blocking-strict|blocking-ceiling)"
            ),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            CheckMode::Advisory => "advisory",
            CheckMode::BlockingAllowlist => "blocking-allowlist",
            CheckMode::BlockingStrict => "blocking-strict",
            CheckMode::BlockingCeiling => "blocking-ceiling",
        }
    }

    fn uses_ceiling(self) -> bool {
        matches!(self, CheckMode::BlockingCeiling)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Family {
    Unwrap,
    Expect,
    PanicMacro,
    Todo,
    Unimplemented,
    Unreachable,
    Indexing,
    StringSlice,
    GetUnwrap,
    UnwrapInResult,
}

impl Family {
    fn as_str(self) -> &'static str {
        match self {
            Family::Unwrap => "unwrap",
            Family::Expect => "expect",
            Family::PanicMacro => "panic_macro",
            Family::Todo => "todo",
            Family::Unimplemented => "unimplemented",
            Family::Unreachable => "unreachable",
            Family::Indexing => "indexing",
            Family::StringSlice => "string_slice",
            Family::GetUnwrap => "get_unwrap",
            Family::UnwrapInResult => "unwrap_in_result",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Selector {
    pub kind: String,
    pub container: String,
    pub callee: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub receiver_fingerprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub call_fingerprint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LastSeen {
    pub line: usize,
    pub column: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub path: String,
    pub family: Family,
    pub selector: Selector,
    /// If set, the selector is ambiguous in this file and cannot be receipted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selector_occurrences: Option<usize>,
    pub last_seen: LastSeen,
    /// `production` | `test_only` | `out_of_scope` (see module docs).
    pub scope: String,
}

#[derive(Debug, Default, Deserialize)]
#[allow(dead_code)]
struct AllowlistFile {
    #[serde(default)]
    schema_version: Option<String>,
    #[serde(default, rename = "allow")]
    entries: Vec<AllowEntry>,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
pub struct AllowEntry {
    pub id: String,
    pub path: String,
    pub family: Family,
    pub classification: String,
    pub owner: String,
    pub explanation: String,
    pub expires: String,
    pub selector: Selector,
    #[serde(default)]
    pub last_seen: Option<LastSeen>,
}

#[derive(Debug, Default, Serialize)]
pub struct CheckReport {
    pub mode: String,
    pub total_findings: usize,
    pub allowlist_size: usize,
    pub matched: usize,
    pub unallowlisted: Vec<Finding>,
    pub stale_entries: Vec<String>,
    pub expired_entries: Vec<ExpiredEntry>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub overlong_entries: Vec<OverlongEntry>,
    /// Candidate `.rs` files discovered (outside hard-ignored dirs).
    pub selected_files: usize,
    /// Candidates successfully read and parsed.
    pub scanned_files: usize,
    /// Scanned files outside the production denominator (`test_only` + `out_of_scope`).
    pub excluded_files: usize,
    /// Read, parse and traversal errors, including missing production roots.
    pub failed_files: usize,
    /// Per-file failure detail. Non-empty fails every mode (hard).
    pub failed_details: Vec<FailedFile>,
    /// Scanned files in production scope. Zero fails every mode (hard).
    pub production_files: usize,
    pub production_findings: usize,
    pub test_only_findings: usize,
    pub out_of_scope_findings: usize,
    /// Present only in `blocking-ceiling` mode: the audited production debt
    /// ceiling and the comparison against it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ceiling: Option<CeilingReport>,
    /// Present only when the ceiling mode could not evaluate the ledger
    /// (missing, malformed, inconsistent, or past review). Hard failure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ceiling_error: Option<String>,
}

/// One `(path, family)` pair whose observed count exceeds the audited ceiling.
#[derive(Debug, Clone, Serialize)]
pub struct CeilingBreach {
    pub path: String,
    pub family: String,
    pub ceiling: usize,
    pub observed: usize,
    /// Current findings in this file/family, for review. The ceiling cannot
    /// distinguish a newly added call from an identical pre-existing one, so
    /// these are candidates, not proven additions.
    pub candidates: Vec<Finding>,
}

/// Audited production debt ceiling compared against the current scan.
#[derive(Debug, Clone, Serialize)]
pub struct CeilingReport {
    pub ledger_path: String,
    pub audited_at: String,
    pub audited_head: String,
    pub expires: String,
    pub ceiling_total: usize,
    pub observed_total: usize,
    /// Pairs where the current count is below the ceiling (burn-down).
    pub reductions: usize,
    pub over_ceiling: Vec<CeilingBreach>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FailedFile {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExpiredEntry {
    pub id: String,
    pub expires: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct OverlongEntry {
    pub id: String,
    pub expires: String,
    pub latest: String,
}

pub fn run_check(mode: CheckMode) -> Result<()> {
    let root = workspace_root()?;
    let report_dir = ensure_report_dir(&root)?;
    let allowlist = load_allowlist(&root)?;
    let prefixes = production_prefixes(&root)?;

    let (findings, stats) = scan_workspace(&root, &prefixes)?;
    let mut report = CheckReport {
        mode: mode.as_str().to_string(),
        total_findings: findings.len(),
        allowlist_size: allowlist.entries.len(),
        selected_files: stats.selected,
        scanned_files: stats.scanned,
        excluded_files: stats.excluded,
        failed_files: stats.failed.len(),
        failed_details: stats.failed,
        production_files: stats.production_files,
        ..Default::default()
    };
    for finding in &findings {
        match finding.scope.as_str() {
            "production" => report.production_findings += 1,
            "test_only" => report.test_only_findings += 1,
            _ => report.out_of_scope_findings += 1,
        }
    }

    let mut matched_ids: BTreeSet<String> = BTreeSet::new();
    for finding in &findings {
        if let Some(entry) = allowlist.match_finding(finding) {
            matched_ids.insert(entry.id.clone());
            report.matched += 1;
        } else {
            report.unallowlisted.push(finding.clone());
        }
    }

    let today = utc_today();
    for entry in &allowlist.entries {
        if !matched_ids.contains(&entry.id) {
            report.stale_entries.push(entry.id.clone());
        }
        if is_expired_on(&entry.expires, today) {
            report.expired_entries.push(ExpiredEntry {
                id: entry.id.clone(),
                expires: entry.expires.clone(),
            });
        } else if let Some(latest) = exceeded_window(&entry.classification, &entry.expires, today) {
            report.overlong_entries.push(OverlongEntry {
                id: entry.id.clone(),
                expires: entry.expires.clone(),
                latest: latest.to_string(),
            });
        }
    }

    // The ceiling mode is the only mode that consumes the audited production
    // baseline. A missing or inconsistent ledger must fail closed, and the
    // report is still written so a CI failure carries a receipt.
    if mode.uses_ceiling() {
        match evaluate_ceiling(&root, &report.unallowlisted) {
            Ok(ceiling) => report.ceiling = Some(ceiling),
            Err(err) => report.ceiling_error = Some(format!("{err:#}")),
        }
    }

    write_reports(&report_dir, &report, &findings)?;
    print_summary(&report);

    // Scan-integrity failures are hard in every mode (see module docs): a
    // broken scan must never report a successful complete scan (#867).
    ensure_scan_integrity(&report.failed_details, report.production_files)?;

    if let Some(err) = &report.ceiling_error {
        anyhow::bail!("no-panic ceiling check failed: {err}");
    }

    match mode {
        CheckMode::Advisory => Ok(()),
        // blocking-allowlist enforces allowlist coverage ONLY. Stale and
        // expired entries are reported (stale_entries/expired_entries) but
        // do not fail this mode; use blocking-strict for freshness.
        CheckMode::BlockingAllowlist => {
            if !report.unallowlisted.is_empty() {
                anyhow::bail!(
                    "no-panic check failed: {} unallowlisted findings",
                    report.unallowlisted.len()
                );
            }
            Ok(())
        }
        CheckMode::BlockingStrict => {
            let bad = report.unallowlisted.len()
                + report.stale_entries.len()
                + report.expired_entries.len()
                + report.overlong_entries.len();
            if bad > 0 {
                anyhow::bail!(
                    "no-panic check failed: {} unallowlisted, {} stale, {} expired, {} beyond review window",
                    report.unallowlisted.len(),
                    report.stale_entries.len(),
                    report.expired_entries.len(),
                    report.overlong_entries.len()
                );
            }
            Ok(())
        }
        // blocking-ceiling admits the audited production debt and fails on
        // any increase plus any stale or expired receipt. Test-only and
        // out-of-scope findings stay advisory.
        CheckMode::BlockingCeiling => {
            let Some(ceiling) = report.ceiling.as_ref() else {
                anyhow::bail!(
                    "no-panic ceiling check failed: {}",
                    report
                        .ceiling_error
                        .as_deref()
                        .unwrap_or("ceiling was not evaluated")
                );
            };
            if !ceiling.over_ceiling.is_empty() {
                println!("  production debt increase vs audited ceiling:");
                for breach in &ceiling.over_ceiling {
                    println!(
                        "    {} [{}]: {} -> {}",
                        breach.path, breach.family, breach.ceiling, breach.observed
                    );
                    for candidate in breach.candidates.iter().take(5) {
                        println!(
                            "      candidate line {}: {} ({})",
                            candidate.last_seen.line,
                            candidate.selector.callee,
                            candidate.selector.container
                        );
                    }
                }
            }
            if !ceiling.over_ceiling.is_empty()
                || !report.stale_entries.is_empty()
                || !report.expired_entries.is_empty()
                || !report.overlong_entries.is_empty()
            {
                anyhow::bail!(
                    "no-panic check failed: {} production file/family pair(s) above the audited ceiling, {} stale receipt(s), {} expired receipt(s), {} beyond review window. Repair the finding or add a reviewed allowlist receipt. Regenerate {} only for a reviewed change in debt.",
                    ceiling.over_ceiling.len(),
                    report.stale_entries.len(),
                    report.expired_entries.len(),
                    report.overlong_entries.len(),
                    ceiling.ledger_path
                );
            }
            Ok(())
        }
    }
}

fn ensure_scan_integrity(failed: &[FailedFile], production_files: usize) -> Result<()> {
    if !failed.is_empty() {
        anyhow::bail!(
            "no-panic scan failed: {} unreadable/unparseable input(s) or missing production root(s): {}",
            failed.len(),
            failed
                .iter()
                .map(|file| format!("{}: {}", file.path, file.reason))
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
    if production_files == 0 {
        anyhow::bail!(
            "no-panic scan failed: empty production denominator (no scanned production-scope files)"
        );
    }
    Ok(())
}

// ---------- executed panic sites ----------

/// One distinct panic location reported by an executed run, linked to the
/// static ledgers.
#[derive(Debug, Serialize)]
struct PanicSite {
    path: String,
    line: usize,
    column: usize,
    /// How many panic reports in the log named this location.
    occurrences: usize,
    /// `production` | `test_only` | `out_of_scope` | `external` | `unknown`.
    scope: String,
    /// `receipted` | `ceiling_debt` | `advisory` | `unscanned_family` |
    /// `ambiguous_location` | `external` | `unresolved_source`.
    ledger: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    receipt: Option<String>,
    /// Scanner findings at this exact caller location.
    findings: Vec<Finding>,
}

#[derive(Debug, Serialize)]
struct PanicSiteReport {
    log: String,
    panic_reports: usize,
    malformed_reports: usize,
    production_sites: usize,
    unresolved_sites: usize,
    sites: Vec<PanicSite>,
}

/// Extract a location from Rust's current or older quoted panic header.
fn panic_location(rest: &str) -> Option<(&str, usize, usize)> {
    let rest = rest.trim_end();
    let location = if rest.starts_with('\'') {
        rest.rsplit_once("', ")?.1
    } else {
        rest.strip_suffix(':').unwrap_or(rest)
    };
    let mut parts = location.rsplitn(3, ':');
    let column = parts.next()?.parse().ok()?;
    let line = parts.next()?.parse().ok()?;
    let path = parts.next()?;
    (!path.is_empty()).then_some((path, line, column))
}

/// rustc's caller locations use display columns. proc_macro2 spans use
/// character offsets. Keep the original scanner coordinates in findings.
fn display_width(chars: impl Iterator<Item = char>) -> usize {
    use unicode_width::UnicodeWidthChar;
    chars
        .map(|ch| match ch {
            '\t' => 4,
            _ => ch.width().unwrap_or(1),
        })
        .sum()
}

fn is_absolute_source(path: &str) -> bool {
    let bytes = path.as_bytes();
    path.starts_with('/') || (bytes.len() > 2 && bytes[1] == b':' && bytes[2] == b'/')
}

/// Whether an absolute path names the Rust toolchain or a fetched dependency.
/// Any other absolute path may be this repository at another checkout root,
/// so it must not be waved through as external.
fn is_toolchain_or_dependency(path: &str) -> bool {
    fn revision(value: &str) -> bool {
        (7..=40).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_hexdigit())
    }
    if let Some(rest) = path.strip_prefix("/rustc/")
        && let Some((rev, source)) = rest.split_once('/')
        && revision(rev)
        && source.starts_with("library/")
    {
        return true;
    }
    if path.contains("/lib/rustlib/src/rust/library/") {
        return true;
    }
    let cargo_home = std::env::var_os("CARGO_HOME").map(|home| {
        format!(
            "{}/",
            home.to_string_lossy()
                .replace('\\', "/")
                .trim_end_matches('/')
        )
    });
    let Some(tail) = path
        .rsplit_once("/.cargo/")
        .map(|(_, rest)| rest)
        .or_else(|| cargo_home.as_ref().and_then(|home| path.strip_prefix(home)))
    else {
        return false;
    };
    let parts = tail.split('/').collect::<Vec<_>>();
    match parts.as_slice() {
        ["registry", "src", index, package, _, ..] => {
            !index.is_empty()
                && package.split('-').skip(1).any(|suffix| {
                    suffix.split_once('.').is_some_and(|(major, rest)| {
                        major.parse::<u64>().is_ok()
                            && rest.starts_with(|ch: char| ch.is_ascii_digit())
                    })
                })
        }
        ["git", "checkouts", repository, rev, _, ..] => {
            revision(rev)
                && repository
                    .rsplit_once('-')
                    .is_some_and(|(_, hash)| revision(hash))
        }
        _ => false,
    }
}

/// Link panic locations from an executed run (a replay or test log) to the
/// no-panic ledgers. A static ceiling records debt; a location in this
/// report is debt that actually fired. Any site in published production
/// code fails, receipted or not, and so does a site this checkout cannot
/// resolve. A log without panic reports proves nothing about the run.
pub fn run_classify_log(log: &Path) -> Result<()> {
    let root = workspace_root()?;
    let report_dir = ensure_report_dir(&root)?;
    let json_path = report_dir.join("no-panic-sites.json");
    // Preserve the input on an output collision. No early return on
    // a failed input lookup may leave a separate previous success.
    if log == json_path
        || same_file::is_same_file(log, &json_path).unwrap_or(false)
        || matches!((log.canonicalize(), json_path.canonicalize()), (Ok(a), Ok(b)) if a == b)
    {
        anyhow::bail!("Use a separate input log and output report.");
    }
    if let Err(error) = std::fs::remove_file(&json_path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(error)
            .with_context(|| format!("clearing previous report {}", json_path.display()));
    }
    let allowlist = load_allowlist(&root)?;
    let prefixes = production_prefixes(&root)?;
    let bytes = std::fs::read(log).with_context(|| format!("reading {}", log.display()))?;
    let root_prefix = format!("{}/", root.to_string_lossy().replace('\\', "/"));

    let mut occurrences: BTreeMap<(String, usize, usize), usize> = BTreeMap::new();
    let mut malformed_reports = 0;
    // Match a complete thread header before the delimiter. Both the name
    // and pre-1.73 quoted message can contain "panicked at". Permit runner
    // prefixes but not quotes that introduce a stringified assertion value.
    let headers = regex::Regex::new(
        r#"^\s*(?:[^"'\r\n]*?\bthread '.*?'(?: \([0-9]+\))? )?panicked at(?: (.*))?$"#,
    )?;
    for bytes in bytes.split(|b| *b == b'\n') {
        // Ignore arbitrary bytes in the replay payload. A repaired header
        // could borrow a real file's U+FFFD spelling and its receipt.
        let text = String::from_utf8_lossy(bytes);
        let Some(captures) = headers.captures(text.trim_end_matches('\r')) else {
            continue;
        };
        if matches!(text, std::borrow::Cow::Owned(_)) {
            malformed_reports += 1;
            continue;
        }
        let header = captures.get(1).map_or("", |m| m.as_str());
        let Some((path, line, column)) = panic_location(header) else {
            malformed_reports += 1;
            continue;
        };
        // On Unix a backslash can be a literal filename byte. If this
        // spelling exists or cannot be ruled out, keep it separate from
        // Windows log paths and mark it unresolved before source lookup.
        if cfg!(unix)
            && path.contains('\\')
            && !matches!(
                std::fs::symlink_metadata(root.join(path)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound
            )
        {
            *occurrences
                .entry((path.to_owned(), line, column))
                .or_default() += 1;
            continue;
        }
        let path = path.replace('\\', "/");
        let raw = path.strip_prefix(&root_prefix).unwrap_or(&path);
        let rel = if is_absolute_source(raw) {
            raw.to_owned()
        } else {
            // Cargo can emit paths such as ./runtime/./src/lib.rs. Match
            // the same workspace spelling used by the static scanner.
            raw.split('/')
                .filter(|part| !matches!(*part, "" | "."))
                .collect::<Vec<_>>()
                .join("/")
        };
        *occurrences.entry((rel, line, column)).or_default() += 1;
    }

    struct Source {
        findings: Vec<(usize, Finding)>,
        columns: Vec<usize>,
        test_ranges: Vec<std::ops::Range<(usize, usize)>>,
    }
    let mut scanned: BTreeMap<String, Option<Source>> = BTreeMap::new();
    let real_root = root.canonicalize()?;
    let mut sites = Vec::new();
    for ((path, line, column), count) in occurrences {
        let mut site = PanicSite {
            path: path.clone(),
            line,
            column,
            occurrences: count,
            scope: "external".into(),
            ledger: "external".into(),
            receipt: None,
            findings: Vec::new(),
        };
        if path.contains('\\')
            || path.split('/').any(|part| part == "..")
            || line == 0
            || column == 0
        {
            site.scope = "unknown".into();
            site.ledger = "unresolved_source".into();
            sites.push(site);
            continue;
        }
        if is_absolute_source(&path) {
            if !is_toolchain_or_dependency(&path) {
                site.scope = "unknown".into();
                site.ledger = "unresolved_source".into();
            }
            sites.push(site);
            continue;
        }
        let file_scope = workspace_scope(&root, &path, &prefixes);
        let source = scanned.entry(path.clone()).or_insert_with(|| {
            // The static walk does not follow file or directory symlinks.
            let file = real_root.join(&path);
            if file.canonicalize().ok()? != file {
                return None;
            }
            let text = std::fs::read_to_string(file).ok()?;
            let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
            let lines: Vec<_> = text.lines().collect();
            let columns = lines
                .iter()
                .map(|line| display_width(line.chars()))
                .collect();
            let mut spans = Vec::new();
            let findings = scan_source_with_scopes(&path, text, file_scope, Some(&mut spans))
                .ok()?
                .into_iter()
                .filter_map(|finding| {
                    let row = lines.get(finding.last_seen.line - 1)?;
                    let at = 1 + display_width(row.chars().take(finding.last_seen.column - 1));
                    Some((at, finding))
                })
                .collect();
            let point = |at: proc_macro2::LineColumn| {
                let row = lines.get(at.line.checked_sub(1)?)?;
                Some((at.line, 1 + display_width(row.chars().take(at.column))))
            };
            let test_ranges = spans
                .into_iter()
                .filter_map(|span| Some(point(span.start())?..point(span.end())?))
                .collect();
            Some(Source {
                findings,
                columns,
                test_ranges,
            })
        });
        let Some(source) = source
            .as_ref()
            .filter(|src| src.columns.get(line - 1).is_some_and(|len| column <= *len))
        else {
            site.scope = "unknown".into();
            site.ledger = "unresolved_source".into();
            sites.push(site);
            continue;
        };
        let matched: Vec<&Finding> = source
            .findings
            .iter()
            .filter_map(|(at, f)| (f.last_seen.line == line && *at == column).then_some(f))
            .collect();
        // For unscanned families, use only the containing cfg range.
        // A test-only finding on the same line may describe another call.
        site.scope = match matched.first() {
            Some(finding) => finding.scope.clone(),
            None if source
                .test_ranges
                .iter()
                .any(|range| range.contains(&(line, column))) =>
            {
                Scope::TestOnly.as_str().to_owned()
            }
            None => file_scope.as_str().to_owned(),
        };
        // Nested indexes can start at the same source column. A panic
        // header cannot tell which access failed, even if only one of the
        // candidates has a matching receipt.
        site.receipt = match matched.as_slice() {
            [finding] => allowlist
                .match_finding(finding)
                .map(|entry| entry.id.clone()),
            _ => None,
        };
        site.ledger = if matched.is_empty() {
            "unscanned_family"
        } else if matched.len() > 1 {
            "ambiguous_location"
        } else if site.receipt.is_some() {
            "receipted"
        } else if site.scope == "production" {
            "ceiling_debt"
        } else {
            "advisory"
        }
        .into();
        site.findings = matched.into_iter().cloned().collect();
        sites.push(site);
    }

    let report = PanicSiteReport {
        log: log.to_string_lossy().replace('\\', "/"),
        panic_reports: sites.iter().map(|site| site.occurrences).sum::<usize>() + malformed_reports,
        malformed_reports,
        production_sites: sites.iter().filter(|s| s.scope == "production").count(),
        unresolved_sites: sites
            .iter()
            .filter(|s| s.ledger == "unresolved_source")
            .count(),
        sites,
    };
    std::fs::write(&json_path, serde_json::to_string_pretty(&report)?)
        .with_context(|| format!("writing {}", json_path.display()))?;

    println!("no-panic executed sites ({})", report.log);
    if report.panic_reports == 0 {
        println!(
            "  no panic location found. This log is not evidence that the run completed or was clean."
        );
        return Ok(());
    }
    for site in &report.sites {
        let family = site
            .findings
            .iter()
            .map(|f| f.family.as_str())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join(",");
        println!(
            "  {}:{}:{} x{} scope={} ledger={}{}{}",
            site.path,
            site.line,
            site.column,
            site.occurrences,
            site.scope,
            site.ledger,
            site.receipt
                .as_ref()
                .map(|id| format!(" receipt={id}"))
                .unwrap_or_default(),
            if family.is_empty() {
                String::new()
            } else {
                format!(" family={family}")
            }
        );
    }
    if report.production_sites > 0 || report.unresolved_sites > 0 || report.malformed_reports > 0 {
        anyhow::bail!(
            "{} production panic site(s), {} unresolved site(s), {} malformed report(s) in {}. Check incomplete reports against the original log. Repair any production panic and keep the input as a regression. A receipt or ceiling row does not excuse it.",
            report.production_sites,
            report.unresolved_sites,
            report.malformed_reports,
            report.log
        );
    }
    Ok(())
}

// ---------- production debt ceiling ----------

/// Committed production debt ledger consumed by `blocking-ceiling`. It records
/// the audited unreceipted production findings per `(path, family)` at an exact
/// source head. Never an authorization: see the module docs.
const CEILING_LEDGER: &str = "policy/no-panic-production-ceiling.toml";

#[derive(Debug, Deserialize)]
struct CeilingFile {
    schema_version: String,
    policy: String,
    owner: String,
    audited_at: String,
    audited_head: String,
    expires: String,
    baseline: CeilingBaseline,
    #[serde(default, rename = "file")]
    files: Vec<CeilingFileRow>,
}

#[derive(Debug, Default, Deserialize)]
#[allow(dead_code)] // Recorded audit context; only total/files/by_family are enforced.
struct CeilingBaseline {
    total: usize,
    files: usize,
    #[serde(default)]
    allowlist_receipts: usize,
    #[serde(default)]
    production_files: usize,
    #[serde(default)]
    selected_files: usize,
    #[serde(default)]
    scanned_files: usize,
    #[serde(default)]
    excluded_files: usize,
    #[serde(default)]
    test_only_findings: usize,
    #[serde(default)]
    out_of_scope_findings: usize,
    #[serde(default)]
    by_family: BTreeMap<String, usize>,
}

#[derive(Debug, Deserialize)]
struct CeilingFileRow {
    path: String,
    counts: BTreeMap<String, usize>,
}

/// Validated ceiling ledger: enforcement denominator plus audit metadata.
#[derive(Debug, Default)]
struct CeilingLedger {
    rows: BTreeMap<(String, Family), usize>,
    total: usize,
    audited_at: String,
    audited_head: String,
    expires: String,
}

impl CeilingLedger {
    fn parse(text: &str, rel: &str) -> Result<Self> {
        let file: CeilingFile = toml::from_str(text).with_context(|| format!("parsing {rel}"))?;
        if file.schema_version != "1.0" {
            anyhow::bail!(
                "{rel}: unsupported schema_version {:?} (expected \"1.0\")",
                file.schema_version
            );
        }
        if file.policy != "no-panic-production-ceiling" {
            anyhow::bail!(
                "{rel}: policy is {:?}, expected \"no-panic-production-ceiling\"",
                file.policy
            );
        }
        if file.owner.trim().is_empty() {
            anyhow::bail!("{rel}: ceiling ledger must name an owner");
        }
        if !is_commit_id(&file.audited_head) {
            anyhow::bail!("{rel}: audited_head must be the reviewed Git commit ID");
        }
        let audited =
            parse_iso_date(&file.audited_at).with_context(|| format!("{rel}: audited_at"))?;
        if audited > utc_today() {
            anyhow::bail!("{rel}: audited_at ({audited}) is in the future");
        }
        let expires = parse_iso_date(&file.expires).with_context(|| format!("{rel}: expires"))?;
        if expires < audited {
            anyhow::bail!(
                "{rel}: expires ({}) precedes audited_at ({})",
                file.expires,
                file.audited_at
            );
        }

        let mut rows: BTreeMap<(String, Family), usize> = BTreeMap::new();
        let mut by_family: BTreeMap<String, usize> = BTreeMap::new();
        for row in &file.files {
            let path = row.path.trim();
            if path.is_empty() || path.starts_with('/') || path.contains('\\') {
                anyhow::bail!("{rel}: invalid ceiling path {:?}", row.path);
            }
            if row.counts.is_empty() {
                anyhow::bail!("{rel}: {path} has no family counts");
            }
            for (family_name, count) in &row.counts {
                let family = parse_family(family_name).ok_or_else(|| {
                    anyhow::anyhow!("{rel}: unknown panic family {family_name:?} for {path}")
                })?;
                if *count == 0 {
                    anyhow::bail!(
                        "{rel}: zero ceiling for {path} [{family_name}]; remove the row instead"
                    );
                }
                if rows.insert((path.to_string(), family), *count).is_some() {
                    anyhow::bail!("{rel}: duplicate ceiling row for {path} [{family_name}]");
                }
                *by_family.entry(family_name.clone()).or_default() += count;
            }
        }

        let total: usize = rows.values().sum();
        if rows.is_empty() && file.baseline.total != 0 {
            anyhow::bail!(
                "{rel}: no ceiling rows but baseline.total is {}; record the audited rows",
                file.baseline.total
            );
        }
        if total != file.baseline.total {
            anyhow::bail!(
                "{rel}: baseline.total ({}) does not match the row sum ({total})",
                file.baseline.total
            );
        }
        if file.baseline.files != file.files.len() {
            anyhow::bail!(
                "{rel}: baseline.files ({}) does not match the {} file row(s)",
                file.baseline.files,
                file.files.len()
            );
        }
        if file.baseline.by_family != by_family {
            anyhow::bail!(
                "{rel}: baseline.by_family does not match the row sums (recorded {:?}, rows {by_family:?})",
                file.baseline.by_family
            );
        }

        Ok(Self {
            rows,
            total,
            audited_at: file.audited_at,
            audited_head: file.audited_head,
            expires: file.expires,
        })
    }
}

fn parse_family(s: &str) -> Option<Family> {
    [
        Family::Unwrap,
        Family::Expect,
        Family::PanicMacro,
        Family::Todo,
        Family::Unimplemented,
        Family::Unreachable,
        Family::Indexing,
        Family::StringSlice,
        Family::GetUnwrap,
        Family::UnwrapInResult,
    ]
    .into_iter()
    .find(|family| family.as_str() == s)
}

fn parse_iso_date(s: &str) -> Result<jiff::civil::Date> {
    jiff::civil::Date::strptime("%Y-%m-%d", s)
        .map_err(|err| anyhow::anyhow!("invalid ISO date {s:?}: {err}"))
}

/// Compare unreceipted production findings against the audited ceiling.
/// Missing, malformed, inconsistent, or over-age ledgers are hard errors: the
/// mode must never pass on an absent baseline.
fn evaluate_ceiling(root: &Path, unallowlisted: &[Finding]) -> Result<CeilingReport> {
    let path = root.join("policy").join("no-panic-production-ceiling.toml");
    if !path.exists() {
        anyhow::bail!(
            "missing audited production ceiling ledger at {CEILING_LEDGER}; generate and review it with `cargo run -q -p xtask -- generate-no-panic-ceiling`"
        );
    }
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let ledger = CeilingLedger::parse(&text, CEILING_LEDGER)?;
    if parse_iso_date(&ledger.expires)? < utc_today() {
        anyhow::bail!(
            "audited production ceiling ledger expired on {} (audited {} at {}); review current production debt and regenerate it",
            ledger.expires,
            ledger.audited_at,
            ledger.audited_head
        );
    }

    let mut observed: BTreeMap<(String, Family), Vec<&Finding>> = BTreeMap::new();
    for finding in unallowlisted
        .iter()
        .filter(|finding| finding.scope == "production")
    {
        observed
            .entry((finding.path.clone(), finding.family))
            .or_default()
            .push(finding);
    }

    let observed_total: usize = observed.values().map(Vec::len).sum();
    let mut over_ceiling = Vec::new();
    for (key, findings) in &observed {
        let ceiling = ledger.rows.get(key).copied().unwrap_or(0);
        if findings.len() > ceiling {
            over_ceiling.push(CeilingBreach {
                path: key.0.clone(),
                family: key.1.as_str().to_string(),
                ceiling,
                observed: findings.len(),
                candidates: findings.iter().map(|finding| (*finding).clone()).collect(),
            });
        }
    }
    let reductions = ledger
        .rows
        .iter()
        .filter(|(key, ceiling)| {
            observed
                .get(*key)
                .is_none_or(|found| found.len() < **ceiling)
        })
        .count();

    Ok(CeilingReport {
        ledger_path: CEILING_LEDGER.to_string(),
        audited_at: ledger.audited_at,
        audited_head: ledger.audited_head,
        expires: ledger.expires,
        ceiling_total: ledger.total,
        observed_total,
        reductions,
        over_ceiling,
    })
}

/// Regenerate the committed ceiling from the current scan. This is the only
/// writer of the ledger; it never touches the allowlist, refuses broken scans,
/// and prints the full delta so the change is reviewable.
pub fn run_generate_ceiling() -> Result<()> {
    let root = workspace_root()?;
    // Preserve scan diagnostics even in an incomplete checkout. Only ledger
    // generation needs Git. Checking a committed ledger works from an archive.
    let initial_head = audited_head(&root);
    let allowlist = load_allowlist(&root)?;
    let prefixes = production_prefixes(&root)?;
    let (findings, stats) = scan_workspace(&root, &prefixes)?;
    ensure_scan_integrity(&stats.failed, stats.production_files)?;

    let head = initial_head?;
    verify_audited_paths(&root, &head, &stats)?;
    if head != audited_head(&root)? {
        anyhow::bail!("Git HEAD changed during the scan. Repeat on a clean checkout.");
    }

    let test_only_findings = findings
        .iter()
        .filter(|finding| finding.scope == "test_only")
        .count();
    let out_of_scope_findings = findings
        .iter()
        .filter(|finding| finding.scope != "production" && finding.scope != "test_only")
        .count();

    let mut counts: BTreeMap<(String, Family), usize> = BTreeMap::new();
    let mut by_family: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut detail: BTreeMap<(String, Family), Vec<&Finding>> = BTreeMap::new();
    for finding in &findings {
        if finding.scope != "production" || allowlist.match_finding(finding).is_some() {
            continue;
        }
        *counts
            .entry((finding.path.clone(), finding.family))
            .or_default() += 1;
        *by_family.entry(finding.family.as_str()).or_default() += 1;
        detail
            .entry((finding.path.clone(), finding.family))
            .or_default()
            .push(finding);
    }
    let total: usize = counts.values().sum();

    let path = root.join("policy").join("no-panic-production-ceiling.toml");
    let previous_text = std::fs::read_to_string(&path).ok();
    let previous = previous_text
        .as_deref()
        .and_then(|text| CeilingLedger::parse(text, CEILING_LEDGER).ok());
    if previous_text.is_some() && previous.is_none() {
        println!(
            "warning: the existing {CEILING_LEDGER} could not be parsed; it will be replaced after the delta review"
        );
    }

    if let Some(previous) = &previous
        && previous.rows == counts
        && parse_iso_date(&previous.expires)? >= utc_today()
    {
        println!(
            "no-panic production ceiling unchanged: {total} unreceipted production finding(s) in {} file(s) at {}",
            counts
                .keys()
                .map(|key| &key.0)
                .collect::<BTreeSet<_>>()
                .len(),
            head
        );
        return Ok(());
    }

    let text = render_ceiling(
        &counts,
        &by_family,
        total,
        &CeilingAudit {
            stats: &stats,
            test_only_findings,
            out_of_scope_findings,
            allowlist_receipts: allowlist.entries.len(),
            head: &head,
        },
    );
    std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;

    println!(
        "wrote {CEILING_LEDGER}: {total} unreceipted production finding(s) in {} file(s) across {} family/path pair(s)",
        counts
            .keys()
            .map(|key| &key.0)
            .collect::<BTreeSet<_>>()
            .len(),
        counts.len()
    );
    match &previous {
        None => println!("  no previous ceiling; this is the initial audited baseline"),
        Some(previous) => {
            let mut increased = 0usize;
            let mut decreased = 0usize;
            for (key, observed) in &counts {
                let old = previous.rows.get(key).copied().unwrap_or(0);
                if *observed > old {
                    increased += 1;
                    println!("  + {} [{}]: {old} -> {observed}", key.0, key.1.as_str());
                    for finding in detail.get(key).into_iter().flatten().take(3) {
                        println!(
                            "      line {}: {} in `{}`",
                            finding.last_seen.line,
                            finding.selector.callee,
                            finding.selector.container
                        );
                    }
                }
            }
            for (key, old) in &previous.rows {
                let observed = counts.get(key).copied().unwrap_or(0);
                if observed < *old {
                    decreased += 1;
                    println!("  - {} [{}]: {old} -> {observed}", key.0, key.1.as_str());
                }
            }
            println!(
                "  audited total: {} -> {total}; {increased} pair(s) increased, {decreased} pair(s) decreased",
                previous.total
            );
            println!(
                "  Review every `+` line and its candidate call sites before committing; increasing the ceiling is a policy decision, not a repair."
            );
        }
    }
    Ok(())
}

fn is_commit_id(head: &str) -> bool {
    (12..=64).contains(&head.len()) && head.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Git ignores can hide a real source file from a clean status check.
/// Compare the scanner's inventory with the recorded tree in both directions.
fn verify_audited_paths(root: &Path, head: &str, stats: &ScanStats) -> Result<()> {
    let files = git_source(root, &["ls-tree", "-r", "-z", "--name-only", head])?;
    let tracked = std::str::from_utf8(&files)
        .context("expected UTF-8 paths in the audited Git tree")?
        .split_terminator('\0')
        .filter(|path| path.ends_with(".rs") && !path.split('/').any(ignored_directory))
        .collect::<BTreeSet<_>>();
    let scanned = stats
        .paths
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    if let Some(path) = scanned.difference(&tracked).next() {
        anyhow::bail!("scanned Rust source {path} is absent from Git commit {head}");
    }
    if let Some(path) = tracked.difference(&scanned).next() {
        anyhow::bail!("Rust source {path} in Git commit {head} is absent from the scan");
    }
    Ok(())
}

fn git_source(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .context("checking the Git source for the production ceiling")?;
    if !output.status.success() {
        anyhow::bail!(
            "cannot verify the Git source for the production ceiling: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output.stdout)
}

fn audited_head(root: &Path) -> Result<String> {
    let git = |args: &[&str]| git_source(root, args);
    // A fixture or extracted archive nested under another checkout must not
    // claim the outer repository's HEAD. The ledger itself is the only output.
    if !git(&["rev-parse", "--show-prefix"])?
        .trim_ascii()
        .is_empty()
    {
        anyhow::bail!("generate the production ceiling at the Git repository root");
    }
    let status = git(&[
        "status",
        "--porcelain",
        "--untracked-files=all",
        "--",
        ".",
        ":(exclude)policy/no-panic-production-ceiling.toml",
    ])?;
    if !status.is_empty() {
        anyhow::bail!(
            "generate the production ceiling from a clean Git checkout. Commit the source changes first."
        );
    }
    let head = String::from_utf8(git(&["rev-parse", "--short=12", "--verify", "HEAD"])?)?;
    let head = head.trim();
    if !is_commit_id(head) {
        anyhow::bail!("cannot determine a Git commit ID for the production ceiling");
    }
    Ok(head.to_owned())
}

/// Audit context recorded alongside the ceiling: denominator and scope counts.
struct CeilingAudit<'a> {
    stats: &'a ScanStats,
    test_only_findings: usize,
    out_of_scope_findings: usize,
    allowlist_receipts: usize,
    head: &'a str,
}

fn render_ceiling(
    counts: &BTreeMap<(String, Family), usize>,
    by_family: &BTreeMap<&'static str, usize>,
    total: usize,
    audit: &CeilingAudit<'_>,
) -> String {
    let stats = audit.stats;
    let mut files: BTreeMap<&str, BTreeMap<&'static str, usize>> = BTreeMap::new();
    for ((path, family), count) in counts {
        files
            .entry(path.as_str())
            .or_default()
            .insert(family.as_str(), *count);
    }

    let mut out = String::new();
    out.push_str(
        "# Audited production panic-family debt ceiling (#867).\n\
         #\n\
         # Generated by `cargo run -q -p xtask -- generate-no-panic-ceiling`.\n\
         # Do not hand-edit: review the generator's printed delta and commit the\n\
         # regenerated file. This ledger is a debt ceiling, NOT an authorization:\n\
         # it records unreceipted production findings observed at an exact source\n\
         # head. `check-no-panic-family --mode blocking-ceiling` fails when any\n\
         # (path, family) pair exceeds its recorded count, and when the ledger or\n\
         # any allowlist receipt is past review. Reductions are allowed and\n\
         # reported; intentional new debt belongs in policy/no-panic-allowlist.toml\n\
         # with an owner, explanation, and expiry.\n\n",
    );
    out.push_str(
        "# Scope: packages marked published + production_use in policy/package-boundary.toml.\n\
         # Test-only files and items, dev-only packages, and allowlisted call shapes are excluded.\n\n",
    );
    out.push_str("schema_version = \"1.0\"\n");
    out.push_str("policy = \"no-panic-production-ceiling\"\n");
    out.push_str("owner = \"policy/no-panic (#867)\"\n");
    out.push_str(&format!("audited_at = \"{}\"\n", utc_today()));
    out.push_str(&format!("expires = \"{}\"\n", default_expiry()));
    out.push_str(&format!("audited_head = \"{}\"\n", audit.head));
    out.push_str("\n[baseline]\n");
    out.push_str(&format!("total = {total}\n"));
    out.push_str(&format!("files = {}\n", files.len()));
    out.push_str(&format!(
        "allowlist_receipts = {}\n",
        audit.allowlist_receipts
    ));
    out.push_str(&format!("production_files = {}\n", stats.production_files));
    out.push_str(&format!("selected_files = {}\n", stats.selected));
    out.push_str(&format!("scanned_files = {}\n", stats.scanned));
    out.push_str(&format!("excluded_files = {}\n", stats.excluded));
    out.push_str(&format!(
        "test_only_findings = {}\n",
        audit.test_only_findings
    ));
    out.push_str(&format!(
        "out_of_scope_findings = {}\n",
        audit.out_of_scope_findings
    ));
    let family_entries: Vec<String> = by_family
        .iter()
        .map(|(family, count)| format!("{family} = {count}"))
        .collect();
    out.push_str(&format!(
        "by_family = {{ {} }}\n",
        family_entries.join(", ")
    ));

    for (path, families) in files {
        out.push_str("\n[[file]]\n");
        out.push_str(&format!("path = {}\n", toml_string_literal(path)));
        let counts: Vec<String> = families
            .iter()
            .map(|(family, count)| format!("{family} = {count}"))
            .collect();
        out.push_str(&format!("counts = {{ {} }}\n", counts.join(", ")));
    }
    out
}

pub fn run_propose(baseline: bool) -> Result<()> {
    let root = workspace_root()?;
    let report_dir = ensure_report_dir(&root)?;
    let prefixes = production_prefixes(&root)?;
    let (findings, stats) = scan_workspace(&root, &prefixes)?;
    ensure_scan_integrity(&stats.failed, stats.production_files)?;

    let allowlist = load_allowlist(&root)?;
    let mut entries = Vec::new();
    let mut id_counter = next_id_seed(&allowlist);
    let mut ambiguous = 0;

    for finding in &findings {
        if finding.selector_occurrences.is_some() {
            ambiguous += 1;
            continue;
        }
        if !baseline && allowlist.match_finding(finding).is_some() {
            continue;
        }
        let id = format!("panic-{id_counter:04}");
        id_counter += 1;
        entries.push(propose_entry(id, finding));
    }

    let proposed = report_dir.join("no-panic-proposed.toml");
    let mut out = String::from(
        "schema_version = \"0.3\"\n# Proposed no-panic allowlist baseline.\n# Review before copying entries into policy/no-panic-allowlist.toml.\n\n",
    );
    out.push_str(&entries.join("\n"));
    std::fs::write(&proposed, out)
        .with_context(|| format!("writing proposal to {}", proposed.display()))?;

    println!(
        "wrote {} proposed entries to {} (skipped {ambiguous} calls with non-unique selectors)",
        entries.len(),
        proposed.display()
    );
    Ok(())
}

const PROPOSED_OWNER: &str = "TODO";
const PROPOSED_EXPLANATION: &str = "TODO: replace with fallible alternative.";

fn propose_entry(id: String, f: &Finding) -> String {
    let receiver = f.selector.receiver_fingerprint.clone().unwrap_or_default();
    let receiver_field = if receiver.is_empty() {
        String::new()
    } else {
        format!(
            "receiver_fingerprint = {}\n",
            toml_string_literal(&receiver)
        )
    };
    let call_field = f
        .selector
        .call_fingerprint
        .as_deref()
        .map_or_else(String::new, |value| {
            format!("call_fingerprint = {}\n", toml_string_literal(value))
        });
    let expires = default_expiry();
    format!(
        r#"[[allow]]
id = "{id}"
path = {path}
family = "{family}"
classification = "legacy"
owner = "{PROPOSED_OWNER}"
explanation = "{PROPOSED_EXPLANATION}"
expires = "{expires}"

[allow.selector]
kind = "{kind}"
container = {container}
callee = "{callee}"
{receiver_field}{call_field}
[allow.last_seen]
line = {line}
column = {column}
"#,
        path = toml_string_literal(&f.path),
        family = f.family.as_str(),
        kind = f.selector.kind,
        container = toml_string_literal(&f.selector.container),
        callee = f.selector.callee,
        line = f.last_seen.line,
        column = f.last_seen.column,
    )
}

fn next_id_seed(allowlist: &Allowlist) -> u32 {
    allowlist
        .entries
        .iter()
        .filter_map(|e| e.id.strip_prefix("panic-"))
        .filter_map(|s| s.parse::<u32>().ok())
        .max()
        .map(|n| n + 1)
        .unwrap_or(1)
}

fn toml_string_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

pub(super) fn utc_today() -> jiff::civil::Date {
    jiff::tz::Offset::UTC
        .to_datetime(jiff::Timestamp::now())
        .date()
}

fn default_expiry_on(today: jiff::civil::Date) -> String {
    today
        .checked_add(jiff::Span::new().months(6))
        .unwrap_or(today)
        .to_string()
}

fn default_expiry() -> String {
    default_expiry_on(utc_today())
}

pub(super) fn is_expired_on(expires: &str, today: jiff::civil::Date) -> bool {
    match jiff::civil::Date::strptime("%Y-%m-%d", expires) {
        Ok(date) => date < today,
        Err(_) => true,
    }
}

/// The ledger has no review timestamp. An expiry farther away than the
/// entire review window cannot have been granted by any past review.
fn exceeded_window(
    class: &str,
    expires: &str,
    today: jiff::civil::Date,
) -> Option<jiff::civil::Date> {
    let months = match class {
        "legacy" => 6,
        "placeholder" => 3,
        _ => return None,
    };
    let latest = today.checked_add(jiff::Span::new().months(months)).ok()?;
    (parse_iso_date(expires).ok()? > latest).then_some(latest)
}

#[derive(Debug, Default)]
struct Allowlist {
    entries: Vec<AllowEntry>,
}

impl Allowlist {
    /// A receipt must identify one occurrence in this file. If two calls
    /// are indistinguishable, both stay visible and the receipt is stale.
    fn match_finding(&self, f: &Finding) -> Option<&AllowEntry> {
        if f.selector_occurrences.is_some() {
            return None;
        }
        self.entries.iter().find(|entry| {
            entry.path == f.path && entry.family == f.family && entry.selector == f.selector
        })
    }
}

fn load_allowlist(root: &Path) -> Result<Allowlist> {
    let path = root.join("policy").join("no-panic-allowlist.toml");
    if !path.exists() {
        return Ok(Allowlist::default());
    }
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let parsed: AllowlistFile =
        toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    // Freshness is keyed by id. Reusing one could make an unrelated stale
    // receipt look live. A proposal's default review fields are not approvals.
    let mut ids = BTreeSet::new();
    for entry in &parsed.entries {
        let id = entry.id.trim();
        if id.is_empty() {
            anyhow::bail!("{}: receipt id is empty", path.display());
        }
        if !ids.insert(id) {
            anyhow::bail!("{}: duplicate receipt id {id:?}", path.display());
        }
        if matches!(entry.owner.trim(), "" | PROPOSED_OWNER) {
            anyhow::bail!("{}: {id} needs a reviewed owner", path.display());
        }
        if matches!(entry.explanation.trim(), "" | PROPOSED_EXPLANATION) {
            anyhow::bail!("{}: {id} needs a reviewed explanation", path.display());
        }
        if !matches!(
            entry.classification.as_str(),
            "test_helper"
                | "fixture_setup"
                | "invariant"
                | "external_contract"
                | "legacy"
                | "placeholder"
                | "governance"
        ) {
            anyhow::bail!(
                "{}: {id} has unknown classification {:?}",
                path.display(),
                entry.classification
            );
        }
    }
    Ok(Allowlist {
        entries: parsed.entries,
    })
}

fn write_reports(report_dir: &Path, report: &CheckReport, findings: &[Finding]) -> Result<()> {
    let json = serde_json::to_string_pretty(&report)?;
    std::fs::write(report_dir.join("no-panic.json"), json)?;

    let mut md = String::new();
    md.push_str("# No-panic policy report\n\n");
    md.push_str(&format!("- mode: `{}`\n", report.mode));
    md.push_str(&format!("- total findings: {}\n", report.total_findings));
    md.push_str(&format!("- allowlist size: {}\n", report.allowlist_size));
    md.push_str(&format!("- matched: {}\n", report.matched));
    md.push_str(&format!(
        "- unallowlisted: {}\n",
        report.unallowlisted.len()
    ));
    md.push_str(&format!(
        "- stale entries: {}\n",
        report.stale_entries.len()
    ));
    md.push_str(&format!(
        "- expired entries: {}\n",
        report.expired_entries.len()
    ));
    md.push_str(&format!("- selected files: {}\n", report.selected_files));
    md.push_str(&format!("- scanned files: {}\n", report.scanned_files));
    md.push_str(&format!(
        "- excluded files (non-production scope): {}\n",
        report.excluded_files
    ));
    md.push_str(&format!("- failed files: {}\n", report.failed_files));
    md.push_str(&format!(
        "- production files (denominator): {}\n",
        report.production_files
    ));
    md.push_str(&format!(
        "- findings by scope: production={}, test_only={}, out_of_scope={}\n",
        report.production_findings, report.test_only_findings, report.out_of_scope_findings
    ));
    md.push_str(
        "\n> blocking-allowlist reports receipt freshness. Use blocking-strict to enforce it.\n",
    );
    for entry in &report.overlong_entries {
        md.push_str(&format!(
            "\n- `{}` expires on {}, beyond the review window ending {}.\n",
            entry.id, entry.expires, entry.latest
        ));
    }

    if let Some(ceiling) = &report.ceiling {
        md.push_str(&format!(
            "\n## Production debt ceiling\n\n- ledger: `{}`\n- audited: {} at `{}`\n- review expires: {}\n- ceiling total: {}\n- observed unreceipted production total: {}\n- burned-down pairs: {}\n- pairs above the ceiling: {}\n",
            ceiling.ledger_path,
            ceiling.audited_at,
            ceiling.audited_head,
            ceiling.expires,
            ceiling.ceiling_total,
            ceiling.observed_total,
            ceiling.reductions,
            ceiling.over_ceiling.len()
        ));
        if !ceiling.over_ceiling.is_empty() {
            md.push_str("\n| path | family | ceiling | observed |\n|---|---|---|---|\n");
            for breach in &ceiling.over_ceiling {
                md.push_str(&format!(
                    "| {} | {} | {} | {} |\n",
                    breach.path, breach.family, breach.ceiling, breach.observed
                ));
            }
        }
    }
    if let Some(error) = &report.ceiling_error {
        md.push_str(&format!("\n## Production debt ceiling error\n\n{error}\n"));
    }

    md.push_str("\n## Family breakdown\n\n");
    let mut by_family: BTreeMap<&'static str, usize> = BTreeMap::new();
    for f in findings {
        *by_family.entry(f.family.as_str()).or_default() += 1;
    }
    md.push_str("| family | count |\n|---|---|\n");
    for (k, v) in by_family {
        md.push_str(&format!("| {k} | {v} |\n"));
    }

    md.push_str("\n## Path prefix breakdown\n\n");
    let mut by_prefix: BTreeMap<&str, usize> = BTreeMap::new();
    for f in findings {
        let prefix = f.path.split('/').next().unwrap_or("<root>");
        *by_prefix.entry(prefix).or_default() += 1;
    }
    let mut prefix_rows = by_prefix.into_iter().collect::<Vec<_>>();
    prefix_rows.sort_by(|(left_name, left_count), (right_name, right_count)| {
        right_count
            .cmp(left_count)
            .then_with(|| left_name.cmp(right_name))
    });
    md.push_str("| prefix | count |\n|---|---|\n");
    for (prefix, count) in prefix_rows {
        md.push_str(&format!("| {prefix} | {count} |\n"));
    }

    md.push_str("\n## Top files by finding count\n\n");
    let mut by_file: BTreeMap<&str, usize> = BTreeMap::new();
    for f in findings {
        *by_file.entry(&f.path).or_default() += 1;
    }
    let mut file_rows = by_file.into_iter().collect::<Vec<_>>();
    file_rows.sort_by(|(left_path, left_count), (right_path, right_count)| {
        right_count
            .cmp(left_count)
            .then_with(|| left_path.cmp(right_path))
    });
    md.push_str("| path | count |\n|---|---|\n");
    for (path, count) in file_rows.iter().take(25) {
        md.push_str(&format!("| {path} | {count} |\n"));
    }

    if !report.unallowlisted.is_empty() {
        md.push_str("\n## Unallowlisted (top 50)\n\n");
        md.push_str("| family | path | container | callee | line |\n|---|---|---|---|---|\n");
        for f in report.unallowlisted.iter().take(50) {
            md.push_str(&format!(
                "| {} | {} | {} | {} | {} |\n",
                f.family.as_str(),
                f.path,
                f.selector.container,
                f.selector.callee,
                f.last_seen.line,
            ));
        }
    }

    if !report.failed_details.is_empty() {
        md.push_str("\n## Failed files (top 20)\n\n");
        md.push_str("| path | reason |\n|---|---|\n");
        for failed in report.failed_details.iter().take(20) {
            md.push_str(&format!("| {} | {} |\n", failed.path, failed.reason));
        }
    }
    std::fs::write(report_dir.join("no-panic.md"), md)?;
    Ok(())
}

fn print_summary(report: &CheckReport) {
    println!("no-panic check ({})", report.mode);
    println!("  total findings: {}", report.total_findings);
    println!("  allowlist:      {}", report.allowlist_size);
    println!("  matched:        {}", report.matched);
    println!("  unallowlisted:  {}", report.unallowlisted.len());
    println!("  stale entries:  {}", report.stale_entries.len());
    println!("  expired:        {}", report.expired_entries.len());
    for entry in &report.overlong_entries {
        println!(
            "  {} expires on {}, beyond the review window ending {}",
            entry.id, entry.expires, entry.latest
        );
    }
    println!("  selected files: {}", report.selected_files);
    println!("  scanned files: {}", report.scanned_files);
    println!("  excluded files: {}", report.excluded_files);
    println!("  failed files: {}", report.failed_files);
    println!("  production files: {}", report.production_files);
    println!(
        "  findings by scope: production={} test_only={} out_of_scope={}",
        report.production_findings, report.test_only_findings, report.out_of_scope_findings
    );
    if let Some(ceiling) = &report.ceiling {
        println!(
            "  ceiling:        {} audited {} at {} (expires {}), observed {}, reductions {}",
            ceiling.ceiling_total,
            ceiling.audited_at,
            ceiling.audited_head,
            ceiling.expires,
            ceiling.observed_total,
            ceiling.reductions
        );
        println!("  above ceiling:  {}", ceiling.over_ceiling.len());
    }
    if let Some(error) = &report.ceiling_error {
        println!("  ceiling error:  {error}");
    }
}

// ---------- scanning ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)] // `OutOfScope` reads best with the `Scope` suffix.
enum Scope {
    Production,
    TestOnly,
    OutOfScope,
}

impl Scope {
    fn as_str(self) -> &'static str {
        match self {
            Scope::Production => "production",
            Scope::TestOnly => "test_only",
            Scope::OutOfScope => "out_of_scope",
        }
    }
}

#[derive(Debug, Default)]
struct ScanStats {
    paths: Vec<String>,
    selected: usize,
    scanned: usize,
    excluded: usize,
    production_files: usize,
    failed: Vec<FailedFile>,
}

fn scan_workspace(root: &Path, prefixes: &[String]) -> Result<(Vec<Finding>, ScanStats)> {
    let mut findings = Vec::new();
    let mut stats = ScanStats::default();
    let mut missing: BTreeSet<&str> = prefixes.iter().map(String::as_str).collect();
    for entry in walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| !is_ignored_dir(e))
    {
        let entry = match entry {
            Ok(e) => e,
            Err(err) => {
                // A traversal failure (unreadable directory, missing root,
                // loop, ...) means part of the selected tree was never
                // scanned. Record it as a failed file so scan integrity
                // fails in every mode instead of reporting a clean scan
                // over a silently truncated denominator (#867).
                let path = err
                    .path()
                    .map(|p| {
                        p.strip_prefix(root)
                            .unwrap_or(p)
                            .to_string_lossy()
                            .replace('\\', "/")
                    })
                    .unwrap_or_else(|| root.to_string_lossy().replace('\\', "/"));
                stats.failed.push(FailedFile {
                    path,
                    reason: format!("traversal_error: {err}"),
                });
                continue;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("rs") {
            continue;
        }
        stats.selected += 1;
        let rel = match path.strip_prefix(root) {
            Ok(rel) => {
                // Ledger paths use UTF-8 and slash separators. A lossy
                // conversion or a literal Unix backslash could otherwise
                // assign two physical files the same approved path.
                let Some(name) = rel
                    .to_str()
                    .map(|name| name.replace('\\', "/"))
                    .filter(|name| Path::new(name) == rel)
                else {
                    stats.failed.push(FailedFile {
                        path: format!("{rel:?}"),
                        reason: "source cannot be represented by a unique UTF-8 receipt path"
                            .into(),
                    });
                    continue;
                };
                name
            }
            Err(err) => {
                stats.failed.push(FailedFile {
                    path: path.to_string_lossy().replace('\\', "/"),
                    reason: format!("traversal_error: outside scan root: {err}"),
                });
                continue;
            }
        };
        stats.paths.push(rel.clone());
        let scope = workspace_scope(root, &rel, prefixes);
        match scan_file(path, &rel, scope) {
            Ok(mut file_findings) => {
                stats.scanned += 1;
                match scope {
                    Scope::Production => {
                        stats.production_files += 1;
                        missing.retain(|prefix| !rel.starts_with(*prefix));
                    }
                    Scope::TestOnly | Scope::OutOfScope => stats.excluded += 1,
                }
                findings.append(&mut file_findings);
            }
            Err(reason) => stats.failed.push(FailedFile { path: rel, reason }),
        }
    }
    // A populated package cannot establish coverage for an absent peer.
    // The existing empty-denominator check covers an entirely empty scan.
    if stats.production_files > 0 {
        for prefix in missing {
            stats.failed.push(FailedFile {
                path: prefix.trim_end_matches('/').to_owned(),
                reason: "missing_production_source: no production Rust file was scanned for this package".into(),
            });
        }
    }
    Ok((findings, stats))
}

/// Directory prefixes that count as production scope, derived from
/// `policy/package-boundary.toml`: `category = "published"` AND
/// `production_use = true`. A missing or empty derivation is an error, never
/// a silent whole-workspace pass.
fn production_prefixes(root: &Path) -> Result<Vec<String>> {
    #[derive(Debug, Default, serde::Deserialize)]
    struct Ledger {
        #[serde(default, rename = "package")]
        packages: Vec<Package>,
    }
    #[derive(Debug, Default, serde::Deserialize)]
    struct Package {
        #[serde(default)]
        path: String,
        #[serde(default)]
        category: String,
        #[serde(default)]
        production_use: Option<bool>,
    }
    let path = root.join("policy").join("package-boundary.toml");
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let ledger: Ledger =
        toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    let mut prefixes: Vec<String> = ledger
        .packages
        .into_iter()
        .filter(|p| p.category == "published" && p.production_use == Some(true))
        .map(|p| {
            let trimmed = p.path.replace('\\', "/");
            let trimmed = trimmed.trim_matches('/').to_string();
            if trimmed.is_empty() {
                String::new()
            } else {
                format!("{trimmed}/")
            }
        })
        .collect();
    prefixes.sort();
    prefixes.dedup();
    if prefixes.is_empty() {
        anyhow::bail!(
            "no-panic scope: package-boundary.toml yields no published+production_use packages"
        );
    }
    Ok(prefixes)
}

fn workspace_scope(root: &Path, rel: &str, prefixes: &[String]) -> Scope {
    match classify_file(rel, prefixes) {
        Scope::OutOfScope => Scope::OutOfScope,
        _ if in_nested_unpublished_package(root, rel, prefixes) => Scope::OutOfScope,
        scope => scope,
    }
}

fn classify_file(rel: &str, prefixes: &[String]) -> Scope {
    let in_production = prefixes
        .iter()
        .any(|p| p.is_empty() || rel == p.trim_end_matches('/') || rel.starts_with(p));
    if !in_production {
        return Scope::OutOfScope;
    }
    if is_test_only_path(rel) {
        Scope::TestOnly
    } else {
        Scope::Production
    }
}

/// A package nested below a published production package (for example a
/// `fuzz/` crate) has its own manifest and its own ledger identity. Unless
/// that nested directory is itself a production prefix, its sources do not
/// inherit the outer package's production scope.
fn in_nested_unpublished_package(root: &Path, rel: &str, prefixes: &[String]) -> bool {
    let mut dir = rel;
    while let Some((parent, _)) = dir.rsplit_once('/') {
        if prefixes.iter().any(|p| p.trim_end_matches('/') == parent) {
            return false;
        }
        if root.join(parent).join("Cargo.toml").is_file() {
            return true;
        }
        dir = parent;
    }
    false
}

/// Cargo-conventional test-only locations inside a production prefix.
/// A directory literally named `tests` is not the whole classifier: file
/// stems (`tests.rs`, `*_test.rs`, `*_tests.rs`) and `benches/`/`examples/`
/// count too. The visitor separately classifies test-only items in other files.
fn is_test_only_path(rel: &str) -> bool {
    let segments: Vec<&str> = rel.split('/').collect();
    if segments
        .iter()
        .any(|s| *s == "tests" || *s == "benches" || *s == "examples")
    {
        return true;
    }
    if let Some(file) = segments.last() {
        let stem = file.strip_suffix(".rs").unwrap_or(file);
        if stem == "tests" || stem.ends_with("_test") || stem.ends_with("_tests") {
            return true;
        }
    }
    false
}

fn is_ignored_dir(entry: &walkdir::DirEntry) -> bool {
    entry.depth() != 0 && ignored_directory(&entry.file_name().to_string_lossy())
}

fn ignored_directory(name: &str) -> bool {
    // `grammar_*` directories are generated parser output, never committed
    // source: `tool/.gitignore` declares them (under wrappers such as `a/`,
    // `flat/`, `relative/`) as build_parser test artifacts, and no tracked
    // directory uses the prefix. Pruning them keeps a checkout where the
    // tool tests already ran from failing this gate on stale build output.
    matches!(
        name,
        "target" | ".git" | "node_modules" | "corpus" | "baselines" | "clippy-report"
    ) || name.starts_with("grammar_")
}

fn scan_file(path: &Path, rel: &str, scope: Scope) -> std::result::Result<Vec<Finding>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("unreadable: {e}"))?;
    scan_source(rel, &text, scope).map_err(|e| format!("parse_error: {e}"))
}

fn scan_source(
    rel: &str,
    text: &str,
    scope: Scope,
) -> std::result::Result<Vec<Finding>, syn::Error> {
    scan_source_with_scopes(rel, text, scope, None)
}

fn scan_source_with_scopes(
    rel: &str,
    text: &str,
    scope: Scope,
    test_spans: Option<&mut Vec<proc_macro2::Span>>,
) -> std::result::Result<Vec<Finding>, syn::Error> {
    let file = syn::parse_file(text)?;
    let mut out = Vec::new();
    let mut visitor = Visitor {
        path: rel.to_string(),
        scope,
        test_spans,
        out: &mut out,
        container_stack: Vec::new(),
        result_stack: Vec::new(),
    };
    syn::visit::Visit::visit_file(&mut visitor, &file);
    // Count on the complete file, before filtering scope or looking up one
    // executed span. Static checks, proposals and log replay must agree.
    let mut positions = BTreeMap::<_, Vec<usize>>::new();
    for (index, finding) in out.iter().enumerate() {
        positions
            .entry((finding.family, finding.selector.clone()))
            .or_default()
            .push(index);
    }
    for indices in positions.into_values().filter(|group| group.len() > 1) {
        for &index in &indices {
            out[index].selector_occurrences = Some(indices.len());
        }
    }
    Ok(out)
}

/// Unknown features, targets, and other predicates can take either value in
/// both build classes. Negating one must leave it unknown.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CfgValue {
    Yes,
    No,
    Unknown,
}

type Predicates = syn::punctuated::Punctuated<syn::Meta, syn::Token![,]>;

/// Evaluate only the `test` flag. Unsupported syntax is not evidence that a
/// gate excludes production, even if another term would short-circuit.
fn cfg_value(meta: &syn::Meta, test: bool) -> Option<CfgValue> {
    use CfgValue::{No, Unknown, Yes};
    match meta {
        syn::Meta::Path(path) if path.is_ident("test") => Some(if test { Yes } else { No }),
        syn::Meta::Path(path) if path.get_ident().is_some() => Some(Unknown),
        syn::Meta::NameValue(pair)
            if pair.path.get_ident().is_some()
                && matches!(&pair.value, syn::Expr::Lit(lit) if matches!(lit.lit, syn::Lit::Str(_))) =>
        {
            Some(Unknown)
        }
        syn::Meta::List(list) => {
            let args = list.parse_args_with(Predicates::parse_terminated).ok()?;
            if list.path.is_ident("not") && args.len() == 1 {
                return Some(match cfg_value(args.first()?, test)? {
                    Yes => No,
                    No => Yes,
                    Unknown => Unknown,
                });
            }
            // A single false term decides all(..), a true one decides any(..).
            let (decisive, mut result) = if list.path.is_ident("all") {
                (No, Yes)
            } else if list.path.is_ident("any") {
                (Yes, No)
            } else {
                return None;
            };
            for arg in &args {
                let value = cfg_value(arg, test)?;
                if value == decisive || (value == Unknown && result != decisive) {
                    result = value;
                }
            }
            Some(result)
        }
        _ => None,
    }
}

fn requires_test(attr: &syn::Attribute) -> bool {
    if !attr.path().is_ident("cfg") {
        return false;
    }
    let Ok(args) = attr.parse_args_with(Predicates::parse_terminated) else {
        return false;
    };
    args.len() == 1
        && args.first().is_some_and(|predicate| {
            cfg_value(predicate, false) == Some(CfgValue::No)
                && matches!(
                    cfg_value(predicate, true),
                    Some(CfgValue::Yes | CfgValue::Unknown)
                )
        })
}

struct Visitor<'a> {
    path: String,
    scope: Scope,
    test_spans: Option<&'a mut Vec<proc_macro2::Span>>,
    out: &'a mut Vec<Finding>,
    container_stack: Vec<String>,
    /// Tracks whether each enclosing fn returns a `Result` (name-based).
    result_stack: Vec<bool>,
}

impl<'a> Visitor<'a> {
    fn visit_scoped(
        &mut self,
        node: &impl syn::spanned::Spanned,
        attrs: &[syn::Attribute],
        visit: impl FnOnce(&mut Self),
    ) {
        let inherited = self.scope;
        if inherited == Scope::Production && attrs.iter().any(requires_test) {
            if let Some(spans) = &mut self.test_spans {
                spans.push(node.span());
            }
            self.scope = Scope::TestOnly;
        }
        visit(self);
        self.scope = inherited;
    }

    fn current_container(&self) -> String {
        if self.container_stack.is_empty() {
            "<file>".to_string()
        } else {
            self.container_stack.join("::")
        }
    }

    fn line_col(&self, span: proc_macro2::Span) -> (usize, usize) {
        let start = span.start();
        (start.line.max(1), start.column + 1)
    }

    fn emit(
        &mut self,
        family: Family,
        kind: &str,
        callee: &str,
        span: proc_macro2::Span,
        fp: Option<String>,
        call_fingerprint: Option<String>,
    ) {
        let (line, column) = self.line_col(span);
        self.out.push(Finding {
            path: self.path.clone(),
            family,
            selector: Selector {
                kind: kind.to_string(),
                container: self.current_container(),
                callee: callee.to_string(),
                receiver_fingerprint: fp,
                call_fingerprint,
            },
            selector_occurrences: None,
            last_seen: LastSeen { line, column },
            scope: self.scope.as_str().to_owned(),
        });
    }

    fn push_fn(&mut self, name: &str, output: &syn::ReturnType) {
        self.container_stack.push(name.to_string());
        self.result_stack.push(returns_result(output));
    }

    fn pop_fn(&mut self) {
        self.container_stack.pop();
        self.result_stack.pop();
    }

    fn in_result_fn(&self) -> bool {
        self.result_stack.last().copied().unwrap_or(false)
    }
}

impl<'ast, 'a> syn::visit::Visit<'ast> for Visitor<'a> {
    fn visit_file(&mut self, node: &'ast syn::File) {
        self.visit_scoped(node, &node.attrs, |v| syn::visit::visit_file(v, node));
    }

    fn visit_item(&mut self, node: &'ast syn::Item) {
        use syn::Item;
        let attrs: &[_] = match node {
            Item::Const(i) => &i.attrs,
            Item::Enum(i) => &i.attrs,
            Item::ExternCrate(i) => &i.attrs,
            Item::Fn(i) => &i.attrs,
            Item::ForeignMod(i) => &i.attrs,
            Item::Impl(i) => &i.attrs,
            Item::Macro(i) => &i.attrs,
            Item::Mod(i) => &i.attrs,
            Item::Static(i) => &i.attrs,
            Item::Struct(i) => &i.attrs,
            Item::Trait(i) => &i.attrs,
            Item::TraitAlias(i) => &i.attrs,
            Item::Type(i) => &i.attrs,
            Item::Union(i) => &i.attrs,
            Item::Use(i) => &i.attrs,
            _ => &[],
        };
        self.visit_scoped(node, attrs, |v| syn::visit::visit_item(v, node));
    }

    fn visit_impl_item(&mut self, node: &'ast syn::ImplItem) {
        use syn::ImplItem;
        let attrs: &[_] = match node {
            ImplItem::Const(i) => &i.attrs,
            ImplItem::Fn(i) => &i.attrs,
            ImplItem::Macro(i) => &i.attrs,
            ImplItem::Type(i) => &i.attrs,
            _ => &[],
        };
        self.visit_scoped(node, attrs, |v| syn::visit::visit_impl_item(v, node));
    }

    fn visit_trait_item(&mut self, node: &'ast syn::TraitItem) {
        use syn::TraitItem;
        let attrs: &[_] = match node {
            TraitItem::Const(i) => &i.attrs,
            TraitItem::Fn(i) => &i.attrs,
            TraitItem::Macro(i) => &i.attrs,
            TraitItem::Type(i) => &i.attrs,
            _ => &[],
        };
        self.visit_scoped(node, attrs, |v| syn::visit::visit_trait_item(v, node));
    }

    fn visit_foreign_item(&mut self, node: &'ast syn::ForeignItem) {
        use syn::ForeignItem;
        let attrs: &[_] = match node {
            ForeignItem::Fn(i) => &i.attrs,
            ForeignItem::Macro(i) => &i.attrs,
            ForeignItem::Static(i) => &i.attrs,
            ForeignItem::Type(i) => &i.attrs,
            _ => &[],
        };
        self.visit_scoped(node, attrs, |v| syn::visit::visit_foreign_item(v, node));
    }

    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        self.push_fn(&node.sig.ident.to_string(), &node.sig.output);
        syn::visit::visit_item_fn(self, node);
        self.pop_fn();
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        self.push_fn(&node.sig.ident.to_string(), &node.sig.output);
        syn::visit::visit_impl_item_fn(self, node);
        self.pop_fn();
    }

    fn visit_trait_item_fn(&mut self, node: &'ast syn::TraitItemFn) {
        self.push_fn(&node.sig.ident.to_string(), &node.sig.output);
        syn::visit::visit_trait_item_fn(self, node);
        self.pop_fn();
    }

    fn visit_expr_closure(&mut self, node: &'ast syn::ExprClosure) {
        // A closure owns its return context. Inferred output is unknown;
        // never borrow a Result classification from the enclosing function.
        // Keep the established function/impl/module selector identity;
        // only the return-context classification changes at this boundary.
        self.result_stack.push(returns_result(&node.output));
        syn::visit::visit_expr_closure(self, node);
        self.result_stack.pop();
    }

    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        self.container_stack.push(node.ident.to_string());
        syn::visit::visit_item_mod(self, node);
        self.container_stack.pop();
    }

    fn visit_item_impl(&mut self, node: &'ast syn::ItemImpl) {
        let pretty = type_to_string(&node.self_ty);
        self.container_stack.push(format!("impl {pretty}"));
        syn::visit::visit_item_impl(self, node);
        self.container_stack.pop();
    }

    fn visit_expr_method_call(&mut self, node: &'ast syn::ExprMethodCall) {
        let method = node.method.to_string();
        let family = match method.as_str() {
            // `map.get(k).unwrap()` still panics on a missing key, but it is
            // a distinct, greppable shape worth its own receipt.
            "unwrap" if is_get_call(&node.receiver) => Some(Family::GetUnwrap),
            // `unwrap` where `?` was available: the highest-value repair target.
            "unwrap" if self.in_result_fn() => Some(Family::UnwrapInResult),
            "unwrap" => Some(Family::Unwrap),
            "expect" => Some(Family::Expect),
            _ => None,
        };
        if let Some(family) = family {
            let fp = receiver_fingerprint(&node.receiver);
            let call = (!node.args.is_empty() || node.turbofish.is_some())
                .then(|| token_fingerprint(node));
            self.emit(family, "method_call", &method, node.method.span(), fp, call);
        }
        syn::visit::visit_expr_method_call(self, node);
    }

    fn visit_expr_macro(&mut self, node: &'ast syn::ExprMacro) {
        if let Some(family) = macro_family(&node.mac.path) {
            let callee = path_last_segment(&node.mac.path);
            self.emit(
                family,
                "macro_call",
                &callee,
                node.mac.path.span(),
                None,
                Some(token_fingerprint(&node.mac)),
            );
        }
        syn::visit::visit_expr_macro(self, node);
    }

    fn visit_stmt_macro(&mut self, node: &'ast syn::StmtMacro) {
        if let Some(family) = macro_family(&node.mac.path) {
            let callee = path_last_segment(&node.mac.path);
            self.emit(
                family,
                "macro_call",
                &callee,
                node.mac.path.span(),
                None,
                Some(token_fingerprint(&node.mac)),
            );
        }
        syn::visit::visit_stmt_macro(self, node);
    }

    /// Macro arguments are opaque tokens to `syn`, so a panic-family call
    /// written inside `format!`, `vec!`, `assert_eq!` and similar invocations
    /// is only visible when the tokens are parsed here.
    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        if quotes_tokens(&node.path) {
            return;
        }
        match parse_macro_arguments(node.tokens.clone()) {
            MacroArguments::Exprs(exprs) => {
                for expr in &exprs {
                    syn::visit::Visit::visit_expr(self, expr);
                }
            }
            MacroArguments::Stmts(stmts) => {
                for stmt in &stmts {
                    syn::visit::Visit::visit_stmt(self, stmt);
                }
            }
        }
    }

    fn visit_expr_index(&mut self, node: &'ast syn::ExprIndex) {
        let fp = Some(expr_fingerprint(&node.expr));
        // A range index (`s[a..b]`, `s[..]`) is `str` byte slicing, which
        // panics on non-boundary/off-range indices — a distinct family from
        // plain element indexing.
        let (family, kind) = match node.index.as_ref() {
            syn::Expr::Range(_) => (Family::StringSlice, "slice_expr"),
            _ => (Family::Indexing, "index_expr"),
        };
        self.emit(
            family,
            kind,
            "[]",
            node.span(),
            fp,
            Some(token_fingerprint(node)),
        );
        syn::visit::visit_expr_index(self, node);
    }

    /// Qualified calls (`Option::unwrap(x)`, `Result::expect(x, ..)`).
    /// Name-based only: `syn` has no type information, so any path whose
    /// last segment is `unwrap`/`expect` is reported.
    fn visit_expr_call(&mut self, node: &'ast syn::ExprCall) {
        if let syn::Expr::Path(path_expr) = node.func.as_ref() {
            let last = path_last_segment(&path_expr.path);
            let family = match last.as_str() {
                "unwrap" => Some(Family::Unwrap),
                "expect" => Some(Family::Expect),
                _ => None,
            };
            if let Some(family) = family {
                self.emit(
                    family,
                    "qualified_call",
                    &last,
                    path_expr.path.span(),
                    None,
                    Some(token_fingerprint(node)),
                );
            }
        }
        syn::visit::visit_expr_call(self, node);
    }
}

fn type_to_string(ty: &syn::Type) -> String {
    let s = quote::quote!(#ty).to_string();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn path_last_segment(path: &syn::Path) -> String {
    path.segments
        .last()
        .map(|s| s.ident.to_string())
        .unwrap_or_else(|| "<unknown>".to_string())
}

fn macro_family(path: &syn::Path) -> Option<Family> {
    let last = path.segments.last()?.ident.to_string();
    match last.as_str() {
        "panic" => Some(Family::PanicMacro),
        "todo" => Some(Family::Todo),
        "unimplemented" => Some(Family::Unimplemented),
        "unreachable" => Some(Family::Unreachable),
        _ => None,
    }
}

/// Macros whose arguments are tokens for later expansion elsewhere, not
/// expressions evaluated at the call site.
fn quotes_tokens(path: &syn::Path) -> bool {
    matches!(
        path_last_segment(path).as_str(),
        "macro_rules"
            | "quote"
            | "quote_spanned"
            | "parse_quote"
            | "parse_quote_spanned"
            | "stringify"
    )
}

enum MacroArguments {
    Exprs(Vec<syn::Expr>),
    Stmts(Vec<syn::Stmt>),
}

/// Best-effort reading of macro arguments as ordinary Rust. The whole stream
/// is tried as a comma-separated expression list (`format!`, `assert_eq!`),
/// then as statements (`vec![value; len]`, `thread_local!`). Otherwise each
/// top-level `,`/`;` segment that parses as an expression is kept, which
/// covers `matches!(value, Pattern if guard)`. Segments in any other grammar
/// are skipped; nothing is expanded.
fn parse_macro_arguments(tokens: proc_macro2::TokenStream) -> MacroArguments {
    use syn::parse::Parser;
    use syn::punctuated::Punctuated;

    let list = Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated;
    if let Ok(exprs) = list.parse2(tokens.clone()) {
        return MacroArguments::Exprs(exprs.into_iter().collect());
    }
    if let Ok(stmts) = syn::Block::parse_within.parse2(tokens.clone()) {
        return MacroArguments::Stmts(stmts);
    }
    let mut exprs = Vec::new();
    let mut segment = proc_macro2::TokenStream::new();
    let mut flush = |segment: &mut proc_macro2::TokenStream| {
        if let Ok(expr) = syn::parse2::<syn::Expr>(std::mem::take(segment)) {
            exprs.push(expr);
        }
    };
    for tree in tokens {
        match &tree {
            proc_macro2::TokenTree::Punct(p) if matches!(p.as_char(), ',' | ';') => {
                flush(&mut segment);
            }
            _ => segment.extend([tree]),
        }
    }
    flush(&mut segment);
    MacroArguments::Exprs(exprs)
}

fn is_get_call(expr: &syn::Expr) -> bool {
    if let syn::Expr::MethodCall(call) = expr {
        return call.method == "get";
    }
    false
}

/// Name-based `Result`-return heuristic: the return type mentions `Result`
/// (`Result<..>`, `anyhow::Result`, `io::Result`, ..). Deliberately
/// approximate — `syn` has no type resolution.
fn returns_result(output: &syn::ReturnType) -> bool {
    match output {
        syn::ReturnType::Default => false,
        syn::ReturnType::Type(_, ty) => type_to_string(ty).contains("Result"),
    }
}

fn receiver_fingerprint(expr: &syn::Expr) -> Option<String> {
    Some(expr_fingerprint(expr))
}

fn expr_fingerprint(expr: &syn::Expr) -> String {
    token_fingerprint(expr)
}

fn token_fingerprint(expr: &impl quote::ToTokens) -> String {
    use sha2::{Digest, Sha256};

    // The token printer already normalizes spacing between tokens. Splitting
    // on whitespace here would also collapse spaces inside string literals.
    let tokens = quote::quote!(#expr).to_string();
    const LIMIT: usize = 80;
    if tokens.chars().count() > LIMIT || tokens.chars().any(char::is_control) {
        // Keep receipt keys bounded without discarding a distinguishing suffix.
        format!("sha256:{:x}", Sha256::digest(tokens.as_bytes()))
    } else {
        tokens
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_family_string_round_trips() {
        for f in [
            Family::Unwrap,
            Family::Expect,
            Family::PanicMacro,
            Family::Todo,
            Family::Unimplemented,
            Family::Unreachable,
            Family::Indexing,
            Family::StringSlice,
            Family::GetUnwrap,
            Family::UnwrapInResult,
        ] {
            assert!(!f.as_str().is_empty());
        }
    }

    #[test]
    fn test_receiver_fingerprints_are_utf8_safe_and_cover_the_full_expression() {
        let key = |src: &str| expr_fingerprint(&syn::parse_str(src).unwrap());
        let prefix = "α".repeat(80);
        assert_eq!(key(&prefix), prefix);
        let long = key(&format!("{prefix}x"));
        assert!(long.chars().count() <= 80);
        assert_eq!(
            long,
            "sha256:3647e32532c9c3ca60cf86ef236832f9c9633093b7da29a679cdacd482d5b9cc"
        );
        assert_ne!(long, key(&format!("{prefix}y")));
        assert_eq!(key("items . get( 0 )"), key("items.get(0)"));
        assert_ne!(key(r#"lookup("a b")"#), key(r#"lookup("a  b")"#));
    }

    #[test]
    fn test_mode_parse_round_trips() {
        assert!(matches!(
            CheckMode::parse("advisory"),
            Ok(CheckMode::Advisory)
        ));
        assert!(matches!(
            CheckMode::parse("blocking-allowlist"),
            Ok(CheckMode::BlockingAllowlist)
        ));
        assert!(matches!(
            CheckMode::parse("blocking-strict"),
            Ok(CheckMode::BlockingStrict)
        ));
        assert!(matches!(
            CheckMode::parse("blocking-ceiling"),
            Ok(CheckMode::BlockingCeiling)
        ));
        assert!(CheckMode::parse("nope").is_err());
    }

    #[test]
    fn test_expiry_is_six_months_out() {
        use jiff::civil::date;

        assert_eq!(default_expiry_on(date(2023, 8, 31)), "2024-02-29");
        assert_eq!(default_expiry_on(date(2024, 8, 31)), "2025-02-28");
        assert_eq!(default_expiry_on(date(2026, 4, 3)), "2026-10-03");
    }

    #[test]
    fn test_receipt_windows_use_calendar_months_and_include_the_last_day() {
        use jiff::civil::date;

        let today = date(2023, 8, 31);
        assert_eq!(exceeded_window("legacy", "2024-02-29", today), None);
        assert_eq!(
            exceeded_window("legacy", "2024-03-01", today),
            Some(date(2024, 2, 29))
        );
        assert_eq!(exceeded_window("placeholder", "2023-11-30", today), None);
        assert_eq!(
            exceeded_window("placeholder", "2023-12-01", today),
            Some(date(2023, 11, 30))
        );
        assert_eq!(exceeded_window("invariant", "2029-01-01", today), None);
    }

    #[test]
    fn test_expiry_includes_the_last_utc_day_and_rejects_malformed_dates() {
        let today = jiff::civil::date(2026, 12, 31);
        assert!(!is_expired_on("2026-12-31", today));
        assert!(!is_expired_on("2027-01-01", today));
        for expired in ["2026-12-30", "2027-02-29", "2027-01-01T00:00:00Z", ""] {
            assert!(is_expired_on(expired, today), "{expired:?}");
        }
    }

    #[test]
    fn test_allowlist_match_requires_full_key() {
        let entry = AllowEntry {
            id: "panic-0001".into(),
            path: "foo.rs".into(),
            family: Family::Unwrap,
            classification: "test_helper".into(),
            owner: "core".into(),
            explanation: "x".into(),
            expires: "2099-01-01".into(),
            selector: Selector {
                kind: "method_call".into(),
                container: "fn_a".into(),
                callee: "unwrap".into(),
                receiver_fingerprint: Some("rx".into()),
                call_fingerprint: None,
            },
            last_seen: None,
        };
        let allow = Allowlist {
            entries: vec![entry],
        };
        let base = || Finding {
            path: "foo.rs".into(),
            family: Family::Unwrap,
            selector: Selector {
                kind: "method_call".into(),
                container: "fn_a".into(),
                callee: "unwrap".into(),
                receiver_fingerprint: Some("rx".into()),
                call_fingerprint: None,
            },
            selector_occurrences: None,
            last_seen: LastSeen { line: 1, column: 1 },
            scope: "production".into(),
        };
        assert!(allow.match_finding(&base()).is_some());

        // A second distinct call must NOT inherit the receipt: kind,
        // container, callee, and receiver fingerprint are all load-bearing.
        let mut kind_miss = base();
        kind_miss.selector.kind = "qualified_call".into();
        assert!(allow.match_finding(&kind_miss).is_none());

        let mut container_miss = base();
        container_miss.selector.container = "fn_b".into();
        assert!(allow.match_finding(&container_miss).is_none());

        let mut fp_miss = base();
        fp_miss.selector.receiver_fingerprint = Some("other".into());
        assert!(allow.match_finding(&fp_miss).is_none());

        let mut fp_none = base();
        fp_none.selector.receiver_fingerprint = None;
        assert!(allow.match_finding(&fp_none).is_none());
    }

    #[test]
    fn test_selector_distinguishes_args_and_ignores_locations() {
        let mut first = Finding {
            path: "foo.rs".into(),
            family: Family::Unwrap,
            selector: Selector {
                kind: "method_call".into(),
                container: "f".into(),
                callee: "unwrap".into(),
                receiver_fingerprint: Some("a".into()),
                call_fingerprint: None,
            },
            selector_occurrences: None,
            last_seen: LastSeen { line: 1, column: 1 },
            scope: "production".into(),
        };
        let mut second = first.clone();
        second.selector.receiver_fingerprint = Some("b".into());
        assert_ne!(first.selector, second.selector);
        second.selector = first.selector.clone();
        second.selector.call_fingerprint = Some("b".into());
        assert_ne!(first.selector, second.selector);
        // Source locations are diagnostic context only.
        first.last_seen.line = 999;
        let mut twin = first.clone();
        twin.last_seen.line = 888;
        assert_eq!(first.selector, twin.selector);
    }

    #[test]
    fn test_visitors_cover_all_claimed_families() {
        let src = r#"
fn plain(x: Option<i32>) -> i32 { x.unwrap() }
fn fallible(x: Option<i32>) -> Result<i32, String> { Ok(x.unwrap()) }
fn qualified(x: Option<i32>) -> i32 { Option::unwrap(x) }
fn macros_(v: &[i32], s: &str) -> i32 {
    if v.is_empty() { panic!("empty"); }
    let _ = todo!();
    let _t: i32 = unimplemented!();
    let _u: i32 = unreachable!();
    let _ = v[0];
    let _ = &s[1..2];
    let _ = v.get(0).unwrap();
    v[0]
}
fn expecting(x: Option<i32>) -> i32 { x.expect("boom") }
"#;
        let findings = scan_source("demo.rs", src, Scope::Production).expect("fixture parses");
        let has = |family: Family| findings.iter().any(|f| f.family == family);
        for family in [
            Family::Unwrap,
            Family::UnwrapInResult,
            Family::Expect,
            Family::PanicMacro,
            Family::Todo,
            Family::Unimplemented,
            Family::Unreachable,
            Family::Indexing,
            Family::StringSlice,
            Family::GetUnwrap,
        ] {
            assert!(has(family), "family {} not detected", family.as_str());
        }
        assert!(findings.iter().any(|f| f.selector.kind == "qualified_call"));
        assert!(findings.iter().all(|f| f.scope == "production"));
    }

    #[test]
    fn test_macro_arguments_are_scanned_with_the_enclosing_selector() {
        let src = r#"
fn formatted(v: &[i32], x: Option<i32>, s: &str) -> String {
    println!("{}", x.unwrap());
    let list = vec![v[0], v[1]];
    let repeated = vec![x.expect("count"); v[2] as usize];
    assert_eq!(Option::unwrap(x), 1, "context {}", &s[1..2]);
    let _ = matches!(v.get(0).unwrap(), 1 | 2);
    let _ = (list, repeated);
    format!("{}", format!("{}", v[3]))
}
fn fallible(f: &mut String, x: Option<i32>) -> Result<(), std::fmt::Error> {
    use std::fmt::Write;
    write!(f, "{}", x.unwrap())
}
fn closure_argument(v: &[(i32, i32)]) {
    debug_assert!(v.iter().all(|&(a, b)| a < b), "{}", v[4].0);
}
"#;
        let findings = scan_source("demo.rs", src, Scope::Production).expect("fixture parses");
        let count = |family: Family, container: &str| {
            findings
                .iter()
                .filter(|f| f.family == family && f.selector.container == container)
                .count()
        };
        assert_eq!(count(Family::Unwrap, "formatted"), 2);
        assert_eq!(count(Family::Indexing, "formatted"), 4);
        assert_eq!(count(Family::Expect, "formatted"), 1);
        assert_eq!(count(Family::StringSlice, "formatted"), 1);
        assert_eq!(count(Family::GetUnwrap, "formatted"), 1);
        assert_eq!(count(Family::UnwrapInResult, "fallible"), 1);
        assert_eq!(count(Family::Indexing, "closure_argument"), 1);
        assert_eq!(findings.len(), 11, "{findings:#?}");

        let qualified = findings
            .iter()
            .find(|f| f.selector.kind == "qualified_call")
            .expect("qualified call inside assert_eq!");
        assert_eq!(qualified.last_seen.line, 6);
        let printed = findings
            .iter()
            .find(|f| f.last_seen.line == 3)
            .expect("call inside println!");
        assert_eq!(printed.selector.receiver_fingerprint.as_deref(), Some("x"));
    }

    #[test]
    fn test_macro_scan_keeps_scope_and_skips_quoted_or_unparseable_tokens() {
        let src = r#"
fn generated(x: u8) -> proc_macro2::TokenStream {
    let _ = quote::quote! { value.unwrap()[0] };
    let _ = quote_spanned! { span => value.unwrap() };
    let _: syn::Expr = syn::parse_quote!(value.unwrap());
    custom_dsl!(key => x; then @ x);
    custom_dsl!(key => x, v[0]);
    stringify!(v[0].unwrap());
    quote! {}
}
macro_rules! helper { ($x:expr) => { $x.unwrap() }; }
#[cfg(test)]
mod tests {
    fn checks(x: Option<u8>) { assert_eq!(x.unwrap(), 1); }
}
"#;
        let findings = scan_source("demo.rs", src, Scope::Production).expect("fixture parses");
        let production: Vec<_> = findings
            .iter()
            .filter(|f| f.scope == "production")
            .collect();
        assert_eq!(production.len(), 1, "{production:#?}");
        assert_eq!(production[0].family, Family::Indexing);
        assert_eq!(production[0].last_seen.line, 7);
        let test_only: Vec<_> = findings.iter().filter(|f| f.scope == "test_only").collect();
        assert_eq!(test_only.len(), 1, "{test_only:#?}");
        assert_eq!(test_only[0].selector.container, "tests::checks");
    }

    #[test]
    fn test_slice_expr_split_from_plain_index() {
        let src = "fn f(a: &[i32], s: &str) { let _ = a[0]; let _ = &s[..]; }\n";
        let findings = scan_source("demo.rs", src, Scope::Production).expect("fixture parses");
        assert!(
            findings
                .iter()
                .any(|f| f.family == Family::Indexing && f.selector.kind == "index_expr")
        );
        assert!(
            findings
                .iter()
                .any(|f| f.family == Family::StringSlice && f.selector.kind == "slice_expr")
        );
    }

    #[test]
    fn test_cfg_excludes_only_items_that_require_test() {
        for (predicate, expected) in [
            ("test", "test_only"),
            ("test,", "test_only"),
            ("all(unix, test)", "test_only"),
            ("any(all(test, unix), all(test, windows))", "test_only"),
            ("not(not(test))", "test_only"),
            ("not(any(not(test), unix))", "test_only"),
            ("not(test)", "production"),
            ("not(feature = \"x\")", "production"),
            ("any(test, feature = \"x\")", "production"),
            ("any(not(unix), test)", "production"),
            ("not(all(test, unix))", "production"),
            ("all(test, not(test))", "production"),
            ("any()", "production"),
            ("all(test, invalid())", "production"),
            ("all(test, not(unix, windows))", "production"),
            ("test, unix", "production"),
            ("test && unix", "production"),
        ] {
            let src = format!("#[cfg({predicate})] fn helper() {{ panic!() }}");
            let findings = scan_source("demo.rs", &src, Scope::Production).unwrap();
            assert_eq!(findings.len(), 1, "{predicate}");
            assert_eq!(findings[0].scope, expected, "{predicate}");
        }
    }

    #[test]
    fn test_scope_follows_enclosing_items_and_restores_for_siblings() {
        let src = r#"
            trait T {
                #[cfg(test)] fn helper() { panic!() }
                fn actual() { panic!() }
            }
            impl T for Parser {
                #[cfg(test)] const FIXTURE: u8 = panic!();
                fn actual() { panic!() }
            }
            #[cfg(test)] impl Parser { fn helper() { panic!() } }
            fn outer() {
                #[cfg(test)] fn local() { panic!() }
                #[cfg(test)] panic!();
                panic!();
            }
            #[cfg(test)] const VALUE: u8 = panic!();
            const ACTUAL: u8 = panic!();
        "#;
        let findings = scan_source("demo.rs", src, Scope::Production).unwrap();
        let scopes: Vec<_> = findings.iter().map(|f| f.scope.as_str()).collect();
        // The gated statement is not an item, so it stays conservative.
        assert_eq!(
            scopes,
            [
                "test_only",
                "production",
                "test_only",
                "production",
                "test_only",
                "test_only",
                "production",
                "production",
                "test_only",
                "production",
            ]
        );
    }

    #[test]
    fn test_file_gate_never_promotes_dev_only_code() {
        let src = "#![cfg(test)]\nfn helper() { panic!() }";
        for (scope, expected) in [
            (Scope::Production, "test_only"),
            (Scope::TestOnly, "test_only"),
            (Scope::OutOfScope, "out_of_scope"),
        ] {
            let findings = scan_source("demo.rs", src, scope).unwrap();
            assert_eq!(findings.len(), 1);
            assert_eq!(findings[0].scope, expected);
        }
    }

    #[test]
    fn test_scope_derivation_splits_test_only_from_production() {
        let prefixes = vec!["runtime/".to_string(), "cli/".to_string()];
        assert_eq!(
            classify_file("runtime/src/lib.rs", &prefixes),
            Scope::Production
        );
        assert_eq!(
            classify_file("runtime/tests/it.rs", &prefixes),
            Scope::TestOnly
        );
        assert_eq!(
            classify_file("runtime/benches/b.rs", &prefixes),
            Scope::TestOnly
        );
        assert_eq!(
            classify_file("runtime/src/foo_test.rs", &prefixes),
            Scope::TestOnly
        );
        assert_eq!(
            classify_file("tooling/src/main.rs", &prefixes),
            Scope::OutOfScope
        );
    }

    #[test]
    fn test_scan_workspace_records_traversal_failure_not_silent_skip() {
        // A root the walker cannot enter yields a walkdir error entry.
        // It must land in `failed` (hard scan-integrity failure in every
        // mode), not be silently skipped as if the scan were complete.
        let missing = std::path::Path::new("definitely-missing-no-panic-scan-root-867");
        let (_findings, stats) =
            scan_workspace(missing, &["runtime/".to_string()]).expect("scan returns stats");
        assert!(
            !stats.failed.is_empty(),
            "traversal failure must be recorded in failed files, got {stats:?}"
        );
        assert!(
            stats.failed.iter().any(|f| f.reason.contains("traversal")),
            "failure must identify traversal as its cause: {:?}",
            stats.failed
        );
        assert!(ensure_scan_integrity(&stats.failed, stats.production_files).is_err());
    }

    #[test]
    fn test_nested_unpublished_package_does_not_inherit_production_scope() {
        let dir = tempfile::tempdir().expect("tempdir");
        let write = |rel: &str, text: &str| {
            let path = dir.path().join(rel);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
            std::fs::write(path, text).expect("write fixture");
        };
        let body = "fn f(x: Option<i32>) { let _ = x.unwrap(); }\n";
        write("runtime/Cargo.toml", "[package]\nname = \"prod\"\n");
        write("runtime/src/lib.rs", body);
        write(
            "runtime/fuzz/Cargo.toml",
            "[package]\nname = \"prod-fuzz\"\n",
        );
        write("runtime/fuzz/fuzz_targets/target.rs", body);
        write("runtime/fuzz/nested/src/deep.rs", body);
        write("runtime/derive/Cargo.toml", "[package]\nname = \"peer\"\n");
        write("runtime/derive/src/lib.rs", body);

        let prefixes = ["runtime/".to_string(), "runtime/derive/".to_string()];
        let (findings, stats) = scan_workspace(dir.path(), &prefixes).expect("scan");
        assert!(stats.failed.is_empty(), "{:?}", stats.failed);
        assert_eq!(stats.production_files, 2);
        assert_eq!(stats.excluded, 2);
        let scope = |path: &str| {
            let found = findings.iter().find(|f| f.path == path);
            found
                .map(|f| f.scope.clone())
                .expect("finding stays reported")
        };
        assert_eq!(scope("runtime/src/lib.rs"), "production");
        assert_eq!(scope("runtime/derive/src/lib.rs"), "production");
        assert_eq!(scope("runtime/fuzz/fuzz_targets/target.rs"), "out_of_scope");
        assert_eq!(scope("runtime/fuzz/nested/src/deep.rs"), "out_of_scope");
    }

    #[test]
    fn test_scan_workspace_skips_generated_grammar_output_dirs() {
        // `tool/.gitignore` declares `grammar_*/` (and wrappers such as
        // `a/`, `flat/`, `relative/`) as generated build_parser test
        // artifacts. Generated parsers left in the tree by a test run are
        // build output, not production source: they must not enter the
        // scan at all, or `just ci-supported` fails on any checkout where
        // the tool tests ran before the gate.
        let dir = tempfile::tempdir().expect("tempdir");
        let write = |rel: &str, text: &str| {
            let path = dir.path().join(rel);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
            std::fs::write(path, text).expect("write fixture");
        };
        let body = "fn f(v: &[i32]) -> i32 { v[0] }\n";
        write("tool/src/lib.rs", body);
        write("tool/grammar_demo/parser_demo.rs", body);
        write("tool/a/b/grammar_deep/parser_deep.rs", body);

        let (findings, stats) = scan_workspace(dir.path(), &["tool/".to_string()]).expect("scan");
        assert!(stats.failed.is_empty(), "{:?}", stats.failed);
        assert_eq!(stats.production_files, 1);
        assert_eq!(stats.scanned, 1);
        assert!(
            findings.iter().all(|f| f.path == "tool/src/lib.rs"),
            "generated parser output must not be scanned: {findings:?}"
        );
    }

    #[test]
    fn test_scan_workspace_scans_temp_production_tree() {
        let dir = tempfile::tempdir().expect("tempdir");
        let src_dir = dir.path().join("runtime").join("src");
        std::fs::create_dir_all(&src_dir).expect("mkdir");
        std::fs::write(
            src_dir.join("lib.rs"),
            "fn f(x: Option<i32>) { let _ = x.unwrap(); }\n",
        )
        .expect("write fixture");
        let (findings, stats) =
            scan_workspace(dir.path(), &["runtime/".to_string()]).expect("scan returns stats");
        assert_eq!(
            stats.failed.len(),
            0,
            "unexpected failures: {:?}",
            stats.failed
        );
        assert_eq!(stats.production_files, 1);
        assert_eq!(stats.scanned, 1);
        assert!(findings.iter().any(|f| f.family == Family::Unwrap));
    }

    #[test]
    fn test_serde_json_value_index_is_reported_fp() {
        // `v["k"]` on `serde_json::Value` never panics (missing key -> Null),
        // but without type info the scanner still reports it: an explicit,
        // classified FP — never a silent suppression.
        let src = "fn f(v: &serde_json::Value) -> &serde_json::Value { &v[\"k\"] }\n";
        let findings = scan_source("demo.rs", src, Scope::Production).expect("fixture parses");
        assert!(
            findings.iter().any(|f| f.family == Family::Indexing),
            "untyped indexing must stay reported, not suppressed"
        );
    }
}
