//! Advisory JavaScript fixture. See the crate README for its tested subset.

#![allow(
    clippy::manual_non_exhaustive,
    reason = "grammar enum shape is intentionally kept compatible with generated parser metadata"
)]

#[adze::grammar("javascript")]
pub mod grammar {
    #[adze::language]
    pub struct Program {
        #[adze::repeat(non_empty = true)]
        pub statements: Vec<Statement>,
    }

    pub enum Statement {
        Expression(ExpressionStatement),
        Variable(VariableDeclaration),
        Assignment(AssignmentStatement),
        Function(FunctionDeclaration),
        Return(ReturnStatement),
        If(IfStatement),
        Block(BlockStatement),
        Empty(EmptyStatement),
    }

    pub struct ExpressionStatement {
        pub expression: Expression,
        #[adze::leaf(text = ";")]
        _semicolon: (),
    }

    pub struct Semicolon {
        #[adze::leaf(text = ";")]
        _semi: (),
    }

    pub struct VariableDeclaration {
        pub kind: VarKind,
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub declarations: Vec<VariableDeclarator>,
        #[adze::leaf(text = ";")]
        _semicolon: (),
    }

    pub enum VarKind {
        Var(VarKeyword),
        Let(LetKeyword),
        Const(ConstKeyword),
    }

    pub struct VarKeyword {
        #[adze::leaf(text = "var")]
        _var: (),
    }

    pub struct LetKeyword {
        #[adze::leaf(text = "let")]
        _let: (),
    }

    pub struct ConstKeyword {
        #[adze::leaf(text = "const")]
        _const: (),
    }

    pub struct VariableDeclarator {
        pub id: Identifier,
        pub init: Option<VariableInit>,
    }

    pub struct VariableInit {
        #[adze::leaf(text = "=")]
        _equals: (),
        pub expression: Expression,
    }

    pub struct FunctionDeclaration {
        #[adze::leaf(text = "function")]
        _function: (),
        pub name: Identifier,
        pub parameters: FormalParameters,
        pub body: BlockStatement,
    }

    pub struct FormalParameters {
        #[adze::leaf(text = "(")]
        _open: (),
        #[adze::repeat]
        pub params: Vec<FormalParameter>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub struct FormalParameter {
        pub name: Identifier,
    }

    pub struct Comma {
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub struct ReturnStatement {
        #[adze::leaf(text = "return")]
        _return: (),
        pub expression: Option<Expression>,
        #[adze::leaf(text = ";")]
        _semicolon: (),
    }

    pub struct IfStatement {
        #[adze::leaf(text = "if")]
        _if: (),
        #[adze::leaf(text = "(")]
        _open: (),
        pub condition: Expression,
        #[adze::leaf(text = ")")]
        _close: (),
        pub then_statement: Box<Statement>,
        pub else_clause: Option<ElseClause>,
    }

    pub struct ElseClause {
        #[adze::leaf(text = "else")]
        _else: (),
        pub statement: Box<Statement>,
    }

    pub struct BlockStatement {
        #[adze::leaf(text = "{")]
        _open: (),
        #[adze::repeat]
        pub statements: Vec<Statement>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    pub struct EmptyStatement {
        #[adze::leaf(text = ";")]
        _semicolon: (),
    }

    pub enum Expression {
        Binary(Box<BinaryExpression>),
        Unary(Box<UnaryExpression>),
        Call(Box<CallExpression>),
        Member(Box<MemberExpression>),
        Primary(PrimaryExpression),
    }

    // Limit assignment to whole statements and right-associative chains.
    // A binary expression cannot be an unparenthesized assignment target.
    pub struct AssignmentStatement {
        pub assignment: AssignmentExpression,
        #[adze::leaf(text = ";")]
        _semicolon: (),
    }

    pub struct AssignmentExpression {
        pub left: Identifier,
        #[adze::leaf(text = "=")]
        _equals: (),
        pub right: AssignmentValue,
    }

    pub enum AssignmentValue {
        Assignment(Box<AssignmentExpression>),
        Expression(Expression),
    }

