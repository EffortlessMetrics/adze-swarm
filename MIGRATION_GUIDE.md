# Legacy Tree-sitter migration notes for Adze 0.6.0

For the current parser, see [Upgrade an existing Adze parser](docs/how-to/upgrade-a-parser.md)
or [Migrating from Tree-sitter](docs/reference/migrating-from-tree-sitter.md).
The examples below describe 0.6.0. Check the [support tiers](docs/status/SUPPORT_TIERS.md)
for current compatibility and limitations.

## Breaking Changes in v0.6.0

### SymbolMetadata Structure Changes

**BREAKING CHANGE**: The `SymbolMetadata` struct has been significantly enhanced for GLR grammar normalization. **All existing code using SymbolMetadata must be updated.**

**Old Structure (v0.5 and earlier):**
```rust
pub struct SymbolMetadata {
    pub name: String,
    pub is_visible: bool,    // REMOVED
    pub is_terminal: bool,   // CHANGED
    pub named: bool,         // Limited functionality
}
```

**New Structure (v0.6.0+):**
```rust
pub struct SymbolMetadata {
    pub name: String,
    pub visible: bool,       // Renamed from is_visible
    pub named: bool,         // Enhanced functionality
    pub hidden: bool,        // NEW: Hidden symbol marker for extras
    pub terminal: bool,      // Renamed from is_terminal
    
    // GLR grammar normalization extensions
    pub is_terminal: bool,   // NEW: GLR core terminal compatibility
    pub is_extra: bool,      // NEW: Extra symbol marker (whitespace/comments)
    pub is_fragile: bool,    // NEW: Fragile token marker for error recovery
    pub symbol_id: SymbolId, // NEW: Unique symbol identifier for GLR mapping
}
```

### Migration Steps

**Step 1: Update field names**
```rust
// OLD CODE (v0.5 and earlier)
if symbol.is_visible {
    // Process visible symbol
}
if symbol.is_terminal {
    // Process terminal symbol
}

// NEW CODE (v0.6.0+)
if symbol.visible {
    // Process visible symbol
}
if symbol.terminal {
    // Process terminal symbol
}
```

**Step 2: Handle new GLR-specific fields**
```rust
// NEW: Check for extra symbols (whitespace, comments)
if symbol.is_extra {
    // Handle extra symbols appropriately
    return None; // Skip in AST construction
}

// NEW: Check for fragile tokens (error recovery)
if symbol.is_fragile {
    // Special handling for fragile tokens
    apply_error_recovery_strategy();
}

// NEW: Use symbol_id for GLR operations
let glr_symbol = GLRSymbol::new(symbol.symbol_id, symbol.is_terminal);
```

**Step 3: Update SymbolMetadata construction**
```rust
// OLD CODE
let metadata = SymbolMetadata {
    name: "identifier".to_string(),
    is_visible: true,
    is_terminal: false,
    named: true,
};

// NEW CODE
let metadata = SymbolMetadata {
    name: "identifier".to_string(),
    visible: true,
    named: true,
    hidden: false,
    terminal: false,
    // GLR extensions
    is_terminal: false,
    is_extra: false,
    is_fragile: false,
    symbol_id: SymbolId::new(42),
};
// Validate the metadata
metadata.validate()?;
```

### Memory Safety Updates

**FFI Safety**: All FFI operations now use safe mock language approach to prevent segmentation faults:
```rust
// OLD: Direct FFI calls (could segfault)
extern "C" fn unsafe_ffi_call(lang: *const TSLanguage) -> *const TSParseTable;

// NEW: Safe mock language approach
let mock_language = create_safe_mock_language();
assert!(mock_language.is_valid());
let parse_table = mock_language.get_parse_table_safely()?;
```

**Span Validation**: All span operations now include proactive bounds checking:
```rust
// OLD: Direct span access (could panic)
let span = &input[start..end];

// NEW: Validated span access
let span = safe_span_access(input, start, end)?;

fn safe_span_access(input: &[u8], start: usize, end: usize) -> Result<&[u8], ParseError> {
    if start <= end && end <= input.len() {
        Ok(&input[start..end])
    } else {
        Err(ParseError::InvalidSpan { start, end, len: input.len() })
    }
}
```

