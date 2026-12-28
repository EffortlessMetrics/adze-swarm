//! Everyday Go for Adze. See `STATUS.md` for the tested syntax and limits.

#![allow(
    clippy::manual_non_exhaustive,
    reason = "a grammar struct has a private unit field for each fixed token"
)]

#[adze::grammar("go")]
pub mod grammar {
    #[adze::language]
    pub struct SourceFile {
        pub package_clause: PackageClause,
        #[adze::repeat]
        pub declarations: Vec<TopLevelDeclaration>,
        pub terminator: Option<Terminator>,
    }

    pub struct TopLevelDeclaration {
        pub terminator: Terminator,
        pub declaration: Declaration,
    }

    pub struct PackageClause {
        #[adze::leaf(text = "package")]
        _package: (),
        pub name: Identifier,
    }

    pub enum Declaration {
        Import(ImportDeclaration),
        Function(FunctionDeclaration),
        Method(MethodDeclaration),
        Local(LocalDeclaration),
    }

    pub enum LocalDeclaration {
        Constant(ConstDeclaration),
        Variable(VarDeclaration),
        Type(TypeDeclaration),
    }

    // Imports

    pub struct ImportDeclaration {
        #[adze::leaf(text = "import")]
        _import: (),
        pub specs: ImportSpecs,
    }

    pub enum ImportSpecs {
        Single(ImportSpec),
        Group(ImportGroup),
    }

    pub struct ImportGroup {
        #[adze::leaf(text = "(")]
        _open: (),
        pub specs: Option<ImportSpecList>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub struct ImportSpecList {
        pub first: ImportSpec,
        #[adze::repeat]
        pub rest: Vec<NextImportSpec>,
        pub terminator: Option<Terminator>,
    }

    pub struct NextImportSpec {
        pub terminator: Terminator,
        pub spec: ImportSpec,
    }

    pub struct ImportSpec {
        pub alias: Option<ImportAlias>,
        pub path: StringLiteral,
    }

    pub enum ImportAlias {
        Dot(Dot),
        Name(Identifier),
    }

    pub struct Dot {
        #[adze::leaf(text = ".")]
        _dot: (),
    }

    // Constants, variables and types

    pub struct ConstDeclaration {
        #[adze::leaf(text = "const")]
        _const: (),
        pub specs: ConstSpecs,
    }

    pub enum ConstSpecs {
        Single(ConstSpec),
        Group(ConstGroup),
    }

    pub struct ConstGroup {
        #[adze::leaf(text = "(")]
        _open: (),
        pub specs: Option<ConstSpecList>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub struct ConstSpecList {
        pub first: ConstSpec,
        #[adze::repeat]
        pub rest: Vec<NextConstSpec>,
        pub terminator: Option<Terminator>,
    }

    pub struct NextConstSpec {
        pub terminator: Terminator,
        pub spec: ConstSpec,
    }

    pub struct ConstSpec {
        pub names: IdentifierList,
        pub type_name: Option<Type>,
        pub value: Option<Initializer>,
    }

    pub struct VarDeclaration {
        #[adze::leaf(text = "var")]
        _var: (),
        pub specs: VarSpecs,
    }

    pub enum VarSpecs {
        Single(VarSpec),
        Group(VarGroup),
    }

    pub struct VarGroup {
        #[adze::leaf(text = "(")]
        _open: (),
        pub specs: Option<VarSpecList>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub struct VarSpecList {
        pub first: VarSpec,
        #[adze::repeat]
        pub rest: Vec<NextVarSpec>,
        pub terminator: Option<Terminator>,
    }

    pub struct NextVarSpec {
        pub terminator: Terminator,
        pub spec: VarSpec,
    }

    pub struct VarSpec {
        pub names: IdentifierList,
        pub binding: VarBinding,
    }

    pub enum VarBinding {
        Typed(TypedBinding),
        Inferred(Initializer),
    }

    pub struct TypedBinding {
        pub type_name: Type,
        pub value: Option<Initializer>,
    }

    pub struct Initializer {
        #[adze::leaf(text = "=")]
        _equals: (),
        pub values: ExpressionList,
    }

    pub struct TypeDeclaration {
        #[adze::leaf(text = "type")]
        _type: (),
        pub specs: TypeSpecs,
    }

    pub enum TypeSpecs {
        Single(TypeSpec),
        Group(TypeGroup),
    }

