//! Test grammar with intentional ambiguity to exercise GLR parsing
//!
//! This grammar creates the classic dangling-else ambiguity:
//! "if a then if b then c else d" can be parsed as either:
//! 1. if a then (if b then c else d)
//! 2. if a then (if b then c) else d

#[allow(dead_code)]
#[adze::grammar("ambiguous")]
pub mod grammar {
    #[adze::language]
    pub enum Statement {
        If(IfStatement),
        Expression(Expression),
    }

    pub struct IfStatement {
        #[adze::leaf(text = "if")]
        _if: (),
        condition: Expression,
        #[adze::leaf(text = "then")]
        _then: (),
        then_branch: Box<Statement>,
        else_branch: Option<ElseBranch>,
    }

    pub struct ElseBranch {
        #[adze::leaf(text = "else")]
        _else: (),
        statement: Box<Statement>,
    }

    pub struct Expression {
        id: Identifier,
    }

    pub struct Identifier {
        #[adze::leaf(pattern = r"[a-z]+")]
        name: String,
    }

    #[adze::extra]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _whitespace: (),
    }
}

#[cfg(test)]
mod tests {
    use super::grammar;

    #[test]
    fn test_dangling_else_ambiguity() {
        let input = "if a then if b then c else d";
        assert!(matches!(
            grammar::parse(input).unwrap(),
            grammar::Statement::If(_)
        ));
    }

    #[test]
    fn test_simple_if() {
        assert!(matches!(
            grammar::parse("if x then y").unwrap(),
            grammar::Statement::If(_)
        ));
    }

    #[test]
    fn test_nested_if_without_else() {
        assert!(matches!(
            grammar::parse("if a then if b then c").unwrap(),
            grammar::Statement::If(_)
        ));
    }
}
