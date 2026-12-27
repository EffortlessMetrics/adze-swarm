// One binding has two different scalar targets and a list of alternatives.
thread_local! {
    static CONVERTED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn remember(value: &str) -> String {
    CONVERTED.with(|seen| seen.borrow_mut().push(value.to_owned()));
    value.to_owned()
}

fn conversions(values: &[&str]) {
    CONVERTED.with(|seen| assert_eq!(seen.take(), values));
}

#[adze::grammar("mixed_fields")]
mod mixed {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Row {
        #[adze::leaf(text = "(")]
        pub open: (),
        #[adze::field("value")]
        pub first: Number,
        #[adze::field("value")]
        pub note: Option<Word>,
        #[adze::leaf(text = ":")]
        pub colon: (),
        #[adze::field("value")]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub items: Vec<Entry>,
        #[adze::leaf(text = ")")]
        pub close: (),
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Number(
        #[adze::leaf(pattern = "[0-9]+", try_transform = |s| super::remember(s).parse::<u8>())]
        pub u8,
    );

    #[derive(Debug, PartialEq, Eq)]
    pub struct Word(
        #[adze::leaf(pattern = "[a-z]+", transform = |s| super::remember(s))] pub String,
    );

    #[derive(Debug, PartialEq, Eq)]
    pub enum Entry {
        Digit {
            #[adze::field("part")]
            number: Number,
        },
        Term {
            #[adze::field("part")]
            word: Word,
        },
        Hole(#[adze::leaf(text = "_")] ()),
    }
}

#[adze::grammar("mixed_literal")]
mod flags {
    // The macro must not bind this constant as a generated local pattern.
    #[allow(non_upper_case_globals)]
    pub const value: u8 = 42;
    #[allow(non_upper_case_globals)]
    pub const child: u8 = 17;

    #[adze::language]
    #[derive(Debug)]
    pub enum Flag {
        #[adze::no_inline]
        Direct(#[adze::leaf(text="D", transform=|s| super::remember(s))] String),
        DifferentField {
            #[adze::field("state")]
            #[adze::leaf(text="Flag_Direct", transform=|s| super::remember(s))]
            word: String,
        },
        #[adze::leaf(transform=|s| FlagText(super::remember(s).to_uppercase()))]
        Outer(#[adze::field("state")] FlagText),
        Inner(#[adze::leaf(transform=|s| InnerText(super::remember(s).to_uppercase()))] InnerText),
        #[adze::no_inline]
        Wrapped(#[adze::leaf(text="W", transform=|s| super::remember(s))] String),
        SameSpelling {
            #[adze::field("state")]
            marker: Marker,
        },
        On {
            #[adze::field("state")]
            yes: Box<Yes>,
        },
        Off {
            #[adze::field("state")]
            no: adze::Spanned<No>,
        },
        Local {
            #[adze::field("state")]
            #[adze::leaf(transform=|s| LocalWord(super::remember(s).to_uppercase()))]
            word: LocalWord,
        },
        Count {
            #[adze::field("state")]
            #[adze::leaf(try_transform=|s| super::remember(s).parse::<u8>().map(|n| Level(n / 2)))]
            level: Level,
        },
        #[adze::no_inline]
        Group {
            #[adze::leaf(text = "[")]
            open: (),
            #[adze::field("state")]
            value: Yes,
            #[adze::leaf(text = "]")]
            close: (),
        },
    }
    #[derive(Debug)]
    pub struct Marker(
        #[adze::leaf(text = "Flag_Wrapped", transform = |s| super::remember(s))] pub String,
    );
    #[derive(Debug)]
    pub struct FlagText(
        #[adze::leaf(text = "outer", transform = |s| super::remember(s))] pub String,
    );
    #[derive(Debug)]
    pub struct InnerText(
        #[adze::leaf(text = "inner", transform = |s| super::remember(s))] pub String,
    );
    #[derive(Debug)]
    pub struct Yes(#[adze::leaf(text = "yes", transform = |s| super::remember(s))] pub String);
    #[derive(Debug)]
    pub struct No(#[adze::leaf(text = "no", transform = |s| super::remember(s))] pub String);
    #[derive(Debug)]
    pub struct LocalWord(
        #[adze::leaf(text = "local", transform = |s| super::remember(s))] pub String,
    );
    #[derive(Debug)]
    pub struct Level(
        #[adze::leaf(pattern = "[0-9]+", try_transform = |s| super::remember(s).parse::<u8>())]
        pub u8,
    );
}

#[adze::grammar("mixed_duplicate")]
mod duplicate {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Choice {
        First {
            #[adze::field("value")]
            first: A,
        },
        Second {
            #[adze::field("value")]
            second: B,
        },
    }
    #[derive(Debug, PartialEq, Eq)]
    pub struct A(#[adze::leaf(pattern = "[a-z]+", transform = |s| super::remember(s))] pub String);
    #[derive(Debug, PartialEq, Eq)]
    pub struct B(#[adze::leaf(pattern = "[a-z]+", transform = |s| super::remember(s))] pub String);
}

#[adze::grammar("mixed_ambiguous")]
mod ambiguous {
    // Give each collision its own spelling. No other pair can hide a
    // missing entry when we count possible converters for that token.
    #[adze::language]
    #[derive(Debug)]
    pub enum Choice {
        #[adze::no_inline]
        Wrapped(#[adze::leaf(text="W", transform=|s| super::remember(s))] String),
        A1 {
            #[adze::field("value")]
            first: A,
        },
        A2 {
            #[adze::field("value")]
            second: A,
        },
        B1 {
            #[adze::field("value")]
            first: B,
        },
        B2 {
            #[adze::field("value")]
            second: Box<B>,
        },
        C1 {
            #[adze::field("value")]
            first: C,
        },
        C2 {
            #[adze::field("value")]
            #[adze::leaf(transform=|s| C(super::remember(s).to_uppercase()))]
            second: C,
        },
        D1 {
            #[adze::field("value")]
            first: D,
        },
        D2(
            #[adze::field("value")]
            #[adze::leaf(transform=|s| D(super::remember(s).to_uppercase()))]
            D,
        ),
        E1 {
            #[adze::field("value")]
            first: E,
        },
        #[adze::leaf(transform=|s| E(super::remember(s).to_uppercase()))]
        E2(#[adze::field("value")] E),
        F1 {
            #[adze::field("value")]
            first: F,
        },
        F2 {
            #[adze::field("value")]
            second: F,
        },
    }
    #[derive(Debug)]
    pub struct A(#[adze::leaf(pattern = "[a-z]+", transform = |s| super::remember(s))] pub String);
    #[derive(Debug)]
    pub struct B(#[adze::leaf(text = "B", transform = |s| super::remember(s))] pub String);
    #[derive(Debug)]
    pub struct C(#[adze::leaf(text = "C", transform = |s| super::remember(s))] pub String);
    #[derive(Debug)]
    pub struct D(#[adze::leaf(text = "D", transform = |s| super::remember(s))] pub String);
    #[derive(Debug)]
    pub struct E(#[adze::leaf(text = "E", transform = |s| super::remember(s))] pub String);
    #[derive(Debug)]
    pub struct F(
        #[adze::leaf(text = "Choice_Wrapped", transform = |s| super::remember(s))] pub String,
    );
}

#[test]
fn test_mixed_ambiguous_binding() {
    for source in ["foo", "B", "C", "D", "E", "Choice_Wrapped"] {
        let doc = ambiguous::parse_document(source).unwrap();
        assert_eq!(
            doc.outcome(),
            adze::document::ParseOutcome::Complete,
            "{source}"
        );
        conversions(&[]);
        for direct in [true, false] {
            let result = if direct {
                ambiguous::parse(source)
            } else {
                doc.ast::<ambiguous::Choice>()
            };
            let errors = result.unwrap_err();
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0].byte_span(), 0..source.len());
            assert!(
                matches!(&errors[0].reason, adze::errors::ParseErrorReason::UnexpectedToken(message) if message.contains("Could not determine enum variant"))
            );
            conversions(&[]);
        }
    }
}

#[adze::grammar("mixed_spelling")]
mod spelling {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Choice {
        Digits(
            #[adze::field("value")]
            #[adze::leaf(pattern = "[0-9]+", transform = |s| super::remember(s))]
            String,
        ),
        NumberName {
            #[adze::field("value")]
            first: A,
        },
        LowerName {
            #[adze::field("text")]
            #[adze::leaf(text = "/[a-z]+/", transform = |s| super::remember(s))]
            second: String,
        },
        #[adze::leaf(pattern = "[a-z]+", transform = |s| super::remember(s))]
        Lower(#[adze::field("text")] String),
        Declared {
            #[adze::field("shared")]
            tag: D,
        },
        Tuple(
            #[adze::field("shared")]
            #[adze::leaf(text = "D", transform = |s| super::remember(s))]
            String,
        ),
        #[adze::leaf(text = "F", transform = |s| super::remember(s))]
        Flag(#[adze::field("state")] String),
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct A(#[adze::leaf(text = "/[0-9]+/", transform = |s| super::remember(s))] pub String);
    #[derive(Debug, PartialEq, Eq)]
    pub struct D(#[adze::leaf(text = "D", transform = |s| super::remember(s))] pub String);
}

#[test]
fn test_mixed_terminal_identity() {
    use adze::document::SyntaxNode;
    use spelling::{A, Choice};
    // The two spellings within each pair share a kind name and a field
    // label, but have distinct symbol IDs and different namedness.
    for (label, kind, left, right) in [
        (
            "value",
            "/[0-9]+/",
            ("123", Choice::Digits("123".into())),
            Choice::NumberName {
                first: A("/[0-9]+/".into()),
            },
        ),
        (
            "text",
            "/[a-z]+/",
            ("abc", Choice::Lower("abc".into())),
            Choice::LowerName {
                second: "/[a-z]+/".into(),
            },
        ),
    ] {
        let mut ids = Vec::new();
        for (source, expected, named) in [(left.0, left.1, true), (kind, right, false)] {
            let doc = spelling::parse_document(source).unwrap();
            assert_eq!(doc.outcome(), adze::document::ParseOutcome::Complete);
            let choice = doc.tree().root().child(0).unwrap();
            let edge = choice.child_edges().next().unwrap();
            assert_eq!(edge.field_name(), Some(label));
            let token = edge.child().unwrap();
            assert_eq!(token.byte_range(), 0..source.len());
            let identity = token.kind().unwrap();
            assert_eq!(identity.name(), kind);
            assert_eq!(identity.is_named(), named);
            ids.push(identity.symbol_id());
            conversions(&[]);
            assert_eq!(spelling::parse(source).unwrap(), expected);
            conversions(&[source]);
            assert_eq!(doc.ast::<Choice>().unwrap(), expected);
            conversions(&[source]);
        }
        assert_ne!(ids[0], ids[1]);
    }

    // An ordinary quoted literal stays independently selectable.
    let flag = spelling::parse_document("F").unwrap();
    assert_eq!(spelling::parse("F").unwrap(), Choice::Flag("F".into()));
    conversions(&["F"]);
    assert_eq!(flag.ast::<Choice>().unwrap(), Choice::Flag("F".into()));
    conversions(&["F"]);

    // Equal interned literals with the same label and no distinguishing
    // wrapper are ambiguous. No callback may run on either path.
    let doc = spelling::parse_document("D").unwrap();
    assert_eq!(doc.outcome(), adze::document::ParseOutcome::Complete);
    for errors in [
        spelling::parse("D").unwrap_err(),
        doc.ast::<Choice>().unwrap_err(),
    ] {
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].byte_span(), 0..1);
        assert!(
            matches!(&errors[0].reason, adze::errors::ParseErrorReason::UnexpectedToken(message) if message.contains("shared field 'shared'"))
        );
        conversions(&[]);
    }
}

#[adze::grammar("mixed_display")]
mod mixed_display {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Choice {
        QuotedQ {
            #[adze::field("q_name")]
            a: Q,
        },
        PlainQ(
            #[adze::field("q_name")]
            #[adze::leaf(text="Q",transform=|s|super::remember(s))]
            String,
        ),
        QuotedR {
            #[adze::field("r_name")]
            #[adze::leaf(text="\"R\"",transform=|s|super::remember(s))]
            a: String,
        },
        PlainR(
            #[adze::field("r_name")]
            #[adze::leaf(text="R",transform=|s|super::remember(s))]
            String,
        ),
        PlainS(
            #[adze::field("s_name")]
            #[adze::leaf(text="S",transform=|s|super::remember(s))]
            String,
        ),
        QuotedS {
            #[adze::field("s_name")]
            a: S,
        },
        PlainT(
            #[adze::field("t_name")]
            #[adze::leaf(text="T",transform=|s|super::remember(s))]
            String,
        ),
        QuotedT {
            #[adze::field("t_name")]
            #[adze::leaf(text="\"T\"",transform=|s|super::remember(s))]
            a: String,
        },
        Digits {
            #[adze::field("count")]
            #[adze::leaf(pattern="[0-9]+",transform=|s|super::remember(s))]
            n: String,
        },
        Label(
            #[adze::field("count")]
            #[adze::leaf(text="_/[0-9]+/",transform=|s|super::remember(s))]
            String,
        ),
        Words {
            #[adze::field("word")]
            entry: Word,
        },
        WordLabel(
            #[adze::field("word")]
            #[adze::leaf(text="_/[a-z]+/",transform=|s|super::remember(s))]
            String,
        ),
    }
    #[derive(Debug, PartialEq, Eq)]
    pub struct Q(#[adze::leaf(text="\"Q\"",transform=|s|super::remember(s))] pub String);
    #[derive(Debug, PartialEq, Eq)]
    pub struct S(#[adze::leaf(text="\"S\"",transform=|s|super::remember(s))] pub String);
    #[derive(Debug, PartialEq, Eq)]
    pub struct Word(#[adze::leaf(pattern="[a-z]+",transform=|s|super::remember(s))] pub String);
}

#[test]
fn test_mixed_quoted_and_hidden_names() {
    use adze::document::SyntaxNode;
    use mixed_display::{Choice, Q, S, Word};
    // Four quoted pairs cover a type reference and a direct leaf in
    // each declaration order. The two hidden patterns check the inverse
    // case where the raw spelling of the tuple could name a regex.
    for (source, label, kind, expected) in [
        ("Q", "q_name", "\"Q\"", Choice::PlainQ("Q".into())),
        (
            "\"Q\"",
            "q_name",
            "\"Q\"",
            Choice::QuotedQ {
                a: Q("\"Q\"".into()),
            },
        ),
        ("R", "r_name", "\"R\"", Choice::PlainR("R".into())),
        (
            "\"R\"",
            "r_name",
            "\"R\"",
            Choice::QuotedR { a: "\"R\"".into() },
        ),
        ("S", "s_name", "\"S\"", Choice::PlainS("S".into())),
        (
            "\"S\"",
            "s_name",
            "\"S\"",
            Choice::QuotedS {
                a: S("\"S\"".into()),
            },
        ),
        ("T", "t_name", "\"T\"", Choice::PlainT("T".into())),
        (
            "\"T\"",
            "t_name",
            "\"T\"",
            Choice::QuotedT { a: "\"T\"".into() },
        ),
        (
            "123",
            "count",
            "_/[0-9]+/",
            Choice::Digits { n: "123".into() },
        ),
        (
            "_/[0-9]+/",
            "count",
            "\"_/[0-9]+/\"",
            Choice::Label("_/[0-9]+/".into()),
        ),
        (
            "abc",
            "word",
            "_/[a-z]+/",
            Choice::Words {
                entry: Word("abc".into()),
            },
        ),
        (
            "_/[a-z]+/",
            "word",
            "\"_/[a-z]+/\"",
            Choice::WordLabel("_/[a-z]+/".into()),
        ),
    ] {
        let doc = mixed_display::parse_document(source).unwrap();
        assert_eq!(doc.outcome(), adze::document::ParseOutcome::Complete);
        let choice = doc.tree().root().child(0).unwrap();
        let edge = choice.child_edges().next().unwrap();
        assert_eq!(edge.field_name(), Some(label));
        let token = edge.child().unwrap();
        assert_eq!(token.byte_range(), 0..source.len());
        let identity = token.kind().unwrap();
        assert_eq!(identity.name(), kind, "{source}");
        assert!(!identity.is_named());
        conversions(&[]);
        assert_eq!(mixed_display::parse(source).unwrap(), expected);
        conversions(&[source]);
        assert_eq!(doc.ast::<Choice>().unwrap(), expected);
        conversions(&[source]);
    }
}

#[adze::grammar("mixed_hybrid")]
mod hybrid {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Choice {
        Direct {
            #[adze::field("value")]
            #[adze::leaf(pattern = "[a-z]+", transform = |s| super::remember(s))]
            first: String,
        },
        ByType {
            #[adze::field("value")]
            second: A,
        },
    }
    #[derive(Debug, PartialEq, Eq)]
    pub struct A(#[adze::leaf(pattern = "[a-z]+", transform = |s| super::remember(s))] pub String);
}

#[test]
fn test_mixed_reference_and_direct() {
    use adze::document::SyntaxNode;
    let doc = hybrid::parse_document("fox").unwrap();
    let choice = doc.tree().root().child(0).unwrap();
    let edge = choice.child_edges().next().unwrap();
    assert_eq!(edge.field_name(), Some("value"));
    let node = edge.child().unwrap();
    assert_eq!(node.kind().unwrap().name(), "Choice_Direct_value");
    assert_eq!(node.child(0).unwrap().kind().unwrap().name(), "_/[a-z]+/");
    assert_eq!(node.byte_range(), 0..3);
    assert_eq!(doc.outcome(), adze::document::ParseOutcome::Complete);
    conversions(&[]);
    let expected = hybrid::Choice::Direct {
        first: "fox".into(),
    };
    assert_eq!(hybrid::parse("fox").unwrap(), expected);
    conversions(&["fox"]);
    assert_eq!(doc.ast::<hybrid::Choice>().unwrap(), expected);
    conversions(&["fox"]);
}

#[test]
fn test_mixed_lexical_selection() {
    use flags::Flag;
    assert_eq!(flags::value, 42);
    assert_eq!(flags::child, 17);
    for input in [
        "D",
        "Flag_Direct",
        "outer",
        "inner",
        "yes",
        "no",
        "[yes]",
        "Flag_Wrapped",
        "W",
        "local",
        "84",
        "256",
    ] {
        let doc = flags::parse_document(input).unwrap();
        assert_eq!(doc.outcome(), adze::document::ParseOutcome::Complete);
        conversions(&[]);
        for direct in [true, false] {
            let result = if direct {
                flags::parse(input)
            } else {
                doc.ast::<Flag>()
            };
            match (input, result) {
                ("D", Ok(Flag::Direct(word))) => assert_eq!(word, "D"),
                ("Flag_Direct", Ok(Flag::DifferentField { word })) => {
                    assert_eq!(word, "Flag_Direct")
                }
                ("outer", Ok(Flag::Outer(word))) => assert_eq!(word.0, "OUTER"),
                ("inner", Ok(Flag::Inner(word))) => assert_eq!(word.0, "INNER"),
                ("yes", Ok(Flag::On { yes })) => assert_eq!(yes.0, "yes"),
                ("no", Ok(Flag::Off { no })) => {
                    assert_eq!(no.span, (0, 2));
                    assert_eq!(no.value.0, "no");
                }
                ("[yes]", Ok(Flag::Group { value, .. })) => assert_eq!(value.0, "yes"),
                ("W", Ok(Flag::Wrapped(word))) => assert_eq!(word, "W"),
                ("Flag_Wrapped", Ok(Flag::SameSpelling { marker })) => {
                    assert_eq!(marker.0, "Flag_Wrapped")
                }
                ("local", Ok(Flag::Local { word })) => assert_eq!(word.0, "LOCAL"),
                ("84", Ok(Flag::Count { level })) => assert_eq!(level.0, 42),
                ("256", Err(errors)) => {
                    assert_eq!(errors[0].byte_span(), 0..3);
                    assert!(matches!(
                        errors[0].reason,
                        adze::errors::ParseErrorReason::ConversionFailed(_)
                    ));
                }
                (input, result) => panic!("{input:?} selected {result:?}"),
            }
            conversions(&[if input == "[yes]" { "yes" } else { input }]);
        }
    }
}

#[test]
fn test_mixed_shared_terminal() {
    use adze::document::SyntaxNode;
    let doc = duplicate::parse_document("foo").unwrap();
    let choice = doc.tree().root().child(0).unwrap();
    let edge = choice.child_edges().next().unwrap();
    assert_eq!(edge.field_name(), Some("value"));
    let node = edge.child().unwrap();
    assert_eq!(node.kind().unwrap().name(), "A");
    assert_eq!(node.child(0).unwrap().kind().unwrap().name(), "_/[a-z]+/");
    assert_eq!(node.byte_range(), 0..3);
    assert_eq!(doc.outcome(), adze::document::ParseOutcome::Complete);
    conversions(&[]);
    let expected = duplicate::Choice::First {
        first: duplicate::A("foo".into()),
    };
    assert_eq!(duplicate::parse("foo").unwrap(), expected);
    conversions(&["foo"]);
    assert_eq!(doc.ast::<duplicate::Choice>().unwrap(), expected);
    conversions(&["foo"]);
}

#[test]
fn test_mixed_field_bindings() {
    use mixed::{Entry, Number, Row, Word};
    for (input, note, items) in [
        ("(12:)", None, vec![]),
        ("(12ok:)", Some("ok"), vec![]),
        ("(12:4)", None, vec![Entry::Digit { number: Number(4) }]),
        (
            "(12ok:4,abc,_,4)",
            Some("ok"),
            vec![
                Entry::Digit { number: Number(4) },
                Entry::Term {
                    word: Word("abc".into()),
                },
                Entry::Hole(()),
                Entry::Digit { number: Number(4) },
            ],
        ),
    ] {
        let wanted = Row {
            open: (),
            first: Number(12),
            note: note.map(|s| Word(s.into())),
            colon: (),
            items,
            close: (),
        };
        let doc = mixed::parse_document(input).unwrap();
        assert_eq!(
            doc.outcome(),
            adze::document::ParseOutcome::Complete,
            "{doc:?}"
        );
        let (text, spans, converted): (&[&str], &[_], &[&str]) = match input {
            "(12:)" => (&["12"], &[1..3], &["12"]),
            "(12ok:)" => (&["12", "ok"], &[1..3, 3..5], &["12", "ok"]),
            "(12:4)" => (&["12", "4"], &[1..3, 4..5], &["12", "4"]),
            "(12ok:4,abc,_,4)" => (
                &["12", "ok", "4", "abc", "_", "4"],
                &[1..3, 3..5, 6..7, 8..11, 12..13, 14..15],
                &["12", "ok", "4", "abc", "4"],
            ),
            _ => unreachable!(),
        };
        conversions(&[]);
        assert_eq!(mixed::parse(input).unwrap(), wanted, "{input}");
        conversions(converted);
        assert_eq!(doc.ast::<Row>().unwrap(), wanted, "{input}");
        conversions(converted);
        doc.validate_fields().unwrap();
        doc.validate_children().unwrap();
        use adze::document::SyntaxNode;
        let owner = doc.tree().root().child(0).unwrap();
        doc.validate_fields_strict_at(owner.node_id()).unwrap();
        let raw: Vec<_> = owner
            .child_edges()
            .filter(|e| e.field_name() == Some("value"))
            .map(|e| e.child().unwrap())
            .collect();
        assert_eq!(
            raw.iter()
                .map(|n| n.utf8_text().unwrap())
                .collect::<Vec<_>>(),
            text
        );
        assert_eq!(
            raw.iter().map(|n| n.byte_range()).collect::<Vec<_>>(),
            spans
        );
        let row = mixed::syntax::Row::try_cast(&doc, owner.node_id())
            .unwrap()
            .unwrap();
        let digits = row.value_0_9();
        let words = row.value_a_z();
        let entries = row.value_entry();
        assert_eq!(digits.len(), 1);
        assert_eq!(words.len(), usize::from(note.is_some()));
        assert_eq!(entries.len(), wanted.items.len());
        let typed = digits
            .iter()
            .map(|n| n.node_id())
            .chain(words.iter().map(|n| n.node_id()))
            .chain(entries.iter().map(|n| n.node_id()))
            .collect::<Vec<_>>();
        assert_eq!(typed, raw.iter().map(|n| n.node_id()).collect::<Vec<_>>());
        for (offset, entry) in entries.iter().enumerate() {
            let child = raw[1 + words.len() + offset];
            doc.validate_fields_strict_at(child.node_id()).unwrap();
            let part = child.child(0).unwrap();
            let actual = (
                entry.part_0_9().map(|n| n.node_id()),
                entry.part_a_z().map(|n| n.node_id()),
            );
            match &wanted.items[offset] {
                Entry::Digit { .. } => assert_eq!(actual, (Some(part.node_id()), None)),
                Entry::Term { .. } => assert_eq!(actual, (None, Some(part.node_id()))),
                Entry::Hole(()) => assert_eq!(actual, (None, None)),
            }
        }
        for (owner, name, expected, targets) in [
            (
                "Row",
                "value",
                (true, true),
                &[("Entry", true), ("_/[0-9]+/", false), ("_/[a-z]+/", false)][..],
            ),
            (
                "Entry",
                "part",
                (false, false),
                &[("_/[0-9]+/", false), ("_/[a-z]+/", false)][..],
            ),
        ] {
            let lang = doc.language();
            let id = lang
                .symbols()
                .iter()
                .find(|s| !s.is_terminal() && s.name() == owner)
                .unwrap()
                .symbol_id();
            let facts = lang.checked_field_semantics(id, name).unwrap().unwrap();
            assert_eq!((facts.required, facts.multiple), expected, "{owner}.{name}");
            let mut kinds: Vec<_> = facts
                .target_kinds
                .iter()
                .map(|&id| {
                    let s = lang.symbol(id).unwrap();
                    (s.name(), s.is_named())
                })
                .collect();
            kinds.sort_unstable();
            assert_eq!(kinds, targets, "{owner}.{name}");
        }
    }
}

#[test]
fn test_mixed_field_rejections() {
    use adze::errors::ParseErrorReason;
    for (input, span, seen) in [
        ("(256:)", 1..4, &["256"][..]),
        ("(12ok:256)", 6..9, &["12", "ok", "256"][..]),
        ("(12ok:4😀)", 7..11, &[][..]),
        ("(12:4)\0", 6..7, &[][..]),
    ] {
        let doc = mixed::parse_document(input).unwrap();
        assert_eq!(
            doc.outcome() == adze::document::ParseOutcome::Complete,
            !seen.is_empty(),
            "{input:?}"
        );
        conversions(&[]);
        for direct in [true, false] {
            let result = if direct {
                mixed::parse(input)
            } else {
                doc.ast::<mixed::Row>()
            };
            let errors = result.unwrap_err();
            assert_eq!(errors[0].byte_span(), span, "{input:?}: {errors:?}");
            assert_eq!(
                matches!(errors[0].reason, ParseErrorReason::ConversionFailed(_)),
                !seen.is_empty()
            );
            conversions(seen);
        }
    }
}

#[cfg(feature = "query")]
#[test]
fn test_mixed_field_query() {
    use adze::document::SyntaxNode;
    use adze::query::{DocumentQueryError, QueryError, compile_query_for_document};
    for (input, expected) in [
        ("(12:)", &[][..]),
        ("(12ok:4)", &[(6..7, "4")][..]),
        (
            "(12ok:4,abc,_,4)",
            &[(6..7, "4"), (8..11, "abc"), (12..13, "_"), (14..15, "4")][..],
        ),
    ] {
        let doc = mixed::parse_document(input).unwrap();
        // An unquantified field chooses the first entry. A comma ends
        // a quantified run, so name all four field positions explicitly.
        let first = compile_query_for_document("(Row value: (Entry @item))", &doc).unwrap();
        let single = first.matches_document(&doc).unwrap();
        assert_eq!(single.len(), usize::from(!expected.is_empty()));
        let row = doc.tree().root().child(0).unwrap();
        let typed = mixed::syntax::Row::try_cast(&doc, row.node_id())
            .unwrap()
            .unwrap();
        let entries = typed.value_entry();
        assert_eq!(entries.len(), expected.len());
        if let Some(item) = single.first() {
            let [capture] = item.captures.as_slice() else {
                panic!("one selected field")
            };
            assert_eq!(capture.node_id, entries[0].node_id());
        }
        let all = compile_query_for_document(
            "(Row value: (Entry @a) . value: (Entry @b) . value: (Entry @c) . value: (Entry @d))",
            &doc,
        )
        .unwrap();
        let matches = all.matches_document(&doc).unwrap();
        assert_eq!(matches.len(), usize::from(expected.len() == 4));
        if let Some(found) = matches.first() {
            assert_eq!(found.captures.len(), expected.len());
            for ((capture, entry), (span, text)) in
                found.captures.iter().zip(&entries).zip(expected)
            {
                assert_eq!(capture.node_id, entry.node_id());
                let node = doc.tree().node(capture.node_id).unwrap();
                assert_eq!(&node.byte_range(), span);
                assert_eq!(node.utf8_text().unwrap(), *text);
            }
        }
        // An unqualified pattern visits every entry independently.
        let all_entries = compile_query_for_document("(Entry @item)", &doc).unwrap();
        let matches = all_entries.matches_document(&doc).unwrap();
        assert_eq!(matches.len(), expected.len());
        for ((item, entry), (span, text)) in matches.iter().zip(entries.iter()).zip(expected) {
            let [capture] = item.captures.as_slice() else {
                panic!("one capture per selected entry")
            };
            assert_eq!(capture.node_id, entry.node_id());
            let node = doc.tree().node(capture.node_id).unwrap();
            assert_eq!(&node.byte_range(), span);
            assert_eq!(node.utf8_text().unwrap(), *text);
        }
        assert!(
            matches!(compile_query_for_document("(Row value: (Row @wrong))",&doc),
            Err(DocumentQueryError::Query(QueryError::InvalidChild{owner,child})) if owner=="Row" && child=="Row")
        );
        conversions(&[]);
    }
}
