//! Exercise both build-script entry points in an isolated Cargo project.
#[test]
fn test_build_script_grammar_error_names_exact_source_path_and_cause() -> anyhow::Result<()> {
    let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or_else(|| anyhow::anyhow!("tool belongs to repository"))?;
    let fixture = tempfile::Builder::new()
        .prefix("adze-build-error-")
        .tempdir()?;
    std::fs::create_dir(fixture.path().join("src"))?;
    std::fs::write(fixture.path().join("src/lib.rs"), "")?;
    let grammar = fixture.path().join("invalid grammar é.rs");
    std::fs::write(
        &grammar,
        r#"#[adze::grammar("diagnostic")]
mod grammar {
    #[adze::language]
    pub struct Root {}
}
"#,
    )?;
    std::fs::write(
        fixture.path().join("Cargo.toml"),
        format!(
            r#"[package]
name = "adze-build-error-consumer"
version = "0.0.0"
edition = "2024"
[workspace]
[build-dependencies]
adze-tool = {{ path = {:?} }}
"#,
            repository.join("tool")
        ),
    )?;
    std::fs::copy(
        repository.join("Cargo.lock"),
        fixture.path().join("Cargo.lock"),
    )?;
    std::fs::write(
        fixture.path().join("build.rs"),
        format!(
            "fn main() {{ adze_tool::build_parsers(std::path::Path::new({:?})); }}",
            grammar
        ),
    )?;
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| repository.join("target"))
        .join("build-script-error-consumer");
    let target = std::path::absolute(target)?;
    let run = |pure: bool| {
        let mut check = std::process::Command::new(env!("CARGO"));
        check
            .args(["check", "--offline", "--manifest-path"])
            .arg(fixture.path().join("Cargo.toml"))
            .current_dir(fixture.path())
            .env("CARGO_TARGET_DIR", &target)
            .env_remove("CARGO_BUILD_BUILD_DIR")
            .env_remove("CARGO_FEATURE_PURE_RUST")
            .env_remove("ADZE_USE_PURE_RUST")
            .env_remove("ADZE_EMIT_ARTIFACTS");
        if pure {
            check.env("ADZE_USE_PURE_RUST", "1");
        }
        check.output()
    };
    let output = run(false)?;
    assert!(
        !output.status.success(),
        "malformed annotated grammar must fail its real build script"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    let expected = format!(
        "adze: failed to generate grammars from {}: struct Root has no non-skipped fields",
        grammar.display()
    );
    assert!(
        stderr.contains(&expected),
        "expected exact build-script source path and cause {expected:?}; stderr:\n{stderr}"
    );
    assert!(
        stderr.contains("4 |     pub struct Root {}\n    | "),
        "missing source line in the C build; stderr:\n{stderr}"
    );

    // Required Rust generation prints the located cause itself. The panic that
    // stops the script must not print it a second time.
    let output = run(true)?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "malformed grammar accepted");
    assert!(
        stderr.contains("Failed to build pure-Rust parser: ")
            && stderr.contains(&format!(
                "adze: failed to generate pure-Rust parsers from {}",
                grammar.display()
            ))
            && stderr
                .matches("struct Root has no non-skipped fields")
                .count()
                == 1,
        "expected the cause exactly once; stderr:\n{stderr}"
    );

    // The line of the declaration follows the cause, with a marker.
    assert!(
        stderr.contains("4 |     pub struct Root {}\n    | "),
        "missing source line; stderr:\n{stderr}"
    );

    // A file that is not valid Rust has a position and a source line too.
    let valid = std::fs::read_to_string(&grammar)?;
    std::fs::write(&grammar, valid.replace("struct Root {}", "struct Root {"))?;
    let output = run(true)?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success()
            && stderr.contains(&format!("{}:2:13: ", grammar.display()))
            && stderr.contains("2 | mod grammar {\n    |             ^"),
        "missing root syntax position; stderr:\n{stderr}"
    );
    assert!(
        stderr.contains("this `{` has no matching closing bracket"),
        "missing reason; stderr:\n{stderr}"
    );

    // The end of an unfinished file has no token, but it has a place.
    std::fs::write(&grammar, format!("{valid}\npub struct Rest\n"))?;
    for pure in [true, false] {
        let output = run(pure)?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success()
                && stderr.contains(&format!(
                    "{}:7:16: unexpected end of input",
                    grammar.display()
                ))
                && stderr.contains("7 | pub struct Rest\n    |                ^"),
            "missing end position on pure={pure}; stderr:\n{stderr}"
        );
    }

    // Tree-sitter's own error has no place. The warning about the Rust parser
    // does, and its source line is a warning too.
    std::fs::write(
        &grammar,
        valid.replace(
            "Root {}",
            "Root { #[adze::leaf(pattern = \"[a\")] name: String }",
        ),
    )?;
    let output = run(false)?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    let marker = format!("0.0.0:   | {}^^^^", " ".repeat(45));
    assert!(
        !output.status.success()
            && stderr.contains(
                "0.0.0: 4 |     pub struct Root { #[adze::leaf(pattern = \"[a\")] name: String }\n"
            )
            && stderr.contains(&marker),
        "missing source line in the warning; stderr:\n{stderr}"
    );
    std::fs::write(&grammar, valid)?;

    // The documented entry uses Cargo's Result termination. An Err from
    // generation must reach it without a panic or a successful fallback.
    std::fs::write(
        fixture.path().join("build.rs"),
        format!(
            r#"fn main() -> Result<(), Box<dyn std::error::Error>> {{
    adze_tool::try_build_parsers(std::path::Path::new({grammar:?}))?;
    Ok(())
}}"#
        ),
    )?;
    for pure in [false, true] {
        let output = run(pure)?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "malformed grammar accepted");
        let stage = if pure {
            "adze: failed to generate pure-Rust parsers from"
        } else {
            "adze: failed to generate grammars from"
        };
        assert!(
            stderr.contains(&format!("{stage} {}", grammar.display()))
                && stderr.contains("struct Root has no non-skipped fields")
                && !stderr.contains("panicked at"),
            "missing source, cause or clean Result termination on pure={pure}:\n{stderr}"
        );
    }

    // The same project can recover. A real failing scanner must return
    // through the C build error, and cannot affect a forced Rust build.
    std::fs::write(
        &grammar,
        r#"#[adze::grammar("diagnostic")]
mod grammar {
    #[adze::language]
    pub struct Root {
        #[adze::leaf(pattern = r"[0-9]+")]
        pub value: String,
    }
}
"#,
    )?;
    let scanner = fixture.path().join("src/scanner.c");
    std::fs::write(&scanner, "#error adze_scanner_control\n")?;
    let failure = run(false)?;
    let stderr = String::from_utf8_lossy(&failure.stderr);
    assert!(
        !failure.status.success()
            && stderr.contains("adze_scanner_control")
            && stderr.contains("compiling generated parser.c")
            && stderr.contains(&format!(
                "C parser for diagnostic from {}",
                grammar.display()
            ))
            && !stderr.contains("panicked at"),
        "expected a returned C compilation failure:\n{stderr}"
    );
    let pure = run(true)?;
    assert!(
        pure.status.success(),
        "forced pure Rust ran the broken C scanner or failed to recover:\n{}",
        String::from_utf8_lossy(&pure.stderr)
    );
    std::fs::write(scanner, "int adze_scanner_control(void) { return 0; }\n")?;
    let repaired = run(false)?;
    assert!(
        repaired.status.success(),
        "repaired C build failed:\n{}",
        String::from_utf8_lossy(&repaired.stderr)
    );
    Ok(())
}

#[cfg(feature = "build_parsers")]
#[test]
fn missing_out_dir_is_a_contextual_error() -> anyhow::Result<()> {
    // A child keeps the process-wide environment stable for other tests.
    const CHILD: &str = "ADZE_TEST_MISSING_OUTPUT_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let error = adze_tool::try_build_parsers(std::path::Path::new("input é.rs")).unwrap_err();
        assert!(error.downcast_ref::<std::env::VarError>().is_some());
        let message = format!("{error:#}");
        assert!(
            message.contains("input é.rs") && message.contains("OUT_DIR"),
            "{message}"
        );
        return Ok(());
    }
    let output = std::process::Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "missing_out_dir_is_a_contextual_error",
            "--format",
            "pretty",
        ])
        .env(CHILD, "1")
        .env_remove("OUT_DIR")
        .output()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success()
            && stdout.contains("test missing_out_dir_is_a_contextual_error ... ok"),
        "missing OUT_DIR control did not run:\n{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}
