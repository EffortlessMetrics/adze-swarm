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
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Flag {
        On {
            #[adze::field("state")]
            yes: Yes,
        },
        Off {
            #[adze::field("state")]
            no: No,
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
    #[derive(Debug, PartialEq, Eq)]
    pub struct Yes(#[adze::leaf(text = "yes", transform = |s| super::remember(s))] pub String);
    #[derive(Debug, PartialEq, Eq)]
    pub struct No(#[adze::leaf(text = "no", transform = |s| super::remember(s))] pub String);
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
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Choice {
        First {
            #[adze::field("value")]
            first: A,
        },
        Second {
            #[adze::field("value")]
            second: A,
        },
    }
    #[derive(Debug, PartialEq, Eq)]
    pub struct A(#[adze::leaf(pattern = "[a-z]+", transform = |s| super::remember(s))] pub String);
}

#[test]
fn test_mixed_ambiguous_binding() {
    let doc = ambiguous::parse_document("foo").unwrap();
    assert_eq!(doc.outcome(), adze::document::ParseOutcome::Complete);
    conversions(&[]);
    for result in [ambiguous::parse("foo"), doc.ast::<ambiguous::Choice>()] {
        let errors = result.unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].byte_span(), 0..3);
        assert!(
            matches!(&errors[0].reason, adze::errors::ParseErrorReason::UnexpectedToken(message) if message.contains("Could not determine enum variant"))
        );
        conversions(&[]);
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
    use flags::{Flag, No, Yes};
    for (input, spelling, expected) in [
        (
            "yes",
            "yes",
            Flag::On {
                yes: Yes("yes".into()),
            },
        ),
        (
            "no",
            "no",
            Flag::Off {
                no: No("no".into()),
            },
        ),
        (
            "[yes]",
            "yes",
            Flag::Group {
                open: (),
                value: Yes("yes".into()),
                close: (),
            },
        ),
    ] {
        let doc = flags::parse_document(input).unwrap();
        assert_eq!(doc.outcome(), adze::document::ParseOutcome::Complete);
        conversions(&[]);
        assert_eq!(flags::parse(input).unwrap(), expected);
        conversions(&[spelling]);
        assert_eq!(doc.ast::<Flag>().unwrap(), expected);
        conversions(&[spelling]);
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
    use adze::query::{DocumentQueryError, QueryError, compile_query_for_document};
    for (input, span) in [("(12:)", None), ("(12ok:4)", Some(6..7))] {
        let doc = mixed::parse_document(input).unwrap();
        let query = compile_query_for_document("(Row value: (Entry @item))", &doc).unwrap();
        let found = query.matches_document(&doc).unwrap();
        assert_eq!(found.len(), usize::from(span.is_some()));
        if let Some(span) = span {
            let [capture] = found[0].captures.as_slice() else {
                panic!("one item")
            };
            let node = doc.tree().node(capture.node_id).unwrap();
            assert_eq!(node.byte_range(), span);
            assert_eq!(node.utf8_text().unwrap(), "4");
        }
        assert!(
            matches!(compile_query_for_document("(Row value: (Row @wrong))",&doc),
            Err(DocumentQueryError::Query(QueryError::InvalidChild{owner,child})) if owner=="Row" && child=="Row")
        );
        conversions(&[]);
    }
}
