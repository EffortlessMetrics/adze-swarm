//! Builder API for programmatically constructing grammars
//!
//! This module provides an ergonomic API for building grammars in tests
//! and integration scenarios without dealing with the internal complexity.

use crate::{
    Associativity, ConflictDeclaration, ExternalToken, Grammar, GrammarError, LexicalMetadata,
    Precedence, PrecedenceKind, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern,
};
use indexmap::IndexMap;

/// A builder for constructing grammars programmatically
///
/// # Examples
///
/// ```no_run
/// use adze_ir::builder::GrammarBuilder;
///
/// let grammar = GrammarBuilder::new("example")
///     .token("NUMBER", r"\d+")
///     .token("+", "+")
///     .token("-", "-")
///     .rule("expr", vec!["expr", "+", "expr"])
///     .rule("expr", vec!["expr", "-", "expr"])
///     .rule("expr", vec!["NUMBER"])
///     .start("expr")
///     .build();
/// ```
pub struct GrammarBuilder {
    name: String,
    next_symbol_id: u32,
    next_production_id: u32,
    capacity_error: Option<GrammarError>,
    symbol_ids: IndexMap<String, SymbolId>,
    rules: IndexMap<SymbolId, Vec<Rule>>,
    tokens: IndexMap<SymbolId, Token>,
    precedences: Vec<Precedence>,
    externals: Vec<ExternalToken>,
    extras: Vec<SymbolId>,
    start_symbol: Option<SymbolId>,
    inline_rules: Vec<SymbolId>,
    supertypes: Vec<SymbolId>,
    conflicts: Vec<ConflictDeclaration>,
    rule_names: IndexMap<SymbolId, String>,
    word_token: Option<SymbolId>,
    lexical_metadata: IndexMap<SymbolId, LexicalMetadata>,
    pending_wrapper_relations: Vec<(SymbolId, SymbolId)>,
}