    pub struct TypeGroup {
        #[adze::leaf(text = "(")]
        _open: (),
        pub specs: Option<TypeSpecList>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub struct TypeSpecList {
        pub first: TypeSpec,
        #[adze::repeat]
        pub rest: Vec<NextTypeSpec>,
        pub terminator: Option<Terminator>,
    }

    pub struct NextTypeSpec {
        pub terminator: Terminator,
        pub spec: TypeSpec,
    }

    pub struct TypeSpec {
        pub name: Identifier,
        pub type_parameters: Option<TypeParameters>,
        #[adze::leaf(text = "=")]
        pub alias: Option<()>,
        pub type_name: Type,
    }

    // Functions

    pub struct FunctionDeclaration {
        #[adze::leaf(text = "func")]
        _func: (),
        pub name: Identifier,
        pub type_parameters: Option<TypeParameters>,
        pub parameters: ParameterList,
        pub result: Option<FunctionResult>,
        pub body: Option<Block>,
    }

    pub struct MethodDeclaration {
        #[adze::leaf(text = "func")]
        _func: (),
        pub receiver: ParameterList,
        pub name: Identifier,
        pub type_parameters: Option<TypeParameters>,
        pub parameters: ParameterList,
        pub result: Option<FunctionResult>,
        pub body: Option<Block>,
    }

    pub struct TypeParameters {
        #[adze::leaf(text = "[")]
        _open: (),
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub groups: Vec<TypeParameterGroup>,
        #[adze::leaf(text = ",")]
        _trailing_comma: Option<()>,
        #[adze::leaf(text = "]")]
        _close: (),
    }

    pub struct TypeParameterGroup {
        pub names: IdentifierList,
        pub constraint: Constraint,
    }

    pub struct Constraint {
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = "|")] ())]
        pub terms: Vec<ConstraintTerm>,
    }

    pub enum ConstraintTerm {
        Exact(Type),
        Underlying(UnderlyingType),
    }

    pub struct UnderlyingType {
        #[adze::leaf(text = "~")]
        _tilde: (),
        pub type_name: Type,
    }

    #[adze::prec(1)]
    pub struct ParameterOpen {
        #[adze::leaf(text = "(")]
        _open: (),
    }

    pub struct ParameterList {
        pub open: ParameterOpen,
        pub parameters: Option<Parameters>,
        #[adze::leaf(text = ",")]
        _trailing_comma: Option<()>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    // `a, b int` groups two names under one type. `int, string` has types only.
    pub enum Parameters {
        Named(NamedParameters),
        Unnamed(UnnamedParameters),
    }

    pub struct NamedParameters {
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub groups: Vec<NamedParameter>,
    }

    pub struct NamedParameter {
        pub names: IdentifierList,
        pub type_name: ParameterType,
    }

    pub struct UnnamedParameters {
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub types: Vec<ParameterType>,
    }

    pub enum ParameterType {
        Single(Type),
        Variadic(VariadicType),
    }

    pub struct VariadicType {
        #[adze::leaf(text = "...")]
        _ellipsis: (),
        pub element: Type,
    }

    pub enum FunctionResult {
        Parameters(ParameterList),
        Type(UnparenthesizedType),
    }

    // Types

    pub enum Type {
        Plain(UnparenthesizedType),
        Parenthesized(ParenthesizedType),
    }

    pub struct ParenthesizedType {
        #[adze::leaf(text = "(")]
        _open: (),
        pub type_name: Box<Type>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub enum UnparenthesizedType {
        Named(NamedType),
        Pointer(PointerType),
        Literal(TypeLiteral),
    }

    // Types that cannot also be read as an ordinary expression.
    pub enum TypeLiteral {
        Slice(SliceType),
        Array(ArrayType),
        Map(MapType),
        Channel(ChannelType),
        Receive(ReceiveChannelType),
        #[adze::prec(1)]
        Function(FunctionType),
        Struct(StructType),
        Interface(InterfaceType),
    }

    pub struct NamedType {
        pub name: TypeName,
        pub arguments: Option<TypeArguments>,
    }

    pub enum TypeName {
        Local(Identifier),
        Qualified(QualifiedName),
    }

    pub struct QualifiedName {
        pub package: Identifier,
        #[adze::leaf(text = ".")]
        _dot: (),
        pub name: Identifier,
    }

