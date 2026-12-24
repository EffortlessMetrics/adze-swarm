//! Exercise the real filesystem watcher and parser writer together.

use std::fs;
use std::path::Path;
use std::process::{Child, Command};
use std::thread::sleep;
use std::time::{Duration, Instant};

use assert_cmd::cargo::cargo_bin_cmd;

struct Watching(Child);

impl Drop for Watching {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Watching {
    fn wait_for(&mut self, log: &Path, text: &str) {
        let started = Instant::now();
        loop {
            let output = fs::read_to_string(log).unwrap();
            assert_eq!(self.0.try_wait().unwrap(), None, "{output}");
            if output.contains(text) {
                return;
            }
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "waiting for {text}: {output}"
            );
            sleep(Duration::from_millis(20));
        }
    }

    fn assert_quiet(&mut self, log: &Path) {
        let before = fs::read_to_string(log).unwrap();
        sleep(Duration::from_millis(400));
        assert_eq!(self.0.try_wait().unwrap(), None);
        let after = fs::read_to_string(log).unwrap();
        assert_eq!(
            before.matches("Change detected").count(),
            after.matches("Change detected").count(),
            "{after}"
        );
    }
}

enum Layout {
    Default,
    TempInSource,
    #[cfg(unix)]
    LinkedTemp,
    #[cfg(unix)]
    LinkedOutput,
}

fn exercise_watch(target: &str, extra: &[&str], out: &str, layout: Layout) {
    let temp = tempfile::tempdir().unwrap();
    cargo_bin_cmd!("adze")
        .current_dir(temp.path())
        .args(["init", "calc"])
        .assert()
        .success();
    let project = temp.path().join("calc");
    let grammar = project.join("src/grammar.rs");
    let original = fs::read_to_string(&grammar).unwrap();
    let grammar = if target == "." {
        // Even the generated naming convention can be a real user module.
        let module = project.join("src/grammar_user/parser_user.rs");
        fs::create_dir(module.parent().unwrap()).unwrap();
        fs::rename(grammar, &module).unwrap();
        fs::write(
            project.join("src/lib.rs"),
            r#"#[path = "grammar_user/parser_user.rs"] mod user;"#,
        )
        .unwrap();
        module
    } else {
        grammar
    };
    let log = temp.path().join("watch.log");
    let stdout = fs::File::create(&log).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_adze"));
    let scratch = match layout {
        Layout::Default => None,
        // Edits in the same directory as the private build must still work.
        Layout::TempInSource => Some(project.join("src")),
        #[cfg(unix)]
        Layout::LinkedTemp => {
            let link = project.join("tmp-local");
            fs::create_dir(temp.path().join("external-temp")).unwrap();
            std::os::unix::fs::symlink("../external-temp", &link).unwrap();
            Some(link)
        }
        #[cfg(unix)]
        Layout::LinkedOutput => {
            // An output outside the tree can install a parser inside it.
            // Cover the partial write and repair as well as the initial build.
            let output = project.join(out);
            fs::create_dir_all(&output).unwrap();
            let actual = project.join("saved-parsers");
            fs::create_dir(&actual).unwrap();
            for grammar in ["calc", "partial", "repaired"] {
                std::os::unix::fs::symlink(&actual, output.join(format!("grammar_{grammar}")))
                    .unwrap();
            }
            None
        }
    };
    if let Some(scratch) = scratch {
        for key in ["TMPDIR", "TEMP", "TMP"] {
            cmd.env(key, &scratch);
        }
    }
    let mut watch = Watching(
        cmd.current_dir(&project)
            .args(["build", target, "--watch"])
            .args(extra)
            .stderr(stdout.try_clone().unwrap())
            .stdout(stdout)
            .spawn()
            .unwrap(),
    );
    watch.wait_for(&log, "Grammar built successfully!");
    assert!(
        project
            .join(out)
            .join("grammar_calc/parser_calc.rs")
            .is_file()
    );
    watch.assert_quiet(&log);

    // Replace the original inode like an editor's atomic save, then
    // write to its replacement. Both changes must reach this same watcher.
    // The first module writes a new parser before the second fails.
    let replacement = project.join("src/grammar.tmp");
    let blocker = project.join(out).join("grammar_blocked");
    fs::write(&blocker, "keep me").unwrap();
    let failed = original.replace("calc", "partial")
        + r#"
        #[adze::grammar("blocked")]
        mod blocked {
            #[adze::language]
            pub struct Root(#[adze::leaf(text = "x")] ());
        }
    "#;
    fs::write(&replacement, failed).unwrap();
    fs::rename(&replacement, &grammar).unwrap();
    watch.wait_for(&log, "Build failed:");
    assert!(
        project
            .join(out)
            .join("grammar_partial/parser_partial.rs")
            .is_file()
    );
    assert_eq!(fs::read_to_string(blocker).unwrap(), "keep me");
    watch.assert_quiet(&log);

    fs::write(&grammar, original.replace("\"calc\"", "\"repaired\"")).unwrap();
    watch.wait_for(&log, "parser_repaired.rs");
    let parser = project
        .join(out)
        .join("grammar_repaired/parser_repaired.rs");
    assert!(
        fs::read_to_string(parser)
            .unwrap()
            .contains("parser for repaired")
    );
    watch.assert_quiet(&log);
}

#[test]
fn test_watch_project_with_output_beside_source() {
    exercise_watch(".", &["--output", "src"], "src", Layout::Default);
    #[cfg(unix)]
    exercise_watch(".", &["--output", "../out"], "../out", Layout::LinkedOutput);
}

#[test]
fn test_watch_file_with_default_output() {
    exercise_watch("src/grammar.rs", &[], "target/adze-build", Layout::Default);
}

#[test]
fn test_watch_explicit_crate_root_sees_sibling_grammar() {
    exercise_watch("src/lib.rs", &[], "target/adze-build", Layout::Default);
}

#[test]
fn test_watch_staging_inside_project_does_not_trigger_rebuilds() {
    exercise_watch(".", &["--output", "src"], "src", Layout::TempInSource);
    #[cfg(unix)]
    exercise_watch(".", &["--output", "src"], "src", Layout::LinkedTemp);
}
