//! Non-pure-Rust consumer. The build script generates the C parser from
//! the annotated module, just as it would for a user's crate.
use std::cell::Cell;

thread_local! {
    static CALLS: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

fn count(s: &str) -> Result<u8, &'static str> {
    let (numbers, units) = CALLS.get();
    CALLS.set((numbers + 1, units));
    s.parse().map_err(|_| "count out of range")
}

#[derive(Debug, PartialEq, Eq)]
pub enum Unit {
    Mm,
    Cm,
}

fn unit(s: &str) -> Result<Unit, &'static str> {
    let (numbers, units) = CALLS.get();
    CALLS.set((numbers, units + 1));
    match s {
        "mm" => Ok(Unit::Mm),
        "cm" => Ok(Unit::Cm),
        _ => Err("unknown length unit"),
    }
}

#[adze::grammar("foreign_measure")]
pub mod grammar {
    #[derive(Debug, PartialEq, Eq)]
    #[adze::language]
    pub struct Measure {
        #[adze::leaf(text = "λ")]
        pub label: String,
        // The external field name also names an extra. Only the label counts.
        #[adze::field("Whitespace")]
        #[adze::leaf(pattern = r"[0-9]+", try_transform = |s| super::count(s))]
        pub count: u8,
        #[adze::leaf(pattern = r"[a-z]+", try_transform = |s| super::unit(s))]
        pub unit: super::Unit,
    }

    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _ws: (),
    }
}

