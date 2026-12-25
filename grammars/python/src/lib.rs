//! Advisory Python subset for Adze. The standalone profile enables GLR.
//! The examples do not implement general Python indentation.

#![allow(
    clippy::manual_non_exhaustive,
    reason = "grammar enum shape is intentionally kept compatible with generated parser metadata"
)]

pub mod scanner;

// Include the generated parser
pub mod grammar_python {
    include!(concat!(env!("OUT_DIR"), "/grammar_python/parser_python.rs"));
}

/// Return the selected syntax tree without converting Python values.
///
/// The generated identity chooses the same engine as the grammar's typed
/// and document entry points. Syntax failures carry the first native
/// [`adze::errors::ParseError`] through the existing boxed error return.
/// Streaming GLR skips whitespace extras, so the raw root may exclude
/// leading and trailing spaces. LR keeps those extras as nodes. For the
/// whole input use [`grammar::parse_document`] and `source_bytes()`.
pub fn parse(source: &str) -> Result<adze::pure_parser::ParsedNode, Box<dyn std::error::Error>> {
    use adze::pure_parser::ParsedNode;

    // Keep the selected engine's delimiters and any retained extras.
    // Projecting a Rust vector from the document would first flatten its
    // separators. ParsedNode::clone and drop use explicit work stacks.
    struct Syntax(Option<ParsedNode>);
    impl adze::Extract<Syntax> for Syntax {
        type LeafFn = ();
        fn extract(node: Option<&ParsedNode>, _: &[u8], _: usize, _: Option<&()>) -> Self {
            Self(node.cloned())
        }
    }
    let Syntax(root) = adze::__private::parse_with_identity::<Syntax>(
        source,
        get_language(),
        Some(&grammar_python::START_IDENTITY),
    )
    .map_err(|errors| -> Box<dyn std::error::Error> {
        match errors.into_iter().next() {
            Some(error) => Box::new(error),
            None => "Python parser returned no syntax or diagnostic".into(),
        }
    })?;
    let root = root.ok_or("Python parser returned no root")?;

    // The grammar permits an absent newline for the final statement at
    // EOF. Check its source boundary here, including when the next item is
    // a compound statement. Report the missing byte before any separator.
    let mut pending = vec![&root];
    while let Some(node) = pending.pop() {
        if node.kind() == "SimpleStatement" {
            // LR can attach the separator to this statement while GLR
            // leaves it in the gap. Locate the same source boundary in both.
            let (before, after) = source
                .split_at_checked(node.end_byte())
                .ok_or("Invalid Python statement range")?;
            // The grammar's single ASCII whitespace matcher includes
            // vertical tab and form feed. Only LF ends a statement.
            let separator = [' ', '\t', '\r', '\x0b', '\x0c'];
            let before = before.trim_end_matches(separator);
            let after = after.trim_start_matches(separator);
            if !after.is_empty() && !after.starts_with('\n') && !before.ends_with('\n') {
                let at = before.len();
                return Err(Box::new(adze::errors::ParseError {
                    reason: adze::errors::ParseErrorReason::MissingToken("newline".into()),
                    start: at,
                    end: at,
                    expected: vec!["newline".into()],
                }));
            }
        }
        pending.extend(node.children().iter().rev());
    }
    Ok(root)
}

// Function to register the scanner - call this from build.rs or when loading the grammar
pub fn register_scanner() {
    adze::scanner_registry::register_rust_scanner::<scanner::PythonScanner>("python");
}

// Expose the generated LANGUAGE struct for external use (e.g., benchmarks)
pub fn get_language() -> &'static adze::pure_parser::TSLanguage {
    &grammar_python::LANGUAGE
}

#[adze::grammar("python")]
pub mod grammar {
    // External scanner tokens for Python's indentation
    #[adze::external]
    pub struct Newline;

    #[adze::external]
    pub struct Indent;

    #[adze::external]
    pub struct Dedent;

    #[adze::external]
    pub struct StringStart;

    #[adze::external]
    pub struct StringContent;

    #[adze::external]
    pub struct StringEnd;

    #[adze::external]
    pub struct Comment;

    #[adze::external]
    pub struct LineJoining;

    #[adze::external]
    pub struct ErrorSentinel;

    #[adze::language]
    pub struct Module {
        // Allow empty modules - this is crucial for GLR compatibility
        // Empty Python files are valid and should parse successfully
        #[adze::repeat]
        pub statements: Vec<Statement>,
    }

    // An exact keyword and the XID pattern can match the same bytes.
    // Declare these leaves before the first use of Identifier so they win
    // that tie. Longer names such as Trueish still win by length.
    pub struct TrueLiteral {
        #[adze::leaf(text = "True")]
        _true: (),
    }

    pub struct FalseLiteral {
        #[adze::leaf(text = "False")]
        _false: (),
    }

    pub struct NoneLiteral {
        #[adze::leaf(text = "None")]
        _none: (),
    }

