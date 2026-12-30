// Compiled verbatim in the native and both Tree-sitter consumers. A word
// token keeps `or` from matching the start of `orb`, also where no name is
// allowed, wherever the grammar declares the word.

macro_rules! word_grammar {
    ($check:ident, $module:ident) => {
        #[test]
        fn $check() {
            for source in ["a or b", "1 or orb", "orb or 1", "1 or(2)"] {
                assert!(super::$module::parse(source).is_ok(), "{source:?}");
            }
            // `orb` and `or1b` are names, so nothing joins the operands.
            for source in ["1 orb", "a orb or c", "(1)orb", "1 or1b"] {
                let parsed = super::$module::parse(source);
                assert!(parsed.is_err(), "{source:?}: {parsed:?}");
            }
        }
    };
}

#[adze::grammar("word_in_tuple_variant")]
mod word_in_tuple_variant {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Expr {
        Name(
            #[adze::word]
            #[adze::leaf(pattern = "[a-z][a-z0-9]*")]
            String,
        ),
        Number(#[adze::leaf(pattern = "[0-9]+")] String),
        #[adze::prec_left(1)]
        Or(Box<Expr>, #[adze::leaf(text = "or")] (), Box<Expr>),
        Group(
            #[adze::leaf(text = "(")] (),
            Box<Expr>,
            #[adze::leaf(text = ")")] (),
        ),
    }

    #[adze::extra]
    struct Space {
        #[adze::leaf(pattern = " ")]
        _space: (),
    }
}

#[adze::grammar("word_on_variant")]
mod word_on_variant {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Expr {
        #[adze::word]
        #[adze::leaf(pattern = "[a-z][a-z0-9]*")]
        Name(String),
        Number(#[adze::leaf(pattern = "[0-9]+")] String),
        #[adze::prec_left(1)]
        Or(Box<Expr>, #[adze::leaf(text = "or")] (), Box<Expr>),
        Group(
            #[adze::leaf(text = "(")] (),
            Box<Expr>,
            #[adze::leaf(text = ")")] (),
        ),
    }

    #[adze::extra]
    struct Space {
        #[adze::leaf(pattern = " ")]
        _space: (),
    }
}

#[adze::grammar("word_in_scored_variant")]
mod word_in_scored_variant {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Expr {
        #[adze::prec_dynamic(1)]
        Name(
            #[adze::word]
            #[adze::leaf(pattern = "[a-z][a-z0-9]*")]
            adze::Spanned<String>,
        ),
        Number(#[adze::leaf(pattern = "[0-9]+")] String),
        #[adze::prec_left(1)]
        Or(Box<Expr>, Operator, Box<Expr>),
        Group(
            #[adze::leaf(text = "(")] (),
            Box<Expr>,
            #[adze::leaf(text = ")")] (),
        ),
    }

    // The word belongs to the other enum.
    #[derive(Debug, PartialEq)]
    pub enum Operator {
        Or(#[adze::leaf(text = "or")] ()),
        Any(#[adze::leaf(pattern = "[|]+")] String),
    }

    #[adze::extra]
    struct Space {
        #[adze::leaf(pattern = " ")]
        _space: (),
    }
}

#[adze::grammar("word_in_tuple_struct")]
mod word_in_tuple_struct {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Expr {
        Name(Name),
        Number(#[adze::leaf(pattern = "[0-9]+")] String),
        #[adze::prec_left(1)]
        Or(Box<Expr>, #[adze::leaf(text = "or")] (), Box<Expr>),
        Group(
            #[adze::leaf(text = "(")] (),
            Box<Expr>,
            #[adze::leaf(text = ")")] (),
        ),
    }

    #[derive(Debug, PartialEq)]
    pub struct Name(
        #[adze::word]
        #[adze::leaf(pattern = "[a-z][a-z0-9]*")]
        String,
    );

    #[adze::extra]
    struct Space {
        #[adze::leaf(pattern = " ")]
        _space: (),
    }
}

#[cfg(test)]
mod word_tests {
    word_grammar!(in_a_tuple_variant, word_in_tuple_variant);
    word_grammar!(on_a_variant, word_on_variant);
    word_grammar!(in_a_scored_variant, word_in_scored_variant);
    word_grammar!(in_a_tuple_struct, word_in_tuple_struct);

    #[test]
    fn a_word_keeps_its_value() {
        use super::word_in_tuple_variant::{Expr, parse};
        let name = |text: &str| Box::new(Expr::Name(text.to_owned()));
        assert_eq!(
            parse("orb or a1").unwrap(),
            Expr::Or(name("orb"), (), name("a1"))
        );
    }
}
