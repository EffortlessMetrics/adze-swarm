//! Compare typed parsing with extraction from a syntax document.
//! Run `cargo run -p downstream-demo -- --help` from the checkout.
use adze::document::ParseOutcome;
use adze::errors::ParseError;
use downstream_demo::grammar::{self, Expr};
use std::io::{self, Write};
use std::{env, process::ExitCode};

const EXAMPLE: &str = "1 + 2 * 3";
const USAGE: &str = "Usage: downstream-demo [--document] [\"expression\"]\n\
    Quote the expression, for example \"4 + 5 * 6\".\n\
    Use --document to inspect syntax and source ranges before extracting a value.";

fn report_errors(source: &str, errors: &[ParseError]) -> io::Result<ExitCode> {
    for error in errors {
        writeln!(io::stderr(), "{}", error.display_with_source(source))?;
    }
    Ok(ExitCode::FAILURE)
}

fn main() -> io::Result<ExitCode> {
    let mut out = io::stdout().lock();
    let mut args = env::args_os().skip(1).peekable();
    let inspect = args.next_if(|arg| arg == "--document").is_some();
    let expression = args.next();
    let use_example = expression.is_none();
    let input = expression.unwrap_or_else(|| EXAMPLE.into());
    let (Some(source), None) = (input.to_str(), args.next()) else {
        writeln!(io::stderr(), "Supply one UTF-8 expression.\n{USAGE}")?;
        return Ok(ExitCode::from(2));
    };
    if matches!(source, "-h" | "--help") {
        writeln!(out, "{USAGE}")?;
        return Ok(ExitCode::SUCCESS);
    }
    if source.starts_with("--") {
        writeln!(io::stderr(), "{USAGE}")?;
        return Ok(ExitCode::from(2));
    }

    let result = if inspect {
        let document = match grammar::parse_document(source) {
            Ok(document) => document,
            Err(problems) => return report_errors(source, &problems),
        };
        let root = document.tree().root();
        let outcome = document.outcome();
        writeln!(out, "input: {}", document.source_text().escape_debug())?;
        writeln!(out, "syntax: {}", outcome.as_str())?;
        writeln!(
            out,
            "root: {} (bytes {:?})",
            root.kind_name().unwrap_or("<unnamed>"),
            root.byte_range()
        )?;
        writeln!(out, "diagnostics: {}", document.diagnostics().len())?;

        if outcome != ParseOutcome::Complete {
            for diagnostic in document.diagnostics() {
                writeln!(io::stderr(), "{}", diagnostic.display_with_source(source))?;
            }
            return Ok(ExitCode::FAILURE);
        }
        // Reuse the document. A number can still overflow during conversion.
        document.ast::<Expr>()
    } else {
        grammar::parse(source)
    };
    let expr = match result {
        Ok(expr) => expr,
        Err(problems) => return report_errors(source, &problems),
    };
    if !inspect {
        writeln!(out, "input: {}", source.escape_debug())?;
    }
    writeln!(out, "typed AST: {expr:?}")?;

    // The no-argument quickstart also verifies the expected precedence.
    if use_example {
        assert_eq!(
            expr,
            Expr::Add(
                Box::new(Expr::Number(1)),
                (),
                Box::new(Expr::Mul(
                    Box::new(Expr::Number(2)),
                    (),
                    Box::new(Expr::Number(3)),
                )),
            )
        );
    }
    Ok(ExitCode::SUCCESS)
}
