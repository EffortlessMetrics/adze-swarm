//! Native acquisition/publication controls for disabled cache groundwork.
//!
//! Cargo supplies the exact real CLI bootstrap. The tiny dependency-free Cargo
//! package is an owned process fixture, not an Adze-generated grammar and not a
//! warm-cache acceptance oracle. Existing generated parser canaries stay separate.
#![cfg(any(target_os = "linux", windows))]

#[path = "../src/nesting.rs"]
#[allow(dead_code)] // The command itself starts the parser stack.
mod nesting;
#[path = "../src/runner_build_dir.rs"]
#[allow(dead_code)] // The ordinary parse path is not part of this target.
mod runner_build_dir;
#[path = "../src/runner_build_inputs.rs"]
mod runner_build_inputs;
#[path = "../src/runner_cache.rs"]
mod runner_cache;
#[path = "../src/runner_cache_io.rs"]
mod runner_cache_io;
#[path = "../src/runner_cache_store.rs"]
mod runner_cache_store;
#[path = "../src/runner_custody.rs"]
mod runner_custody;
#[path = "../src/runner_invocation.rs"]
mod runner_invocation;
#[cfg(windows)]
#[path = "../src/runner_private_root_windows.rs"]
mod runner_private_root_windows;
#[cfg(target_os = "linux")]
#[path = "../src/runner_process.rs"]
mod runner_process;
#[path = "../src/runner_protocol.rs"]
mod runner_protocol;
#[cfg(target_os = "linux")]
#[path = "../src/runner_warden.rs"]
#[allow(dead_code)] // Bootstrap is exercised by launching the actual CLI.
mod runner_warden;
#[cfg(windows)]
#[path = "../src/runner_windows.rs"]
#[allow(dead_code)] // The non-runner probe adapter is tested by doctor_cli.
mod runner_windows;
#[cfg(windows)]
#[path = "../src/runner_windows_handles.rs"]
mod runner_windows_handles;
#[cfg(windows)]
#[path = "../src/runner_windows_request.rs"]
mod runner_windows_request;

use runner_build_inputs::BuildInputs;
use runner_invocation::{OwnedCleanupReceipt, ProcessFailure, ProcessRunner, RunnerInvocation};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const PAYLOAD: &str = "{\"schema\":\"adze.ambiguity.v1\",\"document_schema\":\"adze.document.v1\",\"language\":{\"name\":\"fixture\"},\"ambiguities\":[]}\n";

// The fixed bytes below are a native process/transport fixture, never a claim
// that a fake producer proves generated parser behavior.
const FIXTURE_MAIN: &str = r##"use std::io::Write;
const GRAMMAR: &str = include_str!("../grammar/grammar space λ.rs");
fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.is_empty() {
        println!("owned fixture {GRAMMAR}");
    } else if args[0] == "--failure" {
        std::io::stdout().write_all(b"purported success bytes\n").unwrap();
        eprintln!("Error: owned fixture failure");
        std::process::exit(37);
    } else {
        assert_eq!(args.len(), 3);
        assert_eq!(args[0], "input space λ.txt");
        assert_eq!(args[1], "ambiguity-json");
        assert_eq!(args[2], "--adze-static-runner-protocol=2");
        assert_eq!(std::env::var_os("ADZE_USE_PURE_RUST"), Some("1".into()));
        let payload = "{\"schema\":\"adze.ambiguity.v1\",\"document_schema\":\"adze.document.v1\",\"language\":{\"name\":\"fixture\"},\"ambiguities\":[]}\n";
        println!("{{\"protocol\":\"adze.static-runner\",\"version\":2,\"operation\":\"ambiguity-json\",\"terminal\":\"output\",\"payload_bytes\":{}}}", payload.len());
        std::io::stdout().write_all(payload.as_bytes()).unwrap();
        eprintln!("legitimate fixture stderr");
    }
}
"##;

