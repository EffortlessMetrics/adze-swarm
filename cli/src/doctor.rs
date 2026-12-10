//! Bounded, read-only probes for `adze doctor` (#1131).
//! No build scripts, registry access, installs, or file writes occur here.

use crate::doctor_report::{CheckId, DoctorReport, Finding, Status};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DoctorFormat {
    Text,
    Json,
}

fn finding(status: Status, message: String, next_action: Option<String>) -> Finding {
    Finding {
        status,
        message,
        next_action,
    }
}

/// Run one `--version` probe with a deadline; the child is killed on timeout.
fn probe_version(program: &str) -> Result<String, (Status, String)> {
    let mut child = Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                (Status::Blocked, format!("{program} was not found on PATH"))
            } else {
                (
                    Status::Error,
                    format!("{program} could not be started: {error}"),
                )
            }
        })?;
    let deadline = Instant::now() + PROBE_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = String::new();
                if let Some(mut pipe) = child.stdout.take() {
                    let _ = pipe.read_to_string(&mut out);
                }
                let line = out.lines().next().unwrap_or("").trim().to_string();
                if !status.success() {
                    return Err((
                        Status::Unknown,
                        format!("{program} --version exited with {status}"),
                    ));
                }
                if line.is_empty() || !line.to_ascii_lowercase().contains(program) {
                    return Err((
                        Status::Unknown,
                        format!("{program} --version returned malformed output"),
                    ));
                }
                return Ok(line.chars().take(120).collect());
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err((Status::Unknown, format!("{program} --version timed out")));
            }
            Err(error) => return Err((Status::Error, format!("{program} probe failed: {error}"))),
        }
    }
}

fn section_keys(text: &str, header: &str) -> Option<Vec<String>> {
    let mut in_section = false;
    let mut found = false;
    let mut keys = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_section = trimmed == header;
            found |= in_section;
            continue;
        }
        if in_section && let Some((key, _)) = trimmed.split_once('=') {
            let key = key.trim().trim_matches('"');
            if !key.is_empty() {
                keys.push(key.to_string());
            }
        }
    }
    found.then_some(keys)
}

fn has_section(text: &str, prefix: &str) -> bool {
    text.lines().any(|line| {
        let t = line.trim();
        t.starts_with(prefix)
    })
}

/// Build the report for `requested` (already resolved against caller CWD by caller).
/// The selected target, via the existing `resolve_project_manifest` authority,
/// determines every project-derived check.
pub(crate) fn build_report(requested: &Path) -> DoctorReport {
    let mut report = DoctorReport::default();
    let manifest = crate::resolve_project_manifest(requested);
    let (project_dir, manifest_text) = match &manifest {
        Ok(path) => {
            let text = fs::read_to_string(path).ok();
            (path.parent().map(Path::to_path_buf), text)
        }
        Err(_) => (None, None),
    };

    let project = match manifest_text.as_deref() {
        None => finding(
            Status::Blocked,
            "Selected path does not resolve to a readable Cargo.toml".into(),
            Some("Pass a project directory or its Cargo.toml to `adze doctor --path`".into()),
        ),
        Some(text) if toml::from_str::<toml::Table>(text).is_err() => finding(
            Status::Blocked,
            "Selected Cargo.toml contains invalid TOML".into(),
            Some("Fix the TOML syntax in the selected Cargo.toml, then rerun `adze doctor`".into()),
        ),
        Some(_) => finding(
            Status::Passed,
            "Selected project manifest Cargo.toml is readable and parses as TOML".into(),
            None,
        ),
    };
    let project_ok = project.status == Status::Passed;
    let _ = report.record(CheckId::Project, project);

    match (probe_version("rustc"), probe_version("cargo")) {
        (Ok(rustc), Ok(cargo)) => {
            let _ = report.record(
                CheckId::Toolchain,
                finding(Status::Passed, format!("{rustc}; {cargo}"), None),
            );
        }
        (Err((status, message)), _) | (_, Err((status, message))) => {
            let _ = report.record(CheckId::Toolchain, finding(status, message,
                Some("Install or repair the Rust toolchain (for example via rustup), then rerun `adze doctor`".into())));
        }
    }

    if !project_ok {
        let _ = report.record(
            CheckId::Dependencies,
            finding(
                Status::NotRun,
                "Dependency check was not run because the project check did not pass".into(),
                Some("Resolve the project check above, then rerun `adze doctor`".into()),
            ),
        );
        let _ = report.record(
            CheckId::Features,
            finding(
                Status::NotRun,
                "Feature check was not run because the project check did not pass".into(),
                Some("Resolve the project check above, then rerun `adze doctor`".into()),
            ),
        );
        return report;
    }
    let text = manifest_text.as_deref().unwrap_or("");
    let dir: &Path = project_dir.as_deref().unwrap_or_else(|| Path::new("."));
    let lock_present = |d: &Path| {
        fs::metadata(d.join("Cargo.lock")).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
    };
    // Cargo places the lockfile at the workspace root, so for workspace
    // members look in ancestor directories whose manifest declares a
    // `[workspace]`.
    let lock_ok = dir.ancestors().enumerate().any(|(depth, d)| {
        lock_present(d)
            && (depth == 0
                || fs::read_to_string(d.join("Cargo.toml"))
                    .is_ok_and(|manifest| has_section(&manifest, "[workspace")))
    });
    let _ = report.record(CheckId::Dependencies, if lock_ok {
        finding(Status::Passed, "Cargo.lock is present; registry and dependency resolution were not contacted".into(), None)
    } else if has_section(text, "[dependencies") || has_section(text, "[dev-dependencies") || has_section(text, "[build-dependencies") {
        finding(Status::Unknown, "Dependencies are declared but no Cargo.lock was found; resolution was not run in read-only mode".into(),
            Some("Run `cargo generate-lockfile` in the project if you want a lockfile, then rerun `adze doctor`".into()))
    } else {
        finding(Status::Passed, "No dependency tables are declared in the selected manifest".into(), None)
    });

    match section_keys(text, "[features]") {
        Some(keys) if !keys.is_empty() => {
            let shown: Vec<String> = keys.iter().take(8).cloned().collect();
            let _ = report.record(
                CheckId::Features,
                finding(
                    Status::Passed,
                    format!(
                        "Features declared in the selected manifest: {}",
                        shown.join(", ")
                    ),
                    None,
                ),
            );
        }
        Some(_) => {
            let _ = report.record(
                CheckId::Features,
                finding(
                    Status::Unknown,
                    "The [features] table declares no features; feature selection was not proven"
                        .into(),
                    Some(
                        "Declare features in Cargo.toml or rerun against the intended manifest"
                            .into(),
                    ),
                ),
            );
        }
        None => {
            let _ = report.record(CheckId::Features, finding(Status::Unknown, "No [features] table was found in the selected manifest; feature selection was not proven".into(),
                Some("Rerun `adze doctor` against a manifest that declares its features".into())));
        }
    }
    report
}

pub(crate) fn run_doctor(path: &Path, format: DoctorFormat) -> u8 {
    let requested: PathBuf = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().map_or_else(|_| path.to_path_buf(), |cwd| cwd.join(path))
    };
    let report = build_report(&requested);
    match format {
        DoctorFormat::Json => println!(
            "{}",
            serde_json::to_string_pretty(&report.as_json())
                .unwrap_or_else(|_| report.as_json().to_string())
        ),
        DoctorFormat::Text => print!("{}", report.render_text()),
    }
    report.summary().exit_code()
}
