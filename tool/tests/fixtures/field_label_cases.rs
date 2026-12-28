// Compiled verbatim in the native and both Tree-sitter consumers. One field
// has a label that is also the Rust name of another field.

// The alias emitted for the single token is also the helper name for
// the second field of A. Only A has two mandatory children.
#[adze::grammar("alias_case")]
mod alias_case {
    #[adze::language]
    #[allow(non_camel_case_types)]
    #[derive(Debug, PartialEq)]
    pub enum Pick {
        A {
            #[adze::leaf(text = "#")]
            head: (),
            #[adze::leaf(text = "+")]
            sign: (),
        },
        A_sign(
            #[adze::field("sign")]
            #[adze::leaf(pattern = "[a-z]+", transform = |v| v.to_string())]
            String,
        ),
    }
}

#[adze::grammar("mixed_labels")]
mod mixed_labels {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Pair {
        #[adze::leaf(text = "#")]
        pub value: (),
        #[adze::field("value")]
        #[adze::leaf(text = "#")]
        pub second: (),
    }
}

#[adze::grammar("mixed_choice")]
mod mixed_choice {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Pick {
        Left {
            #[adze::leaf(text = "#")]
            value: (),
            #[adze::field("value")]
            #[adze::leaf(text = "+")]
            plus: (),
        },
        Right {
            #[adze::field("value")]
            #[adze::leaf(text = "@")]
            at: (),
            #[adze::leaf(text = "-")]
            value: (),
        },
    }
}

