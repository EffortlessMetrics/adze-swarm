//! Exercise the xtask executable with disposable Cargo and Git commands.
use std::env::consts::EXE_SUFFIX;
use std::fs;
use std::process::Command;

// Use a native executable so the same PATH fixture works on Windows and Unix.
const STUB: &str = r##"
use std::{env, fs, process};

fn main() {
    let args: Vec<_> = env::args().skip(1).collect();
    let mode = env::var("LINT_CASE").unwrap();
    match args[0].as_str() {
        "fmt" => {
            if mode == "fmt-error" {
                process::exit(24);
            }
        }
        "diff" if mode == "bad-range" => process::exit(16),
        "ls-files" | "diff" => {
            if mode == "no-cargo" {
                let cargo = env::current_exe().unwrap()
                    .with_file_name(format!("cargo{}", env::consts::EXE_SUFFIX));
                if cargo.is_file() {
                    fs::rename(cargo, "unavailable").unwrap();
                }
            }
        }
        "metadata" => println!("{}", r#"{"packages":[{"name":"adze"}]}"#),
        "clippy" => {
            let mut log = fs::OpenOptions::new().create(true).append(true).open("calls").unwrap();
            use std::io::Write;
            writeln!(log, "{}", args.join(" ")).unwrap();
            eprintln!("Clippy diagnostic on stderr");
            if mode == "conflict" {
                eprintln!("depends on the same crate multiple times with different names");
                process::exit(101);
            }
            if mode == "failed" {
                println!("diagnostic on stdout");
                process::exit(37);
            }
        }
        _ => panic!("unexpected command {args:?}"),
    }
}
"##;

#[test]
fn lint_reports_the_selected_clippy_result() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("fake.rs");
    let stub = temp.path().join(format!("lint_fixture{EXE_SUFFIX}"));
    fs::write(&source, STUB).unwrap();
    let built = Command::new("rustc")
        .arg("--edition=2024")
        .arg(source)
        .arg("-o")
        .arg(&stub)
        .status()
        .unwrap();
    assert!(built.success());

    let supported = include_str!("../../scripts/ci-supported.sh")
        .split_once("supported_crates=(")
        .unwrap()
        .1
        .split_once(')')
        .unwrap()
        .0
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(supported.matches("-p ").count(), 7);

    let modes = [
        "ok",
        "failed",
        "conflict",
        "fmt-error",
        "no-cargo",
        "bad-range",
    ];
    for fast in [true, false] {
        for mode in modes {
            let dir = tempfile::tempdir().unwrap();
            for tool in ["cargo", "git"] {
                let exe = dir.path().join(format!("{tool}{EXE_SUFFIX}"));
                fs::copy(&stub, exe).unwrap();
            }
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_xtask"));
            cmd.current_dir(dir.path())
                .env("PATH", dir.path())
                .env("LINT_CASE", mode)
                .arg("lint");
            if fast {
                cmd.arg("--fast");
            }
            if mode == "bad-range" {
                cmd.args(["--since", "missing-base"]);
            }
            let output = cmd.args(["--", "-W", "unused"]).output().unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            let details = format!("fast={fast} case={mode}\n{stdout}\n{stderr}");
            assert_eq!(output.status.success(), mode == "ok", "{details}");
            assert_eq!(stdout.contains("lint passed"), mode == "ok", "{details}");
            let calls = dir.path().join("calls");
            if matches!(mode, "fmt-error" | "no-cargo" | "bad-range") {
                assert!(!calls.exists(), "{details}");
                let cause = match mode {
                    "no-cargo" => "could not start cargo clippy",
                    "bad-range" => "git diff",
                    _ => "cargo fmt --check failed",
                };
                assert!(stderr.contains(cause), "{details}");
                continue;
            }
            let scope = if fast {
                supported.as_str()
            } else {
                "--workspace --all-features"
            };
            assert_eq!(
                fs::read_to_string(calls).unwrap().trim_end(),
                format!("clippy {scope} -- -D warnings -W unused"),
                "{details}"
            );
            assert!(stderr.contains("Clippy diagnostic on stderr"), "{details}");
            if mode == "failed" {
                assert!(stdout.contains("diagnostic on stdout"), "{details}");
                assert!(stderr.contains("37"), "{details}");
            }
            if mode == "conflict" {
                assert!(stderr.contains("multiple times"), "{details}");
                assert!(stderr.contains("101"), "{details}");
            }
        }
    }
}