    pub struct TypeArguments {
        #[adze::leaf(text = "[")]
        _open: (),
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub types: Vec<Type>,
        #[adze::leaf(text = ",")]
        _trailing_comma: Option<()>,
        #[adze::leaf(text = "]")]
        _close: (),
    }

    pub struct PointerType {
        #[adze::leaf(text = "*")]
        _star: (),
        pub target: Box<Type>,
    }

    pub struct SliceType {
        #[adze::leaf(text = "[")]
        _open: (),
        #[adze::leaf(text = "]")]
        _close: (),
        pub element: Box<Type>,
    }

    pub struct ArrayType {
        #[adze::leaf(text = "[")]
        _open: (),
        pub length: ArrayLength,
        #[adze::leaf(text = "]")]
        _close: (),
        pub element: Box<Type>,
    }

    pub enum ArrayLength {
        Inferred(InferredLength),
        Fixed(Box<Expression>),
    }

    pub struct InferredLength {
        #[adze::leaf(text = "...")]
        _ellipsis: (),
    }

    pub struct MapType {
        #[adze::leaf(text = "map")]
        _map: (),
        #[adze::leaf(text = "[")]
        _open: (),
        pub key: Box<Type>,
        #[adze::leaf(text = "]")]
        _close: (),
        pub value: Box<Type>,
    }

    pub struct ChannelType {
        #[adze::leaf(text = "chan")]
        _chan: (),
        pub element: ChannelElement,
    }

    pub enum ChannelElement {
        Any(Box<Type>),
        SendOnly(SendOnlyElement),
    }

    pub struct SendOnlyElement {
        pub arrow: SendArrow,
        pub element: Box<Type>,
    }

    pub struct ReceiveChannelType {
        pub receive_only: ReceiveArrow,
        #[adze::leaf(text = "chan")]
        _chan: (),
        pub element: Box<Type>,
    }

    // An arrow joins the channel on its left: `chan<- chan int` sends channels.
    #[adze::prec(2)]
    pub struct SendArrow {
        #[adze::leaf(text = "<-")]
        _arrow: (),
    }

    // Before `chan`, prefer the channel type to a receive expression.
    #[adze::prec(1)]
    pub struct ReceiveArrow {
        #[adze::leaf(text = "<-")]
        _arrow: (),
    }

    pub struct FunctionType {
        #[adze::leaf(text = "func")]
        _func: (),
        pub signature: Signature,
    }

    pub enum Signature {
        Returning(ReturningSignature),
        #[adze::prec(1)]
        Plain(ParameterList),
    }

    // A result belongs to the function type before it, so a following `*T`
    // or `(T)` extends the signature when it can.
    #[adze::prec(2)]
    pub struct ReturningSignature {
        pub parameters: ParameterList,
        pub result: Box<FunctionResult>,
    }

    pub struct StructType {
        #[adze::leaf(text = "struct")]
        _struct: (),
        #[adze::leaf(text = "{")]
        _open: (),
        pub fields: Option<Box<StructFieldList>>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    pub struct StructFieldList {
        pub first: StructField,
        #[adze::repeat]
        pub rest: Vec<NextStructField>,
        pub terminator: Option<Terminator>,
    }

    pub struct NextStructField {
        pub terminator: Terminator,
        pub field: StructField,
    }

    pub struct StructField {
        pub declaration: FieldDeclaration,
        pub tag: Option<StringLiteral>,
    }

    pub enum FieldDeclaration {
        Named(NamedField),
        Embedded(EmbeddedField),
    }

    pub struct NamedField {
        pub names: IdentifierList,
        pub type_name: Type,
    }

    pub struct EmbeddedField {
        pub type_name: EmbeddedType,
    }

    pub enum EmbeddedType {
        Value(NamedType),
        Pointer(EmbeddedPointer),
    }

    pub struct EmbeddedPointer {
        #[adze::leaf(text = "*")]
        _star: (),
        pub target: NamedType,
    }

    pub struct InterfaceType {
        #[adze::leaf(text = "interface")]
        _interface: (),
        #[adze::leaf(text = "{")]
        _open: (),
        pub elements: Option<Box<InterfaceElementList>>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    pub struct InterfaceElementList {
        pub first: InterfaceElement,
        #[adze::repeat]
        pub rest: Vec<NextInterfaceElement>,
        pub terminator: Option<Terminator>,
    }

