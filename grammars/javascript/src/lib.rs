//! Advisory JavaScript grammar. See the crate README for the tested syntax
//! and for the everyday forms that it does not parse yet.
//!
//! The grammar has no parse table conflicts, so every input has one reading
//! and both the LR and the GLR engine select the same tree. Two layers keep
//! it that way:
//!
//! - [`grammar::Expression`] holds operands and operators. Its operators use
//!   precedence, and it never begins with `{`, `function` or `class`.
//! - [`grammar::AssignmentValue`] is anything that can follow `=`. It adds
//!   assignments, arrows, conditionals, objects, functions and classes.
//!
//! A statement can therefore start with a [`grammar::StatementExpression`]
//! without confusing an object with a block or a function expression with a
//! declaration.

#![allow(
    clippy::manual_non_exhaustive,
    reason = "grammar enum shape is intentionally kept compatible with generated parser metadata"
)]
#![allow(
    clippy::large_enum_variant,
    reason = "variants hold grammar nodes directly so that patterns stay readable"
)]

mod scanner;

#[adze::grammar("javascript")]
pub mod grammar {
    #[adze::language]
    pub struct Program {
        #[adze::repeat]
        pub body: Vec<Statement>,
    }

    #[adze::external_scanner]
    type Scanner = crate::scanner::LineBreakScanner;

    /// A place where the language adds a missing semicolon: at a line break, a
    /// closing brace or the end of the input. The scanner finds it, and it has
    /// no text.
    #[adze::external]
    pub struct AutomaticSemicolon;

    /// A line break right after `return`, `break` or `continue`. It ends the
    /// statement whatever follows.
    #[adze::external]
    pub struct LineBreak;

    /// `async` used as an ordinary name, as in `async.series(tasks)`. The
    /// scanner looks at what follows to tell it from the keyword.
    #[adze::external]
    pub struct AsyncName;

    /// `static`, `get` or `set` with the class member that it modifies on a
    /// later line. The scanner tells it from a field with that name, which a
    /// line break would end.
    #[adze::external]
    pub struct StaticBeforeLineBreak;
    #[adze::external]
    pub struct GetBeforeLineBreak;
    #[adze::external]
    pub struct SetBeforeLineBreak;

    // ---- Statements ----

    pub enum Statement {
        Simple(SimpleStatement),
        Jump(JumpStatement),
        Function(FunctionDeclaration),
        Class(ClassDeclaration),
        If(IfStatement),
        For(ForStatement),
        ForIn(ForInStatement),
        ForAwait(ForAwaitStatement),
        While(WhileStatement),
        Switch(SwitchStatement),
        Try(TryStatement),
        Labeled(LabeledStatement),
        Block(BlockStatement),
        /// A default or named export of a function or class.
        ExportDeclaration(ExportDeclaration),
        Empty(EmptyStatement),
    }

    /// A statement that ends with a semicolon, written or automatic.
    pub struct SimpleStatement {
        pub kind: SimpleStatementKind,
        pub end: StatementEnd,
    }

    pub enum StatementEnd {
        Semicolon(Semicolon),
        Automatic(AutomaticSemicolon),
    }

    pub struct Semicolon {
        #[adze::leaf(text = ";")]
        _semicolon: (),
    }

    /// `return`, `break` or `continue` with nothing else on its line.
    pub struct JumpStatement {
        pub keyword: JumpKeyword,
        _end: LineBreak,
    }

    pub enum JumpKeyword {
        Return(ReturnKeyword),
        Break(BreakKeyword),
        Continue(ContinueKeyword),
    }

    pub struct ReturnKeyword {
        #[adze::leaf(text = "return")]
        _return: (),
    }

    pub struct BreakKeyword {
        #[adze::leaf(text = "break")]
        _break: (),
    }

    pub struct ContinueKeyword {
        #[adze::leaf(text = "continue")]
        _continue: (),
    }

    pub enum SimpleStatementKind {
        Expression(ExpressionStatement),
        Variable(VariableDeclaration),
        Return(ReturnStatement),
        Throw(ThrowStatement),
        Break(BreakStatement),
        Continue(ContinueStatement),
        DoWhile(DoWhileStatement),
        Import(ImportDeclaration),
        Export(ExportStatement),
    }

    /// One expression, or several separated by the comma operator.
    pub struct ExpressionStatement {
        pub expression: StatementExpression,
        #[adze::repeat]
        pub rest: Vec<SequenceItem>,
    }

    /// Like `ExpressionStatement`, where an object, function or class may come
    /// first.
    pub struct Sequence {
        pub first: AssignmentValue,
        #[adze::repeat]
        pub rest: Vec<SequenceItem>,
    }

    pub struct SequenceItem {
        #[adze::leaf(text = ",")]
        _comma: (),
        pub expression: AssignmentValue,
    }

    pub struct VariableDeclaration {
        pub kind: VarKind,
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub declarations: Vec<VariableDeclarator>,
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
        pub target: Pattern,
        pub init: Option<Initializer>,
    }

    pub struct Initializer {
        #[adze::leaf(text = "=")]
        _equals: (),
        pub value: AssignmentValue,
    }

    pub struct ReturnStatement {
        #[adze::leaf(text = "return")]
        _return: (),
        pub value: Option<Sequence>,
    }

    pub struct ThrowStatement {
        #[adze::leaf(text = "throw")]
        _throw: (),
        pub value: Sequence,
    }

    pub struct BreakStatement {
        #[adze::leaf(text = "break")]
        _break: (),
        pub label: Option<Identifier>,
    }

    pub struct ContinueStatement {
        #[adze::leaf(text = "continue")]
        _continue: (),
        pub label: Option<Identifier>,
    }

    // An `else` belongs to the nearest `if`. The rules share a level, and the
    // right association reads the `else` instead of ending the inner `if`.
    pub enum IfStatement {
        #[adze::prec_right(1)]
        If {
            #[adze::leaf(text = "if")]
            _if: (),
            #[adze::leaf(text = "(")]
            _open: (),
            condition: Sequence,
            #[adze::leaf(text = ")")]
            _close: (),
            consequent: Box<Statement>,
        },
        #[adze::prec_right(1)]
        IfElse {
            #[adze::leaf(text = "if")]
            _if: (),
            #[adze::leaf(text = "(")]
            _open: (),
            condition: Sequence,
            #[adze::leaf(text = ")")]
            _close: (),
            consequent: Box<Statement>,
            #[adze::leaf(text = "else")]
            _else: (),
            alternate: Box<Statement>,
        },
    }

    pub struct ForStatement {
        #[adze::leaf(text = "for")]
        _for: (),
        #[adze::leaf(text = "(")]
        _open: (),
        pub init: Option<ForInit>,
        #[adze::leaf(text = ";")]
        _first: (),
        pub test: Option<Sequence>,
        #[adze::leaf(text = ";")]
        _second: (),
        pub update: Option<ExpressionStatement>,
        #[adze::leaf(text = ")")]
        _close: (),
        pub body: Box<Statement>,
    }

    pub enum ForInit {
        Variable(VariableDeclaration),
        Expression(ExpressionStatement),
    }

