//! Bounded, read-only setup checks for the selected project (#1131).
//! No dependency resolution, builds, package downloads or lockfile writes.

mod project;
mod toolchain;

use crate::doctor_report::{CheckId, DoctorReport, Finding, Status};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DoctorFormat {
    Text,
    Json,
}

fn passed(message: impl Into<String>) -> Finding {
    Finding {
        status: Status::Passed,
        message: message.into(),
        next_action: None,
    }
}

fn problem(status: Status, message: impl Into<String>, action: impl Into<String>) -> Finding {
    Finding {
        status,
        message: message.into(),
        next_action: Some(action.into()),
    }
}

fn read_text(path: &Path, limit: u64) -> Option<String> {
    let metadata = path.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > limit {
        return None;
    }
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(limit + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() as u64 <= limit).then_some(text)
}

const MANIFEST_LIMIT: u64 = 1024 * 1024;

fn selected(requested: &Path) -> Result<(PathBuf, toml::Table), Finding> {
    // Say which selection failed without echoing the path itself.
    let blocked = |message: &str| {
        problem(
            Status::Blocked,
            message,
            "Pass a project directory or its Cargo.toml to 'adze doctor --path'",
        )
    };
    let unreadable = || blocked("Selected Cargo.toml is not a readable file of at most 1 MiB");
    let path = crate::resolve_project_manifest(requested).map_err(|_| {
        blocked(match requested.symlink_metadata() {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                "Selected path does not exist"
            }
            Err(_) => "Selected path could not be inspected",
            Ok(_) if requested.is_dir() => {
                // A directory, dangling link or inaccessible entry named
                // Cargo.toml is different from an absent manifest.
                match requested.join("Cargo.toml").symlink_metadata() {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        "Selected directory does not contain a Cargo.toml"
                    }
                    _ => return unreadable(),
                }
            }
            Ok(_)
                if requested
                    .file_name()
                    .is_some_and(|name| name == "Cargo.toml") =>
            {
                return unreadable();
            }
            Ok(_) if requested.is_file() => {
                "Selected file is not named Cargo.toml; pass the manifest or its directory"
            }
            Ok(_) => "Selected path is not a directory or a Cargo.toml",
        })
    })?;
    let dir = path
        .parent()
        .and_then(|p| p.canonicalize().ok())
        .ok_or_else(unreadable)?;
    let text = read_text(&path, MANIFEST_LIMIT).ok_or_else(unreadable)?;
    let table = toml::from_str(&text).map_err(|_| {
        problem(
            Status::Blocked,
            "Selected Cargo.toml contains invalid TOML",
            "Fix the TOML syntax in the selected Cargo.toml, then rerun the same doctor command from the original directory.",
        )
    })?;
    Ok((dir, table))
}

fn project_check(manifest: &toml::Table) -> Finding {
    // The selected package helps distinguish a --path target from the caller.
    // A parsed TOML string need not be a safe or even a valid Cargo name.
    let name = manifest
        .get("package")
        .and_then(|package| package.get("name"))
        .and_then(toml::Value::as_str)
        .filter(|name| {
            (1..=64).contains(&name.len())
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        });
    match name {
        Some(name) => passed(format!(
            "Selected Cargo.toml parses as TOML and declares package '{name}'"
        )),
        None => passed("Selected Cargo.toml is readable and parses as TOML"),
    }
}

pub(crate) fn build_report(requested: &Path) -> anyhow::Result<DoctorReport> {
    use CheckId::{Dependencies, Features, Project, Toolchain};
    let mut report = DoctorReport::default();
    let mut add = |id, row| report.record(id, row).map_err(anyhow::Error::msg);
    let (dir, manifest) = match selected(requested) {
        Ok(project) => project,
        Err(error) => {
            add(Project, error)?;
            for check in [Toolchain, Dependencies, Features] {
                add(
                    check,
                    problem(
                        Status::NotRun,
                        "No readable target project was selected",
                        "Resolve the project check, then retry from the original directory with the intended --path.",
                    ),
                )?;
            }
            return Ok(report);
        }
    };
    add(Project, project_check(&manifest))?;
    add(Toolchain, toolchain::check(&dir, &manifest)?)?;
    add(Dependencies, project::dependencies(&dir, &manifest))?;
    add(Features, project::features(&dir, &manifest))?;
    Ok(report)
}

pub(crate) fn run_doctor(path: &Path, format: DoctorFormat) -> anyhow::Result<u8> {
    let requested = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let report = build_report(&requested)?;
    match format {
        DoctorFormat::Json => println!("{}", serde_json::to_string_pretty(&report.as_json())?),
        DoctorFormat::Text => print!("{}", report.render_text()),
    }
    Ok(report.summary().exit_code())
}