fn save_error(directory: &Path, error: &anyhow::Error) {
    static NO_STDOUT: Vec<u8> = Vec::new();
    let _ = std::fs::write(directory.join("last-error.txt"), format!("{error:#}\n"));
    let channels = error
        .downcast_ref::<runner_cache::CargoFailed>()
        .map(|failed| (&NO_STDOUT, &failed.stderr));
    #[cfg(target_os = "linux")]
    let channels = channels.or_else(|| {
        error
            .downcast_ref::<runner_warden::WardenObservation>()
            .map(|failed| (&failed.stdout.bytes, &failed.stderr.bytes))
            .or_else(|| {
                error
                    .downcast_ref::<runner_process::CaptureError>()
                    .map(|failed| (&failed.stdout, &failed.stderr))
            })
    });
    #[cfg(windows)]
    let channels = channels.or_else(|| {
        error
            .downcast_ref::<runner_windows::CaptureError>()
            .map(|failed| (&failed.stdout, &failed.stderr))
    });
    if let Some((stdout, stderr)) = channels {
        let _ = std::fs::write(directory.join("last-error.stdout"), stdout);
        let _ = std::fs::write(directory.join("last-error.stderr"), stderr);
    }
}

fn require<T>(result: anyhow::Result<T>, directory: &Path) -> T {
    match result {
        Ok(value) => value,
        Err(error) => {
            save_error(directory, &error);
            #[cfg(target_os = "linux")]
            if let Some(signal) = error
                .downcast_ref::<runner_process::CaptureError>()
                .and_then(runner_process::CaptureError::cancellation)
                .or_else(|| {
                    error
                        .downcast_ref::<runner_process::Cancellation>()
                        .copied()
                })
            {
                eprintln!(
                    "native cache control cancelled; fixture {}: {error:#}",
                    directory.display()
                );
                runner_process::exit_after_cancellation(signal);
            }
            #[cfg(windows)]
            if let Some(event) = error
                .downcast_ref::<runner_windows::CaptureError>()
                .and_then(runner_windows::CaptureError::cancellation)
            {
                eprintln!(
                    "native cache control cancelled; fixture {}: {error:#}",
                    directory.display()
                );
                std::process::exit(event.exit_code());
            }
            panic!(
                "native cache control failed; fixture {}: {error:#}",
                directory.display()
            );
        }
    }
}

fn capture_fixture(
    process: &ProcessRunner,
    executable: &Path,
    owner: [u8; 32],
    args: Vec<OsString>,
    directory: &Path,
) -> (std::process::Output, Option<OwnedCleanupReceipt>) {
    let (captured, receipt) = require(
        process.capture_owned(
            &RunnerInvocation {
                program: executable.as_os_str().to_owned(),
                args,
                environment: vec![("ADZE_USE_PURE_RUST".into(), "1".into())],
                isolated_in: None,
            },
            owner,
        ),
        directory,
    );
    let custody = captured.custody();
    let output = require(captured.into_runner_output(), directory);
    // A failed leader is still a real process result. The Linux warden
    // deliberately issues a success receipt only for a clean leader.
    #[cfg(target_os = "linux")]
    assert_eq!(custody.is_some(), output.status.success());
    #[cfg(windows)]
    assert_eq!(custody, Some(runner_custody::CustodyEvidence::JobEmpty));
    // A failed runner has still been cleaned up.
    assert!(
        receipt
            .as_ref()
            .is_some_and(|receipt| receipt.is_for(&owner))
    );
    (output, receipt)
}

