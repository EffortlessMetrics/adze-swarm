// Exercise annotated inline alternatives in the actual generated consumer.
use adze::document::{ParseOutcome, Provenance};
use adze::errors::ParseErrorReason;

thread_local! {
    static CALLS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn checked(text: &str) -> Result<i32, String> {
    let count = CALLS.with_borrow_mut(|calls| {
        calls.push(text.to_owned());
        calls.len()
    });
    if text == "13" {
        return Err(format!("reserved value 13, invocation {count}"));
    }
    text.parse()
        .map_err(|e: std::num::ParseIntError| e.to_string())
}

#[track_caller]
fn saw(expected: &[&str]) {
    CALLS.with_borrow_mut(|calls| {
        assert_eq!(calls.as_slice(), expected);
        calls.clear();
    });
}

#[adze::grammar("inline_operators")]
mod operators {
    // A generated iterator binding must not resolve to a user constant.
    #[allow(non_upper_case_globals, dead_code)]
    const child: u16 = 0;

    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Expr {
        Number(#[adze::leaf(pattern = r"\d+", try_transform = |v| super::checked(v))] i32),
        Add(Box<Expr>, #[adze::leaf(text = "+")] (), Box<Expr>),
        Mul(Box<Expr>, #[adze::leaf(text = "×")] (), Box<Expr>),
    }
    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _ws: (),
    }
}

#[track_caller]
fn checked_route<T>(run: impl FnOnce() -> T) -> T {
    #[cfg(feature = "observe")]
    {
        use adze::__private::EngineDispatch;
        use adze::__private::engine_observation::{Event, observe};
        let (result, events) = observe(run);
        let expected = if cfg!(feature = "glr") {
            [
                Event::Selected(EngineDispatch::StreamingGlr),
                Event::StreamingInput,
            ]
        } else {
            [
                Event::Selected(EngineDispatch::DeterministicLr),
                Event::LrInput,
            ]
        };
        assert_eq!(events, expected);
        result
    }
    #[cfg(not(feature = "observe"))]
    run()
}

#[test]
fn selected_operators_and_conversions() {
    use operators::Expr::{self, Add, Mul, Number};
    for (source, expected) in [
        ("1+2", Add(Box::new(Number(1)), (), Box::new(Number(2)))),
        ("1 × 2", Mul(Box::new(Number(1)), (), Box::new(Number(2)))),
    ] {
        assert_eq!(
            checked_route(|| operators::parse(source)).unwrap(),
            expected
        );
        saw(&["1", "2"]);
    }
    for value in [
        "0".into(),
        i32::MAX.to_string(),
        "13".into(),
        "2147483648".into(),
        "9".repeat(8192),
    ] {
        let source = format!("1 +\r\n2×{value}");
        let end = source.len();
        let doc = checked_route(|| operators::parse_document(&source)).unwrap();
        saw(&[]);
        assert_eq!(doc.outcome(), ParseOutcome::Complete);
        assert!(doc.diagnostics().is_empty());
        let root = doc.tree().root().child(0).unwrap();
        let mut todo = vec![root];
        let mut expr = Vec::new();
        while let Some(node) = todo.pop() {
            if node.kind_name() == Some("Expr") {
                expr.push(node);
            }
            for i in 0..node.child_count() {
                todo.push(node.child(i).unwrap());
            }
        }
        let pick = |range| *expr.iter().find(|node| node.byte_range() == range).unwrap();
        let leaf = pick(8..end);
        assert_eq!(leaf.utf8_text().unwrap(), value);
        let p = leaf.point_range();
        assert_eq!(
            (p.start.row, p.start.column, p.end.row, p.end.column),
            (1, 3, 1, u32::try_from(end - 5).unwrap())
        );
        let base = pick(0..1);
        let ok = doc.ast_from_node::<Expr>(base.node_id()).unwrap();
        assert_eq!(ok.value(), &Number(1));
        assert_eq!(ok.provenance(), &Provenance::Node(base.node_id()));
        saw(&["1"]);
        let direct = checked_route(|| operators::parse(&source));
        saw(&["1", "2", &value]);
        let whole = doc.ast::<Expr>();
        saw(&["1", "2", &value]);
        let from_root = doc.ast_from_node::<Expr>(root.node_id());
        saw(&["1", "2", &value]);
        let target = doc.ast_from_node::<Expr>(leaf.node_id());
        saw(&[&value]);
        if let Some(v) = value.parse::<i32>().ok().filter(|v| *v != 13) {
            let typed = direct.unwrap();
            // Precedence was deliberately omitted. Either grouping is legal,
            // but the exact value must agree with the selected outer operator.
            let top = (0..root.child_count())
                .filter_map(|index| root.child(index))
                .filter(|child| !child.is_extra())
                .nth(1)
                .unwrap();
            let left = Box::new(Number(1));
            let middle = Box::new(Number(2));
            let right = Box::new(Number(v));
            let expected = match top.utf8_text().unwrap() {
                "+" => {
                    assert_eq!(top.byte_range(), 2..3);
                    Add(left, (), Box::new(Mul(middle, (), right)))
                }
                "×" => {
                    assert_eq!(top.byte_range(), 6..8);
                    Mul(Box::new(Add(left, (), middle)), (), right)
                }
                other => panic!("unexpected operator {other}"),
            };
            assert_eq!(typed, expected);
            assert_eq!(whole.unwrap(), typed);
            assert_eq!(from_root.unwrap().value(), &typed);
            let n = target.unwrap();
            assert_eq!(n.value(), &Number(v));
            assert_eq!(n.provenance(), &Provenance::Node(leaf.node_id()));
            continue;
        }
        for (index, errors) in [
            direct.unwrap_err(),
            whole.unwrap_err(),
            from_root.unwrap_err(),
            target.unwrap_err(),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(errors.len(), 1);
            let error = &errors[0];
            assert_eq!(error.byte_span(), 8..end);
            let p = error.source_span(source.as_bytes());
            assert_eq!(
                (p.start.line, p.start.column, p.end.line, p.end.column),
                (2, 4, 2, end - 4)
            );
            let ParseErrorReason::ConversionFailed(text) = &error.reason else {
                panic!("{error:?}")
            };
            if value == "13" {
                let count = if index == 3 { 1 } else { 3 };
                assert_eq!(text, &format!("reserved value 13, invocation {count}"));
            } else {
                assert_eq!(text, &value.parse::<i32>().unwrap_err().to_string());
            }
        }
    }
    for tail in ["\0", "😀", "+"] {
        let source = format!("1 +\r\n2×13{tail}");
        let errors = checked_route(|| operators::parse(&source)).unwrap_err();
        let doc = checked_route(|| operators::parse_document(&source)).unwrap();
        assert_ne!(doc.outcome(), ParseOutcome::Complete);
        let root = doc.tree().root();
        for es in [
            errors,
            doc.ast::<Expr>().unwrap_err(),
            doc.ast_from_node::<Expr>(root.node_id()).unwrap_err(),
        ] {
            assert!(!es.is_empty());
            assert!(
                !es.iter()
                    .any(|error| matches!(error.reason, ParseErrorReason::ConversionFailed(_)))
            );
            if tail != "+" {
                assert!(
                    es.iter()
                        .any(|error| error.byte_span() == (10..source.len()))
                );
            }
        }
        saw(&[]);
    }
}

#[adze::grammar("inline_slots")]
mod slots {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Pick {
        A(#[adze::leaf(text = "a")] (), #[adze::leaf(text = "+")] ()),
        B(
            #[adze::skip(9)] u16,
            #[adze::leaf(text = "b")] (),
            #[adze::leaf(text = "+")] (),
        ),
        C {
            #[adze::leaf(text = "a")]
            left: (),
            #[adze::leaf(text = "×")]
            right: (),
        },
        D {
            #[adze::leaf(text = "b")]
            left: (),
            #[adze::leaf(text = "×")]
            right: (),
        },
        Number(
            // The generator selects pattern over text in either order.
            #[adze::leaf(pattern = "[0-9]+", text = "_/[A-Z]+/", try_transform = |v| super::checked(v))]
             i32,
            #[adze::leaf(text = "+")] (),
        ),
        Raw(
            #[adze::leaf(text = "_/[0-9]+/")] (),
            #[adze::leaf(text = "+")] (),
        ),
        Word {
            #[adze::leaf(text = "_/[0-9]+/", pattern = "[A-Z]+", transform = |v| v.to_string())]
            name: String,
            #[adze::leaf(text = "+")]
            sign: (),
        },
    }
}

#[test]
fn literal_and_pattern_slots_are_jointly_discriminating() {
    use slots::Pick::{self, *};
    for (source, expected) in [
        ("a+", A((), ())),
        ("b+", B(9, (), ())),
        (
            "a×",
            C {
                left: (),
                right: (),
            },
        ),
        (
            "b×",
            D {
                left: (),
                right: (),
            },
        ),
        ("12+", Number(12, ())),
        ("_/[0-9]+/+", Raw((), ())),
        (
            "HELLO+",
            Word {
                name: "HELLO".into(),
                sign: (),
            },
        ),
    ] {
        let doc = slots::parse_document(source).unwrap();
        assert_eq!(doc.outcome(), ParseOutcome::Complete);
        saw(&[]);
        let calls: &[&str] = if source == "12+" { &["12"] } else { &[] };
        assert_eq!(slots::parse(source).unwrap(), expected);
        saw(calls);
        assert_eq!(doc.ast::<Pick>().unwrap(), expected);
        saw(calls);
        let root = doc.tree().root().child(0).unwrap();
        if matches!(source, "12+" | "_/[0-9]+/+") {
            // The two first children share a display name and named flag.
            // The actual pattern column remains authoritative.
            let token = root.child(0).unwrap();
            assert_eq!(token.kind_name(), Some("_/[0-9]+/"));
            assert!(!token.is_named());
        }
        assert_eq!(
            doc.ast_from_node::<Pick>(root.node_id()).unwrap().value(),
            &expected
        );
        saw(calls);
    }
}

#[adze::grammar("inline_tie")]
mod tie {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Pick {
        First(
            #[adze::leaf(text = "1", try_transform = |v| super::checked(v))] i32,
            #[adze::leaf(text = "+")] (),
        ),
        Second(
            #[adze::leaf(text = "1", try_transform = |v| super::checked(v))] i32,
            #[adze::leaf(text = "+")] (),
        ),
        Other(
            #[adze::leaf(text = "1", try_transform = |v| super::checked(v))] i32,
            #[adze::leaf(text = "-")] (),
        ),
        Fourth(#[adze::leaf(text = "2")] (), #[adze::leaf(text = "+")] ()),
    }
}

#[adze::grammar("inline_foreign")]
mod foreign {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Pick {
        Two(#[adze::leaf(text = "2")] (), #[adze::leaf(text = "-")] ()),
        One(#[adze::leaf(text = "1")] (), #[adze::leaf(text = "-")] ()),
    }
}

// Two one-slot arms cannot claim the same literal. The longer arm gives the
// token its name.
#[adze::grammar("leaf_tie")]
mod leaf_tie {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Pick {
        First(#[adze::leaf(text = "7", try_transform = |v| super::checked(v))] i32),
        Second(#[adze::leaf(text = "7", try_transform = |v| super::checked(v))] i32),
        Pair(#[adze::leaf(text = "+")] (), #[adze::leaf(text = "7")] ()),
    }
}

#[adze::grammar("leaf_short_first")]
mod short_first {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Body {
        Short(#[adze::leaf(text = "7", try_transform = |v| super::checked(v))] i32),
        Long(#[adze::leaf(text = "+")] (), #[adze::leaf(text = "7")] ()),
    }
}

#[adze::grammar("leaf_long_first")]
mod long_first {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Body {
        Long(#[adze::leaf(text = "+")] (), #[adze::leaf(text = "7")] ()),
        Short(#[adze::leaf(text = "7", try_transform = |v| super::checked(v))] i32),
    }
}

fn indistinguishable_literals_do_not_run_converters() {
    assert!(leaf_tie::parse("7").is_err());
    let doc = leaf_tie::parse_document("7").unwrap();
    assert!(doc.ast::<leaf_tie::Pick>().is_err());
    saw(&[]);
    assert_eq!(leaf_tie::parse("+7").unwrap(), leaf_tie::Pick::Pair((), ()));

    assert_eq!(
        short_first::parse("7").unwrap(),
        short_first::Body::Short(7)
    );
    saw(&["7"]);
    assert_eq!(long_first::parse("7").unwrap(), long_first::Body::Short(7));
    saw(&["7"]);
    assert_eq!(
        long_first::parse("+7").unwrap(),
        long_first::Body::Long((), ())
    );
    // The same enum and literal in another language select no converter.
    let doc = short_first::parse_document("7").unwrap();
    assert_eq!(doc.outcome(), ParseOutcome::Complete);
    assert!(doc.ast::<long_first::Body>().is_err());
    let doc = long_first::parse_document("7").unwrap();
    assert!(doc.ast::<short_first::Body>().is_err());
    saw(&[]);
}

#[test]
fn indistinguishable_constructors_do_not_run_converters() {
    indistinguishable_literals_do_not_run_converters();
    use tie::Pick;
    let doc = tie::parse_document("1+").unwrap();
    assert_eq!(doc.outcome(), ParseOutcome::Complete);
    let root = doc.tree().root().child(0).unwrap();
    assert_eq!(root.kind_name(), Some("Pick"));
    assert_eq!(root.child_count(), 2);
    for (index, kind) in ["1", "+"].into_iter().enumerate() {
        let token = root.child(index).unwrap();
        assert!(!token.is_named());
        assert_eq!(token.kind_name(), Some(kind));
    }
    for es in [
        tie::parse("1+").unwrap_err(),
        doc.ast::<Pick>().unwrap_err(),
        doc.ast_from_node::<Pick>(root.node_id()).unwrap_err(),
    ] {
        assert_eq!(es.len(), 1);
        assert_eq!(es[0].byte_span(), 0..2);
        assert!(
            matches!(&es[0].reason,ParseErrorReason::UnexpectedToken(text) if text.contains("enum variant"))
        );
        saw(&[]);
    }
    assert_eq!(tie::parse("1-").unwrap(), Pick::Other(1, ()));
    saw(&["1"]);
    assert_eq!(tie::parse("2+").unwrap(), Pick::Fourth((), ()));
    saw(&[]);
    // Same enum name, even identical tokens, but a different language.
    for source in ["2-", "1-"] {
        let doc = foreign::parse_document(source).unwrap();
        assert_eq!(doc.outcome(), ParseOutcome::Complete);
        let root = doc.tree().root().child(0).unwrap();
        assert_eq!(root.kind_name(), Some("Pick"));
        assert!(doc.ast::<Pick>().is_err());
        assert!(doc.ast_from_node::<Pick>(root.node_id()).is_err());
        saw(&[]);
    }
}
