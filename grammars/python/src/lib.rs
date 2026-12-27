//! Advisory Python grammar. See the crate README for the tested syntax and
//! for the forms that it does not parse.
//!
//! Every parse table cell has one action, so each input has one reading and
//! both the LR and the GLR engine select the same tree. Line structure comes
//! from [`scanner::PythonScanner`], which the grammar module names.

#![allow(
    clippy::large_enum_variant,
    clippy::manual_non_exhaustive,
    reason = "nodes hold their children directly, and private unit fields are the tokens of the grammar"
)]

pub mod scanner;

// Include the generated parser
pub mod grammar_python {
    use crate::scanner::PythonScanner as Scanner;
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
    root.ok_or_else(|| "Python parser returned no root".into())
}

// Expose the generated LANGUAGE struct for external use (e.g., benchmarks)
pub fn get_language() -> &'static adze::pure_parser::TSLanguage {
    &grammar_python::LANGUAGE
}

#[adze::grammar("python")]
pub mod grammar {
    // Tokens from `scanner::PythonScanner`, in the order of its slots.

    /// The end of a logical line. It is empty at the end of the file.
    #[adze::external]
    pub struct Newline;

    #[adze::external]
    pub struct Indent;

    #[adze::external]
    pub struct Dedent;

    /// `match` where it starts a statement, not where it is a name.
    #[adze::external]
    pub struct MatchKeyword;

    /// `with` in front of a list of items in parentheses.
    #[adze::external]
    pub struct WithParenthesesKeyword;

    /// `type` where it starts an alias, not where it is a name.
    #[adze::external]
    pub struct TypeKeyword;

    /// The prefix and opening quote of an f-string or t-string.
    #[adze::external]
    pub struct FStringStart;

    #[adze::external]
    pub struct FStringText;

    #[adze::external]
    pub struct FStringSpecText;

    #[adze::external]
    pub struct FStringEnd;

    /// A line whose indentation fits no open block.
    #[adze::external]
    pub struct UnexpectedIndentation;

    /// The scanner never returns this token.
    #[adze::external]
    pub struct ConsistentIndentation;

    #[adze::external_scanner]
    type Scanner = crate::scanner::PythonScanner;

    #[adze::language]
    pub struct Module {
        #[adze::repeat]
        pub statements: Vec<Statement>,
    }

    // ---- Statements ----

    pub enum Statement {
        Simple(SimpleLine),
        If(IfStatement),
        While(WhileStatement),
        For(ForStatement),
        Try(TryStatement),
        With(WithStatement),
        Match(MatchStatement),
        Function(FunctionDefinition),
        Class(ClassDefinition),
        Decorated(DecoratedDefinition),
        AsyncFunction(AsyncFunction),
        AsyncFor(AsyncFor),
        AsyncWith(AsyncWith),
        /// Never in a tree. It turns wrong indentation into a syntax error.
        Misindented(Misindented),
    }

    pub struct Misindented {
        pub marker: UnexpectedIndentation,
        pub expected: ConsistentIndentation,
    }

    /// One line of simple statements separated by `;`.
    pub struct SimpleLine {
        pub statements: SimpleStatements,
        pub newline: Newline,
    }

    /// Statements in order. A trailing `;` is allowed.
    pub enum SimpleStatements {
        Items {
            #[adze::repeat(non_empty = true)]
            items: Vec<SimpleStatementItem>,
            last: Option<SimpleStatement>,
        },
        Only(SimpleStatement),
    }

    pub struct SimpleStatementItem {
        pub statement: SimpleStatement,
        #[adze::leaf(text = ";")]
        _semicolon: (),
    }

    pub enum SimpleStatement {
        Expression(ExpressionValue),
        Assignment(Assignment),
        Annotated(AnnotatedAssignment),
        Augmented(AugmentedAssignment),
        Return(ReturnStatement),
        Raise(RaiseStatement),
        Pass(PassStatement),
        Break(BreakStatement),
        Continue(ContinueStatement),
        Delete(DeleteStatement),
        Global(GlobalStatement),
        Nonlocal(NonlocalStatement),
        Assert(AssertStatement),
        Import(ImportStatement),
        ImportFrom(ImportFromStatement),
        TypeAlias(TypeAlias),
    }

    /// Anything that can stand alone on a line or follow `=`.
    pub enum ExpressionValue {
        List(ExpressionList),
        Yield(YieldExpression),
    }

    /// `a = b = value`. The targets are in source order.
    pub struct Assignment {
        #[adze::repeat(non_empty = true)]
        pub targets: Vec<AssignmentTarget>,
        pub value: ExpressionValue,
    }

    pub struct AssignmentTarget {
        pub target: ExpressionList,
        #[adze::leaf(text = "=")]
        _equals: (),
    }

    pub struct AnnotatedAssignment {
        pub target: ExpressionList,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub annotation: Expression,
        pub value: Option<AnnotatedValue>,
    }

    pub struct AnnotatedValue {
        #[adze::leaf(text = "=")]
        _equals: (),
        pub value: ExpressionValue,
    }

    pub struct AugmentedAssignment {
        pub target: ExpressionList,
        pub operator: AugmentedOperator,
        pub value: ExpressionValue,
    }

