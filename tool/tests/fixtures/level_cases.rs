// Compiled verbatim in the native and both Tree-sitter consumers. A level
// ranks a rule also where it leaves out or ends with an optional part. The
// parser has to end that part before the next token, but the rule goes on.

#[adze::grammar("levels_beside_an_optional_word")]
mod levels_beside_an_optional_word {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Expr {
        Name(#[adze::leaf(pattern = "[a-z]", transform = |v| v.to_string())] String),
        #[adze::prec_left(3)]
        In(
            Box<Expr>,
            #[adze::leaf(text = "NOT")] Option<()>,
            #[adze::leaf(text = "IN")] (),
            Box<Expr>,
        ),
        #[adze::prec_left(4)]
        Add(Box<Expr>, #[adze::leaf(text = "+")] (), Box<Expr>),
        #[adze::prec_left(2)]
        Or(Box<Expr>, #[adze::leaf(text = "|")] (), Box<Expr>),
        #[adze::prec_right(1)]
        Not(#[adze::leaf(text = "!")] (), Box<Expr>),
    }

    #[adze::extra]
    struct Space {
        #[adze::leaf(pattern = " ")]
        _space: (),
    }

    pub fn show(expr: &Expr) -> String {
        match expr {
            Expr::Name(name) => name.clone(),
            Expr::In(a, None, (), b) => format!("({} IN {})", show(a), show(b)),
            Expr::In(a, Some(()), (), b) => format!("({} NOT IN {})", show(a), show(b)),
            Expr::Add(a, (), b) => format!("({} + {})", show(a), show(b)),
            Expr::Or(a, (), b) => format!("({} | {})", show(a), show(b)),
            Expr::Not((), a) => format!("(!{})", show(a)),
        }
    }
}

#[adze::grammar("levels_beside_an_optional_operand")]
mod levels_beside_an_optional_operand {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Expr {
        Name(#[adze::leaf(pattern = "[a-z]", transform = |v| v.to_string())] String),
        #[adze::prec_left(5)]
        Range(Box<Expr>, #[adze::leaf(text = "..")] (), Option<Box<Expr>>),
        #[adze::prec_left(2)]
        Add(Box<Expr>, #[adze::leaf(text = "+")] (), Box<Expr>),
        #[adze::prec_left(6)]
        Index(
            Box<Expr>,
            #[adze::leaf(text = "[")] (),
            Box<Expr>,
            #[adze::leaf(text = "]")] (),
        ),
        #[adze::prec_right(1)]
        Return(#[adze::leaf(text = "RETURN")] (), Option<Box<Expr>>),
    }

    #[adze::extra]
    struct Space {
        #[adze::leaf(pattern = " ")]
        _space: (),
    }

    pub fn show(expr: &Expr) -> String {
        match expr {
            Expr::Name(name) => name.clone(),
            Expr::Range(a, (), b) => format!("({}..{})", show(a), part(b)),
            Expr::Add(a, (), b) => format!("({} + {})", show(a), show(b)),
            Expr::Index(a, (), b, ()) => format!("({}[{}])", show(a), show(b)),
            Expr::Return((), a) => format!("(RETURN {})", part(a)),
        }
    }

    fn part(expr: &Option<Box<Expr>>) -> String {
        expr.as_deref().map(show).unwrap_or_default()
    }
}

#[adze::grammar("levels_beside_an_optional_ending")]
mod levels_beside_an_optional_ending {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Expr {
        Name(#[adze::leaf(pattern = "[a-z]", transform = |v| v.to_string())] String),
        Group(
            #[adze::leaf(text = "(")] (),
            Box<Expr>,
            #[adze::leaf(text = ")")] (),
        ),
        #[adze::prec_left(5)]
        Call(
            Box<Expr>,
            #[adze::leaf(text = "(")] (),
            Box<Expr>,
            #[adze::leaf(text = ")")] (),
        ),
        #[adze::prec_right(1)]
        If(
            #[adze::leaf(text = "IF")] (),
            Box<Expr>,
            #[adze::leaf(text = "THEN")] (),
            Box<Expr>,
            Option<Else>,
        ),
        #[adze::prec_right(1)]
        Return(#[adze::leaf(text = "RETURN")] (), Option<Box<Expr>>),
    }

    #[adze::prec_right(1)]
    #[derive(Debug, PartialEq)]
    pub struct Else(#[adze::leaf(text = "ELSE")] (), Box<Expr>);

    #[adze::extra]
    struct Space {
        #[adze::leaf(pattern = " ")]
        _space: (),
    }

    pub fn show(expr: &Expr) -> String {
        match expr {
            Expr::Name(name) => name.clone(),
            Expr::Group((), a, ()) => show(a),
            Expr::Call(a, (), b, ()) => format!("{}({})", show(a), show(b)),
            Expr::If((), a, (), b, None) => format!("[IF {} THEN {}]", show(a), show(b)),
            Expr::If((), a, (), b, Some(Else((), c))) => {
                format!("[IF {} THEN {} ELSE {}]", show(a), show(b), show(c))
            }
            Expr::Return((), None) => "[RETURN]".into(),
            Expr::Return((), Some(a)) => format!("[RETURN {}]", show(a)),
        }
    }
}

mod level_tests {
    #[test]
    fn a_level_counts_where_an_optional_word_is_left_out() {
        use super::levels_beside_an_optional_word::{parse, show};
        for (source, expected) in [
            ("a | b IN c | d", "((a | (b IN c)) | d)"),
            ("a | b NOT IN c | d", "((a | (b NOT IN c)) | d)"),
            ("a + b IN c + d", "((a + b) IN (c + d))"),
            ("a + b NOT IN c + d", "((a + b) NOT IN (c + d))"),
            ("a IN b IN c", "((a IN b) IN c)"),
            ("!a IN b", "(!(a IN b))"),
            ("!a NOT IN b | c", "(!((a NOT IN b) | c))"),
        ] {
            assert_eq!(show(&parse(source).unwrap()), expected, "{source}");
        }
    }

    #[test]
    fn a_level_counts_where_a_rule_ends_with_an_optional_operand() {
        use super::levels_beside_an_optional_operand::{parse, show};
        for (source, expected) in [
            ("a + b..c + d", "((a + (b..c)) + d)"),
            ("a + b.. + d", "((a + (b..)) + d)"),
            ("a..b..c", "((a..b)..c)"),
            ("a..b[c]", "(a..(b[c]))"),
            ("RETURN", "(RETURN )"),
            ("RETURN a[b]", "(RETURN (a[b]))"),
            ("RETURN a + b..", "(RETURN (a + (b..)))"),
        ] {
            assert_eq!(show(&parse(source).unwrap()), expected, "{source}");
        }
    }

    #[test]
    fn prec_right_keeps_an_optional_ending_with_the_inner_rule() {
        use super::levels_beside_an_optional_ending::{parse, show};
        for (source, expected) in [
            (
                "IF a THEN IF b THEN c ELSE d",
                "[IF a THEN [IF b THEN c ELSE d]]",
            ),
            (
                "IF a THEN IF b THEN c ELSE d ELSE e",
                "[IF a THEN [IF b THEN c ELSE d] ELSE e]",
            ),
            ("RETURN (a)", "[RETURN a]"),
            ("RETURN RETURN (a)", "[RETURN [RETURN a]]"),
            ("RETURN a(b)", "[RETURN a(b)]"),
            ("(RETURN)(a)", "[RETURN](a)"),
        ] {
            assert_eq!(show(&parse(source).unwrap()), expected, "{source}");
        }
    }
}
