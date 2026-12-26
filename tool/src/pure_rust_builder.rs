// Pure-Rust parser builder that uses the new IR and GLR infrastructure
//! Pure-Rust parser builder bypassing C code generation.

// This module replaces the old Tree-sitter C generation with pure Rust code

use crate::grammar_js::{GrammarJsConverter, parse_grammar_js_v2};
use adze_glr_core::Action;
use adze_ir::{Grammar, ProductionId, Rule, Symbol};
use anyhow::{Context, Result};
use serde_json::Value;
use std::fs;
use std::path::Path;

#[cfg(debug_assertions)]
macro_rules! debug_trace {
    ($($arg:tt)*) => {
        if std::env::var("RUST_LOG")
            .ok()
            .unwrap_or_default()
            .contains("debug")
        {
            eprintln!($($arg)*);
        }
    };
}

/// File diagnostics are best effort. Never use a grammar name as a path,
/// overwrite another build's trace, or fall back to a shared temporary file.
#[cfg(any(debug_assertions, feature = "build_parsers"))]
pub(crate) fn open_builder_debug_file(out_dir: &str) -> Option<fs::File> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    if !matches!(
        std::env::var("ADZE_DEBUG_FILE").as_deref(),
        Ok("1" | "true")
    ) {
        return None;
    }
    let dir = Path::new(out_dir);
    fs::create_dir_all(dir).ok()?;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    // Process IDs can be reused across builds in the same output directory.
    for _ in 0..32 {
        let index = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("adze-debug-{}-{index}.log", std::process::id()));
        match options.open(path) {
            Ok(file) => return Some(file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => break,
        }
    }
    None
}

#[cfg(debug_assertions)]
macro_rules! debug_file_writeln {
    ($dst:expr, $($arg:tt)*) => {
        if let Some(file) = $dst.as_mut() {
            let _ = writeln!(file, $($arg)*);
        }
    };
}

mod build_pipeline;
mod vector_fields;

/// Options for building a parser
#[derive(Debug, Clone)]
pub struct BuildOptions {
    /// Output directory for generated files
    pub out_dir: String,
    /// Whether to emit debug artifacts
    pub emit_artifacts: bool,
    /// Whether to generate compressed tables
    pub compress_tables: bool,
}

impl Default for BuildOptions {
    fn default() -> Self {
        BuildOptions {
            out_dir: std::env::var("OUT_DIR").unwrap_or_else(|_| "target/debug".to_string()),
            emit_artifacts: std::env::var("ADZE_EMIT_ARTIFACTS")
                .map(|s| s.parse().unwrap_or(false))
                .unwrap_or(false),
            compress_tables: true,
        }
    }
}

/// Result of building a parser
#[derive(Debug)]
pub struct BuildResult {
    /// Name of the grammar
    pub grammar_name: String,
    /// Path to generated parser module
    pub parser_path: String,
    /// Generated parser code
    pub parser_code: String,
    /// Generated NODE_TYPES.json content
    pub node_types_json: String,
    /// Parser construction metrics for diagnostics and CLI consumers
    pub build_stats: BuildStats,
}

/// Size and conflict counts for the generated parse table.
#[derive(Clone, Debug)]
pub struct BuildStats {
    /// Number of states in the generated parse table
    pub state_count: usize,
    /// Number of symbols in the generated parse table
    pub symbol_count: usize,
    /// Number of cells in the action table with multiple possible actions
    pub conflict_cells: usize,
}

fn compute_build_stats(parse_table: &adze_glr_core::ParseTable) -> BuildStats {
    let mut conflict_cells = 0;

    for state_actions in &parse_table.action_table {
        for action_cell in state_actions {
            let is_conflict = action_cell
                .iter()
                .any(|action| matches!(action, Action::Fork(_)))
                || action_cell.len() > 1;
            if is_conflict {
                conflict_cells += 1;
            }
        }
    }

    BuildStats {
        state_count: parse_table.state_count,
        symbol_count: parse_table.symbol_count,
        conflict_cells,
    }
}

