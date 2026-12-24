//! Aggregate policy report. Runs every check (advisory) and emits a single
//! Markdown summary at `target/policy/policy-report.md`.

use anyhow::{Context, Result, bail, ensure};
use std::io::Write;
use std::path::Path;

use super::{ensure_report_dir, workspace_root};

pub fn run() -> Result<()> {
    let root = workspace_root()?;
    let dir = ensure_report_dir(&root)?;

    // Run all three even when one cannot produce a report. Advisory findings
    // are Ok, while a failed check may have left an old artifact behind.
    let results = [
        (
            "No-panic",
            "no-panic.md",
            super::no_panic::run_check(super::no_panic::CheckMode::Advisory),
        ),
        (
            "File policy",
            "file-policy.md",
            super::file_policy::run_check(super::Mode::Advisory),
        ),
        (
            "Lint policy",
            "lint-policy.md",
            super::lint_policy::run_check(super::Mode::Advisory),
        ),
    ];

    let mut md = String::from("# Policy report\n\nFindings in these three checks are advisory.\n");
    let mut errors = Vec::new();
    for (title, file, outcome) in results {
        md.push_str(&format!("\n## {title}\n\n"));
        if let Err(error) = outcome.and_then(|()| append_section(&mut md, title, &dir.join(file))) {
            md.push_str(
                "**Check failed.** See the command's error output and rerun after repair.\n",
            );
            errors.push(format!("{title}: {error:#}"));
        }
    }

    let path = dir.join("policy-report.md");
    let mut output = tempfile::NamedTempFile::new_in(&dir)?;
    output.write_all(md.as_bytes())?;
    output
        .persist(&path)
        .with_context(|| format!("writing {}", path.display()))?;
    if !errors.is_empty() {
        bail!(
            "incomplete policy report at {}\n{}",
            path.display(),
            errors.join("\n")
        );
    }
    println!("wrote {}", path.display());
    Ok(())
}

fn append_section(out: &mut String, title: &str, path: &Path) -> Result<()> {
    let body =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    // Do not attribute a different component's output to this check, for
    // example when two component paths are hard links to the same file.
    let (heading, section) = body.split_once('\n').unwrap_or_default();
    ensure!(
        heading.starts_with(&format!("# {title} ")) && !section.trim().is_empty(),
        "unexpected or incomplete report at {}",
        path.display()
    );
    out.push_str(section);
    Ok(())
}
