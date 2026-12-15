//! Read one fixed-order settings record and print its application values.
//! Run from the checkout with
//! `cargo run --locked --manifest-path examples/cookbook/Cargo.toml --example config`.
//! Append `-- '{ host: web, port: 80, debug: false, tags: [a, b] }'` to try your own input.

use std::process::ExitCode;

// ANCHOR: config_summary
use adze::errors::ParseError;
use adze_cookbook::config::{self, Bool};

const SAMPLE: &str = "{ host: api, port: 8080, # local server\n  tags: [] }";

fn summary(source: &str) -> Result<String, Vec<ParseError>> {
    let settings = config::parse(source)?;
    let debug = match settings.debug.map(|flag| flag.enabled) {
        Some(Bool::True(_)) => "true",
        Some(Bool::False(_)) => "false",
        None => "unset",
    };
    let tags: Vec<_> = settings
        .tags
        .tags
        .iter()
        .map(|tag| tag.name.as_str())
        .collect();
    Ok(format!(
        "host={} port={} debug={debug} tags=[{}]",
        settings.host.name.name,
        settings.port.value.value,
        tags.join(", ")
    ))
}
// ANCHOR_END: config_summary

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let input = args.next().unwrap_or_else(|| SAMPLE.into());
    let Some(source) = input.to_str() else {
        eprintln!("settings must be valid UTF-8");
        return ExitCode::from(2);
    };
    if args.next().is_some() {
        eprintln!("usage: config [quoted UTF-8 settings]");
        return ExitCode::from(2);
    }

    match summary(source) {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(errors) => {
            if let Some(error) = errors.first() {
                eprintln!("{}", error.display_with_source(source));
            } else {
                eprintln!("Invalid settings");
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookbook_config_reports_missing_and_explicit_values() {
        assert_eq!(
            summary(SAMPLE).unwrap(),
            "host=api port=8080 debug=unset tags=[]"
        );
        assert_eq!(
            summary("{ host: web, port: 80, debug: false, tags: [a, b] }").unwrap(),
            "host=web port=80 debug=false tags=[a, b]"
        );
    }

    #[test]
    fn cookbook_config_points_to_the_missing_tag() {
        let source = "{ host: web, port: 80, tags: [x,] }";
        let errors = summary(source).expect_err("a comma requires another tag");
        assert_eq!(errors[0].byte_span(), 32..33);
        let message = errors[0].display_with_source(source).to_string();
        assert!(message.contains("expected one of: identifier"), "{message}");
        assert!(message.contains(source), "{message}");
    }
}
