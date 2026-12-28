// An absent element of a list is `None`, and a present one keeps its value.
// `Sum` has no level, so these grammars run on the ambiguous parser with `glr`.

#[adze::grammar("optional_structs")]
mod optional_structs {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct List {
        #[adze::delimited(#[adze::leaf(text = ";")] ())]
        pub items: Vec<Option<Item>>,
        pub total: Option<Total>,
    }

    #[derive(Debug, PartialEq)]
    pub struct Item {
        pub sign: Option<Minus>,
        pub first: Digit,
        #[adze::repeat(non_empty = false)]
        pub rest: Vec<Digit>,
    }

    #[derive(Debug, PartialEq)]
    pub struct Minus(#[adze::leaf(text = "-")] ());

    #[derive(Debug, PartialEq)]
    pub struct Digit(#[adze::leaf(pattern = "[0-9]", transform = |v| v.to_string())] pub String);

    #[derive(Debug, PartialEq)]
    pub struct Total {
        #[adze::leaf(text = "=")]
        equals: (),
        pub sum: Sum,
    }

    #[derive(Debug, PartialEq)]
    pub enum Sum {
        One(#[adze::leaf(text = "x")] ()),
        Add(Box<Sum>, #[adze::leaf(text = "+")] (), Box<Sum>),
    }

    #[adze::extra]
    struct Space(#[adze::leaf(pattern = r"\s")] ());
}

#[adze::grammar("optional_spans")]
mod optional_spans {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum List {
        Outer(
            #[adze::leaf(text = "outer")] (),
            #[adze::delimited(#[adze::leaf(text = ",")] ())] Vec<adze::Spanned<Option<Word>>>,
        ),
        Inner(
            #[adze::leaf(text = "inner")] (),
            #[adze::delimited(#[adze::leaf(text = ",")] ())] Vec<Option<Box<adze::Spanned<Word>>>>,
        ),
        Pair(Box<List>, #[adze::leaf(text = "&")] (), Box<List>),
    }

    #[derive(Debug, PartialEq)]
    pub struct Word {
        #[adze::leaf(pattern = "[a-z]", transform = |v| v.to_string())]
        pub text: String,
    }

    #[adze::extra]
    struct Space(#[adze::leaf(pattern = r"\s")] ());
}

use optional_spans::{List as Spans, Word};
use optional_structs::{Digit, Item, List};

#[test]
fn a_present_optional_element_keeps_its_parts() {
    for (source, items, total) in [
        ("1", &[Some("1")][..], false),
        ("1;2", &[Some("1"), Some("2")], false),
        (
            "12 ; -345 ;-6",
            &[Some("12"), Some("-345"), Some("-6")],
            false,
        ),
        ("-1;;23;", &[Some("-1"), None, Some("23"), None], false),
        ("1 ; 2 = x", &[Some("1"), Some("2")], true),
    ] {
        let expected: Vec<Option<(bool, String)>> = items
            .iter()
            .map(|item| item.map(|t| (t.starts_with('-'), t.trim_start_matches('-').into())))
            .collect();
        let parsed = optional_structs::parse(source).unwrap();
        let document = optional_structs::parse_document(source).unwrap();
        for list in [parsed, document.ast::<List>().unwrap()] {
            let found: Vec<_> = list
                .items
                .iter()
                .map(|item| item.as_ref().map(parts))
                .collect();
            assert_eq!(found, expected, "{source}");
            assert_eq!(list.total.is_some(), total, "{source}");
        }
    }
}

fn parts(item: &Item) -> (bool, String) {
    let digits = std::iter::once(&item.first).chain(&item.rest);
    let text = digits.map(|Digit(text)| text.as_str()).collect();
    (item.sign.is_some(), text)
}

#[test]
fn a_present_optional_element_keeps_its_span() {
    let word = |text: &str| Word { text: text.into() };
    for source in ["outer a , b,, c", "inner a , b,, c"] {
        let parsed = optional_spans::parse(source).unwrap();
        let document = optional_spans::parse_document(source).unwrap();
        for list in [parsed, document.ast::<Spans>().unwrap()] {
            let found: Vec<_> = match &list {
                Spans::Outer(_, items) => items
                    .iter()
                    .map(|item| item.value.as_ref().map(|word| (word, item.span)))
                    .collect(),
                Spans::Inner(_, items) => items
                    .iter()
                    .map(|item| item.as_ref().map(|item| (&item.value, item.span)))
                    .collect(),
                Spans::Pair(..) => panic!("{source}"),
            };
            let (a, b, c) = (word("a"), word("b"), word("c"));
            let expected = [
                Some((&a, (6, 7))),
                Some((&b, (10, 11))),
                None,
                Some((&c, (14, 15))),
            ];
            assert_eq!(found, expected, "{source}");
        }
    }
}