#[adze::grammar("foreign_choice")]
pub mod choice {
    #[derive(Debug, PartialEq, Eq)]
    #[adze::language]
    pub enum Value {
        Number(#[adze::leaf(pattern = r"[0-9]+", try_transform = |s| super::count(s))] u8),
        Prefixed(
            #[adze::leaf(text = "@")] String,
            #[adze::leaf(pattern = r"[0-9]+", try_transform = |s| super::count(s))] u8,
        ),
        #[adze::leaf(text = "!")]
        Bang,
        Named {
            #[adze::field("quantity")]
            #[adze::leaf(pattern = r"[a-z]+", try_transform = |s| super::unit(s))]
            unit: super::Unit,
        },
    }
}

#[adze::grammar("foreign_anonymous")]
pub mod anonymous {
    #[derive(Debug, PartialEq, Eq)]
    #[adze::language]
    pub enum Readout {
        Count(#[adze::leaf(pattern = r"[0-9]+", try_transform = |s| super::count(s))] u8),
        Unit(
            #[adze::field("unit")]
            #[adze::leaf(pattern = r"[a-z]+", try_transform = |s| super::unit(s))]
            super::Unit,
        ),
        Marker(#[adze::leaf(text = "%")] String),
        SameSpelling(#[adze::leaf(text = "Readout_Count")] String),
    }
}

#[adze::grammar("foreign_nested")]
pub mod nested {
    #[derive(Debug, PartialEq, Eq)]
    #[adze::language]
    pub enum Expr {
        Number(#[adze::leaf(pattern = r"[0-9]+", try_transform = |s| super::count(s))] u8),
        #[adze::prec_left(1)]
        Add(
            Box<Expr>,
            #[adze::leaf(text = "+", try_transform = |s| if s == "+" { Ok(1u8) } else { Err("wrong operator") })]
             u8,
            Box<Expr>,
        ),
        #[adze::prec_left(1)]
        Sub(
            Box<Expr>,
            #[adze::leaf(text = "-", try_transform = |s| Err::<u8, _>(format!("unsupported: {s}")))]
             u8,
            Box<Expr>,
        ),
    }
}

#[adze::grammar("foreign_newtype")]
pub mod newtype {
    #[derive(Debug, PartialEq, Eq)]
    #[adze::language]
    pub struct Count(
        #[adze::leaf(pattern = r"[0-9]+", try_transform = |s| super::count(s))] pub u8,
    );
}

#[adze::grammar("foreign_container_leaf")]
pub mod container_leaf {
    #[derive(Debug, PartialEq, Eq)]
    #[adze::language]
    #[adze::leaf(pattern = r"[a-z]+", try_transform = |s| super::unit(s))]
    pub struct Length(pub super::Unit);
}

#[adze::grammar("foreign_reference")]
pub mod reference {
    fn __adze_generated_c(s: &str) -> &str {
        s
    }

    fn __adze_field(s: &str) -> Result<Number, &'static str> {
        super::count(s).map(Number)
    }

    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _ws: (),
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Number(
        #[adze::leaf(pattern = r"[0-9]+", try_transform = |s| super::count(s))] pub u8,
    );
    #[derive(Debug, PartialEq, Eq)]
    #[adze::language]
    pub enum Value {
        // Its child deliberately matches the first field of Pair.
        Wrapped(
            #[adze::field("part")]
            #[adze::leaf(try_transform = |s| __adze_field(__adze_generated_c(s)))]
            Number,
        ),
        Pair(
            #[adze::field("part")] Number,
            #[adze::field("part")]
            #[adze::leaf(pattern = r"[a-z]+", try_transform = |s| super::unit(s))]
            super::Unit,
        ),
        #[adze::leaf(text = "!")]
        Stop,
    }
}

#[adze::grammar("foreign_tuple")]
pub mod tuple {
    #[derive(Debug, PartialEq, Eq)]
    #[adze::language]
    pub struct Pair(
        #[adze::leaf(text = "#")] pub String,
        #[adze::skip(7)] pub u8,
        #[adze::field("first")]
        #[adze::leaf(pattern = r"[0-9]+", try_transform = |s| super::count(s))]
        pub u8,
        #[adze::leaf(text = ":")] pub String,
        #[adze::leaf(pattern = r"[0-9]+", try_transform = |s| super::count(s))] pub u8,
    );
}

#[adze::grammar("foreign_hidden")]
pub mod hidden {
    #[derive(Debug, PartialEq, Eq)]
    #[adze::language]
    pub struct _Count {
        #[adze::leaf(pattern = r"[0-9]+", try_transform = |s| super::count(s))]
        pub value: u8,
    }
}

#[adze::grammar("foreign_envelope")]
pub mod envelope {
    #[derive(Debug, PartialEq, Eq)]
    #[adze::language]
    pub struct _Envelope {
        pub value: Number,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Number {
        #[adze::leaf(pattern = r"[0-9]+", try_transform = |s| super::count(s))]
        pub n: u8,
    }
}

#[adze::grammar("foreign_mixed")]
pub mod mixed {
    #[derive(Debug, PartialEq, Eq)]
    #[adze::language]
    pub struct _Mixed {
        #[adze::leaf(pattern = r"[0-9]+", try_transform = |s| super::count(s))]
        pub count: u8,
        pub suffix: Suffix,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Suffix {
        #[adze::leaf(pattern = r"[a-z]+", try_transform = |s| super::unit(s))]
        pub unit: super::Unit,
    }
}

fn signed(text: &str, minus: bool) -> Result<i32, &'static str> {
    let (plus_calls, minus_calls) = CALLS.get();
    if minus {
        CALLS.set((plus_calls, minus_calls + 1));
        if text == "13" {
            return Err("minus refuses 13");
        }
    } else {
        CALLS.set((plus_calls + 1, minus_calls));
    }
    let value = text.parse::<i32>().map_err(|_| "out of range")?;
    Ok(if minus { -value } else { value })
}

#[adze::grammar("shared_named_c")]
pub mod shared_named {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Pick {
        Plus {
            #[adze::leaf(pattern = "[0-9]+", try_transform = |v| super::signed(v, false))]
            number: i32,
            #[adze::leaf(text = "+")]
            sign: (),
        },
        Minus {
            #[adze::leaf(pattern = "[0-9]+", try_transform = |v| super::signed(v, true))]
            number: i32,
            #[adze::leaf(text = "-")]
            sign: (),
        },
    }
}

#[adze::grammar("shared_tuple_c")]
pub mod shared_tuple {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Pick {
        Minus(
            #[adze::leaf(pattern = "[0-9]+", try_transform = |v| super::signed(v, true))] i32,
            #[adze::leaf(text = "-")] (),
        ),
        Plus(
            #[adze::leaf(pattern = "[0-9]+", try_transform = |v| super::signed(v, false))] i32,
            #[adze::leaf(text = "+")] (),
        ),
    }
}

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

// Even at the same width, the visible kind can be a sibling's alias.
// The two spellings guard against spurious numbering of a reference.
#[adze::grammar("optional_alias")]
mod optional_alias {
    #[derive(Debug, PartialEq)]
    pub struct Tail(#[adze::leaf(text = "!")] pub ());

    #[adze::language]
    #[allow(non_camel_case_types)]
    #[derive(Debug, PartialEq)]
    pub enum Pick {
        A {
            #[adze::leaf(text = "#")]
            value: (),
            #[adze::field("value")]
            tail: Option<Tail>,
        },
        A_value(
            #[adze::field("value")]
            #[adze::leaf(pattern = "[a-z]+", transform = |s| s.to_string())]
            String,
        ),
        A_value_0(
            #[adze::field("value")]
            #[adze::leaf(pattern = "[0-9]+", transform = |s| s.to_string())]
            String,
        ),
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

#[cfg(test)]
mod tests {
    use super::{CALLS, Unit, grammar};
    use adze::errors::{ParseError, ParseErrorReason};
    use adze::tree_sitter::{Language, Parser};

    #[test]
    fn optional_matcher_spans_advance_past_named_extras() {
        use super::span_opt;
        let mut parser = Parser::new();
        parser.set_language(&span_opt::language()).unwrap();
        for (s, start, val) in [
            ("#@!", 1, None),
            ("#~x@!", 2, Some("x")),
            ("#~@!", 2, None),
            ("#~~@!", 3, None),
            ("#~!", 2, None),
            ("#~~!", 3, None),
            ("#~x!", 2, Some("x")),
        ] {
            let tree = parser.parse(s, None).unwrap();
            assert!(!tree.root_node().has_error());
            let mut extra = 0usize;
            let mut nodes = vec![tree.root_node()];
            while let Some(n) = nodes.pop() {
                if n.is_extra() {
                    extra += 1;
                }
                nodes.extend(n.children(&mut n.walk()));
            }
            let row = span_opt::parse(s).unwrap();
            assert_eq!(extra, s.matches('~').count());
            assert_eq!(row.opt.value.as_deref(), val);
            assert_eq!(
                row.opt.span,
                (start, start + usize::from(val.is_some())),
                "{s}"
            );
        }
    }

    #[test]
    fn alias_cannot_supply_a_mandatory_field_before_an_optional_reference() {
        use super::optional_alias::{Pick, Tail, parse};
        assert_eq!(
            parse("#").unwrap(),
            Pick::A {
                value: (),
                tail: None
            }
        );
        assert_eq!(
            parse("#!").unwrap(),
            Pick::A {
                value: (),
                tail: Some(Tail(()))
            }
        );
        assert_eq!(parse("x").unwrap(), Pick::A_value("x".into()));
        assert_eq!(parse("30").unwrap(), Pick::A_value_0("30".into()));
    }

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

    fn shared_prefix<T: std::fmt::Debug + PartialEq>(
        language: Language,
        parse: fn(&str) -> Result<T, Vec<ParseError>>,
        plus: T,
        minus: T,
    ) {
        // The syntax is complete even when the selected converter refuses 13.
        let mut parser = Parser::new();
        parser.set_language(&language).unwrap();
        for (text, expected, calls) in [
            ("13+", Some(plus), (1, 0)),
            ("2-", Some(minus), (0, 1)),
            ("13-", None, (0, 1)),
        ] {
            let tree = parser.parse(text, None).unwrap();
            assert!(!tree.root_node().has_error(), "{text}");
            CALLS.set((0, 0));
            let result = parse(text);
            assert_eq!(CALLS.get(), calls, "{text} {result:?}");
            if let Some(value) = expected {
                assert_eq!(result.unwrap(), value);
            } else {
                let errors = result.unwrap_err();
                assert_eq!(errors.len(), 1);
                assert_eq!(errors[0].byte_span(), 0..2);
                assert!(
                    matches!(&errors[0].reason, ParseErrorReason::ConversionFailed(message) if message == "minus refuses 13")
                );
            }
        }
        CALLS.set((0, 0));
        assert!(parse("13?").is_err());
        assert_eq!(CALLS.get(), (0, 0));
    }

    #[test]
    fn same_label_prefix_uses_the_suffix() {
        use super::shared_named::{Pick::*, language, parse};
        shared_prefix(
            language(),
            parse,
            Plus {
                number: 13,
                sign: (),
            },
            Minus {
                number: -2,
                sign: (),
            },
        );
    }

    #[test]
    fn tuple_prefix_uses_the_suffix() {
        use super::shared_tuple::{Pick::*, language, parse};
        shared_prefix(language(), parse, Plus(13, ()), Minus(-2, ()));
    }

    fn parse(
        source: &str,
        syntax_ok: bool,
        calls: (usize, usize),
    ) -> Result<grammar::Measure, Vec<ParseError>> {
        // The generated non-pure API returns an owned Tree-sitter language.
        // Validate syntax independently of conversion on this same grammar.
        let language: Language = grammar::language();
        let mut parser = Parser::new();
        parser.set_language(&language).unwrap();
        let tree = parser.parse(source, None).unwrap();
        assert_eq!(!tree.root_node().has_error(), syntax_ok, "{source:?}");
        if syntax_ok {
            let mut cursor = tree.root_node().walk();
            let measure = tree
                .root_node()
                .children(&mut cursor)
                .find(|n| n.kind() == "Measure")
                .unwrap();
            assert!(measure.child_by_field_name("count").is_none());
            let quantity = measure.child_by_field_name("Whitespace").unwrap();
            assert!(source[quantity.byte_range()].parse::<u32>().is_ok());
        }
        CALLS.set((0, 0));
        let result = grammar::parse(source);
        assert_eq!(CALLS.get(), calls, "{source:?}: {result:?}");
        result
    }

    #[test]
    fn exact_value() {
        for (source, count, unit) in [
            ("λ 255 mm", 255, Unit::Mm),
            ("λ0cm", 0, Unit::Cm),
            ("\r\nλ 19 mm \t", 19, Unit::Mm),
        ] {
            assert_eq!(
                parse(source, true, (1, 1)).unwrap(),
                grammar::Measure {
                    label: "λ".to_string(),
                    count,
                    unit,
                },
            );
        }
    }

    #[test]
    fn conversion_refusal() {
        for (source, span, message, calls) in [
            ("λ 256 mm", 3..6, "count out of range", (1, 0)),
            ("λ 12 zz", 6..8, "unknown length unit", (1, 1)),
        ] {
            let errors = parse(source, true, calls).unwrap_err();
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0].byte_span(), span);
            assert!(
                matches!(&errors[0].reason, ParseErrorReason::ConversionFailed(actual) if actual == message),
                "{errors:?}"
            );
        }
    }

    #[test]
    fn anonymous_leaves() {
        use super::anonymous::{self, Readout};
        let mut parser = Parser::new();
        parser.set_language(&anonymous::language()).unwrap();
        for (sample, kind) in [
            ("42", "Readout_Count"),
            ("mm", "Readout_Unit"),
            ("%", "%"),
            ("Readout_Count", "Readout_Count"),
            ("zz", "Readout_Unit"),
        ] {
            let tree = parser.parse(sample, None).unwrap();
            assert!(!tree.root_node().has_error());
            let value = tree.root_node().named_child(0).unwrap();
            assert_eq!(value.kind(), "Readout");
            assert_eq!(value.child_count(), 1);
            let token = value.child(0).unwrap();
            assert_eq!(token.kind(), kind);
            assert_eq!(token.is_named(), !matches!(sample, "%" | "Readout_Count"));
            assert_eq!(token.byte_range(), 0..sample.len());
            if kind == "Readout_Unit" {
                assert_eq!(value.child_by_field_name("unit"), Some(token));
            }
        }
        CALLS.set((0, 0));
        assert_eq!(anonymous::parse("42").unwrap(), Readout::Count(42));
        assert_eq!(anonymous::parse("mm").unwrap(), Readout::Unit(Unit::Mm));
        assert_eq!(
            anonymous::parse("%").unwrap(),
            Readout::Marker("%".to_owned())
        );
        assert_eq!(CALLS.get(), (1, 1));
        for (source, span, reason) in [
            ("zz", 0..2, "unknown length unit"),
            ("256", 0..3, "count out of range"),
        ] {
            let errors = anonymous::parse(source).unwrap_err();
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0].byte_span(), span);
            assert!(
                matches!(&errors[0].reason, ParseErrorReason::ConversionFailed(actual) if actual == reason)
            );
        }
        assert_eq!(CALLS.get(), (2, 2));
        assert_eq!(
            anonymous::parse("Readout_Count").unwrap(),
            Readout::SameSpelling("Readout_Count".to_owned()),
        );
        assert_eq!(CALLS.get(), (2, 2));
        assert!(anonymous::parse("mm!").is_err());
        assert_eq!(CALLS.get(), (2, 2));
    }

    #[test]
    fn nested_left_associative_conversions() {
        use super::nested::{self, Expr};
        CALLS.set((0, 0));
        let first = Expr::Add(Box::new(Expr::Number(2)), 1, Box::new(Expr::Number(3)));
        assert_eq!(
            nested::parse("2+3+4").unwrap(),
            Expr::Add(Box::new(first), 1, Box::new(Expr::Number(4))),
        );
        assert_eq!(CALLS.get(), (3, 0));
        let errors = nested::parse("2+256+3").unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].byte_span(), 2..5);
        assert!(matches!(
            &errors[0].reason, ParseErrorReason::ConversionFailed(reason) if reason == "count out of range"
        ));
        assert_eq!(CALLS.get(), (5, 0));
        assert!(nested::parse("2+").is_err());
        assert_eq!(CALLS.get(), (5, 0));
        assert_eq!(nested::parse("8").unwrap(), Expr::Number(8));
        assert_eq!(CALLS.get(), (6, 0));
        let errors = nested::parse("2-3").unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].byte_span(), 1..2);
        assert!(matches!(
            &errors[0].reason, ParseErrorReason::ConversionFailed(reason) if reason == "unsupported: -"
        ));
        assert_eq!(CALLS.get(), (7, 0));
    }