## Quick Start

### 1. Basic Grammar Migration with v0.6.0 Safety

**Tree-sitter (JavaScript):**
```javascript
module.exports = grammar({
  name: 'my_language',
  
  rules: {
    source_file: $ => repeat($.statement),
    
    statement: $ => choice(
      $.expression_statement,
      $.if_statement
    ),
    
    expression_statement: $ => seq(
      $.expression,
      ';'
    ),
    
    expression: $ => choice(
      $.identifier,
      $.number
    ),
    
    identifier: $ => /[a-zA-Z_]\w*/,
    number: $ => /\d+/
  }
});
```

**Adze:**
```rust
#[adze::grammar("my_language")]
mod grammar {
    #[adze::language]
    pub struct SourceFile {
        statements: Vec<Statement>,
    }
    
    pub enum Statement {
        Expression(ExpressionStatement),
        If(IfStatement),
    }
    
    pub struct ExpressionStatement {
        expression: Expression,
        #[adze::leaf(text = ";")]
        semicolon: (),
    }
    
    pub enum Expression {
        Identifier(
            #[adze::leaf(pattern = r"[a-zA-Z_]\w*")]
            String
        ),
        Number(
            #[adze::leaf(pattern = r"\d+")]
            u32
        ),
    }
}
```

### 2. Precedence and Associativity

**Tree-sitter:**
```javascript
expression: $ => choice(
  prec.left(2, seq($.expression, '*', $.expression)),
  prec.left(1, seq($.expression, '+', $.expression)),
  $.primary
)
```

**Adze:**
```rust
pub enum Expression {
    #[adze::prec_left(2)]
    Multiply(
        Box<Expression>,
        #[adze::leaf(text = "*")] (),
        Box<Expression>
    ),
    
    #[adze::prec_left(1)]
    Add(
        Box<Expression>,
        #[adze::leaf(text = "+")] (),
        Box<Expression>
    ),
    
    Primary(Primary),
}
```

### 3. Field Names

**Tree-sitter:**
```javascript
function_declaration: $ => seq(
  'function',
  field('name', $.identifier),
  field('parameters', $.parameter_list),
  field('body', $.block)
)
```

**Adze:**
```rust
pub struct FunctionDeclaration {
    #[adze::leaf(text = "function")]
    keyword: (),
    
    #[adze::field("name")]
    name: Identifier,
    
    #[adze::field("parameters")]
    parameters: ParameterList,
    
    #[adze::field("body")]
    body: Block,
}
```

### 4. Repetition and Options

**Tree-sitter:**
```javascript
parameter_list: $ => seq(
  '(',
  optional(seq(
    $.parameter,
    repeat(seq(',', $.parameter))
  )),
  ')'
)
```

**Adze:**
```rust
pub struct ParameterList {
    #[adze::leaf(text = "(")]
    lparen: (),
    
    #[adze::delimited(
        #[adze::leaf(text = ",")]
        ()
    )]
    parameters: Vec<Parameter>,
    
    #[adze::leaf(text = ")")]
    rparen: (),
}
```

### 5. External Scanners

**Tree-sitter (C):**
```c
enum TokenType {
  INDENT,
  DEDENT,
  NEWLINE
};

void *tree_sitter_python_external_scanner_create() {
  return calloc(1, sizeof(Scanner));
}

bool tree_sitter_python_external_scanner_scan(
  void *payload,
  TSLexer *lexer,
  const bool *valid_symbols
) {
  Scanner *scanner = (Scanner *)payload;
  // Scanning logic...
}
```

**Adze:**
```rust
use adze::external_scanner::{ExternalScanner, Lexer, ScanResult};

#[derive(Default)]
struct PythonScanner {
    indent_stack: Vec<usize>,
}

impl ExternalScanner for PythonScanner {
    fn scan(&mut self, lexer: &mut Lexer, valid_symbols: &[bool]) -> ScanResult {
        if valid_symbols[NEWLINE] && lexer.lookahead() == '\n' {
            lexer.advance(false);
            lexer.mark_end();
            lexer.result_symbol(NEWLINE);
            
            // Handle indentation...
            
            return ScanResult::Found;
        }
        ScanResult::NotFound
    }
}
```