impl GrammarBuilder {
    /// Create a new grammar builder with the given name
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            next_symbol_id: 1, // Reserve SymbolId(0) for EOF
            next_production_id: 0,
            capacity_error: None,
            symbol_ids: IndexMap::new(),
            rules: IndexMap::new(),
            tokens: IndexMap::new(),
            precedences: Vec::new(),
            externals: Vec::new(),
            extras: Vec::new(),
            start_symbol: None,
            inline_rules: Vec::new(),
            supertypes: Vec::new(),
            conflicts: Vec::new(),
            rule_names: IndexMap::new(),
            word_token: None,
            lexical_metadata: IndexMap::new(),
            pending_wrapper_relations: Vec::new(),
        }
    }

    fn take_symbol_id(next: &mut u32) -> Result<SymbolId, GrammarError> {
        let value = u16::try_from(*next).map_err(|_| GrammarError::SymbolSpaceExhausted)?;
        if value == 0 {
            return Err(GrammarError::SymbolSpaceExhausted);
        }
        *next += 1;
        Ok(SymbolId(value))
    }

    /// Get or create a symbol ID for a given name
    fn get_or_create_symbol(&mut self, name: &str) -> SymbolId {
        if let Some(&id) = self.symbol_ids.get(name) {
            id
        } else {
            // Checked allocation (#985): never wrap into EOF/occupied ids.
            let id = match Self::take_symbol_id(&mut self.next_symbol_id) {
                Ok(id) => id,
                Err(error) => {
                    self.capacity_error.get_or_insert(error);
                    SymbolId(0)
                }
            };
            self.symbol_ids.insert(name.to_string(), id);
            // Preserve legacy lookups for token and reference names.
            // Explicit rule declarations record their names separately.
            if !name.chars().all(|c| c.is_uppercase() || c == '_')
                && name != "("
                && name != ")"
                && name != "{"
                && name != "}"
                && name != "["
                && name != "]"
                && name != "+"
                && name != "-"
                && name != "*"
                && name != "/"
                && name != "="
                && name != ";"
                && name != ":"
                && name != ","
            {
                self.rule_names.insert(id, name.to_string());
            }
            id
        }
    }

    fn declare_nonterminal(&mut self, name: &str) -> SymbolId {
        let id = self.get_or_create_symbol(name);
        // A left-hand side is authoritative even when referenced earlier
        // or spelled like a token (e.g. S -> A).
        self.rule_names.entry(id).or_insert_with(|| name.to_owned());
        id
    }

    fn alloc_production_id(&mut self) -> ProductionId {
        match u16::try_from(self.next_production_id) {
            Ok(value) => {
                self.next_production_id += 1;
                ProductionId(value)
            }
            Err(_) => {
                self.capacity_error
                    .get_or_insert(GrammarError::ProductionSpaceExhausted);
                ProductionId(0)
            }
        }
    }

    // The convenience builder accepts bare operator spellings, including
    // regex metacharacters. An explicit /pattern/ still chooses regex syntax.
    fn is_operator(pattern: &str) -> bool {
        (pattern.len() == 1 && pattern.as_bytes()[0].is_ascii_punctuation())
            || matches!(
                pattern,
                "++" | "--"
                    | "**"
                    | "//"
                    | "||"
                    | "&&"
                    | "??"
                    | "..."
                    | ".."
                    | "=="
                    | "!="
                    | "+="
                    | "*="
                    | "->"
                    | "=>"
                    | "|>"
                    | "<="
                    | ">="
            )
    }

    /// Add a token (terminal) to the grammar. Use /pattern/ to select a
    /// regex explicitly, for example /./ for any non-newline scalar.
    pub fn token(mut self, name: &str, pattern: &str) -> Self {
        let symbol_id = self.get_or_create_symbol(name);

        // Determine if it's a literal or regex pattern. Explicit /pattern/
        // syntax wins over the name-equality fallback; bare operators stay
        // literals via is_operator above.
        let token_pattern = if Self::is_operator(pattern) {
            TokenPattern::String(pattern.to_string())
        } else if let Some(body) = pattern.strip_prefix('/').and_then(|s| s.strip_suffix('/')) {
            TokenPattern::Regex(body.to_string())
        } else if pattern == name && !pattern.chars().any(|c| c.is_alphanumeric() || c == '_') {
            TokenPattern::String(pattern.to_string())
        } else if pattern.contains(|c: char| "\\[]{}()*+?|^$.".contains(c)) {
            TokenPattern::Regex(pattern.to_string())
        } else {
            TokenPattern::String(pattern.to_string())
        };

        self.tokens.insert(
            symbol_id,
            Token {
                name: name.to_string(),
                pattern: token_pattern,
                fragile: false,
            },
        );
        self
    }

    /// Add a fragile token (for error recovery)
    pub fn fragile_token(mut self, name: &str, pattern: &str) -> Self {
        let symbol_id = self.get_or_create_symbol(name);
        let token_pattern = if pattern == name || Self::is_operator(pattern) {
            TokenPattern::String(pattern.to_string())
        } else {
            TokenPattern::Regex(pattern.to_string())
        };

        self.tokens.insert(
            symbol_id,
            Token {
                name: name.to_string(),
                pattern: token_pattern,
                fragile: true,
            },
        );
        self
    }

    // Store references first. try_build resolves their kind when all
    // terminal and external declarations are known, including forward ones.
    fn references(&mut self, names: Vec<&str>) -> Vec<Symbol> {
        names
            .into_iter()
            .map(|name| Symbol::NonTerminal(self.get_or_create_symbol(name)))
            .collect()
    }

    /// Add a rule to the grammar
    ///
    /// Multiple calls with the same left-hand side add alternatives. Both
    /// rule constructors resolve RHS names at build time. An external
    /// declaration takes precedence over a token declaration of the same
    /// name, and either may occur before or after the reference. A
    /// reference to an explicit rule always remains a nonterminal.
    pub fn rule(mut self, lhs: &str, rhs: Vec<&str>) -> Self {
        let lhs_id = self.declare_nonterminal(lhs);

        let rhs_symbols = if rhs.is_empty() {
            vec![Symbol::Epsilon]
        } else {
            self.references(rhs)
        };

        let production_id = self.alloc_production_id();

        let rule = Rule {
            lhs: lhs_id,
            rhs: rhs_symbols,
            precedence: None,
            associativity: None,
            fields: Vec::new(),
            production_id,
        };

        self.rules.entry(lhs_id).or_default().push(rule);
        self
    }

    /// Add a rule with precedence
    pub fn rule_with_precedence(
        mut self,
        lhs: &str,
        rhs: Vec<&str>,
        prec: i16,
        assoc: Associativity,
    ) -> Self {
        let lhs_id = self.declare_nonterminal(lhs);

        let rhs_symbols = self.references(rhs);
        let production_id = self.alloc_production_id();

        let rule = Rule {
            lhs: lhs_id,
            rhs: rhs_symbols,
            precedence: Some(PrecedenceKind::Static(prec)),
            associativity: Some(assoc),
            fields: Vec::new(),
            production_id,
        };

        self.rules.entry(lhs_id).or_default().push(rule);
        self
    }

    /// Set the start symbol for the grammar  
    /// This will ensure the first rule in the grammar is for this symbol
    pub fn start(mut self, symbol: &str) -> Self {
        self.start_symbol = Some(self.get_or_create_symbol(symbol));
        self
    }

    /// Add an extra token (like whitespace)
    pub fn extra(mut self, name: &str) -> Self {
        let id = self.get_or_create_symbol(name);
        self.extras.push(id);
        self
    }

    /// Mark a rule as inline (should not create AST nodes)
    pub fn inline(mut self, name: &str) -> Self {
        let id = self.get_or_create_symbol(name);
        self.inline_rules.push(id);
        self
    }

    /// Mark a symbol as a supertype (union type node)
    pub fn supertype(mut self, name: &str) -> Self {
        let id = self.get_or_create_symbol(name);
        self.supertypes.push(id);
        self
    }

    /// Add an external scanner token. An explicit rule with the same name
    /// keeps its ID and references. The scanner retains its declaration
    /// name and position with a distinct ID allocated after the named
    /// symbols. Its syntax kind is private. An explicit extra of the same
    /// name still requests the scanner, not the rule's component tokens.
    pub fn external(mut self, name: &str) -> Self {
        let symbol_id = self.get_or_create_symbol(name);
        self.externals.push(ExternalToken {
            name: name.to_string(),
            symbol_id,
        });
        self
    }

    /// Add a precedence declaration
    pub fn precedence(mut self, level: i16, assoc: Associativity, symbols: Vec<&str>) -> Self {
        let symbol_ids: Vec<SymbolId> = symbols
            .iter()
            .map(|&s| self.get_or_create_symbol(s))
            .collect();

        self.precedences.push(Precedence {
            level,
            associativity: assoc,
            symbols: symbol_ids,
        });
        self
    }

    /// Mark the authoritative word token for keyword-versus-identifier resolution.
    pub fn word_token(mut self, name: &str) -> Self {
        let id = self.get_or_create_symbol(name);
        self.word_token = Some(id);
        self
    }

    /// Mark a token as immediate (no leading extras before matching).
    pub fn immediate_token(mut self, name: &str, pattern: &str) -> Self {
        let symbol_id = self.get_or_create_symbol(name);
        let token_pattern = if pattern == name || Self::is_operator(pattern) {
            TokenPattern::String(pattern.to_string())
        } else {
            TokenPattern::Regex(pattern.to_string())
        };
        self.tokens.insert(
            symbol_id,
            Token {
                name: name.to_string(),
                pattern: token_pattern,
                fragile: false,
            },
        );
        self.lexical_metadata.insert(
            symbol_id,
            LexicalMetadata {
                immediate: true,
                lexical_priority: 0,
            },
        );
        self
    }

    /// Record an explicit wrapper-to-token relation in the built grammar.
    pub fn wrapper_token(mut self, wrapper: &str, token: &str) -> Self {
        let wrapper_id = self.get_or_create_symbol(wrapper);
        let token_id = self.get_or_create_symbol(token);
        self.pending_wrapper_relations.push((wrapper_id, token_id));
        self
    }

    /// Build the final grammar, returning a typed capacity error (#985).
    ///
    /// # Errors
    /// Returns [`GrammarError::SymbolSpaceExhausted`],
    /// [`GrammarError::ProductionSpaceExhausted`], or
    /// [`GrammarError::RuleSpaceExhausted`] when a bounded ID domain
    /// cannot represent the requested grammar; no partial grammar is returned.
    pub fn try_build(mut self) -> Result<Grammar, GrammarError> {
        if let Some(error) = self.capacity_error.take() {
            return Err(error);
        }
        let total_rules: usize = self.rules.values().map(Vec::len).sum();
        if total_rules > usize::from(u16::MAX) + 1 {
            return Err(GrammarError::RuleSpaceExhausted);
        }
        // Resolve same-name declarations only after all rule owners are known.
        // The scanner mask is indexed by declaration order. Deleting an unused
        // declaration would silently renumber every scanner token after it.
        let mut shadowed = IndexMap::new();
        for external in &mut self.externals {
            if self.rules.contains_key(&external.symbol_id) {
                let id = external.symbol_id;
                external.symbol_id = if let Some(&input) = shadowed.get(&id) {
                    input
                } else {
                    let input = Self::take_symbol_id(&mut self.next_symbol_id)?;
                    // The scanner still has its original declaration name
                    // and slot. Only the rule owns the public syntax kind.
                    let mut private = format!("_adze_external_{}", input.0);
                    while self.symbol_ids.contains_key(&private) {
                        private.push('_');
                    }
                    self.rule_names.insert(input, private);
                    shadowed.insert(id, input);
                    input
                };
            }
        }
        for extra in &mut self.extras {
            if let Some(&scanner) = shadowed.get(extra) {
                *extra = scanner;
            }
        }
        let external_ids: indexmap::IndexSet<_> = self
            .externals
            .iter()
            .map(|external| external.symbol_id)
            .collect();
        let terminals: indexmap::IndexSet<_> = self
            .tokens
            .keys()
            .copied()
            .filter(|id| !self.rules.contains_key(id))
            .collect();
        for rule in self.rules.values_mut().flatten() {
            for symbol in &mut rule.rhs {
                if let Symbol::NonTerminal(id) = *symbol {
                    if external_ids.contains(&id) {
                        *symbol = Symbol::External(id);
                    } else if terminals.contains(&id) {
                        *symbol = Symbol::Terminal(id);
                    }
                }
            }
        }
        // If a start symbol was specified, ensure its rules come first
        let mut ordered_rules = IndexMap::new();

        if let Some(start_id) = self.start_symbol
            && let Some(rules) = self.rules.shift_remove(&start_id)
        {
            ordered_rules.insert(start_id, rules);
        }

        // Add remaining rules
        for (id, rules) in self.rules {
            ordered_rules.insert(id, rules);
        }

        let mut wrapper_token_relations = IndexMap::new();
        for (wrapper, token) in self.pending_wrapper_relations {
            wrapper_token_relations.insert(wrapper, token);
        }

        // When no `start()` was called, pin the first rule LHS as explicit metadata.
        // This replaces runtime name/order heuristics (#862 PR6).
        let start_symbol = self
            .start_symbol
            .or_else(|| ordered_rules.keys().next().copied());

        let mut grammar = Grammar {
            name: self.name,
            rules: ordered_rules,
            tokens: self.tokens,
            precedences: self.precedences,
            conflicts: self.conflicts,
            externals: self.externals,
            extras: self.extras,
            fields: IndexMap::new(),
            supertypes: self.supertypes,
            inline_rules: self.inline_rules,
            alias_sequences: IndexMap::new(),
            production_ids: IndexMap::new(),
            max_alias_sequence_length: 0,
            rule_names: self.rule_names,
            symbol_registry: None,
            word_token: self.word_token,
            lexical_metadata: self.lexical_metadata,
            start_symbol,
            document_start_symbol: None,
            wrapper_token_relations,
            optional_origins: IndexMap::new(),
            optional_field_origins: Vec::new(),
            repeat_field_origins: Vec::new(),
        };
        // The RuleId -> ProductionId map is total from build time (#980).
        grammar.refresh_production_ids()?;
        Ok(grammar)
    }

    /// Build the final grammar.
    ///
    /// # Panics
    /// Panics only when a bounded ID domain is exhausted; use
    /// [`try_build`](Self::try_build) for the typed-error form.
    pub fn build(self) -> Grammar {
        self.try_build()
            .unwrap_or_else(|error| panic!("grammar construction failed: {error}"))
    }
}