    pub struct NextInterfaceElement {
        pub terminator: Terminator,
        pub element: InterfaceElement,
    }

    pub enum InterfaceElement {
        Method(MethodSpec),
        Constraint(Constraint),
    }

    pub struct MethodSpec {
        pub name: Identifier,
        pub parameters: ParameterList,
        pub result: Option<FunctionResult>,
    }

    // Statements

    pub struct Block {
        pub open: BlockOpen,
        pub statements: Option<Box<StatementList>>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    // The brace after a function signature starts its body.
    #[adze::prec(3)]
    pub struct BlockOpen {
        #[adze::leaf(text = "{")]
        _open: (),
    }

    pub struct StatementList {
        pub first: Statement,
        #[adze::repeat]
        pub rest: Vec<NextStatement>,
        pub terminator: Option<Terminator>,
    }

    pub struct NextStatement {
        pub terminator: Terminator,
        pub statement: Statement,
    }

    pub enum Statement {
        Declaration(LocalDeclaration),
        Simple(SimpleStatement),
        Return(ReturnStatement),
        If(IfStatement),
        For(ForStatement),
        Switch(SwitchStatement),
        Select(SelectStatement),
        Go(GoStatement),
        Defer(DeferStatement),
        Block(Block),
        Labeled(LabeledStatement),
        Break(BreakStatement),
        Continue(ContinueStatement),
        Goto(GotoStatement),
        Fallthrough(FallthroughStatement),
    }

    pub enum SimpleStatement {
        Expression(Expression),
        Send(SendStatement),
        Increment(IncrementStatement),
        Decrement(DecrementStatement),
        Assignment(AssignmentStatement),
        ShortVariable(ShortVarDeclaration),
    }

    pub struct SendStatement {
        pub channel: Expression,
        #[adze::leaf(text = "<-")]
        _arrow: (),
        pub value: Expression,
    }

    pub struct IncrementStatement {
        pub operand: Expression,
        #[adze::leaf(text = "++")]
        _increment: (),
    }

    pub struct DecrementStatement {
        pub operand: Expression,
        #[adze::leaf(text = "--")]
        _decrement: (),
    }

    pub struct AssignmentStatement {
        pub targets: ExpressionList,
        pub operator: AssignmentOperator,
        pub values: ExpressionList,
    }

    pub enum AssignmentOperator {
        #[adze::leaf(text = "=")]
        Assign,
        #[adze::leaf(text = "+=")]
        Add,
        #[adze::leaf(text = "-=")]
        Subtract,
        #[adze::leaf(text = "*=")]
        Multiply,
        #[adze::leaf(text = "/=")]
        Divide,
        #[adze::leaf(text = "%=")]
        Remainder,
        #[adze::leaf(text = "&=")]
        BitAnd,
        #[adze::leaf(text = "|=")]
        BitOr,
        #[adze::leaf(text = "^=")]
        BitXor,
        #[adze::leaf(text = "<<=")]
        ShiftLeft,
        #[adze::leaf(text = ">>=")]
        ShiftRight,
        #[adze::leaf(text = "&^=")]
        BitClear,
    }

    // The declared level keeps `:=` in the rule, so a range clause or a
    // type switch can share this prefix.
    #[adze::prec(0)]
    pub struct ShortVarDeclaration {
        pub names: ExpressionList,
        #[adze::leaf(text = ":=")]
        _define: (),
        pub values: ExpressionList,
    }

    pub struct ReturnStatement {
        #[adze::leaf(text = "return")]
        _return: (),
        pub values: Option<ExpressionList>,
    }

    pub struct StatementInitializer {
        pub statement: SimpleStatement,
        pub terminator: Terminator,
    }

    pub struct IfStatement {
        #[adze::leaf(text = "if")]
        _if: (),
        pub header: IfHeader,
        pub body: Block,
        pub else_clause: Option<ElseClause>,
    }

    pub enum IfHeader {
        Condition(Expression),
        Initialized(InitializedCondition),
    }

    pub struct InitializedCondition {
        pub initializer: StatementInitializer,
        pub condition: Expression,
    }

    pub struct ElseClause {
        #[adze::leaf(text = "else")]
        _else: (),
        pub body: ElseBody,
    }

    pub enum ElseBody {
        If(Box<IfStatement>),
        Block(Block),
    }