fn native_contract(directory: &Path) {
    let cli = PathBuf::from(env!("CARGO_BIN_EXE_adze"));
    assert!(
        cli.is_file(),
        "Cargo's exact CLI artifact must exist: {}",
        cli.display()
    );
    eprintln!("native cache bootstrap: {}", cli.display());
    let process = ProcessRunner { bootstrap: cli };
    #[cfg(windows)]
    assert!(runner_windows::bootstrap_if_requested().is_none());

    // Real compiler acquisition remains required. The pure path/content units
    // deliberately do not claim to have launched rustc.
    let root = directory.join("cache");
    let cargo_home = directory.join("cargo home");
    std::fs::create_dir(&root).unwrap();
    std::fs::create_dir(&cargo_home).unwrap();
    // CI may select a compiler wrapper, which refuses the cache. This fixture
    // needs no registry, so give it an empty Cargo home of its own.
    let environment: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(name, _)| {
            // Windows names have no fixed case.
            let name = name.to_str().map(str::to_ascii_uppercase);
            name.is_none_or(|name| {
                !name.starts_with("RUSTC")
                    && !name.starts_with("CARGO_BUILD_")
                    && !name.ends_with("_RUNNER")
                    && name != "CARGO_HOME"
            })
        })
        .chain([
            ("CARGO_HOME".into(), cargo_home.into()),
            // Neither is listed, so the build must not see them.
            ("CARGO_REGISTRY_TOKEN".into(), "planted".into()),
            ("RUST_LOG".into(), "planted".into()),
        ])
        .collect();
    let grammar = directory.join("grammar space λ.rs");
    std::fs::write(&grammar, "// pinned").unwrap();
    // The build script reports the variables it can read.
    let spec = || {
        runner_cache::RunnerSpec {
        grammar: &grammar,
        module: "fixture",
        package: "adze-cli-parse-runner",
        cargo_toml: "[package]\nname = \"adze-cli-parse-runner\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n".into(),
        build_rs: r#"fn main() {
    let names: Vec<_> = std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .collect();
    std::fs::write("variables.txt", names.join("\n")).unwrap();
}"#
        .into(),
        main_rs: FIXTURE_MAIN.into(),
    }
    };
    let acquire = |spec: &runner_cache::RunnerSpec<'_>| {
        require(
            BuildInputs::acquire(spec, &root, environment.clone(), &process),
            directory,
        )
        .expect("pinned build inputs")
    };
    let fingerprint = require(
        runner_cache::probe_rustc(&process, &root, &environment),
        directory,
    )
    .expect("real rustc must supply a successful fingerprint");
    assert!(
        fingerprint
            .lines()
            .any(|line| line.starts_with("release: ") && line.len() > 9)
    );
    assert!(
        fingerprint
            .lines()
            .any(|line| line.starts_with("host: ") && line.len() > 6)
    );
    let inputs = acquire(&spec());
    // The first answer is remembered for this process.
    assert_eq!(
        require(
            runner_cache::rustc_fingerprint(&process, &root, &environment),
            directory
        )
        .as_deref(),
        Some(fingerprint.as_str())
    );
    eprintln!("native cache fingerprint:\n{fingerprint}");
    std::fs::write(directory.join("fingerprint.txt"), &fingerprint).unwrap();

    let config = runner_cache::CacheConfig {
        root: root.clone(),
        max_entries: 2,
    };
    // The compiler must read the pinned copy, not the file as it is now.
    std::fs::write(&grammar, "// edited after pinning").unwrap();
    assert!(inputs.recorded_lock(&root).is_none());
    let staging = runner_cache::Scratch::claim(&root).expect("owned staging");
    let built = require(
        runner_cache::build_and_publish(&inputs, &config, &staging, &process),
        directory,
    );
    let lock = inputs
        .recorded_lock(&root)
        .expect("the resolution is recorded");
    let key = inputs.key(&lock);
    let edited = acquire(&spec());
    assert_eq!(edited.recorded_lock(&root).as_ref(), Some(&lock));
    assert_ne!(edited.key(&lock), key);
    let visible = std::fs::read_to_string(staging.path().join("variables.txt")).unwrap();
    let visible: Vec<_> = visible.lines().collect();
    let listed = inputs
        .cargo(staging.path(), staging.path(), &[])
        .environment;
    let listed: Vec<_> = listed
        .iter()
        .filter_map(|(name, _)| name.to_str())
        .collect();
    for name in &visible {
        let from_cargo = ["CARGO", "RUST", "DEP_"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
            || [
                "OUT_DIR",
                "TARGET",
                "HOST",
                "NUM_JOBS",
                "OPT_LEVEL",
                "PROFILE",
                "DEBUG",
                "PWD",
                "LD_LIBRARY_PATH",
                "PATH",
            ]
            .contains(name);
        assert!(
            from_cargo || listed.iter().any(|kept| kept.eq_ignore_ascii_case(name)),
            "the build saw {name}"
        );
    }
    for planted in ["CARGO_REGISTRY_TOKEN", "RUST_LOG"] {
        assert!(!visible.contains(&planted), "the build saw {planted}");
    }
    let scratch = staging.path().to_owned();
    drop(staging);
    assert!(!scratch.exists(), "scratch outlived a finished build");
    assert!(
        std::env::vars_os().any(|(name, _)| {
            name.to_str()
                .is_some_and(|name| !visible.iter().any(|kept| kept.eq_ignore_ascii_case(name)))
        }),
        "this process has no variable to withhold"
    );
    let runner_cache::CachedBuild::Ready(lease) = built else {
        panic!("expected owned fixture publication")
    };
    let active = lease.start().unwrap();
    let executable = active.executable().unwrap();
    assert_eq!(
        executable
            .extension()
            .and_then(|extension| extension.to_str()),
        if cfg!(windows) { Some("exe") } else { None }
    );
    let (output, other_receipt) = capture_fixture(
        &process,
        &executable,
        active.binding(),
        Vec::new(),
        directory,
    );
    assert!(
        output.status.success(),
        "owned executable failed: {output:?}"
    );
    assert_eq!(output.stdout, b"owned fixture // pinned\n");
    let Err(completion) = runner_cache::finalize_execution(active, Ok(output), None) else {
        panic!("generic successful Output fabricated empty-owner release")
    };
    assert!(
        completion
            .downcast_ref::<runner_cache_store::StoreError>()
            .is_some()
    );
    let Err(completion) = runner_cache::finish_cached_build(Err(completion)) else {
        panic!("successful fixture execution followed by finalization refusal became a fresh retry")
    };
    save_error(directory, &completion);
    let inspected =
        require(runner_cache::validate_entry(&config, &key), directory).expect("published fixture");
    inspected.cancel().unwrap();
    // Preserve the prior oracle: isolated publication never grants production
    // lookup/build admission, even after a complete fixture entry exists.
    assert!(runner_cache::lookup(&spec()).is_none());
    assert!(matches!(
        require(runner_cache::build_cached(&spec(), &process), directory),
        runner_cache::CachedBuild::Unavailable
    ));

    assert_eq!(runner_protocol::PROTOCOL_NAME, "adze.static-runner");
    assert_eq!(
        runner_protocol::request_token(),
        "--adze-static-runner-protocol=2"
    );
    let framed_lease = require(runner_cache::validate_entry(&config, &key), directory)
        .expect("framed fixture lease")
        .start()
        .unwrap();
    let framed_executable = framed_lease.executable().unwrap();
    let (mut framed, _) = capture_fixture(
        &process,
        &framed_executable,
        framed_lease.binding(),
        vec![
            "input space λ.txt".into(),
            "ambiguity-json".into(),
            runner_protocol::request_token().into(),
        ],
        directory,
    );
    assert!(
        framed.status.success(),
        "framed native fixture failed: {framed:?}"
    );
    assert_eq!(framed.stderr, b"legitimate fixture stderr\n");
    require(
        runner_protocol::unframe(&mut framed.stdout, "ambiguity-json"),
        directory,
    );
    assert_eq!(framed.stdout, PAYLOAD.as_bytes());
    let error = framed_lease.finish(other_receipt).unwrap_err();
    assert!(
        error.to_string().contains("another execution owner"),
        "{error}"
    );
    // The first two executions stay reserved. A receipt for the lease itself
    // releases it, whether the runner succeeded or failed.
    let released = require(runner_cache::validate_entry(&config, &key), directory)
        .expect("released fixture lease")
        .start()
        .unwrap();
    let executable = released.executable().unwrap();
    let (output, receipt_released) = capture_fixture(
        &process,
        &executable,
        released.binding(),
        Vec::new(),
        directory,
    );
    let output = require(
        runner_cache::finalize_execution(released, Ok(output), receipt_released),
        directory,
    );
    assert!(output.status.success());
    let failed_lease = require(runner_cache::validate_entry(&config, &key), directory)
        .expect("failure fixture lease")
        .start()
        .unwrap();
    let failed_executable = failed_lease.executable().unwrap();
    let (failure, receipt) = capture_fixture(
        &process,
        &failed_executable,
        failed_lease.binding(),
        vec!["--failure".into()],
        directory,
    );
    assert_eq!(failure.status.code(), Some(37));
    assert_eq!(failure.stdout, b"purported success bytes\n");
    assert_eq!(failure.stderr, b"Error: owned fixture failure\n");
    failed_lease.finish(receipt).unwrap();

    // A generic zero exit must never authorize admission.
    let unverified = runner_custody::CapturedOutput::unverified(framed);
    assert!(
        unverified
            .into_runner_output()
            .unwrap_err()
            .to_string()
            .contains("did not prove")
    );

    // NUL is a concrete OS/request setup refusal on both platforms. It must
    // remain typed through caller context and cache fallback classification.
    #[cfg(target_os = "linux")]
    {
        let mut refused = std::process::Command::new("refused\0program");
        let error =
            runner_process::capture(&mut refused, runner_process::CARGO_RUN_POLICY).unwrap_err();
        assert!(matches!(
            error.cause,
            runner_process::CaptureCause::Spawn(_)
        ));
    }
    let error = process
        .capture(&RunnerInvocation {
            program: "refused\0program".into(),
            args: Vec::new(),
            environment: Vec::new(),
            isolated_in: None,
        })
        .expect_err("invalid program must refuse");
    assert!(error.downcast_ref::<ProcessFailure>().is_some());
    #[cfg(target_os = "linux")]
    assert!(matches!(
        error.downcast_ref::<runner_warden::WardenError>(),
        Some(runner_warden::WardenError::InvalidInput(io)) if io.kind() == std::io::ErrorKind::InvalidInput
    ));
    #[cfg(target_os = "linux")]
    assert!(
        error
            .downcast_ref::<runner_warden::WardenObservation>()
            .is_some_and(|observation| observation.natural_status.is_none())
    );
    #[cfg(windows)]
    assert!(
        error
            .downcast_ref::<runner_windows::CaptureError>()
            .is_some()
    );
    let Err(error) = runner_cache::finish_cached_build(Err(error.context("cache process caller")))
    else {
        panic!("actual process refusal was swallowed into fallback")
    };
    assert!(error.downcast_ref::<ProcessFailure>().is_some());
    #[cfg(target_os = "linux")]
    assert!(matches!(
        error.downcast_ref::<runner_warden::WardenError>(),
        Some(runner_warden::WardenError::InvalidInput(io)) if io.kind() == std::io::ErrorKind::InvalidInput
    ));
    #[cfg(windows)]
    assert!(
        error
            .downcast_ref::<runner_windows::CaptureError>()
            .is_some()
    );
    save_error(directory, &error);

    // Actual Cargo failure remains distinct from framing and cache misses.
    // A build that needs a file outside the pinned copy fails; it cannot read
    // the user's directory unnoticed.
    std::fs::write(directory.join("unpinned.txt"), "present beside the grammar").unwrap();
    let bad = acquire(&runner_cache::RunnerSpec {
        main_rs: "const _: &str = include_str!(\"../grammar/unpinned.txt\"); fn main() {}".into(),
        ..spec()
    });
    let bad_staging = runner_cache::Scratch::claim(&root).expect("second owned staging");
    let failed_key = bad.key(&lock);
    assert_ne!(failed_key, key);
    let outcome = runner_cache::build_and_publish(&bad, &config, &bad_staging, &process);
    let Err(error) = runner_cache::finish_cached_build(outcome) else {
        panic!("actual failed Cargo build became a miss or successful publication")
    };
    let failed = error
        .downcast_ref::<runner_cache::CargoFailed>()
        .expect("original Cargo failure");
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("unpinned.txt"));
    assert!(!bad_staging.path().join("entry").exists());
    let scratch = bad_staging.path().to_owned();
    drop(bad_staging);
    assert!(!scratch.exists(), "scratch outlived a failed build");
    assert!(
        require(
            runner_cache::validate_entry(&config, &failed_key),
            directory
        )
        .is_none()
    );
    std::fs::write(directory.join("failed-cargo.stderr"), &failed.stderr).unwrap();

    // A build script that rewrites a pinned file, even after it was compiled,
    // cannot publish. Neither can one that adds Cargo configuration.
    for write in [
        "std::fs::write(\"grammar/grammar space λ.rs\", \"// other\")",
        "std::fs::create_dir(\"../.cargo\").and_then(|()| std::fs::write(\"../.cargo/config.toml\", \"\"))",
    ] {
        let changing = acquire(&runner_cache::RunnerSpec {
            build_rs: format!("fn main() {{ {write}.unwrap(); }}"),
            ..spec()
        });
        let staging = runner_cache::Scratch::claim(&root).expect("owned staging");
        let Err(error) = runner_cache::build_and_publish(&changing, &config, &staging, &process)
        else {
            panic!("published a runner whose inputs changed: {write}")
        };
        assert!(
            format!("{error:#}").contains("runner inputs changed during compilation"),
            "{error:#}"
        );
        assert!(
            require(
                runner_cache::validate_entry(&config, &changing.key(&lock)),
                directory
            )
            .is_none()
        );
    }
    eprintln!(
        "native cache process/publication controls complete; production reuse remains disabled"
    );
}

