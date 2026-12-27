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

// Tagged and TaggedWord intern the two literal tokens elsewhere in the
// grammar. The same spelling can now identify either terminal, and both
// terminals are unnamed. The field labels alone cannot choose a converter.
#[adze::grammar("mixed_interned")]
mod interned {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Choice {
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
        WordLabel(
            #[adze::field("word")]
            #[adze::leaf(text="_/[a-z]+/",transform=|s|super::remember(s))]
            String,
        ),
        Words {
            #[adze::field("word")]
            entry: Word,
        },
        #[adze::no_inline]
        Tagged {
            #[adze::leaf(text = "@")]
            open: (),
            #[adze::leaf(text="_/[0-9]+/",transform=|s|super::remember(s))]
            marker: String,
        },
        #[adze::no_inline]
        TaggedWord {
            #[adze::leaf(text = "#")]
            open: (),
            #[adze::leaf(text="_/[a-z]+/",transform=|s|super::remember(s))]
            marker: String,
        },
    }
    #[derive(Debug, PartialEq, Eq)]
    pub struct Word(#[adze::leaf(pattern="[a-z]+",transform=|s|super::remember(s))] pub String);
}

#[test]
fn test_mixed_interned_literal() {
    use adze::document::SyntaxNode;
    use interned::{Choice, Word};
    let count = "_/[0-9]+/";
    let word = "_/[a-z]+/";
    for (plain, kind, tagged, pattern, literal, composite) in [
        (
            "123",
            count,
            "@_/[0-9]+/",
            Choice::Digits { n: "123".into() },
            Choice::Label(count.into()),
            Choice::Tagged {
                open: (),
                marker: count.into(),
            },
        ),
        (
            "abc",
            word,
            "#_/[a-z]+/",
            Choice::Words {
                entry: Word("abc".into()),
            },
            Choice::WordLabel(word.into()),
            Choice::TaggedWord {
                open: (),
                marker: word.into(),
            },
        ),
    ] {
        let mut ids = Vec::new();
        for (source, start, expected) in [
            (plain, 0, pattern),
            (kind, 0, literal),
            (tagged, 1, composite),
        ] {
            let doc = interned::parse_document(source).unwrap();
            assert_eq!(doc.outcome(), adze::document::ParseOutcome::Complete);
            let mut node = doc.tree().root();
            while let Some(child) = node.child_edges().last().and_then(|edge| edge.child()) {
                node = child;
            }
            let identity = node.kind().unwrap();
            assert_eq!(identity.name(), kind);
            assert!(!identity.is_named());
            assert_eq!(node.byte_range(), start..source.len());
            ids.push(identity.symbol_id());
            conversions(&[]);
            assert_eq!(interned::parse(source).unwrap(), expected);
            conversions(&[&source[start..]]);
            assert_eq!(doc.ast::<Choice>().unwrap(), expected);
            conversions(&[&source[start..]]);
        }
        assert_ne!(ids[0], ids[1]);
        assert_eq!(ids[1], ids[2]);
    }
}

#[adze::grammar("mixed_tie")]
mod mixed_tie {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Pick {
        Label(
            #[adze::field("arg")]
            #[adze::leaf(text="_/[ -~]+/",transform=|s|super::remember(s))]
            String,
        ),
        Printed {
            #[adze::field("arg")]
            #[adze::leaf(pattern="[ -~]+",transform=|s|super::remember(s))]
            n: String,
        },
        #[adze::no_inline]
        Tagged {
            #[adze::leaf(text = "λ")]
            open: (),
            #[adze::leaf(text="_/[ -~]+/",transform=|s|super::remember(s))]
            marker: String,
        },
    }
}

#[test]
fn test_mixed_lexical_tie_keeps_selected_pattern() {
    use adze::document::SyntaxNode;
    use mixed_tie::Pick;
    // On the middle input both terminals match the same bytes. The
    // generated lexer selects the pattern, despite the literal arm first.
    let text = "_/[ -~]+/";
    let mut ids = Vec::new();
    for (source, start, expected) in [
        (
            "ordinary",
            0,
            Pick::Printed {
                n: "ordinary".into(),
            },
        ),
        (text, 0, Pick::Printed { n: text.into() }),
        (
            "λ_/[ -~]+/",
            2,
            Pick::Tagged {
                open: (),
                marker: text.into(),
            },
        ),
    ] {
        let doc = mixed_tie::parse_document(source).unwrap();
        assert_eq!(doc.outcome(), adze::document::ParseOutcome::Complete);
        let mut node = doc.tree().root();
        while let Some(child) = node.child_edges().last().and_then(|edge| edge.child()) {
            node = child;
        }
        let identity = node.kind().unwrap();
        assert_eq!(identity.name(), text);
        assert!(!identity.is_named());
        assert_eq!(node.byte_range(), start..source.len());
        ids.push(identity.symbol_id());
        conversions(&[]);
        assert_eq!(mixed_tie::parse(source).unwrap(), expected);
        conversions(&[&source[start..]]);
        assert_eq!(doc.ast::<Pick>().unwrap(), expected);
        conversions(&[&source[start..]]);
    }
    assert_eq!(ids[0], ids[1]);
    assert_ne!(ids[1], ids[2]);
}