    pub struct ForStatement {
        #[adze::leaf(text = "for")]
        _for: (),
        pub header: Option<ForHeader>,
        pub body: Block,
    }

    pub enum ForHeader {
        Condition(Expression),
        Clause(ForClause),
        Range(RangeClause),
    }

    pub struct ForClause {
        pub initializer: ForInitializer,
        pub condition: ForCondition,
        pub post: Option<SimpleStatement>,
    }

    // A line end closes a part that is present. A missing part needs its `;`.
    pub enum ForInitializer {
        #[adze::leaf(text = ";")]
        Missing,
        Present(StatementInitializer),
    }

    pub enum ForCondition {
        #[adze::leaf(text = ";")]
        Missing,
        Present(TerminatedCondition),
    }

    pub struct TerminatedCondition {
        pub condition: Expression,
        pub terminator: Terminator,
    }

    pub struct RangeClause {
        pub target: Option<RangeTarget>,
        #[adze::leaf(text = "range")]
        _range: (),
        pub value: Expression,
    }

    pub enum RangeTarget {
        Define(RangeDefinition),
        Assign(RangeAssignment),
    }

    #[adze::prec(0)]
    pub struct RangeDefinition {
        pub names: ExpressionList,
        #[adze::leaf(text = ":=")]
        _define: (),
    }

    pub struct RangeAssignment {
        pub targets: ExpressionList,
        #[adze::leaf(text = "=")]
        _equals: (),
    }

    pub struct SwitchStatement {
        #[adze::leaf(text = "switch")]
        _switch: (),
        pub header: SwitchHeader,
    }

    pub enum SwitchHeader {
        Plain(SwitchKind),
        Initialized(InitializedSwitch),
    }

    pub struct InitializedSwitch {
        pub initializer: StatementInitializer,
        pub kind: SwitchKind,
    }

    pub enum SwitchKind {
        Expression(ExpressionSwitch),
        Type(TypeSwitch),
    }

    pub struct ExpressionSwitch {
        pub value: Option<Expression>,
        #[adze::leaf(text = "{")]
        _open: (),
        #[adze::repeat]
        pub clauses: Vec<ExpressionCaseClause>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    pub struct ExpressionCaseClause {
        pub guard: ExpressionCaseGuard,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub statements: Option<Box<StatementList>>,
    }

    pub enum ExpressionCaseGuard {
        Case(ExpressionCase),
        Default(DefaultKeyword),
    }

    pub struct ExpressionCase {
        #[adze::leaf(text = "case")]
        _case: (),
        pub values: ExpressionList,
    }

    pub struct DefaultKeyword {
        #[adze::leaf(text = "default")]
        _default: (),
    }

    pub struct TypeSwitch {
        pub guard: TypeSwitchGuard,
        #[adze::leaf(text = "{")]
        _open: (),
        #[adze::repeat]
        pub clauses: Vec<TypeCaseClause>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    pub enum TypeSwitchGuard {
        Bound(BoundTypeSwitchGuard),
        Plain(TypeSwitchValue),
    }

    #[adze::prec(0)]
    pub struct BoundTypeSwitchGuard {
        pub name: ExpressionList,
        #[adze::leaf(text = ":=")]
        _define: (),
        pub value: TypeSwitchValue,
    }

    #[adze::prec(0)]
    pub struct TypeSwitchValue {
        pub value: PrimaryExpression,
        #[adze::leaf(text = ".")]
        _dot: (),
        #[adze::leaf(text = "(")]
        _open: (),
        #[adze::leaf(text = "type")]
        _type: (),
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub struct TypeCaseClause {
        pub guard: TypeCaseGuard,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub statements: Option<Box<StatementList>>,
    }

    pub enum TypeCaseGuard {
        Case(TypeCase),
        Default(DefaultKeyword),
    }

    pub struct TypeCase {
        #[adze::leaf(text = "case")]
        _case: (),
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub types: Vec<Type>,
    }

    pub struct SelectStatement {
        #[adze::leaf(text = "select")]
        _select: (),
        #[adze::leaf(text = "{")]
        _open: (),
        #[adze::repeat]
        pub clauses: Vec<CommunicationClause>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    pub struct CommunicationClause {
        pub guard: CommunicationGuard,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub statements: Option<Box<StatementList>>,
    }

    pub enum CommunicationGuard {
        Case(CommunicationCase),
        Default(DefaultKeyword),
    }

