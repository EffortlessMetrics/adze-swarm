//! Public behavior of the two paths in the API choice guide.
use std::process::{Command, Output};
use std::sync::Mutex;

/// Held while a test starts the demo or opens a pipe. A child process holds
/// copies of the parent's open files until it has started its own program, so
/// a parallel test could otherwise keep a closed pipe open for a moment.
static STARTING: Mutex<()> = Mutex::new(());

fn output_of(command: &mut Command) -> Output {
    let _starting = STARTING.lock().unwrap_or_else(|held| held.into_inner());
    command.output().expect("run the demo")
}

fn run(args: &[&str], code: i32) -> (String, String) {
    let output = output_of(Command::new(env!("CARGO_BIN_EXE_downstream-demo")).args(args));
    assert_eq!(output.status.code(), Some(code), "{args:?}: {output:?}");
    let text = |bytes| String::from_utf8(bytes).unwrap().replace("\r\n", "\n");
    (text(output.stdout), text(output.stderr))
}

#[test]
fn default_output_keeps_the_quickstart_contract() {
    let (stdout, stderr) = run(&[], 0);
    assert_eq!(
        stdout,
        "input: 1 + 2 * 3\ntyped AST: Add(Number(1), (), Mul(Number(2), (), Number(3)))\n"
    );
    assert!(stderr.is_empty());

    let (stdout, stderr) = run(&["--document"], 0);
    assert!(
        stdout.starts_with("input: 1 + 2 * 3\nsyntax: complete\n"),
        "{stdout}"
    );
    assert!(stderr.is_empty());
}

#[test]
fn both_paths_use_the_supplied_expression() {
    let expected = "typed AST: Add(Number(4), (), Mul(Number(5), (), Number(6)))\n";
    let (typed, errors) = run(&["4 + 5 * 6"], 0);
    assert_eq!(typed, format!("input: 4 + 5 * 6\n{expected}"));
    assert!(errors.is_empty());

    let (document, errors) = run(&["--document", "4 + 5 * 6"], 0);
    assert_eq!(
        document,
        format!(
            "input: 4 + 5 * 6\nsyntax: complete\nroot: source_file (bytes 0..9)\ndiagnostics: 0\n{expected}"
        )
    );
    assert!(errors.is_empty());
}

#[test]
fn source_preview_cannot_add_output_lines_or_change_byte_ranges() {
    let multiline = "1 +\r\n2";
    for args in [&[multiline][..], &["--document", multiline]] {
        let (stdout, stderr) = run(args, 0);
        assert!(stdout.starts_with("input: 1 +\\r\\n2\n"), "{stdout:?}");
        if args.len() == 2 {
            assert!(stdout.contains("bytes 0..6"), "{stdout}");
        }
        assert!(stderr.is_empty());
    }

    let (stdout, stderr) = run(&["--document", "1 +\ntyped AST: Number(999)"], 1);
    assert!(stdout.starts_with("input: 1 +\\ntyped AST: Number(999)\n"));
    assert!(!stdout.lines().any(|line| line.starts_with("typed AST:")));
    assert!(stderr.contains("bytes 4..9"), "{stderr}");

    let (stdout, stderr) = run(&["--document", "1 + \u{202e}\x1b"], 1);
    assert!(
        stdout.starts_with("input: 1 + \\u{202e}\\u{1b}\n"),
        "{stdout:?}"
    );
    assert!(stderr.contains("bytes 4..8"), "{stderr}");
}

#[test]
fn malformed_input_reports_its_actual_source_range_without_a_value() {
    for (input, span) in [
        ("", "0..0"),
        ("1 + @", "4..5"),
        ("1 + 🍋", "4..8"),
        ("1 +", "3..3"),
    ] {
        for args in [&[input][..], &["--document", input]] {
            let (stdout, stderr) = run(args, 1);
            assert!(!stdout.contains("typed AST"), "{stdout}");
            assert!(stderr.contains(&format!("bytes {span}")), "{stderr}");
            assert!(stderr.contains("number"), "{stderr}");
            assert!(stderr.contains(input), "{stderr}");
            if !input.is_empty() {
                assert!(stderr.contains('^'), "{stderr}");
            }
        }
    }
}

#[test]
fn recovered_syntax_and_overflow_do_not_become_accepted_values() {
    let (stdout, stderr) = run(&["--document", "1 + 2 3"], 1);
    assert!(stdout.contains("syntax: recovered\n"), "{stdout}");
    assert!(!stdout.contains("typed AST"), "{stdout}");
    assert!(stderr.contains("bytes 6..7"), "{stderr}");

    for args in [&["2 * 2147483648"][..], &["--document", "2 * 2147483648"]] {
        let (stdout, stderr) = run(args, 1);
        assert!(!stdout.contains("typed AST"), "{stdout}");
        assert!(stderr.contains("bytes 4..14"), "{stderr}");
        assert!(stderr.contains("too large"), "{stderr}");
        if args.len() == 2 {
            assert!(stdout.contains("syntax: complete\n"), "{stdout}");
            assert!(stdout.contains("diagnostics: 0\n"), "{stdout}");
        }
    }
}

#[test]
fn help_and_bad_arguments_do_not_run_the_default_example() {
    let (stdout, stderr) = run(&["--help"], 0);
    assert!(stdout.contains("--document"));
    assert!(!stdout.contains("typed AST:"));
    assert!(stderr.is_empty());

    for args in [
        &["1", "+", "2"][..],
        &["--unknown"],
        &["--document", "1", "2"],
    ] {
        let (stdout, stderr) = run(args, 2);
        assert!(stdout.is_empty());
        assert!(stderr.contains("Usage:"), "{stderr}");
    }
}

#[cfg(unix)]
#[test]
fn non_utf8_input_gets_a_usage_error() {
    use std::os::unix::ffi::OsStrExt;
    let output = output_of(
        Command::new(env!("CARGO_BIN_EXE_downstream-demo"))
            .arg(std::ffi::OsStr::from_bytes(b"\xff")),
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("UTF-8"));
}

#[test]
fn closed_output_pipe_does_not_panic() {
    for (source, error_stream) in [("4 + 5", false), ("1 + @", true)] {
        let writer = {
            let _starting = STARTING.lock().unwrap_or_else(|held| held.into_inner());
            let (reader, writer) = std::io::pipe().unwrap();
            drop(reader);
            writer
        };
        let mut command = Command::new(env!("CARGO_BIN_EXE_downstream-demo"));
        if error_stream {
            command.stderr(writer);
        } else {
            command.stdout(writer);
        }
        let output = output_of(command.arg(source));
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(!String::from_utf8_lossy(&output.stderr).contains("panicked"));
    }
}