### 6. Extras and Word

**Tree-sitter:**
```javascript
module.exports = grammar({
  name: 'my_language',
  
  extras: $ => [
    /\s/,
    $.comment
  ],
  
  word: $ => $.identifier,
  
  rules: {
    // ...
  }
});
```

**Adze:**
```rust
#[adze::grammar("my_language")]
mod grammar {
    #[adze::extra]
    pub enum Extra {
        Whitespace(
            #[adze::leaf(pattern = r"\s")]
            ()
        ),
        Comment(Comment),
    }
    
    #[adze::word]
    pub struct Identifier {
        #[adze::leaf(pattern = r"[a-zA-Z_]\w*")]
        value: String,
    }
}
```

## Advanced Migration

### Conflicts

**Tree-sitter:**
```javascript
conflicts: $ => [
  [$.type_expression, $.primary_expression]
]
```

**Adze:**
```rust
// Handled automatically by GLR parsing
// Or use explicit precedence annotations
```

### Dynamic Precedence

**Tree-sitter:**
```javascript
prec.dynamic(1, $.expression)
```

**Adze:**
```rust
#[adze::prec_dynamic(1)]
Expression(Box<Expression>)
```

### Inline Rules

**Tree-sitter:**
```javascript
inline: $ => [
  $._expression,
  $._statement
]
```

**Adze:**
```rust
// Use Rust's type system instead
type Expression = ExpressionImpl;
type Statement = StatementImpl;
```

## Build System Migration

### Tree-sitter:
```javascript
// binding.gyp, package.json, etc.
```

### Adze:
```toml
# Cargo.toml
[dependencies]
adze = "0.4.5"

[build-dependencies]
adze-tool = "0.4.5"
```

```rust
// build.rs
fn main() {
    adze_tool::build_parsers(&PathBuf::from("src/grammar.rs"));
}
```

## Query Migration

Adze supports a [subset of Tree-sitter queries](docs/reference/query-compatibility.md).
Test each query against your own grammar. `#match?` looks for
the expression anywhere in the captured text, so anchor a prefix with `^`:

```scheme
(function_declaration
  name: (identifier) @function.name
  body: (block) @function.body)

(#match? @function.name "^test_")
```

## Performance Tips

1. **Use `Box<T>` for recursive types** to avoid infinite size
2. **Prefer enums over choices** for better performance
3. **Use field names** for better incremental parsing
4. **Enable table compression** in release builds

## Common Pitfalls

### 1. Token Transformation
```rust
// Wrong: transform returns wrong type
#[adze::leaf(pattern = r"\d+", transform = |s| s)]

// Correct: parse the number and report one that is out of range
#[adze::leaf(pattern = r"\d+", try_transform = |s: &str| s.parse::<u32>())]
```

### 2. Missing Extras
```rust
// Don't forget to mark whitespace as extra
#[adze::extra]
struct Whitespace {
    #[adze::leaf(pattern = r"\s+")]
    _ws: (),
}
```

### 3. Recursive Types
```rust
// Wrong: infinite size
pub enum Expr {
    Binary(Expr, Op, Expr)
}

// Correct: use Box
pub enum Expr {
    Binary(Box<Expr>, Op, Box<Expr>)
}
```

## Testing Migration

### Tree-sitter:
```javascript
const parser = require('tree-sitter-my-language');
// Test with tree-sitter CLI
```

### Adze:
```rust
#[test]
fn test_parsing() {
    let result = grammar::parse("let x = 42;");
    assert!(result.is_ok());
}
```

## Tool Compatibility

For a current migration, run the [Tree-sitter adapter example](docs/reference/migrating-from-tree-sitter.md).
Check the [supported tree operations](docs/reference/tree-sitter-compatibility.md)
and [query subset](docs/reference/query-compatibility.md) against your own grammar
before reusing highlighting queries.