    pub struct BinaryExpression {
        pub left: Expression,
        pub operator: BinaryOperator,
        pub right: Expression,
    }

    pub enum BinaryOperator {
        Add(AddOp),
        Subtract(SubOp),
        Multiply(MulOp),
        Divide(DivOp),
        Equal(EqOp),
        NotEqual(NeOp),
        Less(LtOp),
        Greater(GtOp),
    }

    pub struct AddOp {
        #[adze::leaf(text = "+")]
        _op: (),
    }

    pub struct SubOp {
        #[adze::leaf(text = "-")]
        _op: (),
    }

    pub struct MulOp {
        #[adze::leaf(text = "*")]
        _op: (),
    }

    pub struct DivOp {
        #[adze::leaf(text = "/")]
        _op: (),
    }

    pub struct EqOp {
        #[adze::leaf(text = "==")]
        _op: (),
    }

    pub struct NeOp {
        #[adze::leaf(text = "!=")]
        _op: (),
    }

    pub struct LtOp {
        #[adze::leaf(text = "<")]
        _op: (),
    }

    pub struct GtOp {
        #[adze::leaf(text = ">")]
        _op: (),
    }

    pub struct UnaryExpression {
        pub operator: UnaryOperator,
        pub argument: Expression,
    }

    pub enum UnaryOperator {
        Not(NotOp),
        Minus(MinusOp),
    }

    pub struct NotOp {
        #[adze::leaf(text = "!")]
        _op: (),
    }

    pub struct MinusOp {
        #[adze::leaf(text = "-")]
        _op: (),
    }

    pub struct CallExpression {
        pub callee: Expression,
        pub arguments: Arguments,
    }

    pub struct Arguments {
        #[adze::leaf(text = "(")]
        _open: (),
        #[adze::repeat]
        pub args: Vec<Argument>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub struct Argument {
        pub expression: Expression,
    }

    pub struct MemberExpression {
        pub object: Expression,
        pub property: MemberProperty,
    }

    pub enum MemberProperty {
        Dot(DotProperty),
        Bracket(BracketProperty),
    }

    pub struct DotProperty {
        #[adze::leaf(text = ".")]
        _dot: (),
        pub property: Identifier,
    }

    pub struct BracketProperty {
        #[adze::leaf(text = "[")]
        _open: (),
        pub property: Expression,
        #[adze::leaf(text = "]")]
        _close: (),
    }

    pub enum PrimaryExpression {
        Identifier(Identifier),
        Literal(Literal),
        Parenthesized(ParenthesizedExpression),
    }

    pub struct Identifier {
        #[adze::leaf(pattern = r"[a-zA-Z_$][a-zA-Z0-9_$]*")]
        pub name: String,
    }

    pub enum Literal {
        String(StringLiteral),
        Number(NumberLiteral),
        Boolean(BooleanLiteral),
        Null(NullLiteral),
    }

    pub enum StringLiteral {
        SingleQuoted(SingleQuotedString),
        DoubleQuoted(DoubleQuotedString),
    }

    pub struct SingleQuotedString {
        #[adze::leaf(pattern = r"'([^'\\]|\\.)*'")]
        pub value: String,
    }

    pub struct DoubleQuotedString {
        #[adze::leaf(pattern = r#""([^"\\]|\\.)*""#)]
        pub value: String,
    }

    pub struct NumberLiteral {
        #[adze::leaf(pattern = r"(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?")]
        pub value: String,
    }

    pub enum BooleanLiteral {
        True(TrueLiteral),
        False(FalseLiteral),
    }

    pub struct TrueLiteral {
        #[adze::leaf(text = "true")]
        _true: (),
    }

    pub struct FalseLiteral {
        #[adze::leaf(text = "false")]
        _false: (),
    }

    pub struct NullLiteral {
        #[adze::leaf(text = "null")]
        _null: (),
    }

    pub struct ParenthesizedExpression {
        #[adze::leaf(text = "(")]
        _open: (),
        pub expression: Box<Expression>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _whitespace: (),
    }
}

#[cfg(test)]
mod tests;
