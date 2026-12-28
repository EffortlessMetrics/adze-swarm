// Compiled verbatim in the native and both Tree-sitter consumers.

// The third variant has a type where its siblings have their own token.
#[adze::grammar("typed_slot")]
mod typed_slot {
    #[derive(Debug, PartialEq)]
    pub struct Tail(#[adze::leaf(text = "!")] pub ());

    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Pick {
        Plus(
            #[adze::leaf(pattern = "[0-9]+", transform = |s| s.parse().unwrap())] i32,
            #[adze::leaf(text = "+")] (),
        ),
        Minus(
            #[adze::leaf(pattern = "[0-9]+", transform = |s| -s.parse::<i32>().unwrap())] i32,
            #[adze::leaf(text = "-")] (),
        ),
        Other(#[adze::leaf(text = "~")] (), Tail),
    }
}

// The keyword token has the same pattern as two leading fields. `if` is
// declared last and still wins over the pattern.
#[adze::grammar("shared_word")]
mod shared_word {
    #[adze::word]
    #[derive(Debug, PartialEq)]
    pub struct Name(#[adze::leaf(pattern = "[a-z]+", transform = |s| s.to_string())] pub String);

    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Pick {
        Path(Name, #[adze::leaf(text = ".")] ()),
        Set(
            #[adze::leaf(pattern = "[a-z]+", transform = |s| format!("set {s}"))] String,
            #[adze::leaf(text = "=")] (),
        ),
        Call(
            #[adze::leaf(pattern = "[a-z]+", transform = |s| format!("call {s}"))] String,
            #[adze::leaf(text = "(")] (),
        ),
        If(
            #[adze::leaf(text = "if")] (),
            #[adze::leaf(pattern = "[a-z]+", transform = |s| format!("if {s}"))] String,
        ),
    }

    #[adze::extra]
    struct Space {
        #[adze::leaf(pattern = " +")]
        _space: (),
    }
}

// Two equal tokens come before the one that decides.
#[adze::grammar("long_prefix")]
mod long_prefix {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Pick {
        Left {
            #[adze::leaf(text = "[")]
            open: (),
            #[adze::leaf(pattern = "[0-9]+", transform = |s| s.parse().unwrap())]
            number: u8,
            #[adze::leaf(text = "]")]
            close: (),
        },
        Right {
            #[adze::leaf(text = "[")]
            start: (),
            #[adze::leaf(pattern = "[0-9]+", transform = |s| s.parse().unwrap())]
            amount: u8,
            #[adze::leaf(text = ")")]
            end: (),
        },
    }

    #[adze::extra]
    struct Space {
        #[adze::leaf(pattern = " +")]
        _space: (),
    }
}

// The header uses `[a-z]+` before the tail uses `[a-c]+`.
#[adze::grammar("first_use")]
mod first_use {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Line {
        #[adze::leaf(pattern = "[a-z]+")]
        _header: (),
        #[adze::leaf(text = ":")]
        _colon: (),
        pub tail: Tail,
    }

    #[derive(Debug, PartialEq)]
    pub enum Tail {
        Short(
            #[adze::leaf(pattern = "[a-c]+")] (),
            #[adze::leaf(text = "!")] (),
        ),
        Long(
            #[adze::leaf(pattern = "[a-z]+")] (),
            #[adze::leaf(text = "?")] (),
        ),
    }
}

#[cfg(test)]
mod shared_token_tests {
    #[test]
    fn the_pattern_used_first_wins_a_tie_on_every_backend() {
        use super::first_use::{Tail, parse};
        assert_eq!(parse("ab:cd?").unwrap().tail, Tail::Long((), ()));
        assert_eq!(parse("ab:ab?").unwrap().tail, Tail::Long((), ()));
        assert!(parse("ab:ab!").is_err());
    }

    #[test]
    fn a_type_in_the_deciding_slot_keeps_its_siblings_apart() {
        use super::typed_slot::{Pick, Tail, parse};
        assert_eq!(parse("2+").unwrap(), Pick::Plus(2, ()));
        assert_eq!(parse("2-").unwrap(), Pick::Minus(-2, ()));
        assert_eq!(parse("~!").unwrap(), Pick::Other((), Tail(())));
        for bad in ["2!", "~+", "2"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_keyword_pattern_can_lead_other_variants() {
        use super::shared_word::{Name, Pick, parse};
        assert_eq!(parse("ab .").unwrap(), Pick::Path(Name("ab".into()), ()));
        assert_eq!(parse("ab =").unwrap(), Pick::Set("set ab".into(), ()));
        assert_eq!(parse("ab(").unwrap(), Pick::Call("call ab".into(), ()));
        assert_eq!(parse("if ab").unwrap(), Pick::If((), "if ab".into()));
        assert!(parse("if =").is_err());
    }

    #[test]
    fn two_equal_tokens_can_precede_the_deciding_one() {
        use super::long_prefix::{Pick, parse};
        assert_eq!(
            parse("[ 1 ]").unwrap(),
            Pick::Left {
                open: (),
                number: 1,
                close: ()
            }
        );
        assert_eq!(
            parse("[2 )").unwrap(),
            Pick::Right {
                start: (),
                amount: 2,
                end: ()
            }
        );
    }
}
