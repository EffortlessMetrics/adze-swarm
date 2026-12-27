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

    // Git reports the real directory, whichever name the caller used.
    #[cfg(unix)]
    {
        let links = tempfile::tempdir().unwrap();
        let link = links.path().join("link");
        std::os::unix::fs::symlink(root, &link).unwrap();
        let linked = check(&["--changed-only", link.join(file).to_str().unwrap()]);
        assert!(linked.status.success(), "{linked:?}");
    }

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

#[test]
fn nested_changes_and_repairs_keep_the_requested_scope() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("empty-config"), "").unwrap();
    let git = |args: &[&str]| {
        let output = isolated("git", root)
            .args(["-c", "maintenance.auto=false", "-c", "gc.auto=0"])
            .args(["-c", "user.name=Lint"])
            .args(["-c", "user.email=lint@example.invalid"])
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let check = |args: &[&str], mode: &str| {
        isolated(env!("CARGO_BIN_EXE_xtask"), root)
            .env(mode, "1")
            .args(args)
            .output()
            .unwrap()
    };

    git(&["init", "--quiet", "--template="]);
    fs::create_dir(root.join("src")).unwrap();
    let file = "src/nested.rs";
    let path = root.join(file);
    #[cfg(unix)]
    std::os::unix::fs::symlink("original", &path).unwrap();
    #[cfg(not(unix))]
    fs::write(&path, "// before\n").unwrap();
    git(&["add", "-f", "--", file]);
    git(&["commit", "-qm", "baseline"]);

    fs::remove_file(&path).unwrap();
    let bad = concat!("#[", "no_mangle]\n// eprintln!(\n// incomplete\n");
    fs::write(&path, bad).unwrap();
    git(&["add", "-f", "--", file]);
    #[cfg(unix)]
    {
        let changed = git(&["diff", "--cached", "--name-only", "--diff-filter=T"]);
        assert_eq!(changed.trim(), file);
    }

    let modes = [
        "GIT_LITERAL_PATHSPECS",
        "GIT_NOGLOB_PATHSPECS",
        "GIT_GLOB_PATHSPECS",
    ];
    let expect_violation = |args: &[&str]| {
        for mode in modes {
            let out = check(args, mode);
            assert!(!out.status.success(), "{mode}: {out:?}");
            assert!(String::from_utf8_lossy(&out.stdout).contains("nested.rs:"));
        }
    };
    expect_violation(&["check-debug-blocks", "--changed-only"]);
    expect_violation(&["check-no-mangle"]);
    git(&["commit", "-qm", "replace file"]);
    expect_violation(&["check-debug-blocks", "--since", "HEAD^"]);

    // Create an unmerged entry with no stage zero. Neither reading nor
    // repairing the working copy can answer this staged query.
    let hash = git(&["rev-parse", "HEAD:src/nested.rs"]);
    let info = root.join("index-info");
    fs::write(&info, format!("100644 {} 2\tconflict.rs\n", hash.trim())).unwrap();
    let staged = isolated("git", root)
        .args(["update-index", "--index-info"])
        .stdin(fs::File::open(info).unwrap())
        .output()
        .unwrap();
    assert!(staged.status.success(), "{staged:?}");
    fs::write(root.join("conflict.rs"), "// fine\n").unwrap();
    for fix in [false, true] {
        let mut args = vec!["check-debug-blocks", "--changed-only"];
        if fix {
            args.push("--fix");
        }
        let out = check(&args, modes[0]);
        assert!(!out.status.success(), "{out:?}");
        let reason = String::from_utf8_lossy(&out.stderr);
        assert!(reason.contains("read staged conflict.rs"), "{reason}");
    }

    let bytes = b"\xff\n// eprintln!(\n";
    fs::write(root.join("bytes.rs"), bytes).unwrap();
    let out = check(&["check-debug-blocks", "--fix", "bytes.rs"], modes[0]);
    assert!(!out.status.success(), "{out:?}");
    assert_eq!(fs::read(root.join("bytes.rs")).unwrap(), bytes.as_slice());

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let outside = tempfile::tempdir().unwrap();
        let target = outside.path().join("external.rs");
        fs::write(&target, bad).unwrap();
        symlink(&target, root.join("link.rs")).unwrap();
        symlink(outside.path(), root.join("alias")).unwrap();
        for name in ["link.rs", "alias/external.rs"] {
            let out = check(&["check-debug-blocks", "--fix", name], modes[0]);
            assert!(!out.status.success(), "{out:?}");
            assert!(String::from_utf8_lossy(&out.stderr).contains("symlink"));
            assert_eq!(fs::read_to_string(&target).unwrap(), bad);
        }
    }
}
