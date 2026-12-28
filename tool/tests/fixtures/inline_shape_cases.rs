// Variants of different lengths without a token of their own stay inline.
#[adze::grammar("foreign_shapes")]
pub mod shapes {
    #[derive(Debug, PartialEq, Eq)]
    #[adze::language]
    pub enum Item {
        Two(Name, Pair),
        Three {
            pair: Pair,
            #[adze::skip(7)]
            hidden: u8,
            #[adze::leaf(text = "?")]
            maybe: Option<()>,
            name: Name,
            last: Name,
        },
        // The same labels as above, and one token.
        Four {
            pair: Pair,
            #[adze::leaf(text = "!")]
            mark: (),
            name: Name,
        },
        Five {
            pair: Pair,
            name: Name,
            last: Name,
            other: Pair,
            end: Pair,
        },
        Overlap(Overlap),
    }
    // Each input leaves out the part that would tell two variants apart by
    // their labels alone.
    #[derive(Debug, PartialEq, Eq)]
    pub enum Overlap {
        First {
            #[adze::leaf(text = ":")]
            start: (),
            tag: Tag,
        },
        Listed {
            left: Dot,
            #[adze::repeat(non_empty = true)]
            #[adze::leaf(text = "!")]
            marks: Vec<()>,
            right: Pair,
        },
        Plain {
            left: Dot,
            right: Pair,
        },
        Swapped {
            left: Pair,
            right: Dot,
            #[adze::leaf(text = "?")]
            end: Option<()>,
            #[adze::leaf(text = ";")]
            stop: Option<()>,
        },
        Number(
            #[adze::field("part")]
            #[adze::leaf(pattern = "[0-9]+", transform = |v| v.parse().unwrap_or(0))]
            u32,
        ),
        Compound {
            part: Tag,
            suffix: Option<Pair>,
            #[adze::leaf(text = "?")]
            end: Option<()>,
            #[adze::leaf(text = "!")]
            mark: Option<()>,
            last: Option<Dot>,
        },
    }
    #[derive(Debug, PartialEq, Eq)]
    pub struct Dot {
        #[adze::leaf(text = ".")]
        pub dot: (),
    }
    #[derive(Debug, PartialEq, Eq)]
    pub struct Tag {
        #[adze::leaf(text = "@")]
        pub at: (),
    }
    #[derive(Debug, PartialEq, Eq)]
    pub struct Name {
        #[adze::leaf(text = "f")]
        pub name: (),
    }
    #[derive(Debug, PartialEq, Eq)]
    pub struct Pair {
        #[adze::leaf(text = "{")]
        pub open: (),
        #[adze::leaf(text = "}")]
        pub close: (),
    }
    #[adze::extra]
    #[allow(dead_code)]
    struct Space {
        #[adze::leaf(pattern = " +")]
        _space: (),
    }
}

#[cfg(test)]
mod inline_shape_tests {
    #[test]
    fn a_variant_without_a_token_is_found_by_its_parts() {
        use super::shapes::{self, Item, Name, Pair};
        let name = || Name { name: () };
        let pair = || Pair {
            open: (),
            close: (),
        };
        let three = |maybe| Item::Three {
            pair: pair(),
            hidden: 7,
            maybe,
            name: name(),
            last: name(),
        };
        for (source, expected) in [
            ("f{}", Item::Two(name(), pair())),
            ("f { }", Item::Two(name(), pair())),
            ("{}ff", three(None)),
            ("{} ? f f", three(Some(()))),
            (
                "{}!f",
                Item::Four {
                    pair: pair(),
                    mark: (),
                    name: name(),
                },
            ),
            (
                "{}ff{} {}",
                Item::Five {
                    pair: pair(),
                    name: name(),
                    last: name(),
                    other: pair(),
                    end: pair(),
                },
            ),
        ] {
            assert_eq!(shapes::parse(source).unwrap(), expected, "{source}");
        }
        assert!(shapes::parse("{}f").is_err());

        use super::shapes::{Dot, Overlap, Tag};
        let dot = || Dot { dot: () };
        let compound = |suffix| Overlap::Compound {
            part: Tag { at: () },
            suffix,
            end: None,
            mark: None,
            last: None,
        };
        for (source, expected) in [
            (
                ".{}",
                Overlap::Plain {
                    left: dot(),
                    right: pair(),
                },
            ),
            (
                ".!!{}",
                Overlap::Listed {
                    left: dot(),
                    marks: vec![(), ()],
                    right: pair(),
                },
            ),
            (
                "{}.",
                Overlap::Swapped {
                    left: pair(),
                    right: dot(),
                    end: None,
                    stop: None,
                },
            ),
            ("42", Overlap::Number(42)),
            ("@", compound(None)),
            ("@{}", compound(Some(pair()))),
        ] {
            let expected = Item::Overlap(expected);
            assert_eq!(shapes::parse(source).unwrap(), expected, "{source}");
        }
    }
}