/// Helper for creating nullable start symbol grammars (like Python)
impl GrammarBuilder {
    /// Create a Python-like grammar with nullable start symbol
    pub fn python_like() -> Grammar {
        GrammarBuilder::new("python_like")
            .token("def", "def")
            .token("pass", "pass")
            .token("IDENTIFIER", r"[a-zA-Z_][a-zA-Z0-9_]*")
            .token("(", "(")
            .token(")", ")")
            .token(":", ":")
            .token("NEWLINE", r"\n")
            .token("INDENT", "INDENT") // External scanner
            .token("DEDENT", "DEDENT") // External scanner
            .external("INDENT")
            .external("DEDENT")
            .extra("WHITESPACE")
            .token("WHITESPACE", r"[ \t]+")
            // Module can be empty (nullable)
            .rule("module", vec![])
            .rule("module", vec!["statement"])
            .rule("module", vec!["module", "statement"])
            // Statement
            .rule("statement", vec!["function_def"])
            .rule("statement", vec!["pass", "NEWLINE"])
            // Function definition
            .rule(
                "function_def",
                vec!["def", "IDENTIFIER", "(", ")", ":", "suite"],
            )
            // Suite with indentation
            .rule("suite", vec!["NEWLINE", "INDENT", "statements", "DEDENT"])
            .rule("statements", vec!["statement"])
            .rule("statements", vec!["statements", "statement"])
            .start("module")
            .build()
    }

