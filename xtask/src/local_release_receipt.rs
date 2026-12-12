//! Machine-readable receipt for #856 local-registry package-first proof.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::local_registry::{CapturedCommand, PublishedCrate};

pub const SCHEMA_VERSION: &str = "2";
pub const RECEIPT_KIND: &str = "local-registry-package-first";
pub const CLAIM_BOUNDARY: &str = "local archive preparation and observed starter commands; install resolution/binary provenance and cross-platform qualification remain incomplete; not crates.io proof";

pub struct SourceBinding<'a> {
    pub commit: &'a str,
    pub artifacts_dir: &'a Path,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct LocalReleaseReceipt {
    pub schema_version: String,
    pub kind: String,
    pub claim_boundary: String,
    pub source_commit: String,
    pub artifact_directory: String,
    pub archive_provenance: String,
    pub package_first_qualified: bool,
    pub rust_version: String,
    pub target: String,
    pub version: String,
    pub authority: String,
    pub registry: String,
    pub crates: Vec<ReceiptCrate>,
    pub starter_project: String,
    pub commands: Vec<ReceiptCommand>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ReceiptCrate {
    pub publish_order: usize,
    pub name: String,
    pub version: String,
    pub checksum: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ReceiptCommand {
    pub name: String,
    pub argv: Vec<String>,
    pub exit_code: i32,
    pub success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stdout_excerpt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stderr_excerpt: Option<String>,
}

pub fn build_receipt(
    source: SourceBinding<'_>,
    version: &str,
    authority: &str,
    registry: &str,
    published: &[PublishedCrate],
    starter_project: &Path,
    commands: &[CapturedCommand],
) -> Result<LocalReleaseReceipt> {
    let crates = published
        .iter()
        .enumerate()
        .map(|(idx, published)| ReceiptCrate {
            publish_order: idx + 1,
            name: published.name.clone(),
            version: published.version.clone(),
            checksum: published.checksum.clone(),
        })
        .collect();

    Ok(LocalReleaseReceipt {
        schema_version: SCHEMA_VERSION.to_string(),
        kind: RECEIPT_KIND.to_string(),
        claim_boundary: CLAIM_BOUNDARY.to_string(),
        source_commit: source.commit.to_string(),
        artifact_directory: source.artifacts_dir.display().to_string(),
        archive_provenance: "archive-provenance.json".to_string(),
        package_first_qualified: false,
        rust_version: rust_version()?,
        target: host_target()?,
        version: version.to_string(),
        authority: authority.to_string(),
        registry: registry.to_string(),
        crates,
        starter_project: starter_project.display().to_string(),
        commands: commands.iter().map(receipt_command_from_capture).collect(),
    })
}

/// Export copies belong outside the entire owned evidence namespace, not only
/// outside the four known files of the most recent command.
pub fn export_path(root: &Path, path: &Path) -> Result<PathBuf> {
    let absolute = std::env::current_dir()?.join(path);
    let name = absolute
        .file_name()
        .context("receipt export requires a file name")?;
    let parent = fs::canonicalize(absolute.parent().context("receipt export has no parent")?)
        .context("receipt export parent must already exist")?;
    let target = parent.join(name);
    if target.starts_with(fs::canonicalize(root)?) {
        bail!(
            "--receipt-out must be outside the retained evidence directory: {}",
            target.display()
        );
    }
    match fs::symlink_metadata(&target) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(target),
        Err(err) => {
            Err(err).with_context(|| format!("checking receipt export {}", target.display()))
        }
        Ok(_) => bail!("--receipt-out must name a new file: {}", target.display()),
    }
}

pub fn retain_and_export(root: &Path, export: Option<&Path>, json: &str) -> Result<()> {
    let export = export.map(|path| export_path(root, path)).transpose()?;
    write_new(&root.join("journey-observations.json"), json)?;
    if let Some(path) = export {
        write_new(&path, json)?;
    }
    Ok(())
}

fn write_new(path: &Path, json: &str) -> Result<()> {
    let parent = path.parent().context("receipt path has no parent")?;
    let mut file =
        tempfile::NamedTempFile::new_in(parent).context("creating pending release receipt")?;
    file.write_all(json.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path)
        .with_context(|| format!("publishing new receipt {}", path.display()))?;
    Ok(())
}