#[adze::grammar("mixed_reference")]
mod mixed_reference {
    #[derive(Debug, PartialEq)]
    pub struct Tail(#[adze::leaf(text = "!")] pub ());
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Row {
        #[adze::leaf(text = "#")]
        pub value: (),
        #[adze::field("value")]
        pub second: Tail,
        #[adze::leaf(text = "+")]
        pub value_0: (),
    }
}

#[adze::grammar("span_opt")]
mod span_opt {
    use adze::Spanned;
    #[adze::language]
    #[derive(Debug)]
    pub struct Row {
        #[adze::leaf(text = "#")]
        pub start: (),
        #[adze::field("v")]
        #[adze::leaf(text="x",transform=|s| s.to_string())]
        pub opt: Spanned<Option<String>>,
        #[adze::leaf(text = "@")]
        pub middle: Option<()>,
        #[adze::field("v")]
        #[adze::leaf(text = "!")]
        pub end: (),
    }
    #[adze::extra]
    pub struct Note(#[adze::leaf(text = "~")] ());
}

// A reference creates only its Vec container, not a token named "value".
#[adze::grammar("vec_reference")]
mod vec_reference {
    #[derive(Debug, PartialEq)]
    pub struct Tail(#[adze::leaf(text = "!")] pub ());

    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Row {
        #[adze::leaf(text = "#")]
        pub value: (),
        #[adze::field("value")]
        #[adze::repeat(non_empty = true)]
        pub many: Vec<Tail>,
        #[adze::leaf(text = "+")]
        pub value_1_vec_contents: (),
    }
}

thread_local! {
    static OPTIONAL_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn optional_text(s: &str) -> String {
    OPTIONAL_CALLS.set(OPTIONAL_CALLS.get() + 1);
    s.to_string()
}

#[adze::grammar("absent_matcher")]
mod absent_matcher {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Pick {
        A {
            #[adze::leaf(text = "x", transform = |s| super::optional_text(s))]
            value: Option<String>,
            #[adze::field("value")]
            #[adze::leaf(text = "!")]
            end: (),
        },
        B(#[adze::leaf(text = "~")] ()),
    }
}

// Two parts that can be absent refer to declared types.
#[adze::grammar("absent_parts")]
mod absent_parts {
    #[derive(Debug, PartialEq)]
    pub struct Tail(#[adze::leaf(text = "!")] pub ());

    #[derive(Debug, PartialEq)]
    pub struct Step(#[adze::leaf(text = "x")] pub ());

    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Row {
        #[adze::field("value")]
        pub tail: Option<Tail>,
        #[adze::field("value")]
        pub steps: Vec<Step>,
        #[adze::leaf(pattern = "[0-9]+", transform = |s| s.parse().unwrap())]
        pub value: u8,
    }
}

// Optional tokens in a rule with precedence are not written into the rule.
#[adze::grammar("optional_operators")]
mod optional_operators {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Item {
        #[adze::prec_left(1)]
        Signed(
            #[adze::field("sign")]
            #[adze::leaf(text = "+")]
            Option<()>,
            #[adze::field("sign")]
            #[adze::leaf(text = "-")]
            Option<()>,
            #[adze::leaf(text = ";")] (),
        ),
    }
}

// A hidden type shows its visible child instead of itself.
#[adze::grammar("hidden_part")]
mod hidden_part {
    #[derive(Debug, PartialEq)]
    pub struct Mark(#[adze::leaf(text = "x")] pub ());

    #[allow(non_camel_case_types)]
    #[derive(Debug, PartialEq)]
    pub struct _Tail {
        pub value: Mark,
    }

    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Row {
        #[adze::leaf(transform = |_| _Tail { value: Mark(()) })]
        pub value: Option<_Tail>,
        #[adze::field("value")]
        #[adze::leaf(text = "!")]
        pub end: (),
    }
}

// Short tokens beside a precedence have no rule of their own. Their values,
// spans and slots still belong to their fields.
#[adze::grammar("operator_values")]
mod operator_values {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Expr {
        Num(#[adze::leaf(pattern = "[0-9]+", transform = |v| v.parse().unwrap())] u32),
        #[adze::prec_left(1)]
        Add {
            left: Box<Expr>,
            #[adze::leaf(text = "+")]
            op: adze::Spanned<()>,
            right: Box<Expr>,
        },
        #[adze::prec_left(2)]
        Mul {
            left: Box<Expr>,
            #[adze::leaf(text = "*", transform = |v| v.to_string())]
            op: String,
            right: Box<Expr>,
        },
        #[adze::prec_right(3)]
        Pow(
            Box<Expr>,
            #[adze::leaf(text = "**", transform = |v| v.to_string())] String,
            Box<Expr>,
        ),
        #[adze::prec(4)]
        Neg {
            #[adze::leaf(text = "-", try_transform = |v| if v == "-" { Ok(-1) } else { Err(format!("not a sign: {v:?}")) })]
            sign: i8,
            value: Box<Expr>,
        },
    }
}

#[adze::grammar("operator_between_labels")]
mod operator_between_labels {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Pick {
        #[adze::prec_left(1)]
        Pair {
            #[adze::leaf(text = "k")]
            key: (),
            #[adze::field("side")]
            first: Option<Word>,
            #[adze::leaf(text = "!")]
            mark: (),
            #[adze::field("side")]
            second: Option<Word>,
        },
    }

    #[derive(Debug, PartialEq)]
    pub struct Word(#[adze::leaf(pattern = "[A-Z]+", transform = |v| v.to_string())] pub String);
}

// The list is absent, and the token after it has the same label.
#[adze::grammar("list_before_label")]
mod list_before_label {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Pick {
        #[adze::no_inline]
        Row {
            #[adze::leaf(text = "k")]
            key: (),
            #[adze::repeat(non_empty = true)]
            #[adze::field("part")]
            words: Option<Vec<Word>>,
            #[adze::field("part")]
            #[adze::leaf(text = "!")]
            mark: (),
        },
    }

    #[derive(Debug, PartialEq)]
    pub struct Word(#[adze::leaf(pattern = "[A-Z]", transform = |v| v.to_string())] pub String);
}

#[cfg(test)]
mod label_tests {
    #[test]
    fn reference_does_not_occupy_a_helper_name() {
        use super::mixed_reference::{Row, Tail, parse};
        assert_eq!(
            parse("#!+").unwrap(),
            Row {
                value: (),
                second: Tail(()),
                value_0: ()
            }
        );
    }

    #[test]
    fn suffix_alias_requires_the_whole_arm() {
        use super::alias_case::{Pick, parse};
        assert_eq!(parse("#+").unwrap(), Pick::A { head: (), sign: () });
        assert_eq!(parse("x").unwrap(), Pick::A_sign("x".into()));
    }

    #[test]
    fn explicit_label_can_repeat_a_rust_identifier() {
        use super::mixed_labels::{Pair, parse};
        assert_eq!(
            parse("##").unwrap(),
            Pair {
                value: (),
                second: ()
            }
        );
    }

    #[test]
    fn repeated_matchers_have_positional_helpers_in_both_orders() {
        use super::mixed_choice::{Pick, parse};
        assert_eq!(
            parse("#+").unwrap(),
            Pick::Left {
                value: (),
                plus: ()
            }
        );
        assert_eq!(parse("@-").unwrap(), Pick::Right { at: (), value: () });
    }

    #[test]
    fn absent_optional_spans_start_after_the_last_extra() {
        use super::span_opt::parse;
        for (source, start, value) in [
            ("#@!", 1, None),
            ("#~x@!", 2, Some("x")),
            ("#~@!", 2, None),
            ("#~~@!", 3, None),
            ("#~!", 2, None),
            ("#~~!", 3, None),
            ("#~x!", 2, Some("x")),
        ] {
            let row = parse(source).unwrap();
            assert_eq!(row.opt.value.as_deref(), value, "{source}");
            let end = start + usize::from(value.is_some());
            assert_eq!(row.opt.span, (start, end), "{source}");
        }
    }

    #[test]
    fn vector_retains_its_disjoint_helper() {
        use super::vec_reference::{Row, Tail, parse};
        for (source, many) in [("#!+", vec![Tail(())]), ("#!!+", vec![Tail(()), Tail(())])] {
            assert_eq!(
                parse(source).unwrap(),
                Row {
                    value: (),
                    many,
                    value_1_vec_contents: (),
                }
            );
        }
    }

    #[test]
    fn absent_optional_does_not_convert_the_later_field() {
        use super::OPTIONAL_CALLS;
        use super::absent_matcher::{Pick, parse};
        for (source, value) in [("!", None), ("x!", Some("x".to_string()))] {
            OPTIONAL_CALLS.set(0);
            let actual = parse(source).unwrap();
            assert_eq!(OPTIONAL_CALLS.get(), usize::from(value.is_some()));
            assert_eq!(actual, Pick::A { value, end: () });
        }
        OPTIONAL_CALLS.set(0);
        assert!(parse("x?").is_err());
        assert_eq!(OPTIONAL_CALLS.get(), 0);
    }

    #[test]
    fn absent_references_leave_the_later_field_alone() {
        use super::absent_parts::{Row, Step, Tail, parse};
        for (source, tail, steps) in [("7", 0, 0), ("!7", 1, 0), ("xx7", 0, 2), ("!x7", 1, 1)] {
            let expected = Row {
                tail: (tail == 1).then_some(Tail(())),
                steps: (0..steps).map(|_| Step(())).collect(),
                value: 7,
            };
            assert_eq!(parse(source).unwrap(), expected, "{source}");
        }
    }

    #[test]
    fn optional_operators_keep_their_own_matchers() {
        use super::optional_operators::{Item, parse};
        for (source, plus, minus) in [
            (";", None, None),
            ("+;", Some(()), None),
            ("-;", None, Some(())),
            ("+-;", Some(()), Some(())),
        ] {
            assert_eq!(
                parse(source).unwrap(),
                Item::Signed(plus, minus, ()),
                "{source}"
            );
        }
        assert!(parse("-+;").is_err());
    }

    #[test]
    fn a_present_hidden_part_keeps_its_value() {
        use super::hidden_part::{_Tail, Mark, parse};
        let row = parse("x!").unwrap();
        assert_eq!(row.value, Some(_Tail { value: Mark(()) }));
    }

    #[test]
    fn a_short_operator_keeps_its_value_and_span() {
        use super::operator_values::{Expr, parse};
        let num = |value| Box::new(Expr::Num(value));
        let Expr::Add { left, op, right } = parse("1+2*3").unwrap() else {
            panic!("expected a sum");
        };
        assert_eq!((left, op.span), (num(1), (1, 2)));
        let product = Expr::Mul {
            left: num(2),
            op: "*".into(),
            right: num(3),
        };
        assert_eq!(*right, product);
        assert_eq!(
            parse("2**3").unwrap(),
            Expr::Pow(num(2), "**".into(), num(3))
        );
        let negative = Expr::Neg {
            sign: -1,
            value: num(5),
        };
        assert_eq!(parse("-5").unwrap(), negative);
    }

    #[test]
    fn a_short_operator_separates_two_fields_with_one_label() {
        use super::operator_between_labels::{Pick, Word, parse};
        let word = |text: &str| (!text.is_empty()).then(|| Word(text.into()));
        for (source, first, second) in [
            ("kX!D", "X", "D"),
            ("k!D", "", "D"),
            ("kX!", "X", ""),
            ("k!", "", ""),
        ] {
            let expected = Pick::Pair {
                key: (),
                first: word(first),
                mark: (),
                second: word(second),
            };
            assert_eq!(parse(source).unwrap(), expected, "{source}");
        }
    }

    #[test]
    fn an_absent_list_leaves_a_later_token_with_its_label_alone() {
        use super::list_before_label::{Pick, Word, parse};
        let word = |text: &str| Word(text.into());
        for (source, words) in [
            ("k!", None),
            ("kA!", Some(vec![word("A")])),
            ("kAB!", Some(vec![word("A"), word("B")])),
        ] {
            let expected = Pick::Row {
                key: (),
                words,
                mark: (),
            };
            assert_eq!(parse(source).unwrap(), expected, "{source}");
        }
    }
}
