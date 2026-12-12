//! Parse a command-line arithmetic expression into a typed Rust enum.
//! Run with `cargo run --example arithmetic_pure_parser -- '10 - 2 * 3'`.
use std::process::ExitCode;

fn main() -> ExitCode {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let source = if args.is_empty() {
        "10 - 2 * 3".to_owned()
    } else {
        args.join(" ")
    };
    match adze_example::arithmetic::grammar::parse(&source) {
        Ok(expr) => {
            println!("{expr:#?}");
            ExitCode::SUCCESS
        }
        Err(errors) => {
            for error in errors {
                eprintln!("bytes {}..{}: {error}", error.start, error.end);
            }
            ExitCode::FAILURE
        }
    }
}