    pub struct CommunicationCase {
        #[adze::leaf(text = "case")]
        _case: (),
        pub statement: SimpleStatement,
    }

    pub struct GoStatement {
        #[adze::leaf(text = "go")]
        _go: (),
        pub call: Expression,
    }

    pub struct DeferStatement {
        #[adze::leaf(text = "defer")]
        _defer: (),
        pub call: Expression,
    }

    pub struct LabeledStatement {
        pub label: Identifier,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub statement: Box<Statement>,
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

    pub struct GotoStatement {
        #[adze::leaf(text = "goto")]
        _goto: (),
        pub label: Identifier,
    }

    pub struct FallthroughStatement {
        #[adze::leaf(text = "fallthrough")]
        _fallthrough: (),
    }

    // Expressions

    pub struct ExpressionList {
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub expressions: Vec<Expression>,
    }

    pub enum Expression {
        #[adze::prec_left(4)]
        Or(
            Box<Expression>,
            #[adze::leaf(text = "||")] (),
            Box<Expression>,
        ),
        #[adze::prec_left(5)]
        And(
            Box<Expression>,
            #[adze::leaf(text = "&&")] (),
            Box<Expression>,
        ),
        #[adze::prec_left(6)]
        Equal(
            Box<Expression>,
            #[adze::leaf(text = "==")] (),
            Box<Expression>,
        ),
        #[adze::prec_left(6)]
        NotEqual(
            Box<Expression>,
            #[adze::leaf(text = "!=")] (),
            Box<Expression>,
        ),
        #[adze::prec_left(6)]
        Less(
            Box<Expression>,
            #[adze::leaf(text = "<")] (),
            Box<Expression>,
        ),
        #[adze::prec_left(6)]
        LessEqual(
            Box<Expression>,
            #[adze::leaf(text = "<=")] (),
            Box<Expression>,
        ),
        #[adze::prec_left(6)]
        Greater(
            Box<Expression>,
            #[adze::leaf(text = ">")] (),
            Box<Expression>,
        ),
        #[adze::prec_left(6)]
        GreaterEqual(
            Box<Expression>,
            #[adze::leaf(text = ">=")] (),
            Box<Expression>,
        ),
        #[adze::prec_left(7)]
        Add(
            Box<Expression>,
            #[adze::leaf(text = "+")] (),
            Box<Expression>,
        ),
        #[adze::prec_left(7)]
        Subtract(
            Box<Expression>,
            #[adze::leaf(text = "-")] (),
            Box<Expression>,
        ),
        #[adze::prec_left(7)]
        BitOr(
            Box<Expression>,
            #[adze::leaf(text = "|")] (),
            Box<Expression>,
        ),
        #[adze::prec_left(7)]
        BitXor(
            Box<Expression>,
            #[adze::leaf(text = "^")] (),
            Box<Expression>,
        ),
        #[adze::prec_left(8)]
        Multiply(
            Box<Expression>,
            #[adze::leaf(text = "*")] (),
            Box<Expression>,
        ),
        #[adze::prec_left(8)]
        Divide(
            Box<Expression>,
            #[adze::leaf(text = "/")] (),
            Box<Expression>,
        ),
        #[adze::prec_left(8)]
        Remainder(
            Box<Expression>,
            #[adze::leaf(text = "%")] (),
            Box<Expression>,
        ),
        #[adze::prec_left(8)]
        ShiftLeft(
            Box<Expression>,
            #[adze::leaf(text = "<<")] (),
            Box<Expression>,
        ),
        #[adze::prec_left(8)]
        ShiftRight(
            Box<Expression>,
            #[adze::leaf(text = ">>")] (),
            Box<Expression>,
        ),
        #[adze::prec_left(8)]
        BitAnd(
            Box<Expression>,
            #[adze::leaf(text = "&")] (),
            Box<Expression>,
        ),
        #[adze::prec_left(8)]
        BitClear(
            Box<Expression>,
            #[adze::leaf(text = "&^")] (),
            Box<Expression>,
        ),
        Unary(Box<UnaryExpression>),
        // A brace after a header expression starts the statement body, so
        // `if x == y {` does not read `y {` as a composite literal.
        #[adze::prec(2)]
        Primary(Box<PrimaryExpression>),
        // A type such as `[]T` cannot end a header, so its brace always starts
        // a literal.
        #[adze::prec(0)]
        Type(Box<TypeLiteral>),
    }