    pub enum Statement {
        Simple(SimpleStatement),
        Compound(CompoundStatement),
    }

    pub struct SimpleStatement {
        pub statement: SimpleStmt,
        // Optional so a final statement at EOF without a trailing
        // newline (`pass`, `x = 1`) still terminates the statement.
        #[adze::leaf(pattern = r"\n")]
        _newline: Option<String>,
    }

    pub enum SimpleStmt {
        Expression(ExpressionStatement),
        Assignment(Assignment),
        Return(ReturnStatement),
        Pass(PassStatement),
        Break(BreakStatement),
        Continue(ContinueStatement),
        Import(ImportStatement),
    }

    pub enum CompoundStatement {
        Function(FunctionDefinition),
        Class(ClassDefinition),
        If(IfStatement),
        While(WhileStatement),
        For(ForStatement),
    }

    pub struct ExpressionStatement {
        pub expression: Expression,
    }

    pub struct Assignment {
        pub target: Expression,
        #[adze::leaf(text = "=")]
        _equals: (),
        pub value: Expression,
    }

    pub struct ReturnStatement {
        #[adze::leaf(text = "return")]
        _return: (),
        pub value: Option<Expression>,
    }

    pub struct PassStatement {
        #[adze::leaf(text = "pass")]
        _pass: (),
    }

    pub struct BreakStatement {
        #[adze::leaf(text = "break")]
        _break: (),
    }

    pub struct ContinueStatement {
        #[adze::leaf(text = "continue")]
        _continue: (),
    }

    pub struct ImportStatement {
        #[adze::leaf(text = "import")]
        _import: (),
        pub module: DottedName,
    }

    pub enum DottedName {
        // Single identifier like "os"
        Single(Identifier),
        // Dotted name like "os.path"
        Dotted {
            first: Identifier,
            #[adze::repeat(non_empty = true)]
            rest: Vec<DottedNamePart>,
        },
    }

    pub struct DottedNamePart {
        #[adze::leaf(text = ".")]
        _dot: (),
        pub name: Identifier,
    }

    pub struct FunctionDefinition {
        #[adze::leaf(text = "def")]
        _def: (),
        pub name: Identifier,
        pub parameters: Parameters,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub body: Suite,
    }

    pub struct Parameters {
        #[adze::leaf(text = "(")]
        _open: (),
        // Option supplies absence. Every present whitespace token consumes input.
        #[adze::leaf(pattern = r"\s+")]
        _ws1: Option<()>,
        #[adze::repeat]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub params: Vec<Parameter>,
        #[adze::leaf(pattern = r"\s+")]
        _ws2: Option<()>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub struct Parameter {
        pub name: Identifier,
    }

    #[adze::prec_left(1)]
    pub struct Block {
        #[adze::repeat(non_empty = true)]
        pub statements: Vec<Statement>,
    }

    /// Suite after `:` in a compound statement (CPython `suite`).
    /// `Block` is the newline-led form; `Inline` is simple statements
    /// on the same line, separated by `;` and ended by a newline.
    pub enum Suite {
        Inline(InlineSuite),
        Block(BlockSuite),
    }

