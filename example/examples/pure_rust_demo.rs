//! Separate clean parses, syntax diagnostics and typed conversion failures.
#[cfg(feature = "pure-rust")]
fn main() {
    use adze_example::arithmetic::grammar::{Expression, parse_document};

    for source in ["10 - 2 * 3", "1 -", "2147483648"] {
        let document = parse_document(source).expect("arithmetic language");
        println!("{source:?}");
        if !document.diagnostics().is_empty() {
            for diagnostic in document.diagnostics() {
                println!("  syntax: {diagnostic:?}");
            }
            continue;
        }
        match document.ast::<Expression>() {
            Ok(expression) => println!("  tree: {expression:?}"),
            Err(errors) => {
                for error in errors {
                    println!(
                        "  conversion at {}..{}: {}",
                        error.start, error.end, error.reason
                    );
                }
            }
        }
    }
}

#[cfg(not(feature = "pure-rust"))]
fn main() {
    eprintln!("Enable the pure-rust feature to parse native documents.");
}