    #[adze::prec(9)]
    pub struct UnaryExpression {
        pub operator: UnaryOperator,
        pub operand: Expression,
    }

    pub enum UnaryOperator {
        #[adze::leaf(text = "+")]
        Plus,
        #[adze::leaf(text = "-")]
        Negate,
        #[adze::leaf(text = "!")]
        Not,
        #[adze::leaf(text = "^")]
        Complement,
        #[adze::leaf(text = "*")]
        Dereference,
        #[adze::leaf(text = "&")]
        AddressOf,
        #[adze::leaf(text = "<-")]
        Receive,
    }

    pub enum PrimaryExpression {
        Name(Identifier),
        Literal(Literal),
        Function(FunctionLiteral),
        Composite(CompositeLiteral),
        Parenthesized(ParenthesizedExpression),
        Selector(SelectorExpression),
        Subscript(SubscriptExpression),
        TypeAssertion(TypeAssertionExpression),
        Call(CallExpression),
        Conversion(TypeConversionExpression),
    }

    pub struct ParenthesizedExpression {
        #[adze::leaf(text = "(")]
        _open: (),
        pub expression: Expression,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    #[adze::prec(0)]
    pub struct SelectorExpression {
        pub operand: Box<PrimaryExpression>,
        #[adze::leaf(text = ".")]
        _dot: (),
        pub field: Identifier,
    }

    #[adze::prec(0)]
    pub struct TypeAssertionExpression {
        pub operand: Box<PrimaryExpression>,
        #[adze::leaf(text = ".")]
        _dot: (),
        #[adze::leaf(text = "(")]
        _open: (),
        pub type_name: Type,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub struct SubscriptExpression {
        pub operand: Box<PrimaryExpression>,
        #[adze::leaf(text = "[")]
        _open: (),
        pub subscript: Subscript,
        #[adze::leaf(text = "]")]
        _close: (),
    }

    // An index and explicit type arguments have the same syntax.
    pub enum Subscript {
        Index(IndexArguments),
        Slice(SliceBounds),
    }

    pub struct IndexArguments {
        pub arguments: ExpressionList,
        #[adze::leaf(text = ",")]
        _trailing_comma: Option<()>,
    }

    pub struct SliceBounds {
        pub low: Option<Expression>,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub high: Option<Expression>,
        pub capacity: Option<SliceCapacity>,
    }

    pub struct SliceCapacity {
        #[adze::leaf(text = ":")]
        _colon: (),
        pub value: Expression,
    }

    pub struct CallExpression {
        pub function: Box<PrimaryExpression>,
        #[adze::leaf(text = "(")]
        _open: (),
        pub arguments: Option<ExpressionList>,
        #[adze::leaf(text = "...")]
        pub spread: Option<()>,
        #[adze::leaf(text = ",")]
        _trailing_comma: Option<()>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub struct TypeConversionExpression {
        pub type_name: TypeLiteral,
        #[adze::leaf(text = "(")]
        _open: (),
        pub operand: Expression,
        #[adze::leaf(text = ",")]
        _trailing_comma: Option<()>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    pub struct FunctionLiteral {
        pub signature: FunctionType,
        pub body: Block,
    }

    pub struct CompositeLiteral {
        pub type_name: CompositeType,
        pub value: LiteralValue,
    }

    pub enum CompositeType {
        Named(Box<PrimaryExpression>),
        Literal(TypeLiteral),
    }

    pub struct LiteralValue {
        pub open: LiteralOpen,
        #[adze::repeat]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub elements: Vec<LiteralElement>,
        #[adze::leaf(text = ",")]
        _trailing_comma: Option<()>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    #[adze::prec(1)]
    pub struct LiteralOpen {
        #[adze::leaf(text = "{")]
        _open: (),
    }

    pub enum LiteralElement {
        Keyed(KeyedElement),
        Value(ElementValue),
    }

    pub struct KeyedElement {
        pub key: ElementValue,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub value: ElementValue,
    }

    pub enum ElementValue {
        Expression(Expression),
        Literal(LiteralValue),
    }

    pub enum Literal {
        Integer(IntegerLiteral),
        Float(FloatLiteral),
        Imaginary(ImaginaryLiteral),
        String(StringLiteral),
        Rune(RuneLiteral),
    }

    pub enum IntegerLiteral {
        Decimal(DecimalInteger),
        Hexadecimal(HexadecimalInteger),
        Octal(OctalInteger),
        Binary(BinaryInteger),
    }

    pub struct DecimalInteger {
        #[adze::leaf(pattern = r"0|[1-9][0-9_]*")]
        pub value: String,
    }

    pub struct HexadecimalInteger {
        #[adze::leaf(pattern = r"0[xX][0-9a-fA-F_]+")]
        pub value: String,
    }

    pub struct OctalInteger {
        #[adze::leaf(pattern = r"0[oO]?[0-7_]+")]
        pub value: String,
    }

    pub struct BinaryInteger {
        #[adze::leaf(pattern = r"0[bB][01_]+")]
        pub value: String,
    }

    pub enum FloatLiteral {
        Decimal(DecimalFloat),
        Hexadecimal(HexadecimalFloat),
    }

    pub struct DecimalFloat {
        #[adze::leaf(
            pattern = r"([0-9][0-9_]*\.[0-9_]*|\.[0-9][0-9_]*)([eE][+-]?[0-9_]+)?|[0-9][0-9_]*[eE][+-]?[0-9_]+"
        )]
        pub value: String,
    }