    /// `for (const x of xs)` and `for (const key in object)`.
    pub struct ForInStatement {
        #[adze::leaf(text = "for")]
        _for: (),
        #[adze::leaf(text = "(")]
        _open: (),
        pub left: ForBinding,
        pub source: ForInSource,
        #[adze::leaf(text = ")")]
        _close: (),
        pub body: Box<Statement>,
    }

    /// `for await (const chunk of stream)`.
    pub struct ForAwaitStatement {
        #[adze::leaf(text = "for")]
        _for: (),
        pub keyword: AwaitOp,
        #[adze::leaf(text = "(")]
        _open: (),
        pub left: ForBinding,
        pub operator: OfKeyword,
        pub right: AssignmentValue,
        #[adze::leaf(text = ")")]
        _close: (),
        pub body: Box<Statement>,
    }

    pub enum ForBinding {
        Declaration(ForDeclaration),
        Target(AssignmentTarget),
        /// `for ({ id } of rows)` assigns to existing names.
        Object(Box<ObjectExpression>),
    }

    pub struct ForDeclaration {
        pub kind: VarKind,
        pub target: Pattern,
    }

    pub enum ForInSource {
        In(ForInObject),
        Of(ForOfIterable),
    }

    pub struct ForInObject {
        pub operator: InOp,
        pub object: Sequence,
    }

    /// Unlike `in`, `of` takes one value without a comma operator.
    pub struct ForOfIterable {
        pub operator: OfKeyword,
        pub iterable: AssignmentValue,
    }

    pub struct OfKeyword {
        #[adze::leaf(text = "of")]
        _of: (),
    }

    pub struct WhileStatement {
        #[adze::leaf(text = "while")]
        _while: (),
        #[adze::leaf(text = "(")]
        _open: (),
        pub condition: Sequence,
        #[adze::leaf(text = ")")]
        _close: (),
        pub body: Box<Statement>,
    }

    pub struct DoWhileStatement {
        #[adze::leaf(text = "do")]
        _do: (),
        pub body: Box<Statement>,
        #[adze::leaf(text = "while")]
        _while: (),
        #[adze::leaf(text = "(")]
        _open: (),
        pub condition: Sequence,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub struct SwitchStatement {
        #[adze::leaf(text = "switch")]
        _switch: (),
        #[adze::leaf(text = "(")]
        _open: (),
        pub value: Sequence,
        #[adze::leaf(text = ")")]
        _close: (),
        #[adze::leaf(text = "{")]
        _open_body: (),
        #[adze::repeat]
        pub cases: Vec<SwitchCase>,
        #[adze::leaf(text = "}")]
        _close_body: (),
    }

    pub struct SwitchCase {
        pub label: SwitchLabel,
        #[adze::leaf(text = ":")]
        _colon: (),
        #[adze::repeat]
        pub body: Vec<Statement>,
    }

    pub enum SwitchLabel {
        Case(CaseLabel),
        Default(DefaultKeyword),
    }

    pub struct CaseLabel {
        #[adze::leaf(text = "case")]
        _case: (),
        pub test: Sequence,
    }

    pub struct DefaultKeyword {
        #[adze::leaf(text = "default")]
        _default: (),
    }

    pub struct TryStatement {
        #[adze::leaf(text = "try")]
        _try: (),
        pub body: BlockStatement,
        pub handler: TryHandler,
    }

    pub enum TryHandler {
        Catch(CatchHandler),
        Finally(FinallyClause),
    }

    pub struct CatchHandler {
        #[adze::leaf(text = "catch")]
        _catch: (),
        pub parameter: Option<CatchParameter>,
        pub body: BlockStatement,
        pub finally: Option<FinallyClause>,
    }

    pub struct CatchParameter {
        #[adze::leaf(text = "(")]
        _open: (),
        pub pattern: Pattern,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub struct FinallyClause {
        #[adze::leaf(text = "finally")]
        _finally: (),
        pub body: BlockStatement,
    }

    pub struct LabeledStatement {
        pub label: Identifier,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub statement: Box<Statement>,
    }

    pub struct BlockStatement {
        #[adze::leaf(text = "{")]
        _open: (),
        #[adze::repeat]
        pub body: Vec<Statement>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    pub struct EmptyStatement {
        #[adze::leaf(text = ";")]
        _semicolon: (),
    }

    // ---- Modules ----

    pub struct ImportDeclaration {
        #[adze::leaf(text = "import")]
        _import: (),
        pub clause: Option<ImportClause>,
        pub source: StringLiteral,
    }

    pub struct ImportClause {
        pub bindings: ImportBindings,
        #[adze::leaf(text = "from")]
        _from: (),
    }

    pub enum ImportBindings {
        Default(Identifier),
        Namespace(NamespaceImport),
        Named(NamedImports),
        DefaultAndNamespace(DefaultAndNamespaceImport),
        DefaultAndNamed(DefaultAndNamedImports),
    }

    pub struct DefaultAndNamespaceImport {
        pub default: Identifier,
        #[adze::leaf(text = ",")]
        _comma: (),
        pub namespace: NamespaceImport,
    }

    pub struct DefaultAndNamedImports {
        pub default: Identifier,
        #[adze::leaf(text = ",")]
        _comma: (),
        pub named: NamedImports,
    }

    pub struct NamespaceImport {
        #[adze::leaf(text = "*")]
        _star: (),
        #[adze::leaf(text = "as")]
        _as: (),
        pub local: Identifier,
    }

    pub struct NamedImports {
        #[adze::leaf(text = "{")]
        _open: (),
        pub list: Option<ModuleSpecifierList>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    /// Specifiers in order. A trailing comma is allowed.
    pub enum ModuleSpecifierList {
        Items {
            #[adze::repeat(non_empty = true)]
            items: Vec<ModuleSpecifierItem>,
            last: Option<ModuleSpecifier>,
        },
        Only(ModuleSpecifier),
    }

    pub struct ModuleSpecifierItem {
        pub specifier: ModuleSpecifier,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub struct ModuleSpecifier {
        pub name: ModuleName,
        pub alias: Option<ModuleAlias>,
    }

    pub struct ModuleAlias {
        #[adze::leaf(text = "as")]
        _as: (),
        pub name: ModuleName,
    }

    pub enum ModuleName {
        Identifier(Identifier),
        /// `import { "a-b" as c } from "m"`.
        String(StringLiteral),
    }

    /// An export that ends without a semicolon.
    pub struct ExportDeclaration {
        #[adze::leaf(text = "export")]
        _export: (),
        pub item: ExportedDeclaration,
    }

    pub enum ExportedDeclaration {
        Function(FunctionDeclaration),
        Class(ClassDeclaration),
        Default(ExportDefaultDeclaration),
    }

    pub struct ExportDefaultDeclaration {
        #[adze::leaf(text = "default")]
        _default: (),
        pub value: DefaultDeclaration,
    }

    pub enum DefaultDeclaration {
        Function(Box<FunctionExpression>),
        Class(Box<ClassExpression>),
    }

