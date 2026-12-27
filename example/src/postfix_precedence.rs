//! Indexing, calls and conditionals group by the level declared on their rule,
//! even though `]`, `)` and `:` follow the operator that opens them.

/// Postfix operators bind most tightly and a conditional binds least.
#[adze::grammar("postfix_expression")]
pub mod grammar {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Expr {
        Name(#[adze::leaf(pattern = r"[a-z]+", transform = |s| s.to_string())] String),
        #[adze::prec_right(1)]
        If(
            Box<Expr>,
            #[adze::leaf(text = "?")] (),
            Box<Expr>,
            #[adze::leaf(text = ":")] (),
            Box<Expr>,
        ),
        #[adze::prec_left(2)]
        Add(Box<Expr>, #[adze::leaf(text = "+")] (), Box<Expr>),
        #[adze::prec_left(3)]
        Mul(Box<Expr>, #[adze::leaf(text = "*")] (), Box<Expr>),
        #[adze::prec_right(4)]
        Neg(#[adze::leaf(text = "-")] (), Box<Expr>),
        #[adze::prec_left(5)]
        Index(
            Box<Expr>,
            #[adze::leaf(text = "[")] (),
            Box<Expr>,
            #[adze::leaf(text = "]")] (),
        ),
        #[adze::prec_left(5)]
        Call(
            Box<Expr>,
            #[adze::leaf(text = "(")] (),
            Box<Expr>,
            #[adze::leaf(text = ")")] (),
        ),
    }

    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _space: (),
    }
}

/// The same indexing syntax declared below addition and negation.
#[adze::grammar("loose_index_expression")]
pub mod loose {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Expr {
        Name(#[adze::leaf(pattern = r"[a-z]+", transform = |s| s.to_string())] String),
        #[adze::prec_left(1)]
        Index(
            Box<Expr>,
            #[adze::leaf(text = "[")] (),
            Box<Expr>,
            #[adze::leaf(text = "]")] (),
        ),
        #[adze::prec_left(6)]
        Add(Box<Expr>, #[adze::leaf(text = "+")] (), Box<Expr>),
        #[adze::prec_right(8)]
        Neg(#[adze::leaf(text = "-")] (), Box<Expr>),
    }
}

/// `-` ends rules at two levels and also starts an unranked choice.
#[adze::grammar("shared_minus_expression")]
pub mod shared_minus {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub enum Expr {
        #[adze::prec_left(1)]
        Sub(Box<Expr>, #[adze::leaf(text = "-")] (), Box<Expr>),
        #[adze::prec_right(3)]
        Neg(#[adze::leaf(text = "-")] (), Box<Expr>),
        Choice(
            Box<Expr>,
            #[adze::leaf(text = "-")] (),
            Box<Expr>,
            #[adze::leaf(text = ":")] (),
            Box<Expr>,
        ),
        Name(#[adze::leaf(pattern = r"[a-z]+", transform = |s| s.to_string())] String),
    }
}

#[cfg(all(test, feature = "pure-rust"))]
mod tests {
    use super::{grammar, loose, shared_minus};

    fn show(expr: &grammar::Expr) -> String {
        use grammar::Expr::*;
        match expr {
            Name(name) => name.clone(),
            If(a, _, b, _, c) => format!("({} ? {} : {})", show(a), show(b), show(c)),
            Add(a, _, b) => format!("({} + {})", show(a), show(b)),
            Mul(a, _, b) => format!("({} * {})", show(a), show(b)),
            Neg(_, a) => format!("(-{})", show(a)),
            Index(a, _, b, _) => format!("{}[{}]", show(a), show(b)),
            Call(a, _, b, _) => format!("{}({})", show(a), show(b)),
        }
    }

    fn show_loose(expr: &loose::Expr) -> String {
        use loose::Expr::*;
        match expr {
            Name(name) => name.clone(),
            Add(a, _, b) => format!("({} + {})", show_loose(a), show_loose(b)),
            Neg(_, a) => format!("(-{})", show_loose(a)),
            Index(a, _, b, _) => format!("{}[{}]", show_loose(a), show_loose(b)),
        }
    }

    #[test]
    fn postfix_and_conditional_operators_follow_declared_levels() {
        for (text, expected) in [
            ("-a[c]", "(-a[c])"),
            ("-f(x)", "(-f(x))"),
            ("a + b[c]", "(a + b[c])"),
            ("a * f(x) + b", "((a * f(x)) + b)"),
            ("a[b](c)[d]", "a[b](c)[d]"),
            ("a[b + c] * d", "(a[(b + c)] * d)"),
            ("a + b ? c : d", "((a + b) ? c : d)"),
            ("a ? b : c + d", "(a ? b : (c + d))"),
            ("a ? b : c ? d : e", "(a ? b : (c ? d : e))"),
            ("a ? b ? c : d : e", "(a ? (b ? c : d) : e)"),
        ] {
            let parsed = grammar::parse(text).expect(text);
            assert_eq!(show(&parsed), expected, "{text}");
            let doc = grammar::parse_document(text).expect(text);
            assert!(
                doc.diagnostics().is_empty(),
                "{text}: {:?}",
                doc.diagnostics()
            );
            assert!(doc.ambiguities().is_empty(), "{text}");
            assert_eq!(doc.ast::<grammar::Expr>().expect(text), parsed, "{text}");
        }
    }

    #[test]
    fn low_level_index_applies_to_the_whole_operand() {
        for (text, expected) in [
            ("-a[c]", "(-a)[c]"),
            ("a+b[c]", "(a + b)[c]"),
            ("a[b]+c", "(a[b] + c)"),
        ] {
            let parsed = loose::parse(text).expect(text);
            assert_eq!(show_loose(&parsed), expected, "{text}");
        }
    }

    fn show_shared(expr: &shared_minus::Expr) -> String {
        use shared_minus::Expr::*;
        match expr {
            Name(name) => name.clone(),
            Sub(a, _, b) => format!("({} - {})", show_shared(a), show_shared(b)),
            Neg(_, a) => format!("(-{})", show_shared(a)),
            Choice(a, _, b, _, c) => {
                let [a, b, c] = [a, b, c].map(|expr| show_shared(expr));
                format!("({a} - {b} : {c})")
            }
        }
    }

    #[test]
    fn unranked_rule_does_not_hide_the_levels_of_a_shared_operator() {
        for (text, expected) in [
            ("a-b-c", "((a - b) - c)"),
            ("-a-b", "((-a) - b)"),
            ("a-b:c", "(a - b : c)"),
            ("a--b", "(a - (-b))"),
        ] {
            let parsed = shared_minus::parse(text).expect(text);
            assert_eq!(show_shared(&parsed), expected, "{text}");
            let doc = shared_minus::parse_document(text).expect(text);
            assert_eq!(doc.ast::<shared_minus::Expr>().expect(text), parsed);
        }
    }

    #[test]
    fn long_sum_of_postfix_terms_parses() {
        let text = vec!["a[i] + g(b) * c"; 40].join(" + ");
        let mut parsed = &grammar::parse(&text).expect("long sum");
        let mut additions = 0;
        while let grammar::Expr::Add(left, _, _) = parsed {
            additions += 1;
            parsed = left;
        }
        assert_eq!(additions, 79);
        assert_eq!(show(parsed), "a[i]");
    }
}
