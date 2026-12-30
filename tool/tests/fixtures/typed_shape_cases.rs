// Compiled verbatim in the native and both Tree-sitter consumers. A reference
// to a type of one token, an optional token and a raw Rust name must not
// change which value a declaration produces.

#[adze::grammar("token_references")]
mod token_references {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Items {
        #[adze::repeat(non_empty = true)]
        pub items: Vec<Item>,
    }

    // The mark of `Before` looks like the token of `After`.
    #[derive(Debug, PartialEq)]
    pub enum Item {
        Before(#[adze::leaf(text = "a")] (), Mark),
        After(Side, #[adze::leaf(text = "b")] ()),
        Maybe(
            #[adze::leaf(text = "c")] (),
            #[adze::leaf(text = "b")] Option<()>,
        ),
        MaybeMark(#[adze::leaf(text = "d")] (), Option<Box<Mark>>),
    }

    #[derive(Debug, PartialEq)]
    pub struct Mark(#[adze::leaf(text = "b")] pub ());

    #[derive(Debug, PartialEq)]
    pub enum Side {
        Left(#[adze::leaf(text = "p")] ()),
        Right(#[adze::leaf(text = "q")] ()),
    }

    #[adze::extra]
    struct Space {
        #[adze::leaf(pattern = r"\s")]
        _space: (),
    }
}

#[adze::grammar("raw_containers")]
mod raw_containers {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Item {
        Word(
            Word,
            #[adze::leaf(text = "!")] r#Option<()>,
            #[adze::leaf(text = ";")] (),
        ),
        Number(
            Number,
            #[adze::leaf(text = "?")] r#Option<()>,
            #[adze::leaf(text = ";")] (),
        ),
    }

    #[derive(Debug, PartialEq)]
    pub struct Word(#[adze::leaf(pattern = "[a-z]+", transform = |v| v.to_string())] pub String);

    #[derive(Debug, PartialEq)]
    pub struct Number(#[adze::leaf(pattern = "[0-9]+", transform = |v| v.to_string())] pub String);
}

#[adze::grammar("raw_labels")]
mod raw_labels {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Items {
        #[adze::repeat(non_empty = true)]
        pub r#in: Vec<Item>,
    }

    #[allow(non_camel_case_types)]
    #[derive(Debug, PartialEq)]
    pub enum Item {
        r#fn {
            #[adze::leaf(text = "k")]
            r#type: (),
            r#ref: Option<Word>,
            #[adze::leaf(text = ";")]
            r#let: (),
        },
        r#dyn(
            #[adze::leaf(text = "n")] (),
            #[adze::leaf(text = "+")] Option<()>,
        ),
        r#mod {
            r#use: Word,
        },
        r#for {
            #[adze::leaf(text = "l")]
            r#as: (),
            #[adze::delimited(Comma)]
            r#loop: Vec<Word>,
            #[adze::leaf(text = ".")]
            r#move: (),
        },
        r#while(
            #[adze::leaf(text = "m")] (),
            #[adze::delimited(Comma)] Vec<Word>,
            #[adze::leaf(text = ".")] (),
        ),
    }

    // A separator with a node of its own is not an element.
    #[derive(Debug, PartialEq)]
    pub struct Comma(
        #[adze::leaf(text = ",")] pub (),
        #[adze::leaf(text = "'")] pub Option<()>,
    );

    #[derive(Debug, PartialEq)]
    pub struct Word(#[adze::leaf(pattern = "[A-Z]+", transform = |v| v.to_string())] pub String);
}

#[adze::grammar("delegated_list")]
mod delegated_list {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Item {
        Words(#[adze::repeat(non_empty = true)] Vec<Word>),
        Mark(Mark),
        Digits {
            #[adze::repeat(non_empty = true)]
            #[adze::delimited(Comma)]
            digits: Vec<Digit>,
        },
        Capitals {
            #[adze::repeat(non_empty = true)]
            #[adze::delimited(#[adze::leaf(text = ";")] Option<()>)]
            capitals: Vec<Capital>,
        },
        Dots {
            #[adze::repeat(non_empty = true)]
            #[adze::delimited(#[adze::leaf(text = "/")] ())]
            dots: Box<adze::Spanned<Vec<Dot>>>,
        },
    }

    #[derive(Clone, Debug, PartialEq)]
    pub struct Dot(#[adze::leaf(text = ".")] pub ());

    #[derive(Debug, PartialEq)]
    pub struct Comma(#[adze::leaf(text = ",")] ());

    #[derive(Debug, PartialEq)]
    pub struct Digit(#[adze::leaf(pattern = "[0-9]", transform = |v| v.to_string())] pub String);

    #[derive(Debug, PartialEq)]
    pub struct Capital(#[adze::leaf(pattern = "[A-Z]", transform = |v| v.to_string())] pub String);

    #[derive(Debug, PartialEq)]
    pub struct Word(#[adze::leaf(pattern = "[a-z]", transform = |v| v.to_string())] pub String);

    #[derive(Debug, PartialEq)]
    pub struct Mark(
        #[adze::leaf(text = "!")] pub (),
        #[adze::leaf(text = "!")] pub Option<()>,
    );
}

#[adze::grammar("named_reference")]
mod named_reference {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Items {
        #[adze::repeat(non_empty = true)]
        pub items: Vec<Item>,
    }

    #[derive(Debug, PartialEq)]
    pub enum Item {
        One { value: Digit },
        Two { value: Digit, mark: Mark },
    }

    #[derive(Debug, PartialEq)]
    pub struct Digit(#[adze::leaf(pattern = "[0-9]", transform = |v| v.to_string())] pub String);

    #[derive(Debug, PartialEq)]
    pub struct Mark(
        #[adze::leaf(text = "!")] pub (),
        #[adze::leaf(text = "?")] pub Option<()>,
    );
}

// The only field of each type is a list of tokens, not one token.
#[adze::grammar("token_lists")]
mod token_lists {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Items {
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = "/")] ())]
        pub items: Vec<Item>,
    }

    #[derive(Debug, PartialEq)]
    pub enum Item {
        Letters(
            #[adze::repeat(non_empty = true)]
            #[adze::leaf(pattern = "[a-z]", transform = |v| v.to_string())]
            Vec<String>,
        ),
        Dots(
            #[adze::repeat(non_empty = true)]
            #[adze::delimited(#[adze::leaf(text = ",")] ())]
            #[adze::leaf(text = ".")]
            Vec<()>,
        ),
        Digits(Digits),
    }

    #[derive(Debug, PartialEq)]
    pub struct Digits(
        #[adze::repeat(non_empty = true)]
        #[adze::leaf(pattern = "[0-9]", transform = |v| v.to_string())]
        pub Vec<String>,
    );
}

#[cfg(test)]
mod shape_tests {
    #[test]
    fn a_token_type_does_not_hide_the_variant_around_it() {
        use super::token_references::{Item, Mark, Side, parse};
        assert_eq!(
            parse("a b p b q b c b c d b d").unwrap().items,
            [
                Item::Before((), Mark(())),
                Item::After(Side::Left(()), ()),
                Item::After(Side::Right(()), ()),
                Item::Maybe((), Some(())),
                Item::Maybe((), None),
                Item::MaybeMark((), Some(Box::new(Mark(())))),
                Item::MaybeMark((), None),
            ]
        );
    }

    #[test]
    fn a_raw_container_is_still_a_container() {
        use super::raw_containers::{Item, Number, Word, parse};
        let word = || Word("ab".into());
        let number = || Number("1".into());
        for (source, expected) in [
            ("ab!;", Item::Word(word(), Some(()), ())),
            ("ab;", Item::Word(word(), None, ())),
            ("1?;", Item::Number(number(), Some(()), ())),
            ("1;", Item::Number(number(), None, ())),
        ] {
            assert_eq!(parse(source).unwrap(), expected, "{source}");
        }
    }

    #[test]
    fn raw_names_keep_their_values() {
        use super::raw_labels::{Item, Word, parse};
        let word = |text: &str| Word(text.into());
        assert_eq!(
            parse("kA;k;nn+BlA,B.mC,'D.").unwrap().r#in,
            [
                Item::r#fn {
                    r#type: (),
                    r#ref: Some(word("A")),
                    r#let: (),
                },
                Item::r#fn {
                    r#type: (),
                    r#ref: None,
                    r#let: (),
                },
                Item::r#dyn((), None),
                Item::r#dyn((), Some(())),
                Item::r#mod { r#use: word("B") },
                Item::r#for {
                    r#as: (),
                    r#loop: vec![word("A"), word("B")],
                    r#move: (),
                },
                Item::r#while((), vec![word("C"), word("D")], ()),
            ]
        );
    }

    #[test]
    fn a_variant_can_hold_only_a_list() {
        use super::delegated_list::{Capital, Digit, Dot, Item, Mark, Word, parse};
        let words = ["a", "b"].map(|text| Word(text.into()));
        assert_eq!(parse("ab").unwrap(), Item::Words(words.into()));
        assert_eq!(parse("!").unwrap(), Item::Mark(Mark((), None)));
        assert_eq!(parse("!!").unwrap(), Item::Mark(Mark((), Some(()))));
        for source in ["1", "1,2,3"] {
            let digits = source.split(',').map(|text| Digit(text.into()));
            let digits = digits.collect();
            assert_eq!(parse(source).unwrap(), Item::Digits { digits });
        }
        let capitals = ["A", "B", "C"].map(|text| Capital(text.into())).into();
        assert_eq!(parse("A;BC").unwrap(), Item::Capitals { capitals });
        for (source, count) in [(".", 1), ("././.", 3)] {
            let Item::Dots { dots } = parse(source).unwrap() else {
                panic!("{source}");
            };
            assert_eq!(dots.value, vec![Dot(()); count]);
            assert_eq!(dots.span, (0, source.len()));
        }
    }

    #[test]
    fn a_sole_reference_is_not_the_start_of_a_longer_variant() {
        use super::named_reference::{Digit, Item, Mark, parse};
        let digit = |text: &str| Digit(text.into());
        assert_eq!(
            parse("12!3!?").unwrap().items,
            [
                Item::One { value: digit("1") },
                Item::Two {
                    value: digit("2"),
                    mark: Mark((), None),
                },
                Item::Two {
                    value: digit("3"),
                    mark: Mark((), Some(())),
                },
            ]
        );
    }

    #[test]
    fn a_tuple_can_hold_only_a_list_of_tokens() {
        use super::token_lists::{Digits, Item, parse};
        let texts = |texts: &[&str]| texts.iter().map(|text| text.to_string()).collect();
        assert_eq!(
            parse("./12/a/.,.,./3/bcd").unwrap().items,
            [
                Item::Dots(vec![()]),
                Item::Digits(Digits(texts(&["1", "2"]))),
                Item::Letters(texts(&["a"])),
                Item::Dots(vec![(), (), ()]),
                Item::Digits(Digits(texts(&["3"]))),
                Item::Letters(texts(&["b", "c", "d"])),
            ]
        );
    }
}
