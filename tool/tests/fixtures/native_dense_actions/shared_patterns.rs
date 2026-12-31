// Two leaves with the same pattern, allowed at the same place. The lexer
// returns one token for both, and what comes next selects the constructor.
use adze::document::ParseOutcome;
use adze::errors::ParseErrorReason;

fn signed(text: &str, sign: char) -> Result<i32, String> {
    if text == "13" && sign == '-' {
        return Err("minus refuses 13".into());
    }
    let number = text.parse::<i32>().map_err(|error| error.to_string())?;
    Ok(if sign == '+' { number } else { -number })
}

macro_rules! check {
    ($grammar:ident, $root:ident, [$($source:expr => $expected:expr),* $(,)?]) => {
        $(
            assert_eq!($grammar::parse($source).unwrap(), $expected, "{}", $source);
            let document = $grammar::parse_document($source).unwrap();
            assert_eq!(document.outcome(), ParseOutcome::Complete, "{}", $source);
            assert_eq!(document.ast::<$grammar::$root>().unwrap(), $expected, "{}", $source);
        )*
    };
}

#[adze::grammar("shared_plus_first")]
mod plus_first {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Pick {
        Plus(
            #[adze::leaf(pattern = "[0-9]+", try_transform = |v| super::signed(v, '+'))] i32,
            #[adze::leaf(text = "+")] (),
        ),
        Minus(
            #[adze::leaf(pattern = "[0-9]+", try_transform = |v| super::signed(v, '-'))] i32,
            #[adze::leaf(text = "-")] (),
        ),
    }
}

#[adze::grammar("shared_minus_first")]
mod minus_first {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Pick {
        Minus {
            #[adze::leaf(pattern = "[0-9]+", try_transform = |v| super::signed(v, '-'))]
            number: i32,
            #[adze::leaf(text = "-")]
            sign: (),
        },
        Plus {
            #[adze::leaf(pattern = "[0-9]+", try_transform = |v| super::signed(v, '+'))]
            number: i32,
            #[adze::leaf(text = "+")]
            sign: (),
        },
    }
}

#[test]
fn a_later_operator_selects_the_constructor() {
    use minus_first::Pick::{Minus, Plus};
    check!(plus_first, Pick, [
        "2+" => plus_first::Pick::Plus(2, ()),
        "2-" => plus_first::Pick::Minus(-2, ()),
        "13+" => plus_first::Pick::Plus(13, ()),
    ]);
    check!(minus_first, Pick, [
        "2+" => Plus { number: 2, sign: () },
        "2-" => Minus { number: -2, sign: () },
        "13+" => Plus { number: 13, sign: () },
    ]);
}

#[test]
fn only_the_selected_converter_runs() {
    for errors in [
        plus_first::parse("13-").unwrap_err(),
        minus_first::parse("13-").unwrap_err(),
    ] {
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].byte_span(), 0..2);
        assert!(matches!(
            &errors[0].reason,
            ParseErrorReason::ConversionFailed(message) if message == "minus refuses 13"
        ));
    }
    for source in ["13", "13*", "13-+"] {
        let errors = plus_first::parse(source).unwrap_err();
        let converted = |error: &adze::errors::ParseError| {
            matches!(error.reason, ParseErrorReason::ConversionFailed(_))
        };
        assert!(
            !errors.is_empty() && !errors.iter().any(converted),
            "{source}"
        );
    }
}

#[adze::grammar("shared_ranges")]
mod ranges {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Item {
        One(#[adze::leaf(pattern = "[0-9]+", transform = |v| v.parse().unwrap())] i32),
        Range(
            #[adze::leaf(pattern = "[0-9]+", transform = |v| v.parse().unwrap())] i32,
            #[adze::leaf(text = "..")] (),
            #[adze::leaf(pattern = "[0-9]+", transform = |v| v.parse().unwrap())] i32,
        ),
        Percent(Percent),
        Meters(Meters),
    }

    #[derive(Debug, PartialEq)]
    pub struct Percent(
        #[adze::leaf(pattern = "[0-9]+", transform = |v| v.parse().unwrap())] pub i32,
        #[adze::leaf(text = "%")] pub (),
    );

    #[derive(Debug, PartialEq)]
    pub struct Meters(
        #[adze::leaf(pattern = "[0-9]+", transform = |v| v.parse().unwrap())] pub i32,
        #[adze::leaf(text = "m")] pub (),
    );

    #[adze::extra]
    struct Space {
        #[adze::leaf(pattern = r"\s")]
        _space: (),
    }
}

#[test]
fn a_pattern_alone_competes_with_longer_forms() {
    use ranges::{Item, Meters, Percent};
    check!(ranges, Item, [
        "2" => Item::One(2),
        " 2 " => Item::One(2),
        "2 .. 35" => Item::Range(2, (), 35),
        "2%" => Item::Percent(Percent(2, ())),
        "2 m" => Item::Meters(Meters(2, ())),
    ]);
    for source in ["", "2 ..", "2 3", "% 2"] {
        assert!(ranges::parse(source).is_err(), "{source}");
    }
    // The tree shows the same node as for a pattern that competes with nothing.
    let document = ranges::parse_document("2").unwrap();
    let item = document.tree().root().child(0).unwrap();
    assert_eq!(item.kind_name(), Some("Item"));
    let number = item.child(0).unwrap();
    assert_eq!(number.kind_name(), Some("/[0-9]+/"));
    assert_eq!(number.byte_range(), 0..1);
}

#[adze::grammar("shared_undecided")]
mod undecided {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Total(
        pub Vec<Part>,
        #[adze::leaf(pattern = "[0-9]+", transform = |v| v.parse().unwrap())] pub i32,
        #[adze::leaf(text = ".")] pub (),
    );