// Cargo also runs the empty library and doctest suites. Require all three
// generated cases together and allow libtest to schedule them in any order.
fn validate_starter_tests(stdout: &str) -> Result<()> {
    const EXPECTED: [&str; 3] = [
        "test test_bad_input_reports_diagnostics ... ok",
        "test test_generated_parser_respects_precedence ... ok",
        "test test_parse_document_exposes_recovered_document ... ok",
    ];
    let mut lines = stdout.lines().filter(|line| !line.is_empty());
    let mut saw_starter = false;
    while let Some(header) = lines.next() {
        let passed = match header {
            "running 0 tests" => 0,
            "running 3 tests" if !saw_starter => {
                let mut actual = lines.by_ref().take(EXPECTED.len()).collect::<Vec<_>>();
                actual.sort_unstable();
                if actual != EXPECTED {
                    bail!("starter cargo test did not pass all three generated tests");
                }
                saw_starter = true;
                EXPECTED.len()
            }
            _ => bail!(
                "unexpected starter cargo test output: {}",
                excerpt(header, 240)
            ),
        };
        let result = lines
            .next()
            .and_then(|line| line.strip_prefix("test result:"))
            .context("missing starter cargo test summary")?;
        let (counts, filtered) = crate::executed_proof::parse_result_row(result)?;
        if counts.passed != passed || counts.failed != 0 || counts.ignored != 0 || filtered != 0 {
            bail!("starter cargo test summary disagrees with the generated tests");
        }
    }
    if !saw_starter {
        bail!("starter cargo test never ran the three generated tests");
    }
    Ok(())
}

fn parse_precedence_output_matches(stdout: &str) -> bool {
    stdout
        .lines()
        .eq(["Add(Number(1), (), Mul(Number(2), (), Number(3)))"])
}

fn invalid_input_stderr_contains_diagnostics(stderr: &str) -> bool {
    // Cargo can also write build and process messages to stderr.
    let mut lines = stderr.lines();
    lines.any(|line| line == r#"unexpected token "@", expected one of: number at 1:5 (bytes 4..5)"#)
        && lines.next() == Some("1 + @")
        && lines.next() == Some("    ^")
}

pub fn validate_starter_proof(commands: &[CapturedCommand]) -> Result<()> {
    let test = commands
        .first()
        .filter(|command| command.name == "starter-cargo-test")
        .context("starter proof missing cargo test command")?;
    if !test.success() {
        bail!(
            "starter cargo test failed with status {}: stderr={} stdout={}",
            test.exit_code,
            excerpt(&test.stderr, 1600),
            excerpt(&test.stdout, 240)
        );
    }

    validate_starter_tests(&test.stdout)?;

    let [_, parse_ok, parse_bad] = commands else {
        bail!("starter proof requires exactly three commands");
    };
    if parse_ok.name != "starter-parse-valid" || parse_bad.name != "starter-parse-invalid" {
        bail!("starter proof requires valid and invalid parse examples in order");
    }
    if !parse_ok.success() {
        bail!(
            "starter valid parse example failed with status {}: stderr={} stdout={}",
            parse_ok.exit_code,
            excerpt(&parse_ok.stderr, 1600),
            excerpt(&parse_ok.stdout, 240)
        );
    }
    if !parse_precedence_output_matches(&parse_ok.stdout) {
        bail!(
            "starter valid parse output did not match expected precedence shape: {}",
            excerpt(&parse_ok.stdout, 240)
        );
    }

    if parse_bad.exit_code != 1 || !parse_bad.stdout.is_empty() {
        bail!(
            "starter invalid parse expected exit 1 and no value, got exit {}: stdout={} stderr={}",
            parse_bad.exit_code,
            excerpt(&parse_bad.stdout, 240),
            excerpt(&parse_bad.stderr, 1600)
        );
    }
    if !invalid_input_stderr_contains_diagnostics(&parse_bad.stderr) {
        bail!(
            "starter invalid parse stderr missing structured diagnostics: {}",
            excerpt(&parse_bad.stderr, 240)
        );
    }

    Ok(())
}

fn receipt_command_from_capture(command: &CapturedCommand) -> ReceiptCommand {
    ReceiptCommand {
        name: command.name.clone(),
        argv: command.argv.clone(),
        exit_code: command.exit_code,
        success: command.success(),
        stdout_excerpt: excerpt_option(&command.stdout),
        stderr_excerpt: excerpt_option(&command.stderr),
    }
}

fn excerpt_option(text: &str) -> Option<String> {
    if text.trim().is_empty() {
        None
    } else {
        Some(excerpt(text, 240))
    }
}

/// Truncate to at most `max_chars` characters (not bytes), appending `…`
/// when truncation happens. The cut always lands on a character boundary.
fn excerpt(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let mut end = 0;
        for (count, (idx, ch)) in trimmed.char_indices().enumerate() {
            if count == max_chars {
                break;
            }
            end = idx + ch.len_utf8();
        }
        format!("{}…", &trimmed[..end])
    }
}

