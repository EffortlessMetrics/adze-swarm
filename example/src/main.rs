//! Read one arithmetic expression per line, or run the examples with --demo.
use std::io::{self, BufRead, IsTerminal, Write};
use std::process::ExitCode;

use adze_example::{arithmetic, test_precedence, test_whitespace};

const USAGE: &str = "Usage: adze-example [--demo | --help]
Read one expression per line from stdin. Use integers, - and *.
  --demo  Show precedence and whitespace examples and exit.";

fn main() -> io::Result<ExitCode> {
    let mut args = std::env::args_os().skip(1);
    if let Some(arg) = args.next() {
        if args.next().is_none() {
            if arg == "--demo" {
                test_whitespace::test_whitespace_parsing();
                test_precedence::test_precedence();
                return Ok(ExitCode::SUCCESS);
            }
            if arg == "--help" || arg == "-h" {
                println!("{USAGE}");
                return Ok(ExitCode::SUCCESS);
            }
        }
        eprintln!("{USAGE}");
        return Ok(ExitCode::from(2));
    }

    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    let interactive = stdin.is_terminal() && stdout.is_terminal();
    let mut status = ExitCode::SUCCESS;
    let mut line = Vec::new();
    loop {
        if interactive {
            write!(stdout, "> ")?;
            stdout.flush()?;
        }

        line.clear();
        if stdin.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        // Keep leading spaces so byte offsets refer to the original line.
        let bytes = line
            .strip_suffix(b"\r\n")
            .or_else(|| line.strip_suffix(b"\n"))
            .unwrap_or(&line);
        let input = match std::str::from_utf8(bytes) {
            Ok(input) => input,
            Err(error) => {
                status = ExitCode::FAILURE;
                let start = error.valid_up_to();
                let end = error.error_len().map_or(bytes.len(), |len| start + len);
                eprintln!("error: invalid UTF-8 at bytes {start}..{end}");
                continue;
            }
        };
        if input.trim().is_empty() {
            if interactive {
                break;
            }
            continue;
        }

        match arithmetic::grammar::parse(input) {
            Ok(expr) => writeln!(stdout, "{expr:?}")?,
            Err(errors) => {
                status = ExitCode::FAILURE;
                for error in errors {
                    eprintln!("error: {}", error.display_with_source(input));
                }
            }
        }
    }
    Ok(status)
}
