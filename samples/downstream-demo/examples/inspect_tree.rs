//! Walk the selected Tree-sitter-compatible tree and extract a Rust value
//! from one arithmetic document. See docs/reference/migrating-from-tree-sitter.md.
use adze::document::{AdzeDocument, ParseOutcome};
use adze::ts_compat::{Language, Tree};
use downstream_demo::grammar::{self, Expr};
use std::{env, process::ExitCode, sync::Arc};

fn language() -> Result<Arc<Language>, String> {
    // Use the same generated language that produced the document.
    Ok(Arc::new(Language::from_generated(
        grammar::GRAMMAR_NAME,
        &grammar::LANGUAGE_DESCRIPTOR_V2,
        &grammar::START_IDENTITY,
    )?))
}

fn selected_tree(document: &AdzeDocument) -> Result<Tree, String> {
    Ok(Tree::from_document(language()?, document))
}

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let input = args.next().unwrap_or_else(|| "1 + 2 * 3".into());
    let (Some(source), None) = (input.to_str(), args.next()) else {
        eprintln!("Supply one quoted UTF-8 expression, such as \"1 + 2 * 3\".");
        return ExitCode::FAILURE;
    };

    let document = match grammar::parse_document(source) {
        Ok(document) => document,
        Err(errors) => {
            eprintln!("Could not construct a document.");
            for error in errors {
                eprintln!("{}", error.display_with_source(source));
            }
            return ExitCode::FAILURE;
        }
    };

    let tree = match selected_tree(&document) {
        Ok(tree) => tree,
        Err(error) => {
            eprintln!("Cannot read generated language metadata: {error}");
            return ExitCode::FAILURE;
        }
    };
    let root = tree.root_node();
    println!("syntax  {}", document.outcome().as_str());
    println!("root    {}  bytes {:?}", root.kind(), root.byte_range());
    println!("tree    {}", root.to_sexp());

    // A document can carry errors. Even complete syntax can contain a
    // numeric token that does not fit the Rust type.
    if document.outcome() != ParseOutcome::Complete {
        for diagnostic in document.diagnostics() {
            eprintln!("{}", diagnostic.display_with_source(source));
        }
        return ExitCode::FAILURE;
    }
    match document.ast::<Expr>() {
        Ok(value) => {
            println!("value   {value:?}");
            ExitCode::SUCCESS
        }
        Err(errors) => {
            for error in errors {
                eprintln!("{}", error.display_with_source(source));
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze::ts_compat::Parser;

    #[test]
    fn both_entry_points_preserve_the_documented_syntax_and_ranges() {
        let mut parser = Parser::new();
        parser.set_language(language().unwrap()).unwrap();
        for (source, outcome, diagnostic) in [
            ("1 + 2 * 3", ParseOutcome::Complete, None),
            ("1 +", ParseOutcome::Recovered, Some(3..3)),
            ("1 + 2 3", ParseOutcome::Recovered, Some(6..7)),
            ("1 +\n🍋", ParseOutcome::Recovered, Some(4..8)),
            ("2 + 2147483648", ParseOutcome::Complete, None),
        ] {
            let document = grammar::parse_document(source).unwrap();
            assert_eq!(document.outcome(), outcome, "{source}");
            assert_eq!(
                document.diagnostics().first().map(|d| d.byte_span()),
                diagnostic,
                "{source}"
            );
            if source == "2 + 2147483648" {
                let errors = document.ast::<Expr>().unwrap_err();
                assert_eq!(errors.len(), 1);
                assert_eq!(errors[0].start..errors[0].end, 4..14);
            }
            let projected = selected_tree(&document).unwrap();
            let direct = parser.parse(source, None).unwrap();
            for tree in [&projected, &direct] {
                let root = tree.root_node();
                assert_eq!(root.kind(), "source_file");
                assert_eq!(root.byte_range(), 0..source.len(), "{source}");
                assert_eq!(root.has_error(), diagnostic.is_some(), "{source}");
            }
            assert_eq!(
                projected.root_node().to_sexp(),
                direct.root_node().to_sexp()
            );
        }
    }
}
