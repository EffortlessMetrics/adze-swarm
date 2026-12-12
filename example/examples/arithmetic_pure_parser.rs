//! Parse a command-line arithmetic expression into a typed Rust enum.
//! Run with `cargo run --example arithmetic_pure_parser -- '10 - 2 * 3'`.
use std::ffi::OsString;
use std::process::ExitCode;

fn expression(args: impl Iterator<Item = OsString>) -> Result<String, OsString> {
    let words = args
        .map(OsString::into_string)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(if words.is_empty() {
        "10 - 2 * 3".to_owned()
    } else {
        words.join(" ")
    })
}

fn main() -> ExitCode {
    let Ok(source) = expression(std::env::args_os().skip(1)) else {
        eprintln!("expected an arithmetic expression encoded in UTF-8");
        return ExitCode::from(2);
    };
    match adze_example::arithmetic::grammar::parse(&source) {
        Ok(expr) => {
            println!("{expr:#?}");
            ExitCode::SUCCESS
        }
        Err(errors) => {
            for error in errors {
                eprintln!("{error}");
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_arguments_distinguish_empty_input_from_no_arguments() {
        assert_eq!(expression(std::iter::empty()).unwrap(), "10 - 2 * 3");
        assert_eq!(expression(std::iter::once(OsString::new())).unwrap(), "");
        let args = ["1", "-", "2"].into_iter().map(OsString::from);
        assert_eq!(expression(args).unwrap(), "1 - 2");
    }

    #[cfg(unix)]
    #[test]
    fn test_invalid_utf8_arguments_are_rejected() {
        use std::os::unix::ffi::OsStringExt;
        let bad = OsString::from_vec(vec![0xff]);
        assert_eq!(
            expression([OsString::from("1"), bad.clone()].into_iter()),
            Err(bad)
        );
    }
}