    #[derive(Debug, PartialEq)]
    pub struct Part(
        #[adze::leaf(pattern = "[0-9]+", transform = |v| v.parse().unwrap())] pub i32,
        #[adze::leaf(text = ";")] pub (),
    );
}

#[test]
fn tokens_stay_apart_where_the_next_one_does_not_decide() {
    // An empty list has to end in front of the number. One token would make
    // this input fail without `glr`.
    check!(undecided, Total, ["3." => undecided::Total(Vec::new(), 3, ())]);
}

#[adze::grammar("shared_beside_keyword")]
mod beside_keyword {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Line {
        Set(Set),
        Pair(Pair),
        One(#[adze::leaf(pattern = "[a-z]+")] String),
    }

    #[derive(Debug, PartialEq)]
    pub struct Set(#[adze::leaf(text = "$")] pub (), pub Value);

    #[derive(Debug, PartialEq)]
    pub enum Value {
        True(True),
        Name(Name),
    }

    #[derive(Debug, PartialEq)]
    pub struct True(#[adze::leaf(text = "true")] pub ());

    #[derive(Debug, PartialEq)]
    pub struct Name(#[adze::leaf(pattern = "[a-z]+")] pub String);

    #[derive(Debug, PartialEq)]
    pub struct Pair(
        #[adze::leaf(pattern = "[a-z]+")] pub String,
        #[adze::leaf(text = "=")] pub (),
        pub Value,
    );
}

#[adze::grammar("shared_around_keyword")]
mod around_keyword {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Line {
        One(Word),
        Set(#[adze::leaf(text = "$")] (), Value),
        Pair(
            #[adze::leaf(pattern = "[a-z]+")] String,
            #[adze::leaf(text = "=")] (),
            Value,
        ),
    }

    #[derive(Debug, PartialEq)]
    pub struct Word(#[adze::leaf(pattern = "[a-z]+")] pub String);

    #[derive(Debug, PartialEq)]
    pub enum Value {
        True(True),
        Name(Name),
    }

    #[derive(Debug, PartialEq)]
    pub struct True(#[adze::leaf(text = "true")] pub ());

    #[derive(Debug, PartialEq)]
    pub struct Name(#[adze::leaf(pattern = "[a-z]+")] pub String);
}

#[adze::grammar("shared_before_longer_token")]
mod before_longer_token {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Line {
        Two(#[adze::leaf(pattern = "[a-z]+")] String, Rest),
        Marked(
            #[adze::leaf(pattern = "[a-z]+")] String,
            #[adze::leaf(text = "in!")] (),
        ),
    }

    #[derive(Debug, PartialEq)]
    pub struct Rest(
        #[adze::leaf(pattern = "[a-z0-9]+")] pub String,
        pub Option<Bang>,
    );

    #[derive(Debug, PartialEq)]
    pub struct Bang(#[adze::leaf(text = "!")] pub ());

    #[adze::extra]
    struct Space {
        #[adze::leaf(pattern = r"\s")]
        _space: (),
    }
}

#[test]
fn one_token_never_changes_which_token_wins() {
    use beside_keyword::{Line, Name, Pair, Set, True, Value};
    check!(beside_keyword, Line, [
        "$true" => Line::Set(Set((), Value::True(True(())))),
        "$x" => Line::Set(Set((), Value::Name(Name("x".into())))),
        "a=true" => Line::Pair(Pair("a".into(), (), Value::True(True(())))),
        "true" => Line::One("true".into()),
    ]);
    // `true` is declared after the first word and before the last. One token
    // in the place of the first would read `$true` as a name.
    check!(around_keyword, Line, [
        "$true" => around_keyword::Line::Set(
            (),
            around_keyword::Value::True(around_keyword::True(())),
        ),
        "a" => around_keyword::Line::One(around_keyword::Word("a".into())),
    ]);
    // One token would allow the longer `in!` where only `in` and `!` were.
    check!(before_longer_token, Line, [
        "a in!" => before_longer_token::Line::Two(
            "a".into(),
            before_longer_token::Rest("in".into(), Some(before_longer_token::Bang(()))),
        ),
    ]);
}

// The form that docs/reference/diagnostics-and-recovery.md recommends for a
// list in front of a required field with the same pattern.
#[adze::grammar("shared_type_after_list")]
mod type_after_list {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct List {
        pub items: Vec<Item>,
        pub last: Item,
    }

    #[derive(Debug, PartialEq)]
    pub struct Item(#[adze::leaf(pattern = "[ef]")] pub ());
}

#[test]
fn one_type_after_a_list_needs_glr() {
    use type_after_list::{Item, List};
    if cfg!(feature = "glr") {
        check!(type_after_list, List, [
            "e" => List { items: vec![], last: Item(()) },
            "ef" => List { items: vec![Item(())], last: Item(()) },
            "efe" => List { items: vec![Item(()), Item(())], last: Item(()) },
        ]);
    } else {
        assert!(type_after_list::parse("ef").is_err());
    }
    assert!(type_after_list::parse("").is_err());
}

#[adze::grammar("shared_written_out")]
mod written_out {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum List {
        Many(
            #[adze::repeat(non_empty = true)] Vec<Item>,
            #[adze::leaf(pattern = "[ef]")] (),
        ),
        One(#[adze::leaf(pattern = "[ef]")] ()),
    }

    #[derive(Debug, PartialEq)]
    pub struct Item(#[adze::leaf(pattern = "[ef]")] pub ());
}

#[test]
fn a_written_out_empty_list_needs_no_feature() {
    use written_out::{Item, List};
    check!(written_out, List, [
        "e" => List::One(()),
        "ef" => List::Many(vec![Item(())], ()),
        "efe" => List::Many(vec![Item(()), Item(())], ()),
    ]);
    assert!(written_out::parse("").is_err());
}