#[test]
fn test_cache_process_custody_preserves_refusal_and_owned_publication() {
    // One controller owns the only native captures in this target. The shared
    // cache module's other unit tests use independent literal fingerprints.
    let directory = tempfile::Builder::new()
        .prefix("adze cache native λ ")
        .tempdir()
        .unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        native_contract(directory.path())
    }));
    // Two executions stay reserved on purpose, so keep the fixture.
    let retained = directory.keep();
    if let Err(failure) = result {
        eprintln!(
            "retained failed native cache fixture: {}",
            retained.display()
        );
        std::panic::resume_unwind(failure);
    }
    eprintln!(
        "retained unqualified native cache ownership fixture: {}",
        retained.display()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn test_fresh_runner_preserves_explicit_linux_warden_selection() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    // Exercise the real CLI parent and its pre-clap warden bootstrap. This
    // fixture checks transport, inherited cwd and ordered argv, not parsing.
    let root = tempfile::tempdir().unwrap();
    let cargo = root.path().join("cargo");
    let grammar = root.path().join("grammar.rs");
    let input = root.path().join("input λ.txt");
    std::fs::write(&grammar, "#[adze::grammar(\"fixture\")] mod grammar {}").unwrap();
    std::fs::write(&input, "x").unwrap();
    std::fs::write(
        &cargo,
        format!(
            r#"#!/bin/sh
set -eu
test "$ADZE_USE_PURE_RUST" = 1
test "$PWD" = "$ROOT"
test "$#" = 8
test "$1" = run
test "$2" = --quiet
test "$3" = --manifest-path
test -f "$4"
test "$5" = --
test "$6" = "$ROOT/input λ.txt"
test "$7" = ambiguity-json
test "$8" = --adze-static-runner-protocol=2
/bin/cat "/proc/$PPID/cmdline" > parent
echo invoked >> called
printf '%s\n%s' '{{"protocol":"adze.static-runner","version":2,"operation":"ambiguity-json","terminal":"output","payload_bytes":{}}}' '{PAYLOAD}'
"#,
            PAYLOAD.len()
        ),
    ).unwrap();
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut parse = Command::new(env!("CARGO_BIN_EXE_adze"));
    parse
        .current_dir(root.path())
        .env("PATH", root.path())
        .env("ROOT", root.path())
        .arg("parse")
        .arg(&grammar)
        .arg(&input)
        .args(["--output", "ambiguity-json"]);
    let refused = parse
        .env("ADZE_RUNNER_CUSTODY", "invalid")
        .output()
        .unwrap();
    assert!(!refused.status.success(), "{refused:?}");
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("unknown ADZE_RUNNER_CUSTODY"),
        "{refused:?}"
    );
    assert!(!root.path().join("called").exists());
    let output = parse.env("ADZE_RUNNER_CUSTODY", "warden").output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, PAYLOAD.as_bytes());
    let parent = std::fs::read(root.path().join("parent")).unwrap();
    let mode = parent.split(|byte| *byte == 0).nth(1).unwrap();
    assert!(mode.starts_with(b"__adze_warden_"), "{mode:?}");
    assert_eq!(
        std::fs::read(root.path().join("called")).unwrap(),
        b"invoked\n"
    );

    // The default has the same positive evidence requirement. Clear the
    // first observation so an earlier explicit invocation cannot satisfy it.
    std::fs::remove_file(root.path().join("parent")).unwrap();
    let output = parse.env_remove("ADZE_RUNNER_CUSTODY").output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, PAYLOAD.as_bytes());
    let parent = std::fs::read(root.path().join("parent")).unwrap();
    assert_eq!(
        parent.split(|byte| *byte == 0).nth(1),
        Some(&b"__adze_warden_v2"[..])
    );
    assert_eq!(
        std::fs::read(root.path().join("called")).unwrap(),
        b"invoked\ninvoked\n"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn test_late_restore_failure_preserves_captured_runner_diagnostics() {
    use std::sync::atomic::Ordering;

    // A failed restoration deliberately poisons process-wide signal state.
    // Keep the injected failure in a separate copy of this one test.
    const CHILD: &str = "ADZE_TEST_RESTORE_FAILURE_CHILD";
    if std::env::var_os(CHILD).is_none() {
        // Use the warden's own deadline. An assert_cmd timeout installs a
        // process-wide SIGCHLD handler, breaking concurrent child ownership.
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "test_late_restore_failure_preserves_captured_runner_diagnostics",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("checked restore failure"));
        return;
    }

    runner_process::signal_probe::FAIL_RESTORE.store(libc::SIGTERM, Ordering::Release);
    let process = ProcessRunner {
        bootstrap: PathBuf::from(env!("CARGO_BIN_EXE_adze")),
    };
    let error = process
        .capture(&RunnerInvocation {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                "printf 'owned stdout'; printf 'owned stderr' >&2; exit 37".into(),
            ],
            environment: Vec::new(),
            isolated_in: None,
        })
        .unwrap_err();
    assert!(error.is::<ProcessFailure>());
    let observed = error
        .downcast_ref::<runner_warden::WardenObservation>()
        .unwrap_or_else(|| panic!("missing capture evidence: {error:#}"));
    assert!(observed.helper_reaped);
    assert!(observed.terminal.as_ref().unwrap().descendants_exhausted);
    assert_eq!(observed.natural_status.unwrap().code(), Some(37));
    assert!(observed.stdout.eof && observed.stderr.eof);
    assert_eq!(observed.stdout.bytes, b"owned stdout");
    assert_eq!(observed.stderr.bytes, b"owned stderr");
    let diagnostic = format!("{error:#}");
    assert!(diagnostic.contains("signal restore"), "{diagnostic}");
    assert!(diagnostic.contains("37"), "{diagnostic}");
    assert!(diagnostic.contains("owned stderr"), "{diagnostic}");
    assert!(!diagnostic.contains("owned stdout"), "{diagnostic}");
    println!("checked restore failure");
}