    /// An export that ends with a semicolon.
    pub struct ExportStatement {
        #[adze::leaf(text = "export")]
        _export: (),
        pub item: ExportItem,
    }

    pub enum ExportItem {
        Variable(VariableDeclaration),
        Named(ExportNamed),
        All(ExportAll),
        Default(ExportDefaultValue),
    }

    pub struct ExportNamed {
        #[adze::leaf(text = "{")]
        _open: (),
        pub list: Option<ModuleSpecifierList>,
        #[adze::leaf(text = "}")]
        _close: (),
        pub source: Option<ExportSource>,
    }

    pub struct ExportSource {
        #[adze::leaf(text = "from")]
        _from: (),
        pub path: StringLiteral,
    }

    pub struct ExportAll {
        #[adze::leaf(text = "*")]
        _star: (),
        pub alias: Option<ModuleAlias>,
        pub source: ExportSource,
    }

    pub struct ExportDefaultValue {
        #[adze::leaf(text = "default")]
        _default: (),
        pub value: DefaultValue,
    }

    pub enum DefaultValue {
        Object(Box<ObjectExpression>),
        Expression(StatementExpression),
    }

    // ---- Binding patterns ----

    /// The left side of a declaration, or a function parameter.
    pub enum Pattern {
        Identifier(Identifier),
        Object(Box<ObjectPattern>),
        Array(Box<ArrayPattern>),
    }

    pub struct ObjectPattern {
        #[adze::leaf(text = "{")]
        _open: (),
        pub list: Option<ObjectPatternList>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    /// Properties in order. A trailing comma is allowed.
    pub enum ObjectPatternList {
        Items {
            #[adze::repeat(non_empty = true)]
            items: Vec<ObjectPatternItem>,
            last: Option<ObjectPatternLast>,
        },
        Only(ObjectPatternLast),
    }

    pub struct ObjectPatternItem {
        pub property: PatternProperty,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub enum ObjectPatternLast {
        Property(PatternProperty),
        Rest(RestPattern),
    }

    pub enum PatternProperty {
        Shorthand(ShorthandPattern),
        KeyValue(KeyValuePattern),
    }

    pub struct ShorthandPattern {
        pub name: Identifier,
        pub default: Option<Initializer>,
    }

    pub struct KeyValuePattern {
        pub key: PropertyName,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub value: BindingElement,
    }

    pub struct ArrayPattern {
        #[adze::leaf(text = "[")]
        _open: (),
        pub list: Option<ArrayPatternList>,
        #[adze::leaf(text = "]")]
        _close: (),
    }

    /// Slots in order. A trailing comma is allowed.
    pub enum ArrayPatternList {
        Items {
            #[adze::repeat(non_empty = true)]
            items: Vec<ArrayPatternItem>,
            last: Option<PatternLast>,
        },
        Only(PatternLast),
    }

    /// One slot of an array pattern. An empty slot skips an element.
    pub struct ArrayPatternItem {
        pub element: Option<BindingElement>,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub enum PatternLast {
        Element(BindingElement),
        Rest(RestPattern),
    }

    pub struct BindingElement {
        pub target: Pattern,
        pub default: Option<Initializer>,
    }

    pub struct RestPattern {
        #[adze::leaf(text = "...")]
        _dots: (),
        pub target: Pattern,
    }

    // ---- Functions and classes ----

    pub struct FunctionDeclaration {
        pub is_async: Option<AsyncKeyword>,
        #[adze::leaf(text = "function")]
        _function: (),
        pub generator: Option<GeneratorStar>,
        pub name: Identifier,
        pub parameters: FormalParameters,
        pub body: BlockStatement,
    }

    pub struct FunctionExpression {
        pub is_async: Option<AsyncKeyword>,
        #[adze::leaf(text = "function")]
        _function: (),
        pub generator: Option<GeneratorStar>,
        pub name: Option<Identifier>,
        pub parameters: FormalParameters,
        pub body: BlockStatement,
    }

    pub struct AsyncKeyword {
        #[adze::leaf(text = "async")]
        _async: (),
    }

    pub struct GeneratorStar {
        #[adze::leaf(text = "*")]
        _star: (),
    }

    pub struct FormalParameters {
        #[adze::leaf(text = "(")]
        _open: (),
        pub list: Option<FormalParameterList>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    /// Parameters in order. A trailing comma is allowed.
    pub enum FormalParameterList {
        Items {
            #[adze::repeat(non_empty = true)]
            items: Vec<FormalParameterItem>,
            last: Option<PatternLast>,
        },
        Only(PatternLast),
    }

    pub struct FormalParameterItem {
        pub parameter: BindingElement,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub struct ClassDeclaration {
        #[adze::leaf(text = "class")]
        _class: (),
        pub name: Identifier,
        pub heritage: Option<ClassHeritage>,
        pub body: ClassBody,
    }

    pub struct ClassExpression {
        #[adze::leaf(text = "class")]
        _class: (),
        pub name: Option<Identifier>,
        pub heritage: Option<ClassHeritage>,
        pub body: ClassBody,
    }

    pub struct ClassHeritage {
        #[adze::leaf(text = "extends")]
        _extends: (),
        pub superclass: PostfixExpression,
    }

    pub struct ClassBody {
        #[adze::leaf(text = "{")]
        _open: (),
        #[adze::repeat]
        pub members: Vec<ClassMember>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    pub enum ClassMember {
        Instance(ClassElement),
        Static(StaticElement),
        StaticBlock(StaticBlock),
        Empty(EmptyStatement),
    }

    pub struct StaticElement {
        pub modifier: StaticModifier,
        pub element: ClassElement,
    }

    pub enum ClassElement {
        Method(MethodDefinition),
        Field(ClassField),
    }

    pub struct ClassField {
        pub name: PropertyName,
        pub init: Option<Initializer>,
        pub end: StatementEnd,
    }

    pub struct StaticBlock {
        pub modifier: StaticModifier,
        pub body: BlockStatement,
    }

    pub enum StaticModifier {
        SameLine(StaticKeyword),
        BeforeLineBreak(StaticBeforeLineBreak),
    }

    pub struct StaticKeyword {
        #[adze::leaf(text = "static")]
        _static: (),
    }

    /// A method in a class or an object.
    pub enum MethodDefinition {
        Plain(PlainMethod),
        Modified(ModifiedMethod),
    }

    pub struct PlainMethod {
        pub name: PropertyName,
        pub parameters: FormalParameters,
        pub body: BlockStatement,
    }

    pub struct ModifiedMethod {
        pub modifier: MethodModifier,
        pub method: PlainMethod,
    }

    pub enum MethodModifier {
        Get(GetKeyword),
        Set(SetKeyword),
        GetBeforeLineBreak(GetBeforeLineBreak),
        SetBeforeLineBreak(SetBeforeLineBreak),
        Async(AsyncKeyword),
        Generator(GeneratorStar),
        AsyncGenerator(AsyncGeneratorModifier),
    }

    pub struct AsyncGeneratorModifier {
        pub keyword: AsyncKeyword,
        pub star: GeneratorStar,
    }

