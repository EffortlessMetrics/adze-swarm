//! Print the structs and functions declared in a mini-language file.
//! Run from the checkout with
//! `cargo run --locked --manifest-path examples/comprehensive/Cargo.toml --example outline`.
//! Append `-- path/to/file.mini` to read your own program.

use std::process::ExitCode;

use comprehensive_example::grammar::{self, Item, Type, TypedName};

const SAMPLE: &str = include_str!("sample.mini");

fn type_name(ty: &Type) -> String {
    match ty {
        Type::Named(name) => name.name.clone(),
        Type::Array(_, element, _) => format!("[{}]", type_name(element)),
    }
}

fn names(list: &[TypedName]) -> String {
    let list: Vec<_> = list
        .iter()
        .map(|entry| format!("{}: {}", entry.name.name, type_name(&entry.ty)))
        .collect();
    list.join(", ")
}

fn describe(item: &Item) -> String {
    match item {
        Item::Struct(def) => format!("struct {} {{ {} }}", def.name.name, names(&def.fields)),
        Item::Function(function) => {
            let returns = function
                .return_type
                .as_ref()
                .map(|returns| format!(" -> {}", type_name(&returns.ty)))
                .unwrap_or_default();
            format!(
                "fn {}({}){returns}, {} statements",
                function.name.name,
                names(&function.params),
                function.body.statements.len()
            )
        }
    }
}

fn main() -> ExitCode {
    let source = match std::env::args_os().nth(1) {
        None => SAMPLE.to_owned(),
        Some(path) => match std::fs::read_to_string(&path) {
            Ok(source) => source,
            Err(error) => {
                eprintln!("{}: {error}", path.display());
                return ExitCode::from(2);
            }
        },
    };
    match grammar::parse(&source) {
        Ok(program) => {
            for item in &program.items {
                println!("{}", describe(item));
            }
            ExitCode::SUCCESS
        }
        Err(errors) => {
            for error in &errors {
                eprintln!("{}", error.display_with_source(&source));
            }
            ExitCode::FAILURE
        }
    }
}