    pub struct InlineSuite {
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = ";")] ())]
        pub statements: Vec<SimpleStmt>,
        // CPython `simple_stmt` permits one trailing `;` before NEWLINE.
        #[adze::leaf(text = ";")]
        pub _trailing_semicolon: Option<()>,
        #[adze::leaf(pattern = r"\n")]
        _newline: String,
    }

    pub struct BlockSuite {
        #[adze::leaf(pattern = r"\n")]
        _newline: String,
        pub body: Block,
    }

    pub struct ClassDefinition {
        #[adze::leaf(text = "class")]
        _class: (),
        pub name: Identifier,
        pub bases: Option<ClassBases>,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub body: Suite,
    }

    pub struct ClassBases {
        #[adze::leaf(text = "(")]
        _open: (),
        #[adze::leaf(pattern = r"\s+")]
        _ws1: Option<()>,
        #[adze::repeat]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub bases: Vec<Expression>,
        #[adze::leaf(pattern = r"\s+")]
        _ws2: Option<()>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub struct IfStatement {
        #[adze::leaf(text = "if")]
        _if: (),
        pub condition: Expression,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub body: Suite,
        pub else_clause: Option<ElseClause>,
    }

    pub struct ElseClause {
        #[adze::leaf(text = "else")]
        _else: (),
        #[adze::leaf(text = ":")]
        _colon: (),
        pub body: Suite,
    }

    pub struct WhileStatement {
        #[adze::leaf(text = "while")]
        _while: (),
        pub condition: Expression,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub body: Suite,
    }

    pub struct ForStatement {
        #[adze::leaf(text = "for")]
        _for: (),
        pub target: Identifier,
        #[adze::leaf(text = "in")]
        _in: (),
        pub iter: Expression,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub body: Suite,
    }

    pub enum Expression {
        #[adze::prec_left(2)]
        Binary(Box<BinaryExpression>),
        #[adze::prec(1)]
        Unary(Box<UnaryExpression>),
        #[adze::prec(10)]
        Call(Box<CallExpression>),
        #[adze::prec(10)]
        Attribute(Box<AttributeExpression>),
        #[adze::prec(10)]
        Subscript(Box<SubscriptExpression>),
        Primary(PrimaryExpression),
    }

    #[adze::prec_left(2)]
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
        Modulo(ModOp),
        Power(PowerOp),
        Equal(EqOp),
        NotEqual(NeOp),
        Less(LtOp),
        Greater(GtOp),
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

    pub struct ModOp {
        #[adze::leaf(text = "%")]
        _op: (),
    }

    pub struct PowerOp {
        #[adze::leaf(text = "**")]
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
        #[adze::leaf(text = "and")]
        _op: (),
    }

    pub struct OrOp {
        #[adze::leaf(text = "or")]
        _op: (),
    }

    #[adze::prec(1)]
    pub struct UnaryExpression {
        pub operator: UnaryOperator,
        pub operand: Expression,
    }

    pub enum UnaryOperator {
        Not(NotOp),
        Minus(MinusOp),
    }

    pub struct NotOp {
        #[adze::leaf(text = "not")]
        _op: (),
    }

    pub struct MinusOp {
        #[adze::leaf(text = "-")]
        _op: (),
    }

    #[adze::prec(10)]
    pub struct CallExpression {
        pub function: Expression,
        pub arguments: Arguments,
    }

    pub struct Arguments {
        #[adze::leaf(text = "(")]
        _open: (),
        #[adze::leaf(pattern = r"\s+")]
        _ws1: Option<()>,
        #[adze::repeat]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub args: Vec<Expression>,
        #[adze::leaf(pattern = r"\s+")]
        _ws2: Option<()>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    #[adze::prec(10)]
    pub struct AttributeExpression {
        pub value: Expression,
        #[adze::leaf(text = ".")]
        _dot: (),
        pub attr: Identifier,
    }

    pub struct SubscriptExpression {
        pub value: Expression,
        #[adze::leaf(text = "[")]
        _open: (),
        pub index: Expression,
        #[adze::leaf(text = "]")]
        _close: (),
    }

    pub enum PrimaryExpression {
        Identifier(Identifier),
        Literal(Literal),
        List(ListExpression),
        Tuple(TupleExpression),
        Dict(DictExpression),
    }

    pub struct Identifier {
        #[adze::leaf(pattern = r"[\p{XID_Start}_][\p{XID_Continue}_]*")]
        pub name: String,
    }

    pub enum Literal {
        String(StringLiteral),
        Number(NumberLiteral),
        Boolean(BooleanLiteral),
        None(NoneLiteral),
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

    pub struct ListExpression {
        #[adze::leaf(text = "[")]
        _open: (),
        #[adze::leaf(pattern = r"\s+")]
        _ws1: Option<()>,
        #[adze::repeat]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub elements: Vec<Expression>,
        #[adze::leaf(pattern = r"\s+")]
        _ws2: Option<()>,
        #[adze::leaf(text = "]")]
        _close: (),
    }

    pub struct TupleExpression {
        #[adze::leaf(text = "(")]
        _open: (),
        #[adze::leaf(pattern = r"\s+")]
        _ws1: Option<()>,
        #[adze::repeat]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub elements: Vec<Expression>,
        #[adze::leaf(pattern = r"\s+")]
        _ws2: Option<()>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub struct DictExpression {
        #[adze::leaf(text = "{")]
        _open: (),
        #[adze::leaf(pattern = r"\s+")]
        _ws1: Option<()>,
        #[adze::repeat]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub items: Vec<DictItem>,
        #[adze::leaf(pattern = r"\s+")]
        _ws2: Option<()>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    pub struct DictItem {
        pub key: Expression,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub value: Expression,
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _whitespace: (),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_simple_program() {
        use super::grammar::{self, Expression, Literal, PrimaryExpression, SimpleStmt, Statement};

        let source = "π = 3.14\n";
        let direct = grammar::parse(source).unwrap();
        let document = grammar::parse_document(source).unwrap();
        for module in [direct, document.ast::<grammar::Module>().unwrap()] {
            let [Statement::Simple(simple)] = module.statements.as_slice() else {
                panic!("expected one simple statement");
            };
            let SimpleStmt::Assignment(assignment) = &simple.statement else {
                panic!("expected an assignment");
            };
            let Expression::Primary(PrimaryExpression::Identifier(target)) = &assignment.target
            else {
                panic!("expected an identifier");
            };
            let Expression::Primary(PrimaryExpression::Literal(Literal::Number(value))) =
                &assignment.value
            else {
                panic!("expected a number");
            };
            assert_eq!(target.name, "π");
            assert_eq!(value.value, "3.14");
        }
    }
}