The [LSP prototype](docs/how-to/generate-lsp.md) writes files for inspection.
A runnable language server and editor integration require additional work.
Adze does not generate a VS Code extension.

## GLR Runtime Migration (September 2025)

### Enhanced GLR Capabilities

These historical notes describe the design in 0.6.0. For current guarantees,
check the [support tiers](docs/status/SUPPORT_TIERS.md).

**New GLR Features:**
- **Multi-Action Cells**: Handle shift/reduce and reduce/reduce conflicts automatically
- **Ambiguous Grammar Support**: Parse inherently ambiguous grammars without manual resolution
- **Advanced Conflict Resolution**: Intelligent conflict handling with precedence preservation
- **Memory-Safe Operations**: All GLR operations include comprehensive safety validation

**Migration to GLR Runtime:**
```rust
// Old: Simple LR parser (limited to unambiguous grammars)
let parser = Parser::new(simple_grammar);
let result = parser.parse(input)?; // Could fail on conflicts

// New: GLR parser (handles ambiguous grammars)  
let mut parser = Parser::new();
parser.set_language(glr_language)?; // Validates GLR requirements
let result = parser.parse_utf8(input, None)?; // Handles conflicts automatically
```

### GLR Integration Testing

**Test your grammar with GLR features:**
```bash
# Test GLR grammar normalization
cargo test -p adze-glr-core test_complex_symbols_not_normalized

# Validate GLR runtime integration
cargo test -p adze-runtime test_glr_integration -- --nocapture

# Test performance with GLR features
ADZE_LOG_PERFORMANCE=true cargo test glr_performance_test
```

### Query Matching API Changes (PR #54)

**Breaking Change**: The `QueryMatcher` constructor now requires a `symbol_metadata` parameter for proper node metadata validation during pattern matching.

**Before (v0.5.x):**
```rust
let matcher = QueryMatcher::new(&query, source);
let matches = matcher.matches(&parse_tree);
```

**After (v0.6.x):**
```rust
let metadata = language.symbol_metadata(); // Get symbol metadata array
let matcher = QueryMatcher::new(&query, source, &metadata);
let matches = matcher.matches(&parse_tree);
```

**QueryMatches Iterator Changes:**
```rust
// Before
let matches = QueryMatches::new(&query, &root, source);

// After - with symbol metadata support
let matches = QueryMatches::new(&query, &root, source, &metadata);
```

**Behavioral Changes:**
1. **Named Node Filtering**: Patterns now properly distinguish between named and anonymous nodes based on metadata
2. **Extra Node Skipping**: Comments and whitespace nodes marked as "extra" are automatically skipped
3. **Memory Safety**: Null-safe metadata access prevents crashes with malformed grammars
4. **Performance**: Efficient symbol lookup using SymbolId indexing

**Migration Strategy:**
```rust
// Add this helper to get metadata from your language
fn get_symbol_metadata(language: &Language) -> Vec<SymbolMetadata> {
    // Implementation depends on your specific language struct
    language.symbol_metadata().to_vec()
}

// Update all QueryMatcher usage sites
let metadata = get_symbol_metadata(&language);
let matcher = QueryMatcher::new(&query, source, &metadata);
```

**Pattern Matching Improvements:**
- Patterns targeting named nodes (like `(function_definition)`) now only match actual named symbols
- Patterns targeting anonymous tokens (like `"{"`, `"}"`) work as before
- Mixed patterns automatically filter between named and anonymous nodes based on context

## Performance Comparison

The original 0.6.0 comparisons lack reproducible measurements. See
[performance baselines](docs/perf/baselines.md) for the scope and limits
of the available evidence.

## Next Steps

1. **Quick Start**: [Getting Started](./QUICK_START.md)
2. **Browse Examples**: [Example Grammars](./example/)
3. [Inspect the LSP generator prototype](docs/how-to/generate-lsp.md)
4. [Report an issue](https://github.com/EffortlessMetrics/adze-swarm/issues)

Adze is usable today for macro-authored grammars; the GLR conflict generation and table roundtrip pipelines are still evolving.