/// Allocate a valid ProductionId safely
fn alloc_production_id(grammar: &Grammar) -> Result<ProductionId> {
    let max = grammar
        .rules
        .values()
        .flat_map(|rs| rs.iter().map(|r| r.production_id.0))
        .max()
        .unwrap_or(0);
    let next = max
        .checked_add(1)
        .context("too many productions (u16 overflow)")?;
    Ok(ProductionId(next))
}

/// Ensures every wrapper non-terminal that directly produces a pattern has an explicit unit rule N -> T.
/// This guarantees LR items expose terminal lookaheads, enabling token shifts from initial states.
///
/// A wrapper is any non-terminal N that:
/// 1. Has no rules at all (empty wrapper)
/// 2. Has unit rules (RHS length == 1) that need desugaring
fn desugar_pattern_wrappers(grammar: &mut Grammar) -> Result<()> {
    // Track non-terminals that need unit rules to tokens
    let mut wrappers_needing_rules = Vec::new();

    // First pass: honor explicit wrapper-to-token relations.
    for (wrapper_id, token_id) in &grammar.wrapper_token_relations {
        let has_rules = grammar
            .rules
            .get(wrapper_id)
            .map(|rules| !rules.is_empty())
            .unwrap_or(false);
        if !has_rules {
            wrappers_needing_rules.push((*wrapper_id, *token_id));
        }
    }

    // Second pass: Look for existing unit rules that might need desugaring
    // (This handles cases where the wrapper has a rule but it's to an inline pattern)
    #[cfg(debug_assertions)]
    let mut rules_to_add = Vec::new();
    for (_, rules) in &grammar.rules {
        for rule in rules {
            if rule.rhs.len() == 1 {
                // This is a unit rule
                match &rule.rhs[0] {
                    Symbol::Terminal(_) => {
                        // Already a terminal unit rule, good
                    }
                    Symbol::NonTerminal(_) => {
                        // Unit rule to another non-terminal, leave it alone
                    }
                    // Handle other symbol types that might represent inline patterns
                    _ => {
                        // For now, we don't handle these - would need to create tokens for patterns
                    }
                }
            }
        }
    }

    // Add unit rules for all wrappers that need them
    for (nt_id, token_id) in wrappers_needing_rules {
        // Check if this exact unit rule already exists to avoid duplicates
        let already_exists = grammar
            .rules
            .get(&nt_id)
            .map(|existing_rules| {
                existing_rules.iter().any(|r| {
                    r.rhs.len() == 1
                        && matches!(&r.rhs[0], Symbol::Terminal(tid) if *tid == token_id)
                })
            })
            .unwrap_or(false);

        if !already_exists {
            let production_id = alloc_production_id(grammar)?;
            let unit_rule = Rule {
                lhs: nt_id,
                rhs: vec![Symbol::Terminal(token_id)],
                precedence: None,
                associativity: None,
                fields: vec![],
                production_id,
            };
            grammar.add_rule(unit_rule);
            #[cfg(debug_assertions)]
            rules_to_add.push((nt_id, token_id));
        }
    }

    // Rebuild symbol registry after changes
    let _ = grammar.try_get_or_build_registry()?;

    #[cfg(debug_assertions)]
    if !rules_to_add.is_empty() {
        debug_trace!(
            "Desugaring: Added {} unit rules for pattern wrappers",
            rules_to_add.len()
        );
        for (nt, tok) in rules_to_add {
            debug_trace!("  {} -> Terminal({})", nt.0, tok.0);
        }
    }

    Ok(())
}

