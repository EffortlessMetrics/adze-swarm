//! Enum variants keep their identity when their literal is used elsewhere (#876).

/// The list separator `,` and the struct field `!` name their tokens before
/// `Separator` does. Each variant keeps its exact value and byte range.
#[test]
fn test_enum_literals_shared_with_other_rules() {
    use adze_example::shared_literals::grammar::{
        Program,
        Separator::{self, Bang, Comma, Semicolon},
        parse, parse_document,
    };

    let source = "(a, b), c; d.! !e";
    let document = parse_document(source).expect("document");
    assert!(document.diagnostics().is_empty());
    for program in [
        parse(source).expect("typed value"),
        document.ast::<Program>().expect("document value"),
    ] {
        let head: Vec<_> = program.head.names.iter().map(|n| n.text.as_str()).collect();
        assert_eq!(head, ["a", "b"]);
        let items: Vec<(&Separator, &str, bool)> = program
            .items
            .iter()
            .map(|item| (&item.separator, item.name.text.as_str(), item.end.is_some()))
            .collect();
        assert_eq!(
            items,
            [
                (&Comma(()), "c", false),
                (&Semicolon(()), "d", true),
                (&Bang(()), "e", false),
            ]
        );
    }
    for invalid in ["(a);", "(a).b", "(a) b", "(a),,b"] {
        assert!(parse(invalid).is_err(), "{invalid:?} must be rejected");
    }
}