fn rust_version() -> Result<String> {
    let output = Command::new("rustc")
        .arg("--version")
        .output()
        .context("running rustc --version")?;
    if !output.status.success() {
        bail!(
            "rustc --version failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn host_target() -> Result<String> {
    let output = Command::new("rustc")
        .args(["-vV"])
        .output()
        .context("running rustc -vV")?;
    if !output.status.success() {
        bail!(
            "rustc -vV failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Some(host) = line.strip_prefix("host: ") {
            return Ok(host.trim().to_string());
        }
    }
    bail!("rustc -vV did not report host target");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_receipt_export_on_colliding_paths_preserves_retained_evidence() {
        let owner = tempfile::tempdir().unwrap();
        let root = owner.path().join("evidence");
        let entry = root.join("commands/00000001");
        fs::create_dir_all(&entry).unwrap();
        let completion = entry.join("completion.json");
        fs::write(&completion, b"original observation").unwrap();
        let outside = owner.path().join("export.json");

        for destination in [
            &completion,
            &entry.join("new.json"),
            &entry.join("../00000001/intent-copy.json"),
        ] {
            let err = retain_and_export(&root, Some(destination), "new receipt").unwrap_err();
            assert!(
                err.to_string()
                    .contains("outside the retained evidence directory"),
                "{err:#}"
            );
        }
        assert_eq!(fs::read(&completion).unwrap(), b"original observation");
        assert!(!entry.join("new.json").exists());
        assert!(!entry.join("intent-copy.json").exists());
        assert!(!root.join("journey-observations.json").exists());

        retain_and_export(&root, Some(&outside), "new receipt").unwrap();
        assert_eq!(fs::read(&outside).unwrap(), b"new receipt");
        let err = retain_and_export(&root, Some(&outside), "different").unwrap_err();
        assert!(err.to_string().contains("must name a new file"), "{err:#}");
        assert_eq!(fs::read(&outside).unwrap(), b"new receipt");
        // Even an internal-name collision must not replace previously retained bytes.
        assert!(retain_and_export(&root, None, "different").is_err());
        assert_eq!(
            fs::read(root.join("journey-observations.json")).unwrap(),
            b"new receipt"
        );
        assert_eq!(fs::read(&completion).unwrap(), b"original observation");
    }

    #[test]
    fn parse_precedence_output_accepts_expected_debug_shape() {
        let stdout = "Add(Number(1), (), Mul(Number(2), (), Number(3)))\n";
        assert!(parse_precedence_output_matches(stdout));
    }

    #[test]
    fn parse_precedence_output_rejects_flat_add_chain() {
        let stdout = "Add(Add(Number(1), (), Number(2)), (), Number(3))\n";
        assert!(!parse_precedence_output_matches(stdout));
    }

    #[test]
    fn invalid_input_stderr_requires_structured_diagnostics() {
        assert!(invalid_input_stderr_contains_diagnostics(
            "unexpected token \"@\", expected one of: number at 1:5 (bytes 4..5)\n1 + @\n    ^\n"
        ));
        assert!(!invalid_input_stderr_contains_diagnostics("panic: boom"));
    }

    #[test]
    fn validate_starter_proof_failure_includes_stderr() {
        let commands = vec![CapturedCommand {
            name: "starter-cargo-test".to_string(),
            argv: vec!["cargo".to_string(), "test".to_string()],
            exit_code: 101,
            stdout: String::new(),
            stderr: "error: failed to select a version for `adze`".to_string(),
        }];
        let err = validate_starter_proof(&commands).expect_err("must fail");
        assert!(err.to_string().contains("failed to select a version"));
    }

    fn starter_commands() -> [CapturedCommand; 3] {
        let command = |name: &str, exit_code, stdout: &str, stderr: &str| CapturedCommand {
            name: name.into(),
            argv: vec![],
            exit_code,
            stdout: stdout.into(),
            stderr: stderr.into(),
        };
        [
            command(
                "starter-cargo-test",
                0,
                "\
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

running 3 tests
test test_parse_document_exposes_recovered_document ... ok
test test_generated_parser_respects_precedence ... ok
test test_bad_input_reports_diagnostics ... ok

test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s
",
                "",
            ),
            command(
                "starter-parse-valid",
                0,
                "Add(Number(1), (), Mul(Number(2), (), Number(3)))\n",
                "",
            ),
            command(
                "starter-parse-invalid",
                1,
                "",
                "    Running `target/debug/examples/parse '1 + @'`\nunexpected token \"@\", expected one of: number at 1:5 (bytes 4..5)\n1 + @\n    ^\n",
            ),
        ]
    }

    #[test]
    fn starter_evidence_accepts_lf_and_crlf() {
        let mut commands = starter_commands();
        validate_starter_proof(&commands).unwrap();
        for command in &mut commands {
            command.stdout = command.stdout.replace('\n', "\r\n");
            command.stderr = command.stderr.replace('\n', "\r\n");
        }
        validate_starter_proof(&commands).unwrap();
    }

    #[test]
    fn starter_evidence_requires_the_complete_ordered_plan() {
        let mut commands = starter_commands().to_vec();
        assert!(validate_starter_proof(&commands[..2]).is_err());
        commands.swap(1, 2);
        assert!(validate_starter_proof(&commands).is_err());
        commands.swap(1, 2);
        commands.push(commands[1].clone());
        assert!(validate_starter_proof(&commands).is_err());
    }

    #[test]
    fn starter_evidence_requires_the_three_generated_tests_in_one_successful_run() {
        let mut commands = starter_commands();
        let original = &commands[0].stdout;
        for wrong in [
            String::new(),
            original.split("running 3 tests").next().unwrap().to_owned(),
            original.replace(
                "test_bad_input_reports_diagnostics",
                "test_generated_parser_respects_precedence",
            ),
            original.replace("test_generated_parser_respects_precedence", "placeholder"),
            original.replace(
                "test_parse_document_exposes_recovered_document ... ok",
                "test_parse_document_exposes_recovered_document ... ignored",
            ),
            original.replace("3 passed", "2 passed"),
            original.replace("running 3 tests", "running 2 tests"),
            original.replace("0 filtered out", "1 filtered out"),
            original.replace("0 ignored", "1 ignored"),
            original.replace("finished in 0.02s", "unfinished"),
            original.repeat(2),
        ] {
            commands[0].stdout = wrong;
            assert!(
                validate_starter_proof(&commands).is_err(),
                "accepted {:?}",
                commands[0].stdout
            );
        }
    }

    #[test]
    fn starter_evidence_rejects_wrong_values_and_extra_parse_results() {
        let mut commands = starter_commands();
        for wrong in [
            "Add(Number(1), (), Mul(Number(3), (), Number(2)))",
            "Mul(Number(1), (), Add(Number(2), (), Number(3)))",
            "Number(1)\nAdd(Number(1), (), Mul(Number(2), (), Number(3)))",
        ] {
            commands[1].stdout = wrong.into();
            assert!(
                validate_starter_proof(&commands).is_err(),
                "accepted {wrong}"
            );
        }
    }

    #[test]
    fn starter_evidence_rejects_unrelated_failures_and_prefix_success() {
        let mut commands = starter_commands();
        let original = &commands[2].stderr;
        for wrong in [
            "downloaded 1024 bytes from server".to_owned(),
            "expected one of: number".to_owned(),
            original.replace("4..5", "3..4"),
            original.replace("    ^", "   ^"),
            original.replace("1 + @\n", "2 + @\n"),
            original.replace("number", "plus"),
            original.replace("\"@\"", "\"!\""),
        ] {
            commands[2].stderr = wrong;
            assert!(
                validate_starter_proof(&commands).is_err(),
                "accepted {:?}",
                commands[2].stderr
            );
        }
        for status in [0, 23, 101] {
            let mut commands = starter_commands();
            commands[2].exit_code = status;
            assert!(
                validate_starter_proof(&commands).is_err(),
                "accepted exit {status}"
            );
        }
        let mut commands = starter_commands();
        commands[2].stdout = "Number(1)\n".into();
        assert!(validate_starter_proof(&commands).is_err());
    }

    #[test]
    fn test_excerpt_multibyte_input_truncates_on_char_boundary() {
        // Regression: byte 239 splits the two-byte 'é' at the 240-char limit.
        let input = "é".repeat(241);
        let result = excerpt(&input, 240);
        assert_eq!(result.chars().count(), 241, "240 chars plus ellipsis");
        assert!(result.ends_with('…'));
    }

    #[test]
    fn test_excerpt_respects_char_limit_across_unicode_widths() {
        assert_eq!(excerpt("", 240), "");
        assert_eq!(excerpt("hello", 240), "hello");
        assert_eq!(excerpt("hello", 5), "hello");
        assert_eq!(excerpt("hello!", 5), "hello…");
        // Three- and four-byte characters count once each.
        assert_eq!(excerpt("€€€€", 3), "€€€…");
        assert_eq!(excerpt("🦀🦀🦀🦀", 2), "🦀🦀…");
        // A combining sequence is bounded per char, never split mid-scalar.
        let combining = "e\u{301}".repeat(10);
        let result = excerpt(&combining, 4);
        assert_eq!(result, "e\u{301}e\u{301}…");
    }

    #[test]
    fn test_receipt_command_excerpt_preserves_unicode_output() {
        let command = CapturedCommand {
            name: "starter-cargo-test".to_string(),
            argv: vec!["cargo".to_string(), "test".to_string()],
            exit_code: 101,
            stdout: String::new(),
            stderr: "é".repeat(300),
        };
        let receipt_command = receipt_command_from_capture(&command);
        let excerpted = receipt_command
            .stderr_excerpt
            .as_deref()
            .expect("long stderr should produce an excerpt");
        assert_eq!(excerpted.chars().count(), 241);
        let json = serde_json::to_string(&receipt_command).expect("receipt serializes");
        assert!(json.contains("é"), "serialized receipt keeps valid UTF-8");
    }

    #[test]
    fn receipt_serializes_required_fields() {
        let receipt = LocalReleaseReceipt {
            schema_version: SCHEMA_VERSION.to_string(),
            kind: RECEIPT_KIND.to_string(),
            claim_boundary: CLAIM_BOUNDARY.to_string(),
            source_commit: "abc123".to_string(),
            artifact_directory: "/tmp/owned-release-evidence".to_string(),
            archive_provenance: "archive-provenance.json".to_string(),
            package_first_qualified: false,
            rust_version: "rustc 1.95.0".to_string(),
            target: "x86_64-unknown-linux-gnu".to_string(),
            version: "0.10.0".to_string(),
            authority: "policy/release-graph.toml".to_string(),
            registry: "adze-local".to_string(),
            crates: vec![ReceiptCrate {
                publish_order: 1,
                name: "adze".to_string(),
                version: "0.10.0".to_string(),
                checksum: "deadbeef".to_string(),
            }],
            starter_project: "/tmp/calc".to_string(),
            commands: vec![ReceiptCommand {
                name: "starter-cargo-test".to_string(),
                argv: vec!["cargo".to_string(), "test".to_string()],
                exit_code: 0,
                success: true,
                stdout_excerpt: None,
                stderr_excerpt: None,
            }],
        };

        let json = serde_json::to_string(&receipt).expect("serialize receipt");
        assert!(json.contains("\"schema_version\":\"2\""));
        assert!(json.contains("\"source_commit\":\"abc123\""));
        assert!(json.contains("\"package_first_qualified\":false"));
        assert!(json.contains("archive-provenance.json"));
        assert!(json.contains("\"checksum\":\"deadbeef\""));
        assert!(json.contains("\"starter-cargo-test\""));
    }
}