/// Build a parser from a grammar.js file
pub fn build_parser_from_grammar_js(
    grammar_js_path: &Path,
    options: BuildOptions,
) -> Result<BuildResult> {
    // Read and parse grammar.js
    let grammar_js_content = fs::read_to_string(grammar_js_path)
        .with_context(|| format!("Failed to read grammar.js file at {:?}", grammar_js_path))?;

    // Try v3 parser first, fall back to v2 if needed
    let grammar_js = {
        let mut parser_v3 = crate::grammar_js::GrammarJsParserV3::new(grammar_js_content.clone());
        match parser_v3.parse() {
            Ok(g) => g,
            // V2 may recognize another supported declaration. If neither
            // does, retain the specific V3 error for block-local helpers.
            Err(first) => parse_grammar_js_v2(&grammar_js_content)
                .with_context(|| format!("Failed to parse grammar.js (V3 reported {first:#})"))?,
        }
    };

    // Parse grammar.js successfully

    // Convert to IR
    let converter = GrammarJsConverter::new(grammar_js);
    let grammar = converter
        .convert()
        .context("Failed to convert grammar.js to IR")?;

    // Grammar converted successfully

    // TODO: Re-enable optimization after fixing unit rule elimination.
    //
    // The grammar.js path produces pattern-wrapper unit productions such as
    // `source -> item` and `item -> TOKEN`. The current optimizer can remove
    // those unit productions without preserving an equivalent start rule,
    // leaving a grammar with tokens but no rules under `--all-features`.
    // Keep this aligned with `build_parser_from_json` until that optimizer
    // behavior is fixed.

    // Build the parser
    build_parser(grammar, options)
        .with_context(|| format!("building grammar from {}", grammar_js_path.display()))
}

/// Build a parser for all grammars in a crate.
///
/// A root load failure preserves the underlying [`crate::ToolError`] and
/// stops before writing parser output. Nested module discovery is best effort.
pub fn build_parser_for_crate(root_file: &Path, options: BuildOptions) -> Result<Vec<BuildResult>> {
    let file = crate::load_grammar_file(root_file, |_, _| {})
        .with_context(|| format!("loading Rust grammar from {}", root_file.display()))?;
    build_crate_grammars(root_file, file.output(), Some(root_file), options)
}

/// Build parsers from an already expanded Rust source file.
///
/// Callers resolve external modules and retain the source paths for diagnostics.
/// This uses the same grammar checks as [`build_parser_for_crate`] without
/// reopening the source tree. The root path labels generation errors.
/// Every module in the item tree must have a body. An unresolved
/// `mod child;` returns an error before the builder writes any parsers.
/// This function does not evaluate Cargo features or expand macros.
pub fn build_parser_from_expanded_file(
    root_file: &Path,
    file: &syn::File,
    options: BuildOptions,
) -> Result<Vec<BuildResult>> {
    // Grammar collection follows module lists. An unresolved source can
    // also be inside a function or const block, so check the whole syntax tree.
    let mut missing = MissingModule(None);
    syn::visit::Visit::visit_file(&mut missing, file);
    if let Some(module) = missing.0 {
        let error = syn::Error::new(
            module.mod_token.span,
            format!("expected an expanded body for module `{}`", module.ident),
        );
        return Err(crate::ToolError::from(error).into());
    }
    build_crate_grammars(root_file, file, None, options)
}

struct MissingModule<'a>(Option<&'a syn::ItemMod>);

impl<'ast> syn::visit::Visit<'ast> for MissingModule<'ast> {
    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        if module.content.is_none() {
            self.0.get_or_insert(module);
        } else if self.0.is_none() {
            syn::visit::visit_item_mod(self, module);
        }
    }
}

#[cfg(feature = "build_parsers")]
pub(crate) fn build_parser_for_crate_with_inputs(
    root_file: &Path,
    options: BuildOptions,
    on_inputs: impl FnOnce(&crate::GrammarInputs) -> Result<()>,
) -> Result<Vec<BuildResult>> {
    let traced = crate::load_grammar_file_with_inputs(root_file);
    on_inputs(&traced.inputs)?;
    build_crate_grammars(root_file, &traced.file?, Some(root_file), options)
}

