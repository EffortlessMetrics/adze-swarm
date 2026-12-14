// Comprehensive example showcasing adze capabilities

#[adze::grammar("mini_lang")]
pub mod grammar {
    /// The root of our mini language
    #[adze::language]
    pub struct Program {
        #[adze::repeat]
        pub items: Vec<Item>,
    }

    /// Top-level items in the program
    pub enum Item {
        Function(Function),
        Struct(Struct),
        Variable(Variable),
    }

    /// Function definition
    pub struct Function {
        #[adze::leaf(text = "fn")]
        _fn: (),
        pub name: Identifier,
        pub params: Parameters,
        pub return_type: Option<ReturnType>,
        pub body: Block,
    }

    /// Function parameters
    pub struct Parameters {
        #[adze::leaf(text = "(")]
        _open: (),
        #[adze::repeat]
        pub params: Vec<Parameter>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    /// A single parameter
    pub struct Parameter {
        pub name: Identifier,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub type_annotation: Type,
    }

    /// Return type annotation
    pub struct ReturnType {
        #[adze::leaf(text = "->")]
        _arrow: (),
        pub type_annotation: Type,
    }

    /// Struct definition
    pub struct Struct {
        #[adze::leaf(text = "struct")]
        _struct: (),
        pub name: Identifier,
        #[adze::leaf(text = "{")]
        _open: (),
        #[adze::repeat]
        pub fields: Vec<Field>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    /// Struct field
    pub struct Field {
        pub name: Identifier,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub type_annotation: Type,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    /// Variable declaration
    pub struct Variable {
        pub kind: VarKind,
        pub name: Identifier,
        pub type_annotation: Option<TypeAnnotation>,
        #[adze::leaf(text = "=")]
        _equals: (),
        pub value: Expression,
        #[adze::leaf(text = ";")]
        _semicolon: (),
    }

    /// Variable kind (let or const)
    pub enum VarKind {
        Let(LetKeyword),
        Const(ConstKeyword),
    }

    pub struct LetKeyword {
        #[adze::leaf(text = "let")]
        _let: (),
    }

    pub struct ConstKeyword {
        #[adze::leaf(text = "const")]
        _const: (),
    }

    /// Optional type annotation
    pub struct TypeAnnotation {
        #[adze::leaf(text = ":")]
        _colon: (),
        pub type_expr: Type,
    }

    /// Type expressions
    pub enum Type {
        Named(NamedType),
        Array(ArrayType),
        Optional(OptionalType),
    }

    pub struct NamedType {
        pub name: Identifier,
    }

    pub struct ArrayType {
        #[adze::leaf(text = "[")]
        _open: (),
        pub element: Box<Type>,
        #[adze::leaf(text = "]")]
        _close: (),
    }

    pub struct OptionalType {
        pub inner: Box<Type>,
        #[adze::leaf(text = "?")]
        _question: (),
    }

    /// Block of statements
    pub struct Block {
        #[adze::leaf(text = "{")]
        _open: (),
        #[adze::repeat]
        pub statements: Vec<Statement>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    /// Statements
    pub enum Statement {
        Expression(ExpressionStatement),
        Return(ReturnStatement),
        If(IfStatement),
        While(WhileStatement),
        Assignment(AssignmentStatement),
        LocalVariable(Variable),
    }

    pub struct ExpressionStatement {
        pub expression: Expression,
        #[adze::leaf(text = ";")]
        _semicolon: (),
    }

    pub struct ReturnStatement {
        #[adze::leaf(text = "return")]
        _return: (),
        pub value: Option<Expression>,
        #[adze::leaf(text = ";")]
        _semicolon: (),
    }

    pub struct IfStatement {
        #[adze::leaf(text = "if")]
        _if: (),
        pub condition: Expression,
        pub then_block: Block,
        pub else_clause: Option<ElseClause>,
    }

    pub struct ElseClause {
        #[adze::leaf(text = "else")]
        _else: (),
        pub block: Block,
    }

    pub struct WhileStatement {
        #[adze::leaf(text = "while")]
        _while: (),
        pub condition: Expression,
        pub body: Block,
    }

    pub struct AssignmentStatement {
        pub target: Expression,
        #[adze::leaf(text = "=")]
        _equals: (),
        pub value: Expression,
        #[adze::leaf(text = ";")]
        _semicolon: (),
    }

    /// Expressions
    pub enum Expression {
        Binary(Box<BinaryExpression>),
        Unary(Box<UnaryExpression>),
        Call(Box<CallExpression>),
        Access(Box<AccessExpression>),
        Index(Box<IndexExpression>),
        Primary(PrimaryExpression),
    }

    pub struct BinaryExpression {
        pub left: Expression,
        pub operator: BinaryOperator,
        pub right: Expression,
    }

    pub enum BinaryOperator {
        // Arithmetic
        Add(AddOp),
        Subtract(SubOp),
        Multiply(MulOp),
        Divide(DivOp),
        // Comparison
        Equal(EqOp),
        NotEqual(NeOp),
        Less(LtOp),
        Greater(GtOp),
        // Logical
        And(AndOp),
        Or(OrOp),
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

    pub struct AndOp {
        #[adze::leaf(text = "&&")]
        _op: (),
    }

    pub struct OrOp {
        #[adze::leaf(text = "||")]
        _op: (),
    }

    pub struct UnaryExpression {
        pub operator: UnaryOperator,
        pub operand: Expression,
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
        pub function: Expression,
        #[adze::leaf(text = "(")]
        _open: (),
        #[adze::repeat]
        pub arguments: Vec<Expression>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub struct AccessExpression {
        pub object: Expression,
        #[adze::leaf(text = ".")]
        _dot: (),
        pub field: Identifier,
    }

    pub struct IndexExpression {
        pub object: Expression,
        #[adze::leaf(text = "[")]
        _open: (),
        pub index: Expression,
        #[adze::leaf(text = "]")]
        _close: (),
    }

    pub enum PrimaryExpression {
        Identifier(Identifier),
        Number(Number),
        String(StringLiteral),
        Boolean(Boolean),
        Array(ArrayLiteral),
    }

    pub struct Identifier {
        #[adze::leaf(pattern = r"[a-zA-Z_][a-zA-Z0-9_]*")]
        pub name: String,
    }

    pub struct Number {
        #[adze::leaf(pattern = r"\d+(?:\.\d+)?", transform = |s| s.parse::<f64>().unwrap())]
        pub value: f64,
    }

    pub struct StringLiteral {
        #[adze::leaf(pattern = r#""([^"\\]|\\.)*""#, transform = |s| s[1..s.len()-1].to_string())]
        pub value: String,
    }

    pub enum Boolean {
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

    pub struct ArrayLiteral {
        #[adze::leaf(text = "[")]
        _open: (),
        #[adze::repeat]
        pub elements: Vec<Expression>,
        #[adze::leaf(text = "]")]
        _close: (),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_grammar_compiles() {
        // The fact that this compiles means our grammar is valid
        assert!(true);
    }
}