    pub struct GetKeyword {
        #[adze::leaf(text = "get")]
        _get: (),
    }

    pub struct SetKeyword {
        #[adze::leaf(text = "set")]
        _set: (),
    }

    pub enum PropertyName {
        Identifier(Identifier),
        Private(PrivateName),
        String(StringLiteral),
        Number(NumberLiteral),
        Computed(ComputedName),
        /// `get`, `set`, `static` or `async` used as an ordinary name.
        Get(GetKeyword),
        Set(SetKeyword),
        Static(StaticKeyword),
        Async(AsyncKeyword),
    }

    pub struct PrivateName {
        #[adze::leaf(pattern = r"#[\p{ID_Start}_$][\p{ID_Continue}_$\u200c\u200d]*")]
        pub name: String,
    }

    pub struct ComputedName {
        #[adze::leaf(text = "[")]
        _open: (),
        pub expression: AssignmentValue,
        #[adze::leaf(text = "]")]
        _close: (),
    }

    // ---- Expressions that cannot be operands ----

    /// Anything that can follow `=`, or fill an argument or array slot.
    pub enum AssignmentValue {
        Expression(StatementExpression),
        Object(Box<ObjectExpression>),
        Function(Box<FunctionExpression>),
        Class(Box<ClassExpression>),
        /// A call or property access that starts at an object, function or
        /// class, such as `function () {}.bind(this)`.
        LiteralChain(Box<LiteralChain>),
        ObjectAssignment(Box<ObjectAssignment>),
    }

    /// The part of [`AssignmentValue`] that can begin a statement.
    pub enum StatementExpression {
        Operand(Expression),
        Assignment(Box<AssignmentExpression>),
        Conditional(Box<ConditionalExpression>),
        LiteralOperand(Box<LiteralOperand>),
        LiteralUnary(Box<LiteralUnary>),
        Arrow(Box<ArrowFunction>),
        AsyncArrow(Box<AsyncArrowFunction>),
        Yield(YieldExpression),
        YieldDelegate(Box<YieldDelegate>),
    }

    pub struct AssignmentExpression {
        pub left: AssignmentTarget,
        pub operator: AssignmentOperator,
        pub right: AssignmentValue,
    }

    pub enum AssignmentTarget {
        // The level only matters in `for (key in object)`, where the name is
        // a target and not the left operand of the `in` operator.
        #[adze::prec(1)]
        Identifier(Identifier),
        #[adze::prec(1)]
        Async(AsyncName),
        #[adze::prec(1)]
        Member(Box<MemberExpression>),
        #[adze::prec(1)]
        Array(Box<ArrayExpression>),
    }

    /// Destructuring into existing names: `({ a, b } = source)`.
    pub struct ObjectAssignment {
        pub left: ObjectExpression,
        #[adze::leaf(text = "=")]
        _equals: (),
        pub right: AssignmentValue,
    }

    pub struct ConditionalExpression {
        pub test: Expression,
        #[adze::leaf(text = "?")]
        _question: (),
        pub consequent: AssignmentValue,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub alternate: AssignmentValue,
    }

    /// A binary operator with an object, function or class on its right, such as
    /// `options || {}` or `'key' in {}`.
    pub struct LiteralOperand {
        pub left: Expression,
        pub operator: LiteralOperator,
        pub right: BraceLiteral,
    }

    /// A unary operator on a call or property access that starts at an object,
    /// function or class, such as `!function () {}()`.
    pub struct LiteralUnary {
        pub operator: UnaryOperator,
        pub operand: LiteralChain,
    }

    pub enum LiteralOperator {
        Or(OrOp),
        And(AndOp),
        Coalesce(CoalesceOp),
        Equality(EqualityOperator),
        Relational(RelationalOperator),
        Additive(AdditiveOperator),
    }

    pub enum BraceLiteral {
        Object(Box<ObjectExpression>),
        Function(Box<FunctionExpression>),
        Class(Box<ClassExpression>),
    }

    pub struct LiteralChain {
        pub head: BraceLiteral,
        #[adze::repeat(non_empty = true)]
        pub links: Vec<ChainLink>,
    }

    pub enum ChainLink {
        Member(MemberProperty),
        Call(Arguments),
    }

    pub struct AsyncArrowFunction {
        pub keyword: AsyncKeyword,
        pub arrow: ArrowFunction,
    }

    pub struct ArrowFunction {
        pub parameters: ArrowParameters,
        #[adze::leaf(text = "=>")]
        _arrow: (),
        pub body: ArrowBody,
    }

    /// Arrow parameters share their syntax with a parenthesized expression
    /// until `=>` appears. A destructured parameter is therefore stored as an
    /// object or array expression, and a default as an assignment.
    pub enum ArrowParameters {
        Identifier(Identifier),
        List(ParenthesizedExpression),
        Empty(EmptyParameters),
        TrailingComma(TrailingCommaParameters),
        Rest(RestParameters),
        ItemsAndRest(ItemsAndRestParameters),
    }