fn build_crate_grammars(
    root_file: &Path,
    file: &syn::File,
    source_root: Option<&Path>,
    options: BuildOptions,
) -> Result<Vec<BuildResult>> {
    // Validate every module first. An unsupported declaration in the last
    // module must not replace the working parser for the first one.
    let declarations = crate::grammar_values(&file.items, source_root)
        .map_err(|failure| match failure.location {
            Some(location) => anyhow::Error::new(failure.source).context(*location),
            None => failure.source.into(),
        })?
        .into_iter()
        .map(|(module, value)| {
            build_pipeline::BuildPipeline::from_json(&value, options.clone())
                .map_err(|error| with_leaf_location(error, module, source_root, &value))
        })
        .collect::<Result<Vec<_>>>()
        .with_context(|| format!("checking grammars in {}", root_file.display()))?;
    // Some refusals depend on the final automaton or the emitted module.
    // Finish generating every parser before writing any member of the crate.
    let generated = declarations
        .into_iter()
        .map(build_pipeline::BuildPipeline::generate)
        .collect::<Result<Vec<_>>>()
        .with_context(|| format!("generating grammars in {}", root_file.display()))?;
    generated
        .into_iter()
        .map(build_pipeline::GeneratedParser::write)
        .collect()
}

// Tokens can be refused during IR conversion or later when the emitter
// checks its exact matching capability. Preserve the originating error.
fn with_leaf_location(
    error: anyhow::Error,
    module: &syn::ItemMod,
    source_root: Option<&Path>,
    value: &Value,
) -> anyhow::Error {
    let (grammar, source) = match error.downcast_ref() {
        Some(adze_tablegen::TableGenError::UnsupportedLexerPattern { grammar, source }) => {
            (grammar.as_str(), source)
        }
        _ => {
            let (Some(grammar), Some(source)) = (
                value.get("name").and_then(Value::as_str),
                error.downcast_ref::<adze_ir::LexicalPatternError>(),
            ) else {
                return error;
            };
            (grammar, source)
        }
    };
    if let Some(location) =
        crate::expansion::pattern_location(module, source_root, grammar, &source.pattern)
    {
        return error.context(location);
    }
    // Only the tablegen error already includes the grammar name.
    if error
        .downcast_ref::<adze_ir::LexicalPatternError>()
        .is_some()
    {
        let context = format!("grammar `{grammar}`");
        return error.context(context);
    }
    error
}

/// Build a parser from a JSON grammar (Tree-sitter format)
pub fn build_parser_from_json(grammar_json: String, options: BuildOptions) -> Result<BuildResult> {
    let grammar_value: Value =
        serde_json::from_str(&grammar_json).context("Failed to parse grammar JSON")?;
    build_pipeline::BuildPipeline::from_json(&grammar_value, options)?.run()
}

fn grammar_from_value(grammar_value: &Value) -> Result<(Grammar, vector_fields::VectorOrigins)> {
    // Debug: Print the grammar JSON to understand the extras
    #[cfg(debug_assertions)]
    if grammar_value
        .get("name")
        .and_then(Value::as_str)
        .is_some_and(|name| name.contains("arithmetic"))
    {
        debug_trace!("DEBUG: Arithmetic grammar JSON:");
        debug_trace!("{}", serde_json::to_string_pretty(grammar_value)?);
    }

    // Convert directly from JSON to GrammarJs structure
    let grammar_js = crate::grammar_js::from_json(grammar_value)
        .context("Failed to convert JSON to GrammarJs")?;
    vector_fields::VectorOrigins::convert_json(GrammarJsConverter::new(grammar_js), grammar_value)
        .context("Failed to convert grammar JSON to IR")
}