    #[test]
    fn lexical_newtype() {
        use super::newtype;
        CALLS.set((0, 0));
        assert_eq!(newtype::parse("42").unwrap(), newtype::Count(42));
        let errors = newtype::parse("256").unwrap_err();
        assert_eq!(errors[0].byte_span(), 0..3);
        assert_eq!(CALLS.get(), (2, 0));
    }

    #[test]
    fn container_newtype() {
        use super::container_leaf::{Length, parse};
        CALLS.set((0, 0));
        assert_eq!(parse("mm").unwrap(), Length(Unit::Mm));
        let errors = parse("kg").unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].byte_span(), 0..2);
        assert!(matches!(
            &errors[0].reason, ParseErrorReason::ConversionFailed(reason) if reason == "unknown length unit"
        ));
        assert_eq!(CALLS.get(), (0, 2));
    }

    #[test]
    fn transformed_reference() {
        use super::reference::{self, Number, Value};
        CALLS.set((0, 0));
        assert_eq!(reference::parse("!").unwrap(), Value::Stop);
        assert_eq!(CALLS.get(), (0, 0));
        assert_eq!(reference::parse("42").unwrap(), Value::Wrapped(Number(42)));
        let errors = reference::parse("256").unwrap_err();
        assert!(matches!(
            &errors[0].reason, ParseErrorReason::ConversionFailed(reason) if reason == "count out of range"
        ));
        assert_eq!(errors[0].byte_span(), 0..3);
        assert_eq!(CALLS.get(), (2, 0));
        let errors = reference::parse("42kg").unwrap_err();
        assert!(matches!(
            &errors[0].reason, ParseErrorReason::ConversionFailed(reason) if reason == "unknown length unit"
        ));
        assert_eq!(errors[0].byte_span(), 2..4);
        assert_eq!(
            reference::parse("42mm").unwrap(),
            Value::Pair(Number(42), Unit::Mm)
        );
        assert_eq!(CALLS.get(), (4, 2));
        assert_eq!(reference::parse(" 9 ").unwrap(), Value::Wrapped(Number(9)));
        assert_eq!(
            reference::parse("9  cm").unwrap(),
            Value::Pair(Number(9), Unit::Cm)
        );
        let errors = reference::parse("9  kg").unwrap_err();
        assert_eq!(errors[0].byte_span(), 3..5);
        assert_eq!(CALLS.get(), (7, 4));
    }

    #[test]
    fn tuple_labels_and_skips() {
        use super::tuple;
        let mut parser = Parser::new();
        parser.set_language(&tuple::language()).unwrap();
        let tree = parser.parse("#17:23", None).unwrap();
        assert!(!tree.root_node().has_error());
        let pair = tree.root_node().named_child(0).unwrap();
        assert_eq!(pair.kind(), "Pair");
        assert_eq!(
            ["Pair_0", "first", "Pair_3", "Pair_4"].map(|name| {
                let n = pair
                    .child_by_field_name(name)
                    .unwrap_or_else(|| panic!("{name}: {}", pair.to_sexp()));
                &"#17:23"[n.byte_range()]
            }),
            ["#", "17", ":", "23"],
        );
        CALLS.set((0, 0));
        assert_eq!(
            tuple::parse("#17:23").unwrap(),
            tuple::Pair("#".to_owned(), 7, 17, ":".to_owned(), 23)
        );
        assert_eq!(CALLS.get(), (2, 0));
        let errors = tuple::parse("#17:256").unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].byte_span(), 4..7);
        assert!(matches!(
            &errors[0].reason, ParseErrorReason::ConversionFailed(reason) if reason == "count out of range"
        ));
        assert_eq!(CALLS.get(), (4, 0));
        parser.set_language(&super::choice::language()).unwrap();
        for (sample, label, kind) in [
            ("@24", "Value_Prefixed_1", "Value_Prefixed_Value_Prefixed_1"),
            ("mm", "quantity", "Value_Named_quantity"),
        ] {
            let tree = parser.parse(sample, None).unwrap();
            let value = tree.root_node().named_child(0).unwrap();
            assert_eq!(value.child_by_field_name(label).unwrap().kind(), kind);
        }
        assert_eq!(
            super::choice::parse("mm").unwrap(),
            super::choice::Value::Named { unit: Unit::Mm }
        );
        assert_eq!(
            super::choice::parse("@24").unwrap(),
            super::choice::Value::Prefixed("@".into(), 24)
        );
        assert_eq!(CALLS.get(), (5, 1));
    }

    #[test]
    fn enum_and_hidden_roots() {
        use super::{choice, hidden};
        CALLS.set((0, 0));
        assert_eq!(choice::parse("!").unwrap(), choice::Value::Bang);
        assert_eq!(CALLS.get(), (0, 0));
        assert_eq!(choice::parse("42").unwrap(), choice::Value::Number(42));
        assert_eq!(CALLS.get(), (1, 0));
        let mut visible = Parser::new();
        visible.set_language(&super::envelope::language()).unwrap();
        let tree = visible.parse("123", None).unwrap();
        assert_eq!(
            tree.root_node().to_sexp(),
            "(source_file value: (Number n: (Number_n)))"
        );
        assert_eq!(super::envelope::parse("123").unwrap().value.n, 123);
        assert_eq!(CALLS.get(), (2, 0));
        let mut parser = Parser::new();
        parser.set_language(&hidden::language()).unwrap();
        let tree = parser.parse("23", None).unwrap();
        assert_eq!(tree.root_node().to_sexp(), "(source_file)");
        assert!(!tree.root_node().has_error());
        for errors in [
            hidden::parse("23").unwrap_err(),
            super::mixed::parse("23mm").unwrap_err(),
        ] {
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0].byte_span(), 0..2);
            assert!(
                matches!(&errors[0].reason, ParseErrorReason::UnexpectedToken(message) if message.contains("Use a visible root"))
            );
        }
        assert_eq!(CALLS.get(), (2, 0));
    }

    #[test]
    fn native_source_file() {
        use super::independent;
        let mut parser = Parser::new();
        parser.set_language(&independent::language()).unwrap();
        for (source, left, right) in [("12 34", "12", Some("34")), ("solo", "solo", None)] {
            let tree = parser.parse(source, None).unwrap();
            let root = tree.root_node();
            assert!(!root.has_error(), "{source:?}: {}", root.to_sexp());
            assert_eq!(root.kind(), "source_file");
            assert_eq!(
                &source[root.child_by_field_name("left").unwrap().byte_range()],
                left
            );
            if right.is_none() {
                assert_eq!(root.child(0).unwrap().kind(), "NativePair");
                assert_eq!(root.child_count(), 1);
            }
            let pair = independent::parse(source).unwrap();
            assert_eq!(pair.left, left);
            assert_eq!(pair.right.as_deref(), right);
        }
    }

    #[test]
    fn native_numeric_tuple() {
        use super::indexed::{Pair, parse};
        assert_eq!(parse("xy").unwrap(), Pair("x".into(), "y".into()));
    }

    #[test]
    fn native_named_extra() {
        use super::independent;
        let mut parser = Parser::new();
        parser.set_language(&independent::language()).unwrap();
        let tree = parser.parse("12#x34", None).unwrap();
        let root = tree.root_node();
        assert!(!root.has_error());
        assert!(root.child(1).unwrap().is_extra());
        assert_eq!(root.child(1).unwrap().kind(), "comment");
        let pair = independent::parse("12#x34").unwrap();
        assert_eq!(pair.left, "12");
        assert_eq!(pair.comment.as_deref(), Some("#x"));
        assert_eq!(pair.right.as_deref(), Some("34"));
    }

    #[test]
    fn native_regex_enum() {
        use super::numbers::{Number::N, Pair, parse};
        assert_eq!(
            parse("29 255").unwrap(),
            Pair {
                left: N(29),
                right: N(255)
            }
        );
        let errors = parse("29 256").unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].byte_span(), 3..6);
        assert!(matches!(
            errors[0].reason,
            ParseErrorReason::ConversionFailed(_)
        ));
    }

    #[test]
    fn native_named_wrapper() {
        use super::explicit_wrapper::{Value, language, parse};
        let mut parser = Parser::new();
        parser.set_language(&language()).unwrap();
        let tree = parser.parse("@29", None).unwrap();
        assert_eq!(
            tree.root_node().to_sexp(),
            "(source_file (Value_Number value: (Word)))"
        );
        CALLS.set((0, 0));
        assert_eq!(parse("@29").unwrap(), Value::Number { value: 29 });
        assert_eq!(CALLS.get(), (1, 0));
        let errors = parse("@256").unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].byte_span(), 1..4);
        assert!(matches!(
            errors[0].reason,
            ParseErrorReason::ConversionFailed(_)
        ));
        assert_eq!(CALLS.get(), (2, 0));
    }

    #[test]
    fn native_indistinguishable_arms() {
        CALLS.set((0, 0));
        let errors = super::competing::parse("29 255").unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].byte_span(), 0..2);
        assert!(matches!(
            errors[0].reason,
            ParseErrorReason::UnexpectedToken(_)
        ));
        assert_eq!(CALLS.get(), (0, 0));
    }

    #[test]
    fn root_contract() {
        CALLS.set((0, 0));
        let bad = adze::__private::parse_generated::<grammar::Measure>(
            "λ 12 mm",
            grammar::language,
            "Other",
        )
        .unwrap_err();
        assert_eq!(bad.len(), 1);
        assert_eq!(bad[0].byte_span(), 0..8);
        assert_eq!(bad[0].expected, ["Other"]);
        assert_eq!(CALLS.get(), (0, 0));
        let source = "  λ 12 mm  ";
        assert_eq!(parse(source, true, (1, 1)).unwrap().count, 12);
    }

    #[test]
    fn syntax_refusal() {
        for (source, span) in [
            ("λ 12", 5..5),
            ("λ 12 mm?", 8..9),
            ("λ 12 mmλ", 8..10),
            ("λ 12 mm\0", 8..9),
        ] {
            let errors = parse(source, false, (0, 0)).unwrap_err();
            assert_eq!(errors.len(), 1, "{source:?}");
            assert_eq!(errors[0].byte_span(), span);
            if span.is_empty() {
                assert!(
                    matches!(&errors[0].reason, ParseErrorReason::MissingToken(name) if name == "Measure_unit")
                );
            } else {
                assert!(matches!(errors[0].reason, ParseErrorReason::FailedNode(_)));
            }
        }
    }
}