fn isolated(name: &str, root: &std::path::Path) -> Command {
    let mut cmd = Command::new(name);
    cmd.current_dir(root);
    for (key, _) in std::env::vars_os() {
        let upper = key.to_string_lossy().to_ascii_uppercase();
        if upper.starts_with("GIT_") {
            cmd.env_remove(key);
        }
    }
    cmd.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", root.join("empty-config"))
        .env("XDG_CONFIG_HOME", root)
        .env_remove("GITHUB_ACTIONS");
    cmd
}

#[test]
fn explicit_git_scope_cannot_fall_back_to_other_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let git = |args: &[&str]| {
        let output = isolated("git", root).args(args).output().unwrap();
        assert!(output.status.success(), "{output:?}");
    };
    let check = |args: &[&str]| {
        isolated(env!("CARGO_BIN_EXE_xtask"), root)
            .arg("check-debug-blocks")
            .args(args)
            .output()
            .unwrap()
    };
    fs::write(root.join("empty-config"), "").unwrap();
    git(&["init", "--quiet", "--template="]);
    let file = " é sample.rs";
    fs::write(root.join(file), "// eprintln!(\n//   bad\n").unwrap();
    git(&["add", "-f", "--", file]);

    // The index retains the bad content through a worktree edit and removal.
    fs::write(root.join(file), "// fine\n").unwrap();
    for deleted in [false, true] {
        if deleted {
            fs::remove_file(root.join(file)).unwrap();
        }
        let staged = check(&["--changed-only"]);
        assert!(!staged.status.success(), "{staged:?}");
        let stdout = String::from_utf8_lossy(&staged.stdout);
        let reported = stdout.contains("unterminated commented debug block");
        assert!(reported, "{staged:?}");
    }
    fs::write(root.join(file), "// fine\n").unwrap();
    git(&["add", "-f", "--", file]);
    let repaired = check(&["--changed-only"]);
    assert!(repaired.status.success(), "{repaired:?}");

    fs::write(root.join("unstaged.rs"), "// fine\n").unwrap();
    let missing = check(&["--changed-only", "unstaged.rs"]);
    assert!(!missing.status.success(), "{missing:?}");
    let message = String::from_utf8_lossy(&missing.stderr);
    assert!(message.contains("read staged unstaged.rs"), "{message}");

    let invalid = check(&["--since", "no-such-revision"]);
    assert!(!invalid.status.success(), "{invalid:?}");
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("git diff"));
    let ambiguous = check(&["--changed-only", "--since", "HEAD"]);
    assert_eq!(ambiguous.status.code(), Some(2));
    let mixed = check(&["--since", "HEAD", file]);
    assert_eq!(mixed.status.code(), Some(2));

    // The other lint scan must preserve the same tracked filename.
    fs::write(root.join(file), concat!("#[", "no_mangle]\n")).unwrap();
    let bare = isolated(env!("CARGO_BIN_EXE_xtask"), root)
        .arg("check-no-mangle")
        .output()
        .unwrap();
    assert!(!bare.status.success(), "{bare:?}");
    let stdout = String::from_utf8_lossy(&bare.stdout);
    assert!(stdout.contains(&format!("{file}:1:")), "{bare:?}");

    // A valid NUL-separated listing can include a filename that is not UTF-8.
    // It must never turn a full scan into a successful runtime/src-only scan.
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;

        let raw = std::ffi::OsStr::from_bytes(b"bad-\xff.rs");
        fs::write(root.join(raw), "// fine\n").unwrap();
        git(&["add", "-f", "--", "*.rs"]);
        for output in [check(&[]), check(&["--changed-only"])] {
            assert!(!output.status.success(), "{output:?}");
            let error = String::from_utf8_lossy(&output.stderr);
            assert!(error.contains("non-UTF-8 Git filename"), "{error}");
        }
    }
}