/// Build a parser from an IR Grammar
pub fn build_parser(grammar: Grammar, options: BuildOptions) -> Result<BuildResult> {
    build_pipeline::BuildPipeline::new(grammar, options)?.run()
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_ir::{FieldId, Grammar, Symbol, SymbolId, Token, TokenPattern};
    use tempfile::TempDir;

    #[test]
    fn test_build_simple_parser() {
        let grammar_js = r#"
module.exports = grammar({
  name: 'test',
  
  rules: {
    source_file: $ => $.expression,
    expression: $ => /\d+/
  }
});
        "#;

        let temp_dir = TempDir::new().unwrap();
        let grammar_path = temp_dir.path().join("grammar.js");
        fs::write(&grammar_path, grammar_js).unwrap();

        let options = BuildOptions {
            out_dir: temp_dir.path().to_string_lossy().to_string(),
            emit_artifacts: true,
            compress_tables: false,
        };

        let result = build_parser_from_grammar_js(&grammar_path, options).unwrap();
        assert_eq!(result.grammar_name, "test");

        // Check that files were created
        let parser_path = Path::new(&result.parser_path);
        assert!(parser_path.exists());

        // Check NODE_TYPES content
        let node_types: Value = serde_json::from_str(&result.node_types_json).unwrap();
        assert!(node_types.is_array());
    }

    #[test]
    fn build_parser_emits_typed_cst_syntax_module() {
        let mut grammar = Grammar::new("typed_cst_arithmetic".to_string());

        let number = SymbolId(0);
        let minus = SymbolId(1);
        let source_file = SymbolId(2);
        let expression = SymbolId(3);

        grammar.tokens.insert(
            number,
            Token {
                name: "number".to_string(),
                pattern: TokenPattern::Regex(r"\d+".to_string()),
                fragile: false,
            },
        );
        grammar.tokens.insert(
            minus,
            Token {
                name: "minus".to_string(),
                pattern: TokenPattern::String("-".to_string()),
                fragile: false,
            },
        );

        grammar
            .rule_names
            .insert(source_file, "source_file".to_string());
        grammar
            .rule_names
            .insert(expression, "expression".to_string());
        grammar.fields.insert(FieldId(0), "left".to_string());
        grammar.fields.insert(FieldId(1), "operator".to_string());
        grammar.fields.insert(FieldId(2), "right".to_string());

        grammar.add_rule(Rule {
            lhs: source_file,
            rhs: vec![Symbol::NonTerminal(expression)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });
        grammar.add_rule(Rule {
            lhs: expression,
            rhs: vec![Symbol::Terminal(number)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(1),
        });
        grammar.add_rule(Rule {
            lhs: expression,
            rhs: vec![
                Symbol::Terminal(number),
                Symbol::Terminal(minus),
                Symbol::Terminal(number),
            ],
            precedence: None,
            associativity: None,
            fields: vec![(FieldId(0), 0), (FieldId(1), 1), (FieldId(2), 2)],
            production_id: ProductionId(2),
        });

        let temp_dir = TempDir::new().unwrap();
        let result = build_parser(
            grammar,
            BuildOptions {
                out_dir: temp_dir.path().to_string_lossy().to_string(),
                emit_artifacts: false,
                compress_tables: false,
            },
        )
        .unwrap();

        syn::parse_str::<syn::File>(&result.parser_code)
            .expect("generated parser code should remain valid Rust syntax");

        assert!(result.parser_code.contains("pub mod syntax"));
        assert!(result.parser_code.contains("pub fn parse_document"));
        assert!(
            result
                .parser_code
                .contains(":: adze :: __private :: parse_document")
        );
        assert!(
            result
                .parser_code
                .contains(":: adze :: document :: AdzeDocument")
        );
        assert!(result.parser_code.contains("pub struct SourceFile"));
        assert!(result.parser_code.contains("pub struct Expression"));
        assert!(result.parser_code.contains("pub struct MinusToken"));
        assert!(result.parser_code.contains("pub struct NumberToken"));
        assert!(
            result
                .parser_code
                .contains("self . projection . nodes (\"left\")")
        );
        assert!(
            result
                .parser_code
                .contains("self . projection . nodes (\"operator\")")
        );
        assert!(
            result
                .parser_code
                .contains("self . projection . nodes (\"right\")")
        );
        assert!(
            result
                .parser_code
                .contains("NumberToken { document : self . document")
        );
        assert!(
            result
                .parser_code
                .contains("MinusToken { document : self . document")
        );

        let written = fs::read_to_string(&result.parser_path).unwrap();
        assert!(written.contains("pub mod syntax"));
        assert!(written.contains("pub fn parse_document"));
        assert!(written.contains(".nodes(\"left\")"));
    }

    #[test]
    fn test_desugar_pattern_wrappers_returns_registry_capacity_error_without_caching() {
        let mut grammar = Grammar::new("desugar_capacity".to_string());
        grammar.externals = (0..=u16::MAX)
            .map(|index| adze_ir::ExternalToken {
                name: format!("external_{index:05}"),
                symbol_id: SymbolId(index),
            })
            .collect();
        let error = desugar_pattern_wrappers(&mut grammar)
            .expect_err("fallible wrapper lowering must refuse over-domain registry names");
        assert!(
            matches!(
                error.downcast_ref::<adze_ir::GrammarError>(),
                Some(adze_ir::GrammarError::SymbolSpaceExhausted)
            ),
            "expected the typed registry cause from wrapper lowering, got {error:#}"
        );
        assert!(grammar.symbol_registry.is_none());
    }

    #[test]
    fn test_desugar_pattern_wrappers_reproduction() {
        // Reproduce the state where a non-terminal has no rules but matches a token
        let mut grammar = Grammar::new("test_grammar".to_string());

        // NT: "Number" (SymbolId 0)
        let nt_id = SymbolId(0);
        grammar.rule_names.insert(nt_id, "Number".to_string());

        // Token: /[0-9]+/ (SymbolId 1)
        let token_id = SymbolId(1);
        let token = Token {
            name: "Number_token".to_string(), // Named differently than NT
            pattern: TokenPattern::Regex(r"\d+".to_string()),
            fragile: false,
        };
        grammar.tokens.insert(token_id, token);
        grammar.set_wrapper_token_relation(nt_id, token_id);

        // We do NOT add any rules for nt_id.
        // This simulates the "no rules" condition.

        // Ensure registry is built
        grammar.get_or_build_registry();

        // Run desugar_pattern_wrappers
        let result = desugar_pattern_wrappers(&mut grammar);
        assert!(result.is_ok());

        // Check if a rule was added: Number -> Number_token
        let rules = grammar.rules.get(&nt_id);
        assert!(rules.is_some(), "Should have added rules for Number");
        let rules = rules.unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].rhs.len(), 1);
        match &rules[0].rhs[0] {
            Symbol::Terminal(tid) => assert_eq!(*tid, token_id),
            _ => panic!("Expected rule to produce terminal"),
        }
    }

    #[test]
    fn test_desugar_pattern_wrappers_structural() {
        // Test that it works even if name is NOT "Number", but structural match exists
        let mut grammar = Grammar::new("test_grammar".to_string());

        // NT: "Identifier" (SymbolId 0)
        let nt_id = SymbolId(0);
        grammar.rule_names.insert(nt_id, "Identifier".to_string());

        // Token: /[a-z]+/ (SymbolId 1)
        let token_id = SymbolId(1);
        let token = Token {
            name: "Identifier_token".to_string(),
            pattern: TokenPattern::Regex(r"[a-z]+".to_string()),
            fragile: false,
        };
        grammar.tokens.insert(token_id, token);
        grammar.set_wrapper_token_relation(nt_id, token_id);

        // No rules for NT.

        grammar.get_or_build_registry();

        // Run desugar_pattern_wrappers
        let result = desugar_pattern_wrappers(&mut grammar);
        assert!(result.is_ok());

        // Check if a rule was added: Identifier -> Identifier_token
        // With structural matching, this should now succeed
        let rules = grammar.rules.get(&nt_id);
        assert!(
            rules.is_some(),
            "Should have added rules for Identifier using structural matching"
        );
        let rules = rules.unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].rhs.len(), 1);
        match &rules[0].rhs[0] {
            Symbol::Terminal(tid) => assert_eq!(*tid, token_id),
            _ => panic!("Expected rule to produce terminal"),
        }
    }
}