    pub struct HexadecimalFloat {
        #[adze::leaf(pattern = r"0[xX][0-9a-fA-F_]*(\.[0-9a-fA-F_]*)?[pP][+-]?[0-9_]+")]
        pub value: String,
    }

    pub struct ImaginaryLiteral {
        #[adze::leaf(
            pattern = r"(0[xX][0-9a-fA-F_]*(\.[0-9a-fA-F_]*)?([pP][+-]?[0-9_]+)?|0[oO][0-7_]+|0[bB][01_]+|[0-9][0-9_]*(\.[0-9_]*)?([eE][+-]?[0-9_]+)?|\.[0-9][0-9_]*([eE][+-]?[0-9_]+)?)i"
        )]
        pub value: String,
    }

    pub enum StringLiteral {
        Interpreted(InterpretedString),
        Raw(RawString),
    }

    pub struct InterpretedString {
        #[adze::leaf(pattern = r#""([^"\\\n]|\\[^\n])*""#)]
        pub value: String,
    }

    pub struct RawString {
        // Go leaves carriage returns out of a raw string's value.
        #[adze::leaf(pattern = r"`[^`]*`", transform = |text| text.replace('\r', ""))]
        pub value: String,
    }

    pub struct RuneLiteral {
        #[adze::leaf(pattern = r"'([^'\\\n]|\\[^\n][0-9a-fA-F]*)'")]
        pub value: String,
    }

    pub struct Terminator {
        #[adze::leaf(pattern = r"[\n;]")]
        _terminator: (),
    }

    pub struct IdentifierList {
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub names: Vec<Identifier>,
    }

    // Keywords and identifiers can match the same bytes. The earlier
    // declaration wins, so keep this after every keyword.
    pub struct Identifier {
        #[adze::word]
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
    struct LineComment {
        #[adze::leaf(pattern = r"//[^\n]*")]
        _text: (),
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct BlockComment {
        #[adze::leaf(pattern = r"/\*[^*]*\*+(?:[^/*][^*]*\*+)*/")]
        _text: (),
    }
}

/// Return the selected syntax tree without converting Go values.
///
/// The root starts at the first token. [`grammar::parse`] returns the typed
/// tree and [`grammar::parse_document`] keeps the diagnostics of broken source.
pub fn parse(source: &str) -> Result<adze::pure_parser::ParsedNode, Box<dyn std::error::Error>> {
    use adze::pure_parser::ParsedNode;

    struct Syntax(Option<ParsedNode>);
    impl adze::Extract<Syntax> for Syntax {
        type LeafFn = ();
        fn extract(node: Option<&ParsedNode>, _: &[u8], _: usize, _: Option<&()>) -> Self {
            Self(node.cloned())
        }
    }
    let Syntax(root) = adze::__private::parse_with_identity::<Syntax>(
        source,
        grammar::language(),
        Some(&grammar::START_IDENTITY),
    )
    .map_err(|errors| -> Box<dyn std::error::Error> {
        match errors.into_iter().next() {
            Some(error) => Box::new(error),
            None => "Go parser returned no syntax or diagnostic".into(),
        }
    })?;
    root.ok_or_else(|| "Go parser returned no root".into())
}