    pub struct EmptyParameters {
        #[adze::leaf(text = "(")]
        _open: (),
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub struct TrailingCommaParameters {
        #[adze::leaf(text = "(")]
        _open: (),
        pub items: ParenthesizedItems,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub struct RestParameters {
        #[adze::leaf(text = "(")]
        _open: (),
        pub rest: RestPattern,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub struct ItemsAndRestParameters {
        #[adze::leaf(text = "(")]
        _open: (),
        pub items: ParenthesizedItems,
        pub rest: RestPattern,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub enum ArrowBody {
        Block(BlockStatement),
        Expression(StatementExpression),
        Function(Box<FunctionExpression>),
        Class(Box<ClassExpression>),
    }

    pub struct YieldExpression {
        #[adze::leaf(text = "yield")]
        _yield: (),
        pub value: Option<Box<AssignmentValue>>,
    }

    pub struct YieldDelegate {
        #[adze::leaf(text = "yield")]
        _yield: (),
        #[adze::leaf(text = "*")]
        _star: (),
        pub value: AssignmentValue,
    }

    // ---- Operands and operators ----

    pub enum Expression {
        Postfix(PostfixExpression),
        Binary(Box<BinaryExpression>),
        Unary(Box<UnaryExpression>),
        Update(Box<UpdateExpression>),
        /// `new Date` without an argument list.
        BareNew(Box<BareNewExpression>),
    }

    pub enum BinaryExpression {
        #[adze::prec_left(4)]
        Coalesce {
            left: Expression,
            operator: CoalesceOp,
            right: Expression,
        },
        #[adze::prec_left(4)]
        LogicalOr {
            left: Expression,
            operator: OrOp,
            right: Expression,
        },
        #[adze::prec_left(5)]
        LogicalAnd {
            left: Expression,
            operator: AndOp,
            right: Expression,
        },
        #[adze::prec_left(6)]
        BitwiseOr {
            left: Expression,
            operator: BitOrOp,
            right: Expression,
        },
        #[adze::prec_left(7)]
        BitwiseXor {
            left: Expression,
            operator: BitXorOp,
            right: Expression,
        },
        #[adze::prec_left(8)]
        BitwiseAnd {
            left: Expression,
            operator: BitAndOp,
            right: Expression,
        },
        #[adze::prec_left(9)]
        Equality {
            left: Expression,
            operator: EqualityOperator,
            right: Expression,
        },
        #[adze::prec_left(10)]
        Relational {
            left: Expression,
            operator: RelationalOperator,
            right: Expression,
        },
        /// `#name in object`.
        #[adze::prec_left(10)]
        PrivateIn {
            left: PrivateName,
            operator: InOp,
            right: Expression,
        },
        #[adze::prec_left(11)]
        Shift {
            left: Expression,
            operator: ShiftOperator,
            right: Expression,
        },
        #[adze::prec_left(12)]
        Additive {
            left: Expression,
            operator: AdditiveOperator,
            right: Expression,
        },
        #[adze::prec_left(13)]
        Multiplicative {
            left: Expression,
            operator: MultiplicativeOperator,
            right: Expression,
        },
        #[adze::prec_right(14)]
        Exponent {
            left: Expression,
            operator: PowOp,
            right: Expression,
        },
    }

    pub enum EqualityOperator {
        Equal(EqOp),
        NotEqual(NeOp),
        StrictEqual(StrictEqOp),
        StrictNotEqual(StrictNeOp),
    }

    pub enum RelationalOperator {
        Less(LtOp),
        Greater(GtOp),
        LessEqual(LeOp),
        GreaterEqual(GeOp),
        InstanceOf(InstanceOfOp),
        In(InOp),
    }

    pub enum ShiftOperator {
        Left(ShlOp),
        Right(ShrOp),
        UnsignedRight(UshrOp),
    }

    pub enum AdditiveOperator {
        Add(AddOp),
        Subtract(SubOp),
    }

    pub enum MultiplicativeOperator {
        Multiply(MulOp),
        Divide(DivOp),
        Remainder(RemOp),
    }

    #[adze::prec(4)]
    pub struct CoalesceOp {
        #[adze::leaf(text = "??")]
        _op: (),
    }

    #[adze::prec(4)]
    pub struct OrOp {
        #[adze::leaf(text = "||")]
        _op: (),
    }

    #[adze::prec(5)]
    pub struct AndOp {
        #[adze::leaf(text = "&&")]
        _op: (),
    }

    #[adze::prec(6)]
    pub struct BitOrOp {
        #[adze::leaf(text = "|")]
        _op: (),
    }

    #[adze::prec(7)]
    pub struct BitXorOp {
        #[adze::leaf(text = "^")]
        _op: (),
    }

    #[adze::prec(8)]
    pub struct BitAndOp {
        #[adze::leaf(text = "&")]
        _op: (),
    }

    #[adze::prec(9)]
    pub struct EqOp {
        #[adze::leaf(text = "==")]
        _op: (),
    }

    #[adze::prec(9)]
    pub struct NeOp {
        #[adze::leaf(text = "!=")]
        _op: (),
    }

    #[adze::prec(9)]
    pub struct StrictEqOp {
        #[adze::leaf(text = "===")]
        _op: (),
    }

    #[adze::prec(9)]
    pub struct StrictNeOp {
        #[adze::leaf(text = "!==")]
        _op: (),
    }

    #[adze::prec(10)]
    pub struct LtOp {
        #[adze::leaf(text = "<")]
        _op: (),
    }

    #[adze::prec(10)]
    pub struct GtOp {
        #[adze::leaf(text = ">")]
        _op: (),
    }

    #[adze::prec(10)]
    pub struct LeOp {
        #[adze::leaf(text = "<=")]
        _op: (),
    }

    #[adze::prec(10)]
    pub struct GeOp {
        #[adze::leaf(text = ">=")]
        _op: (),
    }

    #[adze::prec(10)]
    pub struct InstanceOfOp {
        #[adze::leaf(text = "instanceof")]
        _op: (),
    }

    #[adze::prec(10)]
    pub struct InOp {
        #[adze::leaf(text = "in")]
        _op: (),
    }

    #[adze::prec(11)]
    pub struct ShlOp {
        #[adze::leaf(text = "<<")]
        _op: (),
    }

    #[adze::prec(11)]
    pub struct ShrOp {
        #[adze::leaf(text = ">>")]
        _op: (),
    }

    #[adze::prec(11)]
    pub struct UshrOp {
        #[adze::leaf(text = ">>>")]
        _op: (),
    }

    #[adze::prec(12)]
    pub struct AddOp {
        #[adze::leaf(text = "+")]
        _op: (),
    }

    #[adze::prec(12)]
    pub struct SubOp {
        #[adze::leaf(text = "-")]
        _op: (),
    }

    #[adze::prec(13)]
    pub struct MulOp {
        #[adze::leaf(text = "*")]
        _op: (),
    }

    #[adze::prec(13)]
    pub struct DivOp {
        #[adze::leaf(text = "/")]
        _op: (),
    }

    #[adze::prec(13)]
    pub struct RemOp {
        #[adze::leaf(text = "%")]
        _op: (),
    }

    #[adze::prec(14)]
    pub struct PowOp {
        #[adze::leaf(text = "**")]
        _op: (),
    }

    pub enum UnaryOperator {
        Not(NotOp),
        BitNot(BitNotOp),
        Minus(MinusOp),
        Plus(PlusOp),
        TypeOf(TypeOfOp),
        Void(VoidOp),
        Delete(DeleteOp),
        Await(AwaitOp),
    }

    pub struct NotOp {
        #[adze::leaf(text = "!")]
        _op: (),
    }

    pub struct BitNotOp {
        #[adze::leaf(text = "~")]
        _op: (),
    }

    pub struct MinusOp {
        #[adze::leaf(text = "-")]
        _op: (),
    }

    pub struct PlusOp {
        #[adze::leaf(text = "+")]
        _op: (),
    }

    pub struct TypeOfOp {
        #[adze::leaf(text = "typeof")]
        _op: (),
    }

    pub struct VoidOp {
        #[adze::leaf(text = "void")]
        _op: (),
    }

    pub struct DeleteOp {
        #[adze::leaf(text = "delete")]
        _op: (),
    }

    pub struct AwaitOp {
        #[adze::leaf(text = "await")]
        _op: (),
    }

    pub enum AssignmentOperator {
        Assign(AssignOp),
        Add(AddAssignOp),
        Subtract(SubAssignOp),
        Multiply(MulAssignOp),
        Divide(DivAssignOp),
        Remainder(RemAssignOp),
        Power(PowAssignOp),
        ShiftLeft(ShlAssignOp),
        ShiftRight(ShrAssignOp),
        UnsignedShiftRight(UshrAssignOp),
        BitAnd(BitAndAssignOp),
        BitXor(BitXorAssignOp),
        BitOr(BitOrAssignOp),
        And(AndAssignOp),
        Or(OrAssignOp),
        Coalesce(CoalesceAssignOp),
    }

    pub struct AssignOp {
        #[adze::leaf(text = "=")]
        _op: (),
    }

    pub struct AddAssignOp {
        #[adze::leaf(text = "+=")]
        _op: (),
    }

    pub struct SubAssignOp {
        #[adze::leaf(text = "-=")]
        _op: (),
    }

    pub struct MulAssignOp {
        #[adze::leaf(text = "*=")]
        _op: (),
    }

    pub struct DivAssignOp {
        #[adze::leaf(text = "/=")]
        _op: (),
    }

    pub struct RemAssignOp {
        #[adze::leaf(text = "%=")]
        _op: (),
    }

    pub struct PowAssignOp {
        #[adze::leaf(text = "**=")]
        _op: (),
    }

    pub struct ShlAssignOp {
        #[adze::leaf(text = "<<=")]
        _op: (),
    }

    pub struct ShrAssignOp {
        #[adze::leaf(text = ">>=")]
        _op: (),
    }

    pub struct UshrAssignOp {
        #[adze::leaf(text = ">>>=")]
        _op: (),
    }

    pub struct BitAndAssignOp {
        #[adze::leaf(text = "&=")]
        _op: (),
    }

    pub struct BitXorAssignOp {
        #[adze::leaf(text = "^=")]
        _op: (),
    }

    pub struct BitOrAssignOp {
        #[adze::leaf(text = "|=")]
        _op: (),
    }

    pub struct AndAssignOp {
        #[adze::leaf(text = "&&=")]
        _op: (),
    }

    pub struct OrAssignOp {
        #[adze::leaf(text = "||=")]
        _op: (),
    }

    pub struct CoalesceAssignOp {
        #[adze::leaf(text = "??=")]
        _op: (),
    }

    pub enum UpdateOperator {
        Increment(IncrementOp),
        Decrement(DecrementOp),
    }

    pub struct IncrementOp {
        #[adze::leaf(text = "++")]
        _op: (),
    }

    pub struct DecrementOp {
        #[adze::leaf(text = "--")]
        _op: (),
    }

    #[adze::prec_right(15)]
    pub struct UnaryExpression {
        pub operator: UnaryOperator,
        pub argument: Expression,
    }

    pub enum UpdateExpression {
        Prefix(PrefixUpdate),
        Postfix(PostfixUpdate),
    }

    pub struct PrefixUpdate {
        pub operator: UpdateOperator,
        pub argument: AssignmentTarget,
    }

    pub struct PostfixUpdate {
        pub argument: AssignmentTarget,
        pub operator: UpdateOperator,
    }

    pub struct BareNewExpression {
        #[adze::leaf(text = "new")]
        _new: (),
        pub callee: NewCallee,
    }

    // ---- Calls and member access ----

    pub enum PostfixExpression {
        Primary(PrimaryExpression),
        Call(Box<CallExpression>),
        OptionalCall(Box<OptionalCallExpression>),
        Member(Box<MemberExpression>),
        New(Box<NewExpression>),
        TaggedTemplate(Box<TaggedTemplate>),
        ImportCall(Box<ImportCall>),
        ImportMeta(ImportMeta),
        NewTarget(NewTarget),
    }

    pub struct CallExpression {
        pub callee: PostfixExpression,
        pub arguments: Arguments,
    }

    /// `callback?.(value)`.
    pub struct OptionalCallExpression {
        pub callee: PostfixExpression,
        pub optional: OptionalChain,
        pub arguments: Arguments,
    }

    pub struct OptionalChain {
        #[adze::leaf(text = "?.")]
        _optional: (),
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
            last: Option<Element>,
        },
        Only(Element),
    }

    pub struct ArgumentItem {
        pub argument: Element,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    /// A call argument or an array element.
    pub enum Element {
        Value(AssignmentValue),
        Spread(SpreadElement),
    }

    pub struct SpreadElement {
        #[adze::leaf(text = "...")]
        _dots: (),
        pub argument: AssignmentValue,
    }

    pub struct MemberExpression {
        pub object: PostfixExpression,
        pub property: MemberProperty,
    }

    pub enum MemberProperty {
        Dot(DotProperty),
        Bracket(BracketProperty),
        OptionalDot(OptionalDotProperty),
        OptionalBracket(OptionalBracketProperty),
    }

    pub struct DotProperty {
        #[adze::leaf(text = ".")]
        _dot: (),
        pub property: MemberName,
    }

    pub enum MemberName {
        Identifier(Identifier),
        Private(PrivateName),
    }

    pub struct BracketProperty {
        #[adze::leaf(text = "[")]
        _open: (),
        pub property: Sequence,
        #[adze::leaf(text = "]")]
        _close: (),
    }

    pub struct OptionalDotProperty {
        pub optional: OptionalChain,
        pub property: MemberName,
    }

    pub struct OptionalBracketProperty {
        pub optional: OptionalChain,
        pub property: BracketProperty,
    }

    pub struct NewExpression {
        #[adze::leaf(text = "new")]
        _new: (),
        pub callee: NewCallee,
        pub arguments: Arguments,
    }

    pub enum NewCallee {
        Primary(PrimaryExpression),
        Member(Box<NewMember>),
    }

    pub struct NewMember {
        pub object: NewCallee,
        pub property: MemberProperty,
    }

    pub struct TaggedTemplate {
        pub tag: PostfixExpression,
        pub template: TemplateLiteral,
    }

    pub enum PrimaryExpression {
        Identifier(Identifier),
        Async(AsyncName),
        Literal(Literal),
        Jsx(Box<JsxElement>),
        Parenthesized(Box<ParenthesizedExpression>),
        Array(Box<ArrayExpression>),
        Template(Box<TemplateLiteral>),
        Regex(RegexLiteral),
        This(ThisKeyword),
        Super(SuperKeyword),
    }

    pub struct ThisKeyword {
        #[adze::leaf(text = "this")]
        _this: (),
    }

    pub struct SuperKeyword {
        #[adze::leaf(text = "super")]
        _super: (),
    }

    pub struct ImportCall {
        #[adze::leaf(text = "import")]
        _import: (),
        pub arguments: Arguments,
    }

    /// `import.meta`.
    pub struct ImportMeta {
        #[adze::leaf(text = "import")]
        _import: (),
        pub property: DotProperty,
    }

    /// `new.target`.
    pub struct NewTarget {
        #[adze::leaf(text = "new")]
        _new: (),
        pub property: DotProperty,
    }

    /// `(value)`, or a comma expression such as `(first, second)`.
    pub enum ParenthesizedExpression {
        Single {
            #[adze::leaf(text = "(")]
            _open: (),
            value: AssignmentValue,
            #[adze::leaf(text = ")")]
            _close: (),
        },
        Sequence {
            #[adze::leaf(text = "(")]
            _open: (),
            items: ParenthesizedItems,
            last: AssignmentValue,
            #[adze::leaf(text = ")")]
            _close: (),
        },
    }

    /// Every value that is followed by a comma, from the last to the first.
    /// The parser cannot know which value ends the list before it reads `)`.
    /// This shape lets it read each value first and decide afterwards.
    pub enum ParenthesizedItems {
        First(ParenthesizedItem),
        Next(Box<ParenthesizedNext>),
    }

    pub struct ParenthesizedNext {
        pub previous: ParenthesizedItems,
        pub item: ParenthesizedItem,
    }

    pub struct ParenthesizedItem {
        pub value: AssignmentValue,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub struct ArrayExpression {
        #[adze::leaf(text = "[")]
        _open: (),
        pub list: Option<ArrayList>,
        #[adze::leaf(text = "]")]
        _close: (),
    }

    /// Slots in order. A trailing comma adds no element.
    pub enum ArrayList {
        Items {
            #[adze::repeat(non_empty = true)]
            items: Vec<ArrayItem>,
            last: Option<Element>,
        },
        Only(Element),
    }

    /// One slot of an array. An empty slot is a hole, as in `[, x]`.
    pub struct ArrayItem {
        pub element: Option<Element>,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub struct ObjectExpression {
        #[adze::leaf(text = "{")]
        _open: (),
        pub list: Option<ObjectList>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    /// Members in order. A trailing comma is allowed.
    pub enum ObjectList {
        Items {
            #[adze::repeat(non_empty = true)]
            items: Vec<ObjectItem>,
            last: Option<ObjectMember>,
        },
        Only(ObjectMember),
    }

    pub struct ObjectItem {
        pub member: ObjectMember,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    pub enum ObjectMember {
        KeyValue(KeyValueProperty),
        Shorthand(Identifier),
        /// `{ a = 1 }`, which is only valid when the object is a target.
        ShorthandDefault(ShorthandDefault),
        Method(MethodDefinition),
        Spread(SpreadElement),
    }

    pub struct KeyValueProperty {
        pub key: PropertyName,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub value: AssignmentValue,
    }

    pub struct ShorthandDefault {
        pub name: Identifier,
        pub default: Initializer,
    }

    // ---- Templates and regular expressions ----
    //
    // Whitespace and comments are skipped before every token. Each piece
    // below starts with its own delimiter or escape, so a space or a `//`
    // inside a template always belongs to the piece in front of it.

    pub struct TemplateLiteral {
        pub start: TemplateStart,
        #[adze::repeat]
        pub parts: Vec<TemplatePart>,
        #[adze::leaf(text = "`")]
        _close: (),
    }

    pub struct TemplateStart {
        #[adze::leaf(pattern = r"`[^`$\\]*")]
        pub text: String,
    }

    pub enum TemplatePart {
        Substitution(TemplateSubstitution),
        EscapedBacktick(TemplateEscapedBacktick),
        EscapedDollar(TemplateEscapedDollar),
        EscapedBackslash(TemplateEscapedBackslash),
        Escape(TemplateEscape),
        Dollar(TemplateDollar),
    }

    pub struct TemplateSubstitution {
        #[adze::leaf(text = "${")]
        _open: (),
        pub expression: Sequence,
        pub text: TemplateResume,
    }

    /// The closing `}` and the text after it.
    pub struct TemplateResume {
        #[adze::leaf(pattern = r"\}[^`$\\]*")]
        pub text: String,
    }

    pub struct TemplateEscapedBacktick {
        #[adze::leaf(pattern = r"\\`[^`$\\]*")]
        pub text: String,
    }

    pub struct TemplateEscapedDollar {
        #[adze::leaf(pattern = r"\\\$[^`$\\]*")]
        pub text: String,
    }

    pub struct TemplateEscapedBackslash {
        #[adze::leaf(pattern = r"\\\\[^`$\\]*")]
        pub text: String,
    }

    pub struct TemplateEscape {
        #[adze::leaf(pattern = r"\\[^`$\\]+")]
        pub text: String,
    }

    /// A `$` that does not start a substitution.
    pub struct TemplateDollar {
        // A pattern, because `text` would be refused as part of the word `$5`.
        #[adze::leaf(pattern = r"\$")]
        _dollar: (),
        pub text: Option<TemplateText>,
    }

    pub struct TemplateText {
        #[adze::leaf(pattern = r"[^`$\\{][^`$\\]*")]
        pub text: String,
    }

    pub struct RegexLiteral {
        pub start: RegexStart,
        #[adze::repeat]
        pub parts: Vec<RegexPart>,
        #[adze::leaf(text = "/")]
        _close: (),
        pub flags: Option<Identifier>,
    }

    pub struct RegexStart {
        #[adze::leaf(pattern = r"/[^/\\\[\n]*")]
        pub text: String,
    }

    pub enum RegexPart {
        EscapedSlash(RegexEscapedSlash),
        EscapedBracket(RegexEscapedBracket),
        EscapedBackslash(RegexEscapedBackslash),
        Escape(RegexEscape),
        Class(RegexClass),
    }

    pub struct RegexEscapedSlash {
        #[adze::leaf(pattern = r"\\/[^/\\\[\n]*")]
        pub text: String,
    }

    pub struct RegexEscapedBracket {
        #[adze::leaf(pattern = r"\\\[[^/\\\[\n]*")]
        pub text: String,
    }

    pub struct RegexEscapedBackslash {
        #[adze::leaf(pattern = r"\\\\[^/\\\[\n]*")]
        pub text: String,
    }

    pub struct RegexEscape {
        #[adze::leaf(pattern = r"\\[^/\\\[\n]+")]
        pub text: String,
    }

    pub struct RegexClass {
        pub start: RegexClassStart,
        #[adze::repeat]
        pub parts: Vec<RegexClassPart>,
        pub end: RegexClassEnd,
    }

    pub struct RegexClassStart {
        #[adze::leaf(pattern = r"\[[^\]\\\n]*")]
        pub text: String,
    }

    pub enum RegexClassPart {
        EscapedBracket(RegexClassEscapedBracket),
        EscapedBackslash(RegexClassEscapedBackslash),
        Escape(RegexClassEscape),
    }

    pub struct RegexClassEscapedBracket {
        #[adze::leaf(pattern = r"\\\][^\]\\\n]*")]
        pub text: String,
    }

    pub struct RegexClassEscapedBackslash {
        #[adze::leaf(pattern = r"\\\\[^\]\\\n]*")]
        pub text: String,
    }

    pub struct RegexClassEscape {
        #[adze::leaf(pattern = r"\\[^\]\\\n]+")]
        pub text: String,
    }

    /// The closing `]` and the text after it.
    pub struct RegexClassEnd {
        #[adze::leaf(pattern = r"\][^/\\\[\n]*")]
        pub text: String,
    }

    // ---- JSX ----
    //
    // The text between tags follows the same rule as template text: the `>` or
    // `}` in front of it is part of its token, so that no space or `//` is
    // skipped. A nested element therefore has its own type. Its last `>` starts
    // the text of the parent, and the last `>` of an outer element does not.

    pub enum JsxElement {
        Empty(JsxEmptyElement),
        Paired(JsxPairedElement),
    }

    /// `<br />`.
    pub struct JsxEmptyElement {
        pub tag: JsxTag,
        #[adze::leaf(text = "/")]
        _slash: (),
        #[adze::leaf(text = ">")]
        _end: (),
    }

    pub struct JsxPairedElement {
        pub start: JsxStart,
        #[adze::repeat]
        pub children: Vec<JsxChild>,
        pub close: JsxClose,
        #[adze::leaf(text = ">")]
        _end: (),
    }

    /// An element or `{expression}` inside another element, with the text
    /// that follows it.
    pub enum JsxChild {
        Empty(JsxEmptyChild),
        Paired(JsxPairedChild),
        Expression(JsxExpressionChild),
    }

    pub struct JsxEmptyChild {
        pub tag: JsxTag,
        #[adze::leaf(text = "/")]
        _slash: (),
        pub text: JsxText,
    }

    pub struct JsxPairedChild {
        pub start: JsxStart,
        #[adze::repeat]
        pub children: Vec<JsxChild>,
        pub close: JsxClose,
        pub text: JsxText,
    }

    /// `{value}`, `{...values}`, or `{}` around nothing or a comment.
    pub struct JsxExpressionChild {
        #[adze::leaf(text = "{")]
        _open: (),
        pub value: Option<Element>,
        pub text: JsxResume,
    }

    pub struct JsxStart {
        pub tag: JsxStartTag,
        pub text: JsxText,
    }

    pub enum JsxStartTag {
        Element(JsxTag),
        Fragment(JsxFragment),
    }

    /// The `<` of a fragment `<>`.
    pub struct JsxFragment {
        #[adze::leaf(text = "<")]
        _open: (),
    }

    pub struct JsxTag {
        #[adze::leaf(text = "<")]
        _open: (),
        pub name: JsxName,
        #[adze::repeat]
        pub attributes: Vec<JsxAttribute>,
    }

    /// `</name`, or `</` for a fragment. The parser does not compare the name
    /// with the opening tag.
    // One token, so that the parser knows at the `<` that no child follows.
    pub struct JsxClose {
        #[adze::leaf(text = "</")]
        _open: (),
        pub name: Option<JsxName>,
    }

    /// The `>` of a tag and the text after it.
    pub struct JsxText {
        #[adze::leaf(pattern = r">[^<>{}]*")]
        pub text: String,
    }

    /// The `}` of an expression and the text after it.
    pub struct JsxResume {
        #[adze::leaf(pattern = r"\}[^<>{}]*")]
        pub text: String,
    }

    pub enum JsxName {
        Simple(JsxIdentifier),
        Namespaced(JsxNamespacedName),
        Member(JsxMemberName),
    }

    /// A name with hyphens, such as `data-id`. Words that are reserved
    /// elsewhere, such as `class` and `for`, are ordinary names here.
    pub struct JsxIdentifier {
        #[adze::leaf(pattern = r"[\p{ID_Start}_$][\p{ID_Continue}_$\u200c\u200d-]*")]
        pub name: String,
    }

    /// `xlink:href`.
    pub struct JsxNamespacedName {
        pub namespace: JsxIdentifier,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub name: JsxIdentifier,
    }

    /// `Menu.Item`.
    pub struct JsxMemberName {
        pub object: JsxIdentifier,
        #[adze::repeat(non_empty = true)]
        pub properties: Vec<JsxMemberProperty>,
    }

    pub struct JsxMemberProperty {
        #[adze::leaf(text = ".")]
        _dot: (),
        pub name: JsxIdentifier,
    }

    pub enum JsxAttribute {
        Named(JsxNamedAttribute),
        Spread(JsxSpreadAttribute),
    }

    pub struct JsxNamedAttribute {
        pub name: JsxAttributeName,
        pub value: Option<JsxInitializer>,
    }

    pub enum JsxAttributeName {
        Simple(JsxIdentifier),
        Namespaced(JsxNamespacedName),
    }

    pub struct JsxInitializer {
        #[adze::leaf(text = "=")]
        _equals: (),
        pub value: JsxAttributeValue,
    }

    pub enum JsxAttributeValue {
        String(JsxString),
        Expression(JsxExpression),
        Element(Box<JsxElement>),
    }

    /// Unlike a JavaScript string, this can span lines and has no escapes.
    pub struct JsxString {
        #[adze::leaf(pattern = r#""[^"]*"|'[^']*'"#)]
        pub value: String,
    }

    pub struct JsxExpression {
        #[adze::leaf(text = "{")]
        _open: (),
        pub value: AssignmentValue,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    pub struct JsxSpreadAttribute {
        #[adze::leaf(text = "{")]
        _open: (),
        pub spread: SpreadElement,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    // ---- Literals and names ----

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

    pub enum NumberLiteral {
        Decimal(DecimalNumber),
        Hex(HexNumber),
        Binary(BinaryNumber),
        Octal(OctalNumber),
        Separated(SeparatedNumber),
        BigInt(BigIntNumber),
    }

    pub struct DecimalNumber {
        #[adze::leaf(pattern = r"(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?")]
        pub value: String,
    }

    pub struct HexNumber {
        #[adze::leaf(pattern = r"0[xX][0-9a-fA-F]+(_[0-9a-fA-F]+)*")]
        pub value: String,
    }

    pub struct BinaryNumber {
        #[adze::leaf(pattern = r"0[bB][01]+(_[01]+)*")]
        pub value: String,
    }

    pub struct OctalNumber {
        #[adze::leaf(pattern = r"0[oO][0-7]+(_[0-7]+)*")]
        pub value: String,
    }

    /// A number with separators, such as `1_000_000` or `.5e1_0`, or one with a
    /// leading zero. A dot never belongs to an octal number such as `077`.
    // The first alternative that matches wins, so longer forms come first.
    pub struct SeparatedNumber {
        #[adze::leaf(
            pattern = r"((0[0-7]*[89][0-9]*|[1-9][0-9]*(_[0-9]+)*)(\.([0-9]+(_[0-9]+)*)?)?|\.[0-9]+(_[0-9]+)*)([eE][+-]?[0-9]+(_[0-9]+)*)?|0[0-7]+|0(\.([0-9]+(_[0-9]+)*)?)?([eE][+-]?[0-9]+(_[0-9]+)*)?"
        )]
        pub value: String,
    }

    /// `10n`, in any base.
    pub struct BigIntNumber {
        #[adze::leaf(
            pattern = r"(0[xX][0-9a-fA-F]+(_[0-9a-fA-F]+)*|0[bB][01]+(_[01]+)*|0[oO][0-7]+(_[0-7]+)*|0|[1-9][0-9]*(_[0-9]+)*)n"
        )]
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

    // Keywords match the same bytes as this pattern. The lexer breaks the tie
    // in favor of the token declared first, so this stays after every keyword.
    pub struct Identifier {
        #[adze::word]
        #[adze::leaf(pattern = r"[\p{ID_Start}_$][\p{ID_Continue}_$\u200c\u200d]*")]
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
    struct UnicodeWhitespace {
        #[adze::leaf(pattern = r"[\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000\ufeff]")]
        _whitespace: (),
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct LineComment {
        #[adze::leaf(pattern = r"//[^\r\n\u2028\u2029]*")]
        _text: (),
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct BlockComment {
        #[adze::leaf(pattern = r"/\*[^*]*\*+(?:[^/*][^*]*\*+)*/")]
        _text: (),
    }
}

#[cfg(test)]
mod tests;