/// A missing kernel facility or host policy must not allow the runner to
/// mutate the project before returning an infrastructure error. Run this
/// opt-in fault test on Linux with strace and permission to trace children.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires Linux strace with fault injection and child tracing enabled"]
fn test_runner_refuses_denied_pidfd_before_starting_cargo() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    fs::write(
        root.join("grammar.rs"),
        "#[adze::grammar(\"fixture\")] mod grammar {}",
    )
    .unwrap();
    fs::write(root.join("input"), "x").unwrap();
    let cargo = root.join("cargo");
    fs::write(&cargo, "#!/bin/sh\necho launched > called\nexit 17\n").unwrap();
    fs::set_permissions(&cargo, fs::Permissions::from_mode(0o700)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(root.to_owned())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let run = |fault: Option<&str>| {
        let mut command = Command::new("strace");
        command
            .current_dir(root)
            .env("PATH", &path)
            .env_remove("ADZE_RUNNER_CUSTODY")
            .args([
                "-f",
                "-qq",
                "-o",
                "trace",
                "-e",
                "trace=pidfd_open,pidfd_send_signal,execve",
                "-s",
                "4096",
            ]);
        if let Some(fault) = fault {
            command.arg("-e").arg(format!("inject={fault}"));
        }
        command
            .arg(env!("CARGO_BIN_EXE_adze"))
            .args(["parse", "grammar.rs", "input", "--output", "document-json"])
            .output()
            .unwrap()
    };

    let launched_cargo = |trace: &str| {
        trace
            .lines()
            .any(|line| line.contains("execve(") && line.contains("/cargo\","))
    };

    // Check that this exact fixture can launch Cargo under the tracer.
    let control = run(None);
    assert!(!control.status.success());
    assert!(launched_cargo(
        &fs::read_to_string(root.join("trace")).unwrap()
    ));
    assert_eq!(fs::read(root.join("called")).unwrap(), b"launched\n");
    fs::remove_file(root.join("called")).unwrap();

    for syscall in ["pidfd_open", "pidfd_send_signal"] {
        for errno in ["EPERM", "ENOSYS"] {
            let fault = format!("{syscall}:error={errno}");
            let output = run(Some(&fault));
            let trace = fs::read_to_string(root.join("trace")).unwrap();
            assert!(
                trace.lines().any(|line| {
                    line.contains(syscall) && line.contains(errno) && line.contains("INJECTED")
                }),
                "{fault}: {trace}"
            );
            assert!(!output.status.success(), "{fault}: {output:?}");
            assert!(output.stdout.is_empty(), "{fault}: {output:?}");
            assert!(!launched_cargo(&trace), "{fault}: {trace}");
            assert!(!root.join("called").try_exists().unwrap(), "{fault}");
            assert!(
                String::from_utf8_lossy(&output.stderr).contains(syscall),
                "{fault}: {output:?}"
            );
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn test_default_runner_reaps_group_and_detached_children_before_success() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    fs::write(
        root.join("grammar.rs"),
        "#[adze::grammar(\"fixture\")] mod grammar {}",
    )
    .unwrap();
    fs::write(root.join("input λ"), "x").unwrap();
    let cargo = root.join("cargo");
    // Neither descendant keeps a capture pipe open. Pipe EOF and leader
    // success are both observed even if a process-group-only cleanup leaks.
    fs::write(&cargo, format!(
        r#"#!/bin/sh
set -eu
sleep 10 </dev/null >/dev/null 2>&1 &
echo $! > same-group
setsid sh -c 'echo $$ > detached; exec sleep 10' </dev/null >/dev/null 2>&1 &
i=0
while ! test -s detached; do
    test "$i" -lt 200
    i=$((i + 1))
    sleep 0.01
done
kill -0 "$(cat same-group)" "$(cat detached)"
printf '%s\n%s' '{{"protocol":"adze.static-runner","version":2,"operation":"ambiguity-json","terminal":"output","payload_bytes":{}}}' '{PAYLOAD}'
"#,
        PAYLOAD.len()
    )).unwrap();
    fs::set_permissions(&cargo, fs::Permissions::from_mode(0o700)).unwrap();
    let paths = std::iter::once(root.to_owned())
        .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap()))
        .collect::<Vec<_>>();
    let output = Command::new(env!("CARGO_BIN_EXE_adze"))
        .current_dir(root)
        .env("PATH", std::env::join_paths(paths).unwrap())
        .env_remove("ADZE_RUNNER_CUSTODY")
        .args([
            "parse",
            "grammar.rs",
            "input λ",
            "--output",
            "ambiguity-json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, PAYLOAD.as_bytes());
    for target in ["same-group", "detached"] {
        let pid: i32 = fs::read_to_string(root.join(target))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(
            !Path::new(&format!("/proc/{pid}")).try_exists().unwrap(),
            "{target} still present when the CLI returned success"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn test_warden_cancellation_reaps_detached_descendant_before_cli_signal_relay() {
    use rustix::process::{Pid, Signal, kill_process};
    use std::fs;
    use std::os::unix::{fs::PermissionsExt, process::ExitStatusExt};
    use std::process::{Child, Command};
    use std::time::{Duration, Instant};

    struct ReapOnDrop(Child);
    impl Drop for ReapOnDrop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    for (signal, raw) in [(Signal::INT, libc::SIGINT), (Signal::TERM, libc::SIGTERM)] {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path();
        let cargo = root.join("cargo");
        fs::write(root.join("input"), "x").unwrap();
        fs::write(
            root.join("grammar.rs"),
            "#[adze::grammar(\"fixture\")] mod grammar {}",
        )
        .unwrap();
        // Leave the leader's process group before notifying the test. Only
        // the live subreaper can find and reap this detached descendant.
        fs::write(
            &cargo,
            r#"#!/bin/sh
set -eu
printf '%s' "$4" > manifest
printf '%s' "$$" > leader
setsid sh -c 'echo $$ > detached; : > ready; exec sleep 20' &
wait
"#,
        )
        .unwrap();
        fs::set_permissions(&cargo, fs::Permissions::from_mode(0o700)).unwrap();
        // Select the fixture cargo first, leaving setsid, sh and sleep on the host PATH.
        let mut paths = vec![root.to_path_buf()];
        paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
        let mut cli = ReapOnDrop(
            Command::new(env!("CARGO_BIN_EXE_adze"))
                .current_dir(root)
                .env("PATH", std::env::join_paths(paths).unwrap())
                .env("TMPDIR", root)
                .env("ADZE_RUNNER_CUSTODY", "warden")
                .args(["parse", "grammar.rs", "input", "--output", "document-json"])
                .stdout(fs::File::create(root.join("stdout")).unwrap())
                .stderr(fs::File::create(root.join("stderr")).unwrap())
                .spawn()
                .unwrap(),
        );
        let end = Instant::now() + Duration::from_secs(10);
        while !root.join("ready").exists() {
            assert!(
                Instant::now() < end && cli.0.try_wait().unwrap().is_none(),
                "fixture did not start"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        kill_process(Pid::from_child(&cli.0), signal).unwrap();
        let status = loop {
            if let Some(status) = cli.0.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < end, "warden cancellation did not finish");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(
            status.signal() == Some(raw) || status.code() == Some(128 + raw),
            "{status}"
        );
        for target in ["detached", "leader"] {
            let pid: i32 = fs::read_to_string(root.join(target))
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            assert!(
                !Path::new(&format!("/proc/{pid}")).exists(),
                "{target} was not reaped"
            );
        }
        let manifest = PathBuf::from(fs::read_to_string(root.join("manifest")).unwrap());
        assert!(
            !manifest.parent().unwrap().exists(),
            "temporary runner survived cancellation"
        );
        assert!(fs::read(root.join("stdout")).unwrap().is_empty());
        assert!(
            fs::read_to_string(root.join("stderr"))
                .unwrap()
                .contains("cancellation")
        );
    }
}
