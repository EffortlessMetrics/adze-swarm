// A lexer can shift only one of two identical patterns at the same site.
// The suffix determines which constructor (and converter) the input selects.
use adze::document::{ParseOutcome, Provenance};
use adze::errors::ParseErrorReason;

thread_local! {
    static CALLS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn checked(text: &str, sign: char) -> Result<i32, String> {
    CALLS.with_borrow_mut(|calls| calls.push(format!("{text}{sign}")));
    if text == "13" && sign == '-' {
        return Err("minus refuses 13".into());
    }
    let n = text.parse::<i32>().map_err(|e| e.to_string())?;
    Ok(if sign == '+' { n } else { -n })
}

#[track_caller]
fn saw(expected: &[&str]) {
    CALLS.with_borrow_mut(|calls| {
        assert_eq!(calls.as_slice(), expected);
        calls.clear();
    })
}

#[adze::grammar("shared_plus_first")]
mod plus_first {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Pick {
        Plus(
            #[adze::leaf(pattern = "[0-9]+", try_transform = |v| super::checked(v, '+'))] i32,
            #[adze::leaf(text = "+")] (),
        ),
        Minus(
            #[adze::leaf(pattern = "[0-9]+", try_transform = |v| super::checked(v, '-'))] i32,
            #[adze::leaf(text = "-")] (),
        ),
    }
}

#[adze::grammar("shared_minus_first")]
mod minus_first {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Pick {
        Minus(
            #[adze::leaf(pattern = "[0-9]+", try_transform = |v| super::checked(v, '-'))] i32,
            #[adze::leaf(text = "-")] (),
        ),
        Plus(
            #[adze::leaf(pattern = "[0-9]+", try_transform = |v| super::checked(v, '+'))] i32,
            #[adze::leaf(text = "+")] (),
        ),
    }
}

macro_rules! check_orders {
    ($grammar:ident) => {{
        use $grammar::{Pick, parse, parse_document};
        for (text, expected) in [("2+", Pick::Plus(2, ())), ("2-", Pick::Minus(-2, ())), ("13+", Pick::Plus(13, ()))] {
            let doc = parse_document(text).unwrap();
            assert_eq!(doc.outcome(), ParseOutcome::Complete, "{text} {:?}", doc.diagnostics());
            assert!(doc.diagnostics().is_empty());
            let root = doc.tree().root().child(0).unwrap();
            assert_eq!(root.kind_name(), Some("Pick"));
            assert_eq!(root.child_count(), 2);
            let number = root.child(0).unwrap();
            let sign = root.child(1).unwrap();
            assert_eq!(number.kind_name(), Some("_/[0-9]+/"));
            assert_eq!(number.byte_range(), 0..text.len()-1);
            assert_eq!(sign.byte_range(), text.len()-1..text.len());
            assert_eq!(sign.utf8_text().unwrap(), &text[text.len()-1..]);
            saw(&[]);
            assert_eq!(parse(text).unwrap(), expected);
            saw(&[text]);
            assert_eq!(doc.ast::<Pick>().unwrap(), expected);
            saw(&[text]);
            let view = doc.ast_from_node::<Pick>(root.node_id()).unwrap();
            assert_eq!(view.value(), &expected);
            assert_eq!(view.provenance(), &Provenance::Node(root.node_id()));
            saw(&[text]);
        }
        let doc = parse_document("13-").unwrap();
        assert_eq!(doc.outcome(), ParseOutcome::Complete);
        let root = doc.tree().root().child(0).unwrap();
        saw(&[]);
        for errors in [parse("13-").unwrap_err(), doc.ast::<Pick>().unwrap_err(), doc.ast_from_node::<Pick>(root.node_id()).unwrap_err()] {
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0].byte_span(), 0..2);
            assert!(matches!(&errors[0].reason, ParseErrorReason::ConversionFailed(message) if message == "minus refuses 13"));
        }
        saw(&["13-", "13-", "13-"]);
        for text in ["13", "13*", "13-\0", "13+😀"] {
            let doc = parse_document(text).unwrap();
            assert_ne!(doc.outcome(), ParseOutcome::Complete, "{text}");
            assert!(!doc.diagnostics().is_empty());
            for errors in [parse(text).unwrap_err(), doc.ast::<Pick>().unwrap_err()] {
                assert!(!errors.is_empty());
                assert!(!errors.iter().any(|e| matches!(e.reason, ParseErrorReason::ConversionFailed(_))));
                if text.len() > 3 {
                    assert!(errors.iter().any(|e| e.byte_span() == (3..text.len())));
                }
            }
            saw(&[]);
        }
    }};
}

