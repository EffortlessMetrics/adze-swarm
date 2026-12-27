// Compiled verbatim in the native and both Tree-sitter consumers.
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

#[cfg(test)]
mod shared_field_tests {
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
}