    pub enum AugmentedOperator {
        #[adze::leaf(text = "+=")]
        Add,
        #[adze::leaf(text = "-=")]
        Subtract,
        #[adze::leaf(text = "*=")]
        Multiply,
        #[adze::leaf(text = "@=")]
        MatrixMultiply,
        #[adze::leaf(text = "/=")]
        Divide,
        #[adze::leaf(text = "//=")]
        FloorDivide,
        #[adze::leaf(text = "%=")]
        Modulo,
        #[adze::leaf(text = "**=")]
        Power,
        #[adze::leaf(text = "<<=")]
        LeftShift,
        #[adze::leaf(text = ">>=")]
        RightShift,
        #[adze::leaf(text = "&=")]
        BitAnd,
        #[adze::leaf(text = "^=")]
        BitXor,
        #[adze::leaf(text = "|=")]
        BitOr,
    }

    pub struct ReturnStatement {
        #[adze::leaf(text = "return")]
        _return: (),
        pub value: Option<ExpressionList>,
    }

    pub struct RaiseStatement {
        #[adze::leaf(text = "raise")]
        _raise: (),
        pub exception: Option<RaisedException>,
    }

    pub struct RaisedException {
        pub value: Expression,
        pub cause: Option<RaiseCause>,
    }

    pub struct RaiseCause {
        #[adze::leaf(text = "from")]
        _from: (),
        pub value: Expression,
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

    pub struct DeleteStatement {
        #[adze::leaf(text = "del")]
        _del: (),
        pub targets: TargetList,
    }

    pub struct GlobalStatement {
        #[adze::leaf(text = "global")]
        _global: (),
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub names: Vec<Identifier>,
    }

    pub struct NonlocalStatement {
        #[adze::leaf(text = "nonlocal")]
        _nonlocal: (),
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub names: Vec<Identifier>,
    }

    pub struct AssertStatement {
        #[adze::leaf(text = "assert")]
        _assert: (),
        pub test: Expression,
        pub message: Option<AssertMessage>,
    }

    pub struct AssertMessage {
        #[adze::leaf(text = ",")]
        _comma: (),
        pub value: Expression,
    }

    pub struct ImportStatement {
        #[adze::leaf(text = "import")]
        _import: (),
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub modules: Vec<ImportedModule>,
    }

    pub struct ImportedModule {
        pub name: DottedName,
        pub alias: Option<ImportAlias>,
    }

    pub struct ImportAlias {
        #[adze::leaf(text = "as")]
        _as: (),
        pub name: Identifier,
    }