#[test]
fn digit_prefix_plus_first() {
    check_orders!(plus_first);
}

#[test]
fn digit_prefix_minus_first() {
    check_orders!(minus_first);
}

#[adze::grammar("shared_named")]
mod named {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Pick {
        Left {
            #[adze::leaf(text = "[")]
            open: (),
            #[adze::leaf(pattern = "[0-9]+", try_transform = |v| super::checked(v, '+'))]
            number: i32,
            #[adze::leaf(text = "+")]
            plus: (),
        },
        Right {
            #[adze::leaf(text = "[")]
            open: (),
            #[adze::leaf(pattern = "[0-9]+", try_transform = |v| super::checked(v, '-'))]
            amount: i32,
            #[adze::leaf(text = "-")]
            minus: (),
        },
    }
}

#[test]
fn prefix_fields_follow_the_selected_rule() {
    use named::Pick;
    for (text, expected, label, sign) in [
        (
            "[21+",
            Pick::Left {
                open: (),
                number: 21,
                plus: (),
            },
            "number",
            "plus",
        ),
        (
            "[21-",
            Pick::Right {
                open: (),
                amount: -21,
                minus: (),
            },
            "amount",
            "minus",
        ),
    ] {
        let doc = named::parse_document(text).unwrap();
        assert_eq!(
            doc.outcome(),
            ParseOutcome::Complete,
            "{text} {:?}",
            doc.diagnostics()
        );
        let root = doc.tree().root().child(0).unwrap();
        assert_eq!(root.child_count(), 3);
        for (index, (name, span)) in [("open", 0..1), (label, 1..3), (sign, 3..4)]
            .into_iter()
            .enumerate()
        {
            let child = root.child(index).unwrap();
            assert_eq!(child.field_name(), Some(name));
            assert_eq!(child.byte_range(), span);
        }
        saw(&[]);
        assert_eq!(named::parse(text).unwrap(), expected);
        saw(&[&text[1..]]);
        assert_eq!(doc.ast::<Pick>().unwrap(), expected);
        saw(&[&text[1..]]);
        assert_eq!(
            doc.ast_from_node::<Pick>(root.node_id()).unwrap().value(),
            &expected
        );
        saw(&[&text[1..]]);
    }
}

// The skipped token has the same pattern as two required ones, which come first.
// Tree-sitter refuses this grammar, so it is not in the shared C cases.
#[adze::grammar("shared_with_extra")]
mod shared_with_extra {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Pick {
        Loud(
            #[adze::leaf(pattern = "[a-z]+", transform = |s| s.to_string())] String,
            #[adze::leaf(text = "!")] (),
        ),
        Asked(
            #[adze::leaf(pattern = "[a-z]+", transform = |s| s.to_uppercase())] String,
            #[adze::leaf(text = "?")] (),
        ),
    }

    #[adze::extra]
    struct Gap {
        #[adze::leaf(pattern = "[a-z]+")]
        _gap: (),
    }
}

#[test]
fn a_skipped_pattern_does_not_take_a_required_token() {
    use shared_with_extra::{Pick, parse};
    assert_eq!(parse("abc!").unwrap(), Pick::Loud("abc".into(), ()));
    assert_eq!(parse("abc?").unwrap(), Pick::Asked("ABC".into(), ()));
    assert!(parse("!").is_err());
}