    /// Create a JavaScript-like grammar with non-nullable start
    pub fn javascript_like() -> Grammar {
        GrammarBuilder::new("javascript_like")
            .token("function", "function")
            .token("var", "var")
            .token("return", "return")
            .token("IDENTIFIER", r"[a-zA-Z_$][a-zA-Z0-9_$]*")
            .token("NUMBER", r"\d+")
            .token(";", ";")
            .token("=", "=")
            .token("+", "+")
            .token("-", "-")
            .token("*", "*")
            .token("/", "/")
            .token("(", "(")
            .token(")", ")")
            .token("{", "{")
            .token("}", "}")
            .extra("WHITESPACE")
            .token("WHITESPACE", r"[ \t\n\r]+")
            // Program must have at least one statement (non-nullable)
            .rule("program", vec!["statement"])
            .rule("program", vec!["program", "statement"])
            // Statements
            .rule("statement", vec!["var_declaration"])
            .rule("statement", vec!["function_declaration"])
            .rule("statement", vec!["expression_statement"])
            // Variable declaration
            .rule(
                "var_declaration",
                vec!["var", "IDENTIFIER", "=", "expression", ";"],
            )
            // Function declaration
            .rule(
                "function_declaration",
                vec!["function", "IDENTIFIER", "(", ")", "block"],
            )
            // Block
            .rule("block", vec!["{", "}"])
            .rule("block", vec!["{", "statements", "}"])
            .rule("statements", vec!["statement"])
            .rule("statements", vec!["statements", "statement"])
            // Expression statement
            .rule("expression_statement", vec!["expression", ";"])
            // Expressions with precedence
            .rule_with_precedence(
                "expression",
                vec!["expression", "+", "expression"],
                1,
                Associativity::Left,
            )
            .rule_with_precedence(
                "expression",
                vec!["expression", "-", "expression"],
                1,
                Associativity::Left,
            )
            .rule_with_precedence(
                "expression",
                vec!["expression", "*", "expression"],
                2,
                Associativity::Left,
            )
            .rule_with_precedence(
                "expression",
                vec!["expression", "/", "expression"],
                2,
                Associativity::Left,
            )
            .rule("expression", vec!["IDENTIFIER"])
            .rule("expression", vec!["NUMBER"])
            .rule("expression", vec!["(", "expression", ")"])
            .start("program")
            .build()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_simple_grammar() {
        let grammar = GrammarBuilder::new("arithmetic")
            .token("NUMBER", r"\d+")
            .token("+", "+")
            .rule("sum", vec!["NUMBER", "+", "NUMBER"])
            .start("sum")
            .build();

        assert_eq!(grammar.name, "arithmetic");
        assert_eq!(grammar.tokens.len(), 2);
        assert_eq!(grammar.rules.len(), 1);
    }

    #[test]
    fn test_python_like_nullable_start() {
        let grammar = GrammarBuilder::python_like();

        // Check that module has an empty production (nullable start)
        let module_id = grammar
            .rule_names
            .iter()
            .find(|(_, name)| name.as_str() == "module")
            .map(|(id, _)| *id)
            .unwrap();

        let module_rules = &grammar.rules[&module_id];
        assert!(
            module_rules
                .iter()
                .any(|r| r.rhs.len() == 1 && matches!(r.rhs[0], Symbol::Epsilon))
        );
    }

    #[test]
    fn test_javascript_like_non_nullable() {
        let grammar = GrammarBuilder::javascript_like();

        // Check that program does NOT have an empty production
        let program_id = grammar
            .rule_names
            .iter()
            .find(|(_, name)| name.as_str() == "program")
            .map(|(id, _)| *id)
            .unwrap();

        let program_rules = &grammar.rules[&program_id];
        assert!(
            !program_rules
                .iter()
                .any(|r| r.rhs.len() == 1 && matches!(r.rhs[0], Symbol::Epsilon))
        );
    }

    #[test]
    fn test_precedence_rules() {
        let grammar = GrammarBuilder::new("calc")
            .token("NUMBER", r"\d+")
            .token("+", "+")
            .token("*", "*")
            .rule_with_precedence("expr", vec!["expr", "+", "expr"], 1, Associativity::Left)
            .rule_with_precedence("expr", vec!["expr", "*", "expr"], 2, Associativity::Left)
            .rule("expr", vec!["NUMBER"])
            .start("expr")
            .build();

        let expr_id = grammar
            .rule_names
            .iter()
            .find(|(_, name)| name.as_str() == "expr")
            .map(|(id, _)| *id)
            .unwrap();

        let expr_rules = &grammar.rules[&expr_id];

        // Find the addition and multiplication rules
        let add_rule = expr_rules
            .iter()
            .find(|r| {
                r.rhs.len() == 3
                    && r.rhs.iter().any(
                        |s| matches!(s, Symbol::Terminal(id) if grammar.tokens[id].name == "+"),
                    )
            })
            .unwrap();

        let mul_rule = expr_rules
            .iter()
            .find(|r| {
                r.rhs.len() == 3
                    && r.rhs.iter().any(
                        |s| matches!(s, Symbol::Terminal(id) if grammar.tokens[id].name == "*"),
                    )
            })
            .unwrap();

        // Check precedence
        if let (Some(PrecedenceKind::Static(add_prec)), Some(PrecedenceKind::Static(mul_prec))) =
            (add_rule.precedence, mul_rule.precedence)
        {
            assert!(add_prec < mul_prec);
        } else {
            panic!("Expected precedence to be set");
        }
    }
}
