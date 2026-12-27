//! A dynamic score chooses between complete readings of the same input.

/// `a * b;` is a pointer declaration or a product.
#[adze::grammar("scored_statement")]
pub mod grammar {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Statement {
        Multiply(
            Value,
            #[adze::leaf(text = "*")] (),
            Value,
            #[adze::leaf(text = ";")] (),
        ),
        #[adze::prec_dynamic(1)]
        Declare(
            Name,
            #[adze::leaf(text = "*")] (),
            Name,
            #[adze::leaf(text = ";")] (),
        ),
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Name {
        #[adze::leaf(pattern = r"[a-z]+", transform = |s| s.to_string())]
        pub text: String,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Value {
        pub name: Name,
    }

    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _space: (),
    }
}

/// The same grammar with the declaration scored below the product.
#[adze::grammar("penalized_statement")]
pub mod penalized {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Statement {
        Multiply(
            Value,
            #[adze::leaf(text = "*")] (),
            Value,
            #[adze::leaf(text = ";")] (),
        ),
        #[adze::prec_dynamic(-1)]
        Declare(
            Name,
            #[adze::leaf(text = "*")] (),
            Name,
            #[adze::leaf(text = ";")] (),
        ),
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Name {
        #[adze::leaf(pattern = r"[a-z]+", transform = |s| s.to_string())]
        pub text: String,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Value {
        pub name: Name,
    }

    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _space: (),
    }
}

/// Scored rules made of one token, and a scored rule with an optional literal.
#[adze::grammar("scored_leaves")]
pub mod leaves {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    #[adze::prec_dynamic(1)]
    pub struct Sentence {
        pub subject: Subject,
        #[adze::leaf(text = ":")]
        pub colon: (),
        pub object: Object,
        #[adze::leaf(text = ".")]
        pub stop: Option<()>,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub enum Subject {
        Plain(#[adze::leaf(text = "x")] ()),
        #[adze::prec_dynamic(1)]
        Preferred(#[adze::leaf(text = "x")] ()),
    }

    #[derive(Debug, PartialEq, Eq)]
    pub enum Object {
        #[adze::prec_dynamic(-1)]
        Number(#[adze::leaf(pattern = r"[0-9]+", transform = |s| s.to_string())] String),
    }
}

#[cfg(test)]
mod tests {
    use super::leaves;

    #[test]
    fn scored_rule_keeps_its_optional_literal() {
        for (text, stop) in [("x:1", None), ("x:1.", Some(()))] {
            let parsed = leaves::parse(text).expect(text);
            assert_eq!(parsed.stop, stop, "{text}");
            assert_eq!(parsed.object, leaves::Object::Number("1".into()));
        }
        assert!(leaves::parse("x1").is_err());
    }
}