    pub struct DottedName {
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = ".")] ())]
        pub parts: Vec<Identifier>,
    }

    pub struct ImportFromStatement {
        #[adze::leaf(text = "from")]
        _from: (),
        pub module: ImportSource,
        #[adze::leaf(text = "import")]
        _import: (),
        pub names: ImportedNames,
    }

    pub enum ImportSource {
        Absolute(DottedName),
        Relative(RelativeModule),
    }

    pub struct RelativeModule {
        #[adze::repeat(non_empty = true)]
        pub dots: Vec<ImportDots>,
        pub name: Option<DottedName>,
    }

    pub enum ImportDots {
        #[adze::leaf(text = ".")]
        One,
        #[adze::leaf(text = "...")]
        Three,
    }

    pub enum ImportedNames {
        All(ImportAll),
        Names(ImportedNameList),
        Parenthesized(ParenthesizedImports),
    }

    pub struct ImportAll {
        #[adze::leaf(text = "*")]
        _star: (),
    }

    pub struct ImportedNameList {
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub names: Vec<ImportedName>,
    }

    pub struct ParenthesizedImports {
        #[adze::leaf(text = "(")]
        _open: (),
        pub names: ParenthesizedNames,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    /// Imported names in order. A trailing comma is allowed.
    pub enum ParenthesizedNames {
        Items {
            #[adze::repeat(non_empty = true)]
            items: Vec<ImportedNameItem>,
            last: Option<ImportedName>,
        },
        Only(ImportedName),
    }

    pub struct ImportedNameItem {
        pub name: ImportedName,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub struct ImportedName {
        pub name: Identifier,
        pub alias: Option<ImportAlias>,
    }

    pub struct TypeAlias {
        pub keyword: TypeKeyword,
        pub name: Identifier,
        pub parameters: Option<TypeParameters>,
        #[adze::leaf(text = "=")]
        _equals: (),
        pub value: Expression,
    }

    // ---- Compound statements ----

    /// The body of a compound statement.
    pub enum Block {
        /// Simple statements on the line of the colon.
        Inline(SimpleLine),
        Indented(IndentedBlock),
    }

    pub struct IndentedBlock {
        pub newline: Newline,
        pub indent: Indent,
        #[adze::repeat(non_empty = true)]
        pub statements: Vec<Statement>,
        pub dedent: Dedent,
    }

    pub struct IfStatement {
        #[adze::leaf(text = "if")]
        _if: (),
        pub condition: NamedExpression,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub body: Block,
        #[adze::repeat]
        pub elifs: Vec<ElifClause>,
        pub orelse: Option<ElseClause>,
    }

    pub struct ElifClause {
        #[adze::leaf(text = "elif")]
        _elif: (),
        pub condition: NamedExpression,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub body: Block,
    }

    pub struct ElseClause {
        #[adze::leaf(text = "else")]
        _else: (),
        #[adze::leaf(text = ":")]
        _colon: (),
        pub body: Block,
    }

    pub struct WhileStatement {
        #[adze::leaf(text = "while")]
        _while: (),
        pub condition: NamedExpression,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub body: Block,
        pub orelse: Option<ElseClause>,
    }

    pub struct ForStatement {
        #[adze::leaf(text = "for")]
        _for: (),
        pub target: TargetList,
        #[adze::leaf(text = "in")]
        _in: (),
        pub iterable: ExpressionList,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub body: Block,
        pub orelse: Option<ElseClause>,
    }

    pub struct AsyncFor {
        #[adze::leaf(text = "async")]
        _async: (),
        pub statement: ForStatement,
    }

    pub struct TryStatement {
        #[adze::leaf(text = "try")]
        _try: (),
        #[adze::leaf(text = ":")]
        _colon: (),
        pub body: Block,
        pub tail: TryTail,
    }

    pub enum TryTail {
        Except(ExceptTail),
        Finally(FinallyClause),
    }

    pub struct ExceptTail {
        #[adze::repeat(non_empty = true)]
        pub handlers: Vec<ExceptClause>,
        pub orelse: Option<ElseClause>,
        pub finally: Option<FinallyClause>,
    }

    pub struct ExceptClause {
        #[adze::leaf(text = "except")]
        _except: (),
        pub star: Option<ExceptStar>,
        pub caught: Option<CaughtException>,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub body: Block,
    }

    /// The `*` of `except*`.
    pub struct ExceptStar {
        #[adze::leaf(text = "*")]
        _star: (),
    }

    pub struct CaughtException {
        pub exception: Expression,
        pub alias: Option<ImportAlias>,
    }

    pub struct FinallyClause {
        #[adze::leaf(text = "finally")]
        _finally: (),
        #[adze::leaf(text = ":")]
        _colon: (),
        pub body: Block,
    }

    pub struct WithStatement {
        pub items: WithItems,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub body: Block,
    }

    pub struct AsyncWith {
        #[adze::leaf(text = "async")]
        _async: (),
        pub statement: WithStatement,
    }

    pub enum WithItems {
        Plain(WithItemList),
        Parenthesized(ParenthesizedWith),
    }

    pub struct WithItemList {
        #[adze::leaf(text = "with")]
        _with: (),
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub items: Vec<WithItem>,
    }

    pub enum WithItem {
        Plain(Expression),
        Aliased(AliasedItem),
    }

    pub struct AliasedItem {
        pub context: Expression,
        #[adze::leaf(text = "as")]
        _as: (),
        pub target: Target,
    }

    /// Items inside parentheses, as in `with (open(a) as f, lock):`.
    pub struct ParenthesizedWith {
        pub keyword: WithParenthesesKeyword,
        #[adze::leaf(text = "(")]
        _open: (),
        pub items: ParenthesizedWithItems,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    /// Context managers in order. A trailing comma is allowed.
    pub enum ParenthesizedWithItems {
        Items {
            #[adze::repeat(non_empty = true)]
            items: Vec<ParenthesizedWithItem>,
            last: Option<WithItem>,
        },
        Only(WithItem),
    }

    pub struct ParenthesizedWithItem {
        pub item: WithItem,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub struct DecoratedDefinition {
        #[adze::repeat(non_empty = true)]
        pub decorators: Vec<Decorator>,
        pub definition: Definition,
    }

    pub struct Decorator {
        #[adze::leaf(text = "@")]
        _at: (),
        pub expression: NamedExpression,
        pub newline: Newline,
    }

    pub enum Definition {
        Function(FunctionDefinition),
        AsyncFunction(AsyncFunction),
        Class(ClassDefinition),
    }

    pub struct AsyncFunction {
        #[adze::leaf(text = "async")]
        _async: (),
        pub function: FunctionDefinition,
    }

    pub struct FunctionDefinition {
        #[adze::leaf(text = "def")]
        _def: (),
        pub name: Identifier,
        pub type_parameters: Option<TypeParameters>,
        #[adze::leaf(text = "(")]
        _open: (),
        pub parameters: Option<ParameterList>,
        #[adze::leaf(text = ")")]
        _close: (),
        pub returns: Option<ReturnAnnotation>,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub body: Block,
    }

    pub struct ReturnAnnotation {
        #[adze::leaf(text = "->")]
        _arrow: (),
        pub annotation: Expression,
    }

    /// Parameters in order. A trailing comma is allowed.
    pub enum ParameterList {
        Items {
            #[adze::repeat(non_empty = true)]
            items: Vec<ParameterItem>,
            last: Option<Parameter>,
        },
        Only(Parameter),
    }

    pub struct ParameterItem {
        pub parameter: Parameter,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub enum Parameter {
        Named(NamedParameter),
        Variadic(VariadicParameter),
        Keywords(KeywordsParameter),
        KeywordOnly(KeywordOnlyMarker),
        PositionalOnly(PositionalOnlyMarker),
    }

    pub struct NamedParameter {
        pub name: Identifier,
        pub annotation: Option<Annotation>,
        pub default: Option<DefaultValue>,
    }

    pub struct VariadicParameter {
        #[adze::leaf(text = "*")]
        _star: (),
        pub name: Identifier,
        pub annotation: Option<VariadicAnnotation>,
    }

    /// The annotation can be starred, as in `*args: *Ts`.
    pub struct VariadicAnnotation {
        #[adze::leaf(text = ":")]
        _colon: (),
        pub annotation: Element,
    }

    pub struct KeywordsParameter {
        #[adze::leaf(text = "**")]
        _stars: (),
        pub name: Identifier,
        pub annotation: Option<Annotation>,
    }

    /// A `*` alone. Later parameters are keyword-only.
    pub struct KeywordOnlyMarker {
        #[adze::leaf(text = "*")]
        _star: (),
    }

    /// A `/`. Earlier parameters are positional-only.
    pub struct PositionalOnlyMarker {
        #[adze::leaf(text = "/")]
        _slash: (),
    }

    pub struct Annotation {
        #[adze::leaf(text = ":")]
        _colon: (),
        pub annotation: Expression,
    }

    pub struct DefaultValue {
        #[adze::leaf(text = "=")]
        _equals: (),
        pub value: Expression,
    }

    pub struct ClassDefinition {
        #[adze::leaf(text = "class")]
        _class: (),
        pub name: Identifier,
        pub type_parameters: Option<TypeParameters>,
        pub arguments: Option<Arguments>,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub body: Block,
    }

    pub struct TypeParameters {
        #[adze::leaf(text = "[")]
        _open: (),
        pub list: TypeParameterList,
        #[adze::leaf(text = "]")]
        _close: (),
    }

    /// Type parameters in order. A trailing comma is allowed.
    pub enum TypeParameterList {
        Items {
            #[adze::repeat(non_empty = true)]
            items: Vec<TypeParameterItem>,
            last: Option<TypeParameter>,
        },
        Only(TypeParameter),
    }

    pub struct TypeParameterItem {
        pub parameter: TypeParameter,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub enum TypeParameter {
        Plain(NamedParameter),
        Variadic(VariadicTypeParameter),
        Specification(ParameterSpecification),
    }

    pub struct VariadicTypeParameter {
        #[adze::leaf(text = "*")]
        _star: (),
        pub name: Identifier,
        pub default: Option<VariadicTypeDefault>,
    }

    pub struct VariadicTypeDefault {
        #[adze::leaf(text = "=")]
        _equals: (),
        pub value: Element,
    }

    pub struct ParameterSpecification {
        #[adze::leaf(text = "**")]
        _stars: (),
        pub name: Identifier,
        pub default: Option<DefaultValue>,
    }

    // ---- Pattern matching ----

    pub struct MatchStatement {
        pub keyword: MatchKeyword,
        pub subject: MatchSubject,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub newline: Newline,
        pub indent: Indent,
        #[adze::repeat(non_empty = true)]
        pub cases: Vec<CaseClause>,
        pub dedent: Dedent,
    }

    pub enum MatchSubject {
        Named(NamedExpression),
        Sequence(Sequence),
    }

    pub struct CaseClause {
        #[adze::leaf(text = "case")]
        _case: (),
        pub pattern: PatternList,
        pub guard: Option<CaseGuard>,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub body: Block,
    }

    pub struct CaseGuard {
        #[adze::leaf(text = "if")]
        _if: (),
        pub condition: NamedExpression,
    }

    /// One pattern, or a sequence of them. A trailing comma is allowed.
    pub enum PatternList {
        Items {
            #[adze::repeat(non_empty = true)]
            items: Vec<PatternItem>,
            last: Option<PatternElement>,
        },
        Only(PatternElement),
    }

    pub struct PatternItem {
        pub element: PatternElement,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub enum PatternElement {
        Pattern(Pattern),
        Starred(StarredPattern),
    }

    pub struct StarredPattern {
        #[adze::leaf(text = "*")]
        _star: (),
        pub name: Identifier,
    }

    /// Alternatives separated by `|`, with an optional name for the result.
    pub struct Pattern {
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = "|")] ())]
        pub alternatives: Vec<ClosedPattern>,
        pub alias: Option<ImportAlias>,
    }

    /// `Name` is a capture, the wildcard `_`, or a dotted value.
    pub enum ClosedPattern {
        Name(DottedName),
        Class(ClassPattern),
        Number(NumberPattern),
        Strings(StringLiterals),
        Constant(Constant),
        Group(GroupPattern),
        List(ListPattern),
        Mapping(Box<MappingPattern>),
    }

    pub struct ClassPattern {
        pub name: DottedName,
        #[adze::leaf(text = "(")]
        _open: (),
        pub arguments: Option<ClassPatternArguments>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    /// Class pattern arguments in order. A trailing comma is allowed.
    pub enum ClassPatternArguments {
        Items {
            #[adze::repeat(non_empty = true)]
            items: Vec<ClassPatternItem>,
            last: Option<ClassPatternArgument>,
        },
        Only(ClassPatternArgument),
    }

    pub struct ClassPatternItem {
        pub argument: ClassPatternArgument,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub enum ClassPatternArgument {
        Positional(Pattern),
        Keyword(KeywordPattern),
    }

    pub struct KeywordPattern {
        pub name: Identifier,
        #[adze::leaf(text = "=")]
        _equals: (),
        pub pattern: Pattern,
    }

    /// A number, a negative number, or a complex number such as `1 + 2j`.
    pub struct NumberPattern {
        #[adze::leaf(text = "-")]
        pub negative: Option<()>,
        pub real: NumberLiteral,
        pub imaginary: Option<ImaginaryPart>,
    }

    pub struct ImaginaryPart {
        pub sign: ImaginarySign,
        pub value: NumberLiteral,
    }

    pub enum ImaginarySign {
        #[adze::leaf(text = "+")]
        Plus,
        #[adze::leaf(text = "-")]
        Minus,
    }

    /// `(pattern)` is a group. `(pattern,)` and `()` are sequences.
    pub struct GroupPattern {
        #[adze::leaf(text = "(")]
        _open: (),
        pub patterns: Option<PatternList>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub struct ListPattern {
        #[adze::leaf(text = "[")]
        _open: (),
        pub patterns: Option<PatternList>,
        #[adze::leaf(text = "]")]
        _close: (),
    }

    pub struct MappingPattern {
        #[adze::leaf(text = "{")]
        _open: (),
        pub entries: Option<MappingPatternEntries>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    /// Mapping entries in order. A trailing comma is allowed.
    pub enum MappingPatternEntries {
        Items {
            #[adze::repeat(non_empty = true)]
            items: Vec<MappingPatternItem>,
            last: Option<MappingPatternEntry>,
        },
        Only(MappingPatternEntry),
    }

    pub struct MappingPatternItem {
        pub entry: MappingPatternEntry,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub enum MappingPatternEntry {
        Pair(MappingPair),
        Rest(MappingRest),
    }

    pub struct MappingPair {
        pub key: ClosedPattern,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub pattern: Pattern,
    }

    pub struct MappingRest {
        #[adze::leaf(text = "**")]
        _stars: (),
        pub name: Identifier,
    }

    // ---- Lists of expressions and targets ----

    /// One expression, or a tuple without parentheses.
    pub enum ExpressionList {
        One(Element),
        Tuple(ElementTuple),
    }

    pub struct ElementTuple {
        #[adze::repeat(non_empty = true)]
        pub items: Vec<ElementItem>,
        pub last: Option<Element>,
    }

    pub struct ElementItem {
        pub element: Element,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub enum Element {
        Expression(Expression),
        Starred(StarredExpression),
    }

    pub struct StarredExpression {
        #[adze::leaf(text = "*")]
        _star: (),
        pub value: Operation,
    }

    /// The names bound by `for` or removed by `del`.
    pub enum TargetList {
        One(Target),
        Tuple(TargetTuple),
    }

    pub struct TargetTuple {
        #[adze::repeat(non_empty = true)]
        pub items: Vec<TargetItem>,
        pub last: Option<Target>,
    }

    pub struct TargetItem {
        pub target: Target,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub enum Target {
        Plain(Postfix),
        Starred(StarredTarget),
    }

    pub struct StarredTarget {
        #[adze::leaf(text = "*")]
        _star: (),
        pub target: Postfix,
    }

    /// Elements inside brackets, with at least one comma.
    pub struct Sequence {
        #[adze::repeat(non_empty = true)]
        pub items: Vec<SequenceItem>,
        pub last: Option<SequenceElement>,
    }

    pub struct SequenceItem {
        pub element: SequenceElement,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub enum SequenceElement {
        Named(NamedExpression),
        Starred(StarredExpression),
    }

    // ---- Expressions ----

    /// An expression, or `name := value`.
    pub enum NamedExpression {
        Expression(Expression),
        Walrus(Box<WalrusExpression>),
    }

    pub struct WalrusExpression {
        pub name: Identifier,
        #[adze::leaf(text = ":=")]
        _walrus: (),
        pub value: Expression,
    }

    pub enum YieldExpression {
        From(YieldFrom),
        Value(YieldValue),
    }

    pub struct YieldFrom {
        #[adze::leaf(text = "yield")]
        _yield: (),
        #[adze::leaf(text = "from")]
        _from: (),
        pub value: Expression,
    }

    pub struct YieldValue {
        #[adze::leaf(text = "yield")]
        _yield: (),
        pub value: Option<ExpressionList>,
    }

    pub enum Expression {
        Boolean(Disjunction),
        Conditional(Box<ConditionalExpression>),
        Lambda(Box<LambdaExpression>),
    }

    /// `body if condition else orelse`.
    pub struct ConditionalExpression {
        pub body: Disjunction,
        #[adze::leaf(text = "if")]
        _if: (),
        pub condition: Disjunction,
        #[adze::leaf(text = "else")]
        _else: (),
        pub orelse: Expression,
    }

    pub struct LambdaExpression {
        #[adze::leaf(text = "lambda")]
        _lambda: (),
        pub parameters: Option<LambdaParameters>,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub body: Expression,
    }

    /// Lambda parameters in order. A trailing comma is allowed.
    pub enum LambdaParameters {
        Items {
            #[adze::repeat(non_empty = true)]
            items: Vec<LambdaParameterItem>,
            last: Option<LambdaParameter>,
        },
        Only(LambdaParameter),
    }

    pub struct LambdaParameterItem {
        pub parameter: LambdaParameter,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub enum LambdaParameter {
        Named(LambdaNamedParameter),
        Variadic(LambdaVariadicParameter),
        Keywords(LambdaKeywordsParameter),
        KeywordOnly(KeywordOnlyMarker),
        PositionalOnly(PositionalOnlyMarker),
    }

    pub struct LambdaNamedParameter {
        pub name: Identifier,
        pub default: Option<DefaultValue>,
    }

    pub struct LambdaVariadicParameter {
        #[adze::leaf(text = "*")]
        _star: (),
        pub name: Identifier,
    }

    pub struct LambdaKeywordsParameter {
        #[adze::leaf(text = "**")]
        _stars: (),
        pub name: Identifier,
    }

    /// `or`, `and` and `not` bind weaker than every other operator, so they
    /// cannot be operands of an [`Operation`] without parentheses.
    pub enum Disjunction {
        Operation(Operation),
        Boolean(Box<BooleanExpression>),
    }

    pub enum BooleanExpression {
        #[adze::prec_left(1)]
        Or {
            left: Disjunction,
            #[adze::leaf(text = "or")]
            _op: (),
            right: Disjunction,
        },
        #[adze::prec_left(2)]
        And {
            left: Disjunction,
            #[adze::leaf(text = "and")]
            _op: (),
            right: Disjunction,
        },
        #[adze::prec_right(3)]
        Not {
            #[adze::leaf(text = "not")]
            _op: (),
            operand: Disjunction,
        },
    }

    pub enum Operation {
        Postfix(Postfix),
        Comparison(Box<Comparison>),
        Binary(Box<BinaryExpression>),
        Unary(Box<UnaryExpression>),
        Await(Box<AwaitExpression>),
    }

    /// One comparison. `a < b < c` nests to the left. Without parentheses
    /// around the left side it is a chain, as in Python.
    pub enum Comparison {
        #[adze::prec_left(4)]
        Equal {
            left: Operation,
            #[adze::leaf(text = "==")]
            _op: (),
            right: Operation,
        },
        #[adze::prec_left(4)]
        NotEqual {
            left: Operation,
            #[adze::leaf(text = "!=")]
            _op: (),
            right: Operation,
        },
        #[adze::prec_left(4)]
        Less {
            left: Operation,
            #[adze::leaf(text = "<")]
            _op: (),
            right: Operation,
        },
        #[adze::prec_left(4)]
        LessEqual {
            left: Operation,
            #[adze::leaf(text = "<=")]
            _op: (),
            right: Operation,
        },
        #[adze::prec_left(4)]
        Greater {
            left: Operation,
            #[adze::leaf(text = ">")]
            _op: (),
            right: Operation,
        },
        #[adze::prec_left(4)]
        GreaterEqual {
            left: Operation,
            #[adze::leaf(text = ">=")]
            _op: (),
            right: Operation,
        },
        #[adze::prec_left(4)]
        In {
            left: Operation,
            #[adze::leaf(text = "in")]
            _op: (),
            right: Operation,
        },
        #[adze::prec_left(4)]
        Is {
            left: Operation,
            #[adze::leaf(text = "is")]
            _op: (),
            right: Operation,
        },
        #[adze::prec_left(4)]
        NotIn {
            left: Operation,
            #[adze::leaf(text = "not")]
            _not: (),
            #[adze::leaf(text = "in")]
            _in: (),
            right: Operation,
        },
        #[adze::prec_left(4)]
        IsNot {
            left: Operation,
            #[adze::leaf(text = "is")]
            _is: (),
            #[adze::leaf(text = "not")]
            _not: (),
            right: Operation,
        },
    }

    pub enum BinaryExpression {
        #[adze::prec_left(5)]
        BitOr {
            left: Operation,
            #[adze::leaf(text = "|")]
            _op: (),
            right: Operation,
        },
        #[adze::prec_left(6)]
        BitXor {
            left: Operation,
            #[adze::leaf(text = "^")]
            _op: (),
            right: Operation,
        },
        #[adze::prec_left(7)]
        BitAnd {
            left: Operation,
            #[adze::leaf(text = "&")]
            _op: (),
            right: Operation,
        },
        #[adze::prec_left(8)]
        LeftShift {
            left: Operation,
            #[adze::leaf(text = "<<")]
            _op: (),
            right: Operation,
        },
        #[adze::prec_left(8)]
        RightShift {
            left: Operation,
            #[adze::leaf(text = ">>")]
            _op: (),
            right: Operation,
        },
        #[adze::prec_left(9)]
        Add {
            left: Operation,
            #[adze::leaf(text = "+")]
            _op: (),
            right: Operation,
        },
        #[adze::prec_left(9)]
        Subtract {
            left: Operation,
            #[adze::leaf(text = "-")]
            _op: (),
            right: Operation,
        },
        #[adze::prec_left(10)]
        Multiply {
            left: Operation,
            #[adze::leaf(text = "*")]
            _op: (),
            right: Operation,
        },
        #[adze::prec_left(10)]
        MatrixMultiply {
            left: Operation,
            #[adze::leaf(text = "@")]
            _op: (),
            right: Operation,
        },
        #[adze::prec_left(10)]
        Divide {
            left: Operation,
            #[adze::leaf(text = "/")]
            _op: (),
            right: Operation,
        },
        #[adze::prec_left(10)]
        FloorDivide {
            left: Operation,
            #[adze::leaf(text = "//")]
            _op: (),
            right: Operation,
        },
        #[adze::prec_left(10)]
        Modulo {
            left: Operation,
            #[adze::leaf(text = "%")]
            _op: (),
            right: Operation,
        },
        #[adze::prec_right(12)]
        Power {
            left: Operation,
            #[adze::leaf(text = "**")]
            _op: (),
            right: Operation,
        },
    }

    pub enum UnaryExpression {
        #[adze::prec_right(11)]
        Negative {
            #[adze::leaf(text = "-")]
            _op: (),
            operand: Operation,
        },
        #[adze::prec_right(11)]
        Positive {
            #[adze::leaf(text = "+")]
            _op: (),
            operand: Operation,
        },
        #[adze::prec_right(11)]
        Invert {
            #[adze::leaf(text = "~")]
            _op: (),
            operand: Operation,
        },
    }

    pub struct AwaitExpression {
        #[adze::leaf(text = "await")]
        _await: (),
        pub value: Postfix,
    }

    // ---- Calls, attributes and subscripts ----

    pub enum Postfix {
        Atom(Atom),
        Attribute(Box<AttributeExpression>),
        Call(Box<CallExpression>),
        Subscript(Box<SubscriptExpression>),
    }

    pub struct AttributeExpression {
        pub value: Postfix,
        #[adze::leaf(text = ".")]
        _dot: (),
        pub attribute: Identifier,
    }

    pub struct CallExpression {
        pub function: Postfix,
        pub arguments: Arguments,
    }

    pub struct Arguments {
        #[adze::leaf(text = "(")]
        _open: (),
        pub list: Option<ArgumentList>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    /// Arguments in order. A trailing comma is allowed.
    pub enum ArgumentList {
        Items {
            #[adze::repeat(non_empty = true)]
            items: Vec<ArgumentItem>,
            last: Option<Argument>,
        },
        Only(Argument),
    }

    pub struct ArgumentItem {
        pub argument: Argument,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub enum Argument {
        Positional(NamedExpression),
        Generator(GeneratorContent),
        Keyword(KeywordArgument),
        Starred(StarredArgument),
        Keywords(KeywordsArgument),
    }

    /// A generator without its own parentheses, as in `sum(x for x in xs)`.
    pub struct GeneratorContent {
        pub element: NamedExpression,
        #[adze::repeat(non_empty = true)]
        pub clauses: Vec<ComprehensionClause>,
    }

    pub struct KeywordArgument {
        pub name: Identifier,
        #[adze::leaf(text = "=")]
        _equals: (),
        pub value: Expression,
    }

    pub struct StarredArgument {
        #[adze::leaf(text = "*")]
        _star: (),
        pub value: Expression,
    }

    pub struct KeywordsArgument {
        #[adze::leaf(text = "**")]
        _stars: (),
        pub value: Expression,
    }

    pub struct SubscriptExpression {
        pub value: Postfix,
        #[adze::leaf(text = "[")]
        _open: (),
        pub index: SubscriptList,
        #[adze::leaf(text = "]")]
        _close: (),
    }

    /// One subscript, or a tuple of them. A trailing comma is allowed.
    pub enum SubscriptList {
        Items {
            #[adze::repeat(non_empty = true)]
            items: Vec<SubscriptItem>,
            last: Option<Subscript>,
        },
        Only(Subscript),
    }

    pub struct SubscriptItem {
        pub subscript: Subscript,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub enum Subscript {
        Index(NamedExpression),
        Slice(Slice),
        Starred(StarredExpression),
    }

    pub struct Slice {
        pub lower: Option<Expression>,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub upper: Option<Expression>,
        pub step: Option<SliceStep>,
    }

    pub struct SliceStep {
        #[adze::leaf(text = ":")]
        _colon: (),
        pub value: Option<Expression>,
    }

    // ---- Atoms ----

    pub enum Atom {
        Name(Identifier),
        Number(NumberLiteral),
        Strings(StringLiterals),
        Constant(Constant),
        Ellipsis(EllipsisLiteral),
        Parenthesized(Box<Parenthesized>),
        List(Box<ListDisplay>),
        Brace(Box<BraceDisplay>),
    }

    pub enum Constant {
        #[adze::leaf(text = "True")]
        True,
        #[adze::leaf(text = "False")]
        False,
        #[adze::leaf(text = "None")]
        None,
    }

    pub struct EllipsisLiteral {
        #[adze::leaf(text = "...")]
        _dots: (),
    }

    /// `()` without content is the empty tuple.
    pub struct Parenthesized {
        #[adze::leaf(text = "(")]
        _open: (),
        pub content: Option<ParenthesizedContent>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub enum ParenthesizedContent {
        Expression(NamedExpression),
        Tuple(Sequence),
        Generator(GeneratorContent),
        Yield(YieldExpression),
    }

    pub struct ListDisplay {
        #[adze::leaf(text = "[")]
        _open: (),
        pub content: Option<CollectionContent>,
        #[adze::leaf(text = "]")]
        _close: (),
    }

    /// The elements of a list or a set.
    pub enum CollectionContent {
        One(SequenceElement),
        Many(Sequence),
        Comprehension(GeneratorContent),
    }

    /// `for target in iterable` with the conditions behind it.
    pub struct ComprehensionClause {
        pub is_async: Option<AsyncKeyword>,
        #[adze::leaf(text = "for")]
        _for: (),
        pub target: TargetList,
        #[adze::leaf(text = "in")]
        _in: (),
        pub iterable: Disjunction,
        #[adze::repeat]
        pub conditions: Vec<ComprehensionIf>,
    }

    pub struct AsyncKeyword {
        #[adze::leaf(text = "async")]
        _async: (),
    }

    pub struct ComprehensionIf {
        #[adze::leaf(text = "if")]
        _if: (),
        pub condition: Disjunction,
    }

    /// A dictionary or a set. `{}` is the empty dictionary.
    pub struct BraceDisplay {
        #[adze::leaf(text = "{")]
        _open: (),
        pub content: Option<BraceContent>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    pub enum BraceContent {
        Set(CollectionContent),
        Dictionary(DictionaryEntries),
        Comprehension(DictionaryComprehension),
    }

    /// Dictionary entries in order. A trailing comma is allowed.
    pub enum DictionaryEntries {
        Items {
            #[adze::repeat(non_empty = true)]
            items: Vec<DictionaryItem>,
            last: Option<DictionaryEntry>,
        },
        Only(DictionaryEntry),
    }

    pub struct DictionaryItem {
        pub entry: DictionaryEntry,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub enum DictionaryEntry {
        Pair(DictionaryPair),
        Unpacked(KeywordsArgument),
    }

    pub struct DictionaryPair {
        pub key: Expression,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub value: Expression,
    }

    pub struct DictionaryComprehension {
        pub pair: DictionaryPair,
        #[adze::repeat(non_empty = true)]
        pub clauses: Vec<ComprehensionClause>,
    }

    // ---- Strings, numbers and names ----

    /// One or more adjacent literals, which Python joins.
    pub struct StringLiterals {
        #[adze::repeat(non_empty = true)]
        pub parts: Vec<StringPart>,
    }

    pub enum StringPart {
        Plain(StringLiteral),
        Formatted(FString),
    }

    /// A string or bytes literal with its prefix and quotes.
    ///
    /// The first alternative that matches wins, so three quotes come first.
    pub struct StringLiteral {
        #[adze::leaf(
            pattern = r##"(?:[rRuUbB]|[rR][bB]|[bB][rR])?(?:'''(?:'{0,2}(?:[^'\\]|\\[\s\S]))*'''|"""(?:"{0,2}(?:[^"\\]|\\[\s\S]))*"""|'(?:[^'\\\r\n]|\\\r\n|\\[\s\S])*'|"(?:[^"\\\r\n]|\\\r\n|\\[\s\S])*")"##
        )]
        pub text: String,
    }

    /// An f-string or t-string. The spans locate its text in the source.
    pub struct FString {
        pub start: adze::Spanned<FStringStart>,
        #[adze::repeat]
        pub parts: Vec<FStringPart>,
        pub end: FStringEnd,
    }

    pub enum FStringPart {
        Text(FormattedText),
        Field(Box<FStringField>),
    }

    pub struct FormattedText {
        pub text: adze::Spanned<FStringText>,
    }

    /// `{value}`, with the optional `=`, `!r` and `:format` parts.
    pub struct FStringField {
        #[adze::leaf(text = "{")]
        _open: (),
        pub value: ExpressionValue,
        #[adze::leaf(text = "=")]
        pub debug: Option<()>,
        pub conversion: Option<FStringConversion>,
        pub format: Option<FStringFormat>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    pub struct FStringConversion {
        #[adze::leaf(text = "!")]
        _mark: (),
        pub name: Identifier,
    }

    pub struct FStringFormat {
        #[adze::leaf(text = ":")]
        _colon: (),
        #[adze::repeat]
        pub parts: Vec<FStringFormatPart>,
    }

    pub enum FStringFormatPart {
        Text(FormatSpecText),
        Field(Box<FStringField>),
    }

    pub struct FormatSpecText {
        pub text: adze::Spanned<FStringSpecText>,
    }

    /// A number in any base, with its separators and imaginary suffix.
    pub struct NumberLiteral {
        #[adze::leaf(
            pattern = r"(?:(?:[0-9](?:_?[0-9])*)?\.[0-9](?:_?[0-9])*|[0-9](?:_?[0-9])*\.)(?:[eE][+-]?[0-9](?:_?[0-9])*)?[jJ]?|[0-9](?:_?[0-9])*[eE][+-]?[0-9](?:_?[0-9])*[jJ]?|[0-9](?:_?[0-9])*[jJ]|0[xX](?:_?[0-9a-fA-F])+|0[oO](?:_?[0-7])+|0[bB](?:_?[01])+|[1-9](?:_?[0-9])*|0(?:_?0)*"
        )]
        pub text: String,
    }

    // Keywords match the same bytes as this pattern. The lexer breaks the tie
    // in favor of the token declared first, so this stays after every keyword.
    pub struct Identifier {
        #[adze::leaf(pattern = r"[\p{XID_Start}_][\p{XID_Continue}_]*")]
        pub name: String,
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _whitespace: (),
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct ByteOrderMark {
        #[adze::leaf(text = "\u{feff}")]
        _mark: (),
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Comment {
        #[adze::leaf(pattern = r"#[^\r\n]*")]
        _text: (),
    }

    /// A backslash that joins two lines.
    #[adze::extra]
    #[allow(dead_code)]
    struct LineJoin {
        #[adze::leaf(pattern = r"\\\r?\n")]
        _text: (),
    }
}
