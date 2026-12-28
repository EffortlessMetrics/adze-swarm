//! Converter from Grammar.js to Adze IR
//!
//! # Diagnostics
//!
//! Conversion is silent by default. Every `eprintln!` in this module and its
//! child modules resolves to the gated macro below: the diagnostics are
//! compiled out of release builds and, in debug builds, printed only when
//! `RUST_LOG` contains `debug` (the existing generation-debug facility, not a
//! second switch). `cli/tests` pins that `adze check`, `adze stats` and
//! `adze build` leave stderr free of `Debug:` lines.

use super::{GrammarJs, Rule as JsRule};
use crate::grammar_js::helpers::hidden_pattern_token_name;
use adze_ir::{
    Associativity, ConflictDeclaration, ConflictResolution, ExternalToken, FieldId, Grammar,
    LexicalMetadata, PrecedenceKind, ProductionId, Rule, Symbol, SymbolId, TOKEN_WRAPPER_PRIORITY,
    Token, TokenPattern, validate_token_pattern,
};
use anyhow::{Context, Result};
use indexmap::IndexMap;
use indexmap::IndexMap as OrderedMap;
use std::collections::{HashMap, HashSet};

// Opt-in conversion tracing: no-op in release builds, RUST_LOG-gated in debug
// builds. Adding a bare `std::eprintln!` here would make ordinary builds noisy.
#[cfg(not(debug_assertions))]
macro_rules! eprintln {
    ($($arg:tt)*) => {};
}

#[cfg(debug_assertions)]
macro_rules! eprintln {
    ($($arg:tt)*) => {
        if std::env::var("RUST_LOG")
            .ok()
            .unwrap_or_default()
            .contains("debug")
        {
            std::eprintln!($($arg)*);
        }
    };
}

// Child modules inherit the guarded diagnostic macro only after its definition.
#[cfg(test)]
mod capacity_tests;
mod choice_rules;
mod field_rules;
mod lexical;
pub(crate) use lexical::imported_token;
mod rule_body;

/// RHS symbols plus `(field, position)` pairs produced from a SEQ body.
type RhsAndFields = (Vec<Symbol>, Vec<(FieldId, usize)>);

enum LexicalLeaf {
    Single(TokenPattern),
    // Only a literal terminal competes with an ineligible word token.
    // A regex with the same spelling has different lexer semantics.
    Keywords(Vec<String>),
}

/// A grammar.js import requested more distinct field names than FieldId can represent.
///
/// A caller can downcast the error returned by [`GrammarJsConverter::convert`]
/// to this type. Repeated uses of an existing name consume no new ID.
#[derive(Debug, thiserror::Error)]
#[error(
    "field ID space exhausted during grammar.js conversion of '{grammar}': requested {requested} fields, maximum {maximum} (FieldId)"
)]
#[non_exhaustive]
pub struct FieldSpaceExhausted {
    /// Source grammar name.
    pub grammar: String,
    /// Number of distinct fields including the refused name.
    pub requested: usize,
    /// Total number of representable IDs, including zero.
    pub maximum: usize,
}

/// Converts a Grammar.js structure to Adze IR
pub struct GrammarJsConverter {
    grammar_js: GrammarJs,
    // Only user-declared rules and external symbols are referenceable by
    // name. A token spelling must never replace a declaration in this map.
    symbol_names: OrderedMap<String, SymbolId>,
    /// Keyed by pattern or text, its spelling, and the lexer flags.
    leaf_tokens: HashMap<(bool, String, bool, i16), SymbolId>,
    /// The rules of declared extras. Skipped input needs its own tokens.
    extra_rules: HashSet<String>,
    in_extra: bool,
    whitespace_token: Option<SymbolId>,
    token_symbols: HashMap<SymbolId, SymbolId>, // Maps token-backed rule symbols to their token IDs
    next_symbol_id: usize,
    next_production_id: usize,
    next_field_id: usize,
    fields: IndexMap<String, FieldId>,
    rule_count: usize,
    productions: HashMap<(Vec<(FieldId, usize)>, i16), ProductionId>,
    plain_vectors: HashSet<String>,
    wrappers: choice_rules::WrapperIndex,
}

impl GrammarJsConverter {
    /// Take ownership of an imported grammar for a later call to [`Self::convert`].
    pub fn new(grammar_js: GrammarJs) -> Self {
        Self {
            wrappers: Self::wrapper_index(&grammar_js),
            extra_rules: Self::extra_rules(&grammar_js),
            in_extra: false,
            grammar_js,
            symbol_names: OrderedMap::new(),
            leaf_tokens: HashMap::new(),
            whitespace_token: None,
            token_symbols: HashMap::new(),
            next_symbol_id: 1, // Start at 1 to reserve SymbolId(0) for EOF
            next_production_id: 0,
            next_field_id: 0,
            fields: IndexMap::new(),
            rule_count: 0,
            productions: HashMap::new(),
            plain_vectors: HashSet::new(),
        }
    }

    /// A declared extra is a rule, or a rule whose field has a rule of its own.
    fn extra_rules(grammar: &GrammarJs) -> HashSet<String> {
        let mut names = Vec::new();
        for extra in &grammar.extras {
            super::flatten::collect_references(extra, &mut names);
        }
        for name in names.clone() {
            if let Some(body) = grammar.rules.get(name) {
                super::flatten::collect_references(body, &mut names);
            }
        }
        names.into_iter().map(str::to_owned).collect()
    }

    // The vector producer declares the exact element binding. Its revision-5
    // carrier labels the base item only. Recheck the physical rule before
    // granting that representation, and never infer this from the rule name.
    pub(crate) fn declare_plain_vector(
        &mut self,
        entry: &str,
        element: &str,
        item: &str,
    ) -> Result<()> {
        let matches = matches!(self.grammar_js.rules.get(entry),
            Some(JsRule::Repeat1 { content }) if matches!(&**content,
                JsRule::Field {name, content} if name == element &&
                    matches!(&**content, JsRule::Symbol {name} if name == item)
            )
        );
        anyhow::ensure!(matches, "stale vector declaration for '{entry}'");
        self.plain_vectors.insert(entry.to_owned());
        Ok(())
    }

    fn alloc_symbol_id(&mut self) -> Result<SymbolId> {
        let id = u16::try_from(self.next_symbol_id)
            .ok()
            .filter(|&value| value != 0)
            .ok_or(adze_ir::GrammarError::SymbolSpaceExhausted)
            .with_context(|| format!(
                "symbol ID space exhausted during grammar.js conversion of '{}': requested {} symbols, maximum {} (SymbolId 0 is reserved for EOF)",
                self.grammar_js.name, self.next_symbol_id, u16::MAX
            ))?;
        self.next_symbol_id += 1;
        Ok(SymbolId(id))
    }

    fn allocate_rule(
        &mut self,
        fields: &[(FieldId, usize)],
        precedence: Option<PrecedenceKind>,
    ) -> Result<ProductionId> {
        // The importer refuses aliases, so the ordered field IDs, child
        // positions and dynamic score are the complete metadata key. A full metadata domain
        // prevents only a new record. A full syntax domain prevents any rule.
        // Validate both before advancing either cursor.
        let score = match precedence {
            Some(PrecedenceKind::Dynamic(score)) => score,
            _ => 0,
        };
        let key = (fields.to_vec(), score);
        let existing = self.productions.get(&key).copied();
        let id = match existing {
            Some(id) => id,
            None => u16::try_from(self.next_production_id)
                .map(ProductionId)
                .map_err(|_| adze_ir::GrammarError::ProductionSpaceExhausted)
                .with_context(|| format!(
                    "production ID space exhausted during grammar.js conversion of '{}': requested {} distinct metadata records, maximum {} (ProductionId)",
                    self.grammar_js.name, self.next_production_id + 1, usize::from(u16::MAX) + 1
                ))?,
        };
        if self.rule_count > usize::from(u16::MAX) {
            return Err(anyhow::Error::new(adze_ir::GrammarError::RuleSpaceExhausted)
                .context(format!(
                    "rule ID space exhausted during grammar.js conversion of '{}': requested {} syntax rules, maximum {} (RuleId)",
                    self.grammar_js.name, self.rule_count + 1, usize::from(u16::MAX) + 1
                )));
        }
        if existing.is_none() {
            self.next_production_id += 1;
            self.productions.insert(key, id);
        }
        self.rule_count += 1;
        Ok(id)
    }

    /// Convert grammar.js to Adze IR, returning the complete grammar on success.
    ///
    /// The importer reserves symbol zero for EOF. Field IDs start at zero.
    /// Repeated field names reuse one ID. Distinct syntax rules can share a
    /// production ID when their ordered field positions are identical, so
    /// use the rule's ordinal in [`Grammar::all_rules`] for syntax identity.
    /// Double labels on one physical child are unsupported. Use a named
    /// rule for the inner owner. Downstream tables have additional limits.
    ///
    /// # Errors
    ///
    /// Source, conversion and ID errors stop conversion. For exhausted IDs,
    /// downcast the returned error to [`FieldSpaceExhausted`] for field names
    /// or [`adze_ir::GrammarError`] for symbols, rules and productions.
    pub fn convert(mut self) -> Result<Grammar> {
        // Source validation is part of the ordinary build path (#1076):
        // missing symbols must fail here, not be dropped during conversion.
        self.grammar_js
            .validate()
            .context("grammar.js source validation failed")?;
        if !self.grammar_js.inline.is_empty() {
            let declared: HashSet<_> = self.grammar_js.inline.iter().collect();
            // A conversion may lower a rank into a helper or discard a
            // nested dynamic rank. Refuse it while the source still
            // identifies the declaration that would have disappeared.
            for (name, rule) in &self.grammar_js.rules {
                if !declared.contains(name) {
                    continue;
                }
                let mut pending = vec![rule];
                while let Some(item) = pending.pop() {
                    match item {
                        JsRule::Prec { .. }
                        | JsRule::PrecLeft { .. }
                        | JsRule::PrecRight { .. }
                        | JsRule::PrecDynamic { .. } => {
                            anyhow::bail!(
                                "cannot inline '{name}' without losing its precedence or associativity"
                            );
                        }
                        JsRule::Choice { members } | JsRule::Seq { members } => {
                            pending.extend(members)
                        }
                        JsRule::Field { content, .. }
                        | JsRule::Alias { content, .. }
                        | JsRule::Repeat { content }
                        | JsRule::Repeat1 { content }
                        | JsRule::Optional { value: content }
                        | JsRule::ImmediateToken { content }
                        | JsRule::Token { content } => pending.push(content),
                        JsRule::Pattern { .. }
                        | JsRule::String { .. }
                        | JsRule::Symbol { .. }
                        | JsRule::Blank => {}
                    }
                }
            }
            for extra in &self.grammar_js.extras {
                if let JsRule::Symbol { name } = extra
                    && declared.contains(name)
                {
                    anyhow::bail!("cannot inline '{name}' because it is an extra");
                }
            }
        }
        eprintln!(
            "DEBUG converter.convert: Starting conversion for grammar '{}'",
            self.grammar_js.name
        );
        eprintln!(
            "DEBUG converter.convert: Grammar.js has {} rules",
            self.grammar_js.rules.len()
        );

        let mut grammar = Grammar {
            name: self.grammar_js.name.clone(),
            rules: IndexMap::new(),
            tokens: IndexMap::new(),
            precedences: Vec::new(),
            conflicts: Vec::new(),
            externals: Vec::new(),
            extras: Vec::new(),
            fields: IndexMap::new(),
            supertypes: Vec::new(),
            inline_rules: Vec::new(),
            alias_sequences: IndexMap::new(),
            production_ids: IndexMap::new(),
            max_alias_sequence_length: 0,
            rule_names: IndexMap::new(),
            symbol_registry: None,
            word_token: None,
            lexical_metadata: IndexMap::new(),
            start_symbol: None,
            document_start_symbol: None,
            wrapper_token_relations: IndexMap::new(),
            optional_origins: IndexMap::new(),
            optional_field_origins: Vec::new(),
            repeat_field_origins: Vec::new(),
        };

        // First pass: collect all symbols (rules and tokens)
        self.collect_symbols(&mut grammar)?;

        if let Some(word_rule) = &self.grammar_js.word {
            if let Some(&symbol_id) = self.symbol_names.get(word_rule) {
                grammar.word_token = Some(symbol_id);
            } else {
                anyhow::bail!(
                    "grammar word token '{}' does not reference an existing rule",
                    word_rule
                );
            }
        }

        // Convert rules to IR rules
        self.convert_rules(&mut grammar)?;

        self.apply_compiler_identity(&mut grammar)?;

        // Handle inline rules
        for inline in &self.grammar_js.inline {
            let symbol_id = self
                .symbol_names
                .get(inline)
                .with_context(|| format!("inline rule '{inline}' has no syntax identity"))?;
            grammar.inline_rules.push(*symbol_id);
        }

        // Handle conflicts
        for conflict_set in &self.grammar_js.conflicts {
            let mut symbols = Vec::new();
            for rule in conflict_set {
                if let Some(&symbol_id) = self.symbol_names.get(rule) {
                    symbols.push(symbol_id);
                }
            }
            if !symbols.is_empty() {
                grammar.conflicts.push(ConflictDeclaration {
                    symbols,
                    resolution: ConflictResolution::GLR, // Default to GLR handling
                });
            }
        }

        // Handle supertypes
        for supertype in &self.grammar_js.supertypes {
            if let Some(&symbol_id) = self.symbol_names.get(supertype) {
                grammar.supertypes.push(symbol_id);
            }
        }

        // Handle extras
        eprintln!(
            "DEBUG converter: Processing extras, count = {}",
            self.grammar_js.extras.len()
        );
        let extras = self.grammar_js.extras.clone();
        for extra in &extras {
            eprintln!("  Processing extra: {:?}", extra);
            if let Some(symbol_id) = self.find_extra_symbol(extra, &grammar) {
                grammar.extras.push(symbol_id);
                continue;
            }
            // Preserve literal/pattern extras (including each member of a
            // CHOICE of extras, e.g. line/block comments) as tokens instead
            // of dropping them (#1076).
            match extra {
                JsRule::String { value } => {
                    let symbol_id = self.get_or_create_string_token(&mut grammar, value)?;
                    grammar.extras.push(symbol_id);
                }
                JsRule::Pattern { value } => {
                    let symbol_id = self.get_or_create_pattern_token(&mut grammar, value)?;
                    grammar.extras.push(symbol_id);
                }
                JsRule::Choice { members } => {
                    for member in members {
                        match member {
                            JsRule::String { value } => {
                                let symbol_id =
                                    self.get_or_create_string_token(&mut grammar, value)?;
                                grammar.extras.push(symbol_id);
                            }
                            JsRule::Pattern { value } => {
                                let symbol_id =
                                    self.get_or_create_pattern_token(&mut grammar, value)?;
                                grammar.extras.push(symbol_id);
                            }
                            _ => {
                                anyhow::bail!(
                                    "unsupported extra CHOICE member {member:?}: only literal/pattern extras are admitted"
                                )
                            }
                        }
                    }
                }
                _ => anyhow::bail!("could not resolve extra {extra:?} to a symbol"),
            }
        }

        // The IR iterates field names in lexical order. Keep declaration
        // IDs stable so existing RHS bindings and production keys still agree.
        self.fields.sort_keys();
        grammar.fields = self
            .fields
            .into_iter()
            .map(|(name, id)| (id, name))
            .collect();

        eprintln!(
            "DEBUG converter.convert: Final grammar has {} rules",
            grammar.rules.len()
        );
        eprintln!(
            "DEBUG converter.convert: Final grammar has {} tokens",
            grammar.tokens.len()
        );
        eprintln!("DEBUG converter.convert: Final grammar rule_names:");
        #[cfg(debug_assertions)]
        for (symbol_id, name) in &grammar.rule_names {
            eprintln!("  SymbolId({}) -> '{}'", symbol_id.0, name);
        }

        // Rule conversion inserts auxiliary rules into existing LHS groups,
        // so the derived production map no longer matches insertion order.
        grammar.refresh_production_ids()?;

        // Check what the start symbol will be
        #[cfg(debug_assertions)]
        if let Some(start_symbol) = grammar.start_symbol() {
            eprintln!(
                "DEBUG converter.convert: Start symbol is SymbolId({}) -> '{}'",
                start_symbol.0,
                grammar
                    .rule_names
                    .get(&start_symbol)
                    .unwrap_or(&"???".to_string())
            );
        } else {
            eprintln!("DEBUG converter.convert: No start symbol found!");
        }

        Ok(grammar)
    }

    fn apply_compiler_identity(&self, grammar: &mut Grammar) -> Result<()> {
        if let Some(start_name) = &self.grammar_js.start_symbol {
            let start_id = self
                .symbol_names
                .get(start_name)
                .copied()
                .filter(|id| grammar.rules.contains_key(id))
                .with_context(|| {
                    format!(
                        "explicit start_symbol '{start_name}' does not reference an existing rule"
                    )
                })?;
            grammar.set_start_symbol(start_id);
        }

        if let Some(name) = &self.grammar_js.document_start_symbol {
            let symbol = self.symbol_names.get(name).copied().with_context(|| {
                format!(
                    "explicit document_start_symbol '{name}' does not reference an existing rule"
                )
            })?;
            anyhow::ensure!(
                grammar.rules.contains_key(&symbol),
                "document start must reference a nonterminal rule"
            );
            grammar.document_start_symbol = Some(symbol);
        }

        // The generated lexer needs a single actual word terminal. A
        // syntax alias or multi-arm declaration has no unique unit binding.
        if let (Some(name), Some(id)) = (&self.grammar_js.word, grammar.word_token) {
            anyhow::ensure!(
                Self::unit_terminal(grammar, id).is_some(),
                "word rule '{name}' must bind one terminal. Point word directly at the lexical rule"
            );
        }
        for (wrapper_name, token_key) in &self.grammar_js.wrapper_token_relations {
            let wrapper_id = self
                .symbol_names
                .get(wrapper_name)
                .copied()
                .filter(|id| grammar.rules.contains_key(id))
                .with_context(|| {
                    format!(
                        "wrapper_token_relations wrapper '{wrapper_name}' does not reference an existing rule"
                    )
                })?;
            // A wrapper binds its own unit terminal. Finding exactly one
            // token with this spelling elsewhere cannot prove ownership.
            let token_id = Self::unit_terminal(grammar, wrapper_id)
                .filter(|id| grammar.tokens.get(id).is_some_and(|token| token.name == *token_key))
                .with_context(||format!(
                    "wrapper_token_relations token '{token_key}' does not name the unit terminal of wrapper '{wrapper_name}'"
                ))?;
            grammar.set_wrapper_token_relation(wrapper_id, token_id);
        }
        Ok(())
    }

    fn unit_terminal(grammar: &Grammar, wrapper: SymbolId) -> Option<SymbolId> {
        let [rule] = grammar.rules.get(&wrapper)?.as_slice() else {
            return None;
        };
        let [Symbol::Terminal(id)] = rule.rhs.as_slice() else {
            return None;
        };
        grammar.tokens.contains_key(id).then_some(*id)
    }

    fn collect_symbols(&mut self, grammar: &mut Grammar) -> Result<()> {
        // Add all rule names as non-terminals
        let rule_names: Vec<String> = self.grammar_js.rules.keys().cloned().collect();
        for rule_name in &rule_names {
            let symbol_id = self.alloc_symbol_id()?;
            eprintln!(
                "Debug: Collecting symbol '{}' as SymbolId({})",
                rule_name, self.next_symbol_id
            );
            if rule_name == "source_file" {
                eprintln!(
                    "Debug: FOUND source_file! Adding to symbol_names and rule_names as SymbolId({})",
                    symbol_id.0
                );
            }
            self.symbol_names.insert(rule_name.clone(), symbol_id);
            grammar.rule_names.insert(symbol_id, rule_name.clone());
        }

        // Add whitespace token if in extras. A bare \s extra is the
        // tree-sitter spelling for whitespace; \s+ is its quantified form.
        // \s* is nullable and must stay on the admission path, not here.
        let has_whitespace = self.grammar_js.extras.iter().any(|extra| {
            if let JsRule::Pattern { value } = extra {
                matches!(value.as_str(), r"\s" | r"\s+")
            } else {
                false
            }
        });

        if has_whitespace {
            let id = self.alloc_symbol_id()?;
            grammar.tokens.insert(
                id,
                Token {
                    name: "_WHITESPACE".into(),
                    pattern: TokenPattern::Regex(r"\s+".into()),
                    fragile: false,
                },
            );
            self.whitespace_token = Some(id);
        }

        // Add external symbols
        let external_names: Vec<String> = self
            .grammar_js
            .externals
            .iter()
            .map(|e| e.name.clone())
            .collect();
        for external_name in &external_names {
            anyhow::ensure!(
                !self.symbol_names.contains_key(external_name),
                "external symbol '{external_name}' conflicts with an existing declaration"
            );
            let symbol_id = self.alloc_symbol_id()?;
            self.symbol_names.insert(external_name.clone(), symbol_id);
            grammar.externals.push(ExternalToken {
                name: external_name.clone(),
                symbol_id,
            });
        }

        Ok(())
    }

    fn convert_rules(&mut self, grammar: &mut Grammar) -> Result<()> {
        // Clone to avoid borrow issues
        let rules: Vec<(String, JsRule)> = self
            .grammar_js
            .rules
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();

        eprintln!("Debug: Converting {} grammar.js rules", rules.len());

        for (rule_name, rule_body) in rules {
            let lhs_symbol = *self
                .symbol_names
                .get(&rule_name)
                .context(format!("Symbol {} not found", rule_name))?;

            eprintln!(
                "Debug: Converting rule '{}' (symbol {})",
                rule_name, lhs_symbol.0
            );
            if rule_name == "source_file" {
                eprintln!("Debug: Converting source_file rule!");
                eprintln!("Debug: source_file rule body: {:?}", rule_body);
            }
            eprintln!(
                "Debug: Rule body type: {:?}",
                std::mem::discriminant(&rule_body)
            );
            self.in_extra = self.extra_rules.contains(&rule_name);
            if let Some(token) = self.token_for_wrapped_rule(grammar, lhs_symbol, &rule_name)? {
                self.add_rule(
                    grammar,
                    lhs_symbol,
                    vec![Symbol::Terminal(token)],
                    None,
                    None,
                )?;
                continue;
            }
            // A singleton syntax sequence keeps the variant wrapper visible
            // to its parent. Give its backing leaf the same token identity
            // as a direct declaration, without caching an inline substitution.
            // An explicit relation to the quoted inline token still uses the
            // ordinary sequence path.
            if self.grammar_js.has_explicit_wrapper_relation(&rule_name)
                && let JsRule::Seq { members } = &rule_body
                && let [leaf] = members.as_slice()
                && let Some(declared) = self.grammar_js.wrapper_token_relations.get(&rule_name)
                && match leaf {
                    JsRule::String { value } => declared == value,
                    JsRule::Pattern { value } => *declared == hidden_pattern_token_name(value),
                    _ => false,
                }
            {
                self.convert_rule_body(grammar, leaf, lhs_symbol)?;
                continue;
            }
            // A scored leaf keeps its score on the reduction of its wrapper.
            // It binds the same token as an unscored declaration.
            if self.grammar_js.has_explicit_wrapper_relation(&rule_name)
                && let JsRule::PrecDynamic { value, content } = &rule_body
                && matches!(**content, JsRule::String { .. } | JsRule::Pattern { .. })
            {
                let score = Some(rule_body::dynamic_score(*value)?);
                for token in self.lower_lexical_leaf(grammar, content)? {
                    let rhs = vec![Symbol::Terminal(token)];
                    self.add_rule(grammar, lhs_symbol, rhs, score, None)?;
                }
                continue;
            }
            // A comment declared as an extra via seq('//', /[^\n]*/)
            // consumes its prefix even when the body is empty. Lower it
            // as a single token so the suffix cannot match on its own.
            if let JsRule::Seq { members } = &rule_body
                && let [
                    JsRule::String { value: prefix },
                    JsRule::Pattern { value: suffix },
                ] = members.as_slice()
                && !prefix.is_empty()
                && self
                    .grammar_js
                    .extras
                    .iter()
                    .any(|extra| matches!(extra, JsRule::Symbol {name} if name == &rule_name))
            {
                regex::Regex::new(suffix)
                    .with_context(|| format!("invalid lexical pattern in extra '{rule_name}'"))?;
                let value = format!("{}(?:{suffix})", regex::escape(prefix));
                self.convert_rule_body(grammar, &JsRule::Pattern { value }, lhs_symbol)?;
                continue;
            }
            self.convert_rule_body(grammar, &rule_body, lhs_symbol)?;
        }

        eprintln!(
            "Debug: After conversion, grammar has {} IR rules",
            grammar.rules.len()
        );

        // Check which symbols are referenced but have no rules
        eprintln!("Debug: Checking for symbols without rules...");
        #[cfg(debug_assertions)]
        for (name, &symbol_id) in &self.symbol_names {
            if !self.grammar_js.is_external(name)
                && grammar.rules.get(&symbol_id).is_none_or(Vec::is_empty)
            {
                eprintln!(
                    "  WARNING: Symbol '{}' (SymbolId({})) has no rules!",
                    name, symbol_id.0
                );
            }
        }

        Ok(())
    }

    fn get_or_create_string_token(
        &mut self,
        grammar: &mut Grammar,
        value: &str,
    ) -> Result<SymbolId> {
        let key = (false, value.to_owned(), false, 0);
        if let Some(&existing) = self.leaf_tokens.get(&key) {
            return Ok(existing);
        }

        let id = self.alloc_symbol_id()?;
        self.leaf_tokens.insert(key, id);
        let token = Token {
            name: format!("\"{}\"", value),
            pattern: TokenPattern::String(value.to_string()),
            fragile: false,
        };
        grammar.set_lexical_metadata(id, literal_metadata(LexicalMetadata::default()));
        grammar.tokens.insert(id, token);
        Ok(id)
    }

    fn get_or_create_pattern_token(
        &mut self,
        grammar: &mut Grammar,
        pattern: &str,
    ) -> Result<SymbolId> {
        // Inline regex identity is separate from rule-scoped wrapper tokens,
        // even when their regex text is equal.
        let token_name = adze_common::pattern_token_name(pattern);
        for (id, token) in &grammar.tokens {
            if token.name == token_name
                && let TokenPattern::Regex(p) = &token.pattern
                && p == pattern
            {
                return Ok(*id);
            }
        }

        // Create new token
        let id = self.alloc_symbol_id()?;
        let token = Token {
            name: token_name,
            pattern: TokenPattern::Regex(pattern.to_string()),
            fragile: false,
        };
        grammar.tokens.insert(id, token);
        Ok(id)
    }

    fn find_extra_symbol(&self, rule: &JsRule, grammar: &Grammar) -> Option<SymbolId> {
        eprintln!("DEBUG find_extra_symbol: rule = {:?}", rule);
        match rule {
            JsRule::Symbol { name } => {
                eprintln!("  Looking for symbol '{}'", name);

                // First check if it's directly a token
                if let Some(&symbol_id) = self.symbol_names.get(name) {
                    eprintln!("    Found symbol '{}' with id {:?}", name, symbol_id);

                    // Check if this is actually a token in the grammar
                    if grammar.tokens.contains_key(&symbol_id) {
                        eprintln!("    Symbol is a token, returning {:?}", symbol_id);
                        return Some(symbol_id);
                    }

                    // If it's a rule, we need to check if it's a simple wrapper around a token
                    // For extras like Whitespace that wrap a token pattern
                    if let Some(rules) = grammar.rules.get(&symbol_id) {
                        eprintln!("    Symbol is a rule with {} alternatives", rules.len());
                        // If there's exactly one rule and it's a simple sequence with one token
                        if rules.len() == 1
                            && rules[0].rhs.len() == 1
                            && let Symbol::Terminal(token_id) = &rules[0].rhs[0]
                        {
                            eprintln!("    Rule wraps token {:?}, using that for extra", token_id);
                            return Some(*token_id);
                        }
                    }
                }

                // Fallback: return the symbol itself
                let result = self.symbol_names.get(name).copied();
                eprintln!("  Symbol '{}' -> {:?}", name, result);
                result
            }
            JsRule::Pattern { value } => {
                // Look for a token with matching pattern
                eprintln!("  Looking for pattern '{}' in tokens", value);
                // Special handling for whitespace patterns
                if matches!(value.as_str(), r"\s" | r"\s+") {
                    // Look for the whitespace token we added
                    if let Some(id) = self.whitespace_token {
                        eprintln!("    Found whitespace token with id {:?}", id);
                        return Some(id);
                    }
                }
                eprintln!("  Pattern '{}' not found in tokens", value);
                None
            }
            _ => {
                eprintln!("  Unhandled rule type");
                None
            }
        }
    }

    fn aux_symbol(&mut self, grammar: &mut Grammar, kind: &str) -> Result<SymbolId> {
        let aux_id = self.alloc_symbol_id()?;
        grammar
            .rule_names
            .insert(aux_id, format!("_{kind}_aux_{}", aux_id.0));
        Ok(aux_id)
    }

    pub(super) fn rule_to_symbol(
        &mut self,
        grammar: &mut Grammar,
        rule: &JsRule,
    ) -> Result<Symbol> {
        match rule {
            JsRule::Symbol { name } => {
                let &id = self.symbol_names.get(name).with_context(|| {
                    format!("Symbol '{name}' referenced but not found in grammar rules")
                })?;
                if self.grammar_js.is_external(name) {
                    Ok(Symbol::External(id))
                } else if let Some(token_id) = self.token_for_wrapped_rule(grammar, id, name)? {
                    Ok(Symbol::Terminal(token_id))
                } else {
                    Ok(Symbol::NonTerminal(id))
                }
            }
            JsRule::String { value } => Ok(Symbol::Terminal(
                self.get_or_create_string_token(grammar, value)?,
            )),
            JsRule::Pattern { value } => Ok(Symbol::Terminal(
                self.get_or_create_pattern_token(grammar, value)?,
            )),
            JsRule::Field { name, .. } => anyhow::bail!(
                "unsupported nested FIELD '{name}' in grammar '{}': one child cannot carry two direct field labels",
                self.grammar_js.name
            ),
            JsRule::Prec { content, .. }
            | JsRule::PrecLeft { content, .. }
            | JsRule::PrecRight { content, .. } => self.rule_to_symbol(grammar, content),
            JsRule::Token { .. } | JsRule::ImmediateToken { .. } => {
                let tokens = self.lower_lexical_leaf(grammar, rule)?;
                if let [id] = tokens.as_slice() {
                    return Ok(Symbol::Terminal(*id));
                }
                // Keep the enclosing sequence's field and RHS positions
                // stable. Each alternative consumes one whole literal.
                let aux = self.aux_symbol(grammar, "choice")?;
                for id in tokens {
                    self.add_rule(grammar, aux, vec![Symbol::Terminal(id)], None, None)?;
                }
                Ok(Symbol::NonTerminal(aux))
            }
            JsRule::Choice { members } => {
                let aux_id = self.aux_symbol(grammar, "choice")?;
                self.convert_choice_members(grammar, aux_id, members, true)?;
                // Retain the source optional choice at allocation time. The
                // constructor knows which source member is empty; consumers
                // must not infer this later from the helper's name or shape.
                if members.len() == 2 {
                    let empty = members
                        .iter()
                        .position(|member| matches!(member, JsRule::Blank));
                    if let Some(empty_alternative) = empty {
                        let present_alternative = 1 - empty_alternative;
                        if let Some(present_rule) = grammar
                            .rules
                            .get(&aux_id)
                            .filter(|rules| rules.len() == 2)
                            .and_then(|rules| rules.get(present_alternative))
                            && let [present] = present_rule.rhs.as_slice()
                        {
                            grammar.optional_origins.insert(
                                aux_id,
                                adze_ir::OptionalOrigin {
                                    present: present.clone(),
                                    present_alternative,
                                    empty_alternative,
                                },
                            );
                        }
                    }
                }
                Ok(Symbol::NonTerminal(aux_id))
            }
            JsRule::Blank => Ok(Symbol::Epsilon),
            JsRule::Repeat { .. } | JsRule::Repeat1 { .. } => {
                let aux_id = self.aux_symbol(grammar, "repeat")?;
                self.convert_rule_body(grammar, rule, aux_id)
                    .context("failed to convert nested REPEAT")?;
                Ok(Symbol::NonTerminal(aux_id))
            }
            JsRule::Seq { .. } => {
                let aux_id = self.aux_symbol(grammar, "seq")?;
                self.convert_rule_body(grammar, rule, aux_id)
                    .context("failed to convert nested SEQ")?;
                Ok(Symbol::NonTerminal(aux_id))
            }
            JsRule::Optional { .. } => {
                let aux_id = self.aux_symbol(grammar, "optional")?;
                self.convert_rule_body(grammar, rule, aux_id)
                    .context("failed to convert nested OPTIONAL")?;
                Ok(Symbol::NonTerminal(aux_id))
            }
            JsRule::Alias { value, .. } => {
                anyhow::bail!(
                    "unsupported ALIAS to '{value}': alias semantics are not admitted by this converter (#1076)"
                )
            }
            JsRule::PrecDynamic { content, .. } => self.rule_to_symbol(grammar, content),
        }
    }

    // A precedence annotation does not consume an RHS position. Look
    // through it to locate a child or field, leaving scoring to the owner.
    fn without_precedence(mut rule: &JsRule) -> &JsRule {
        while let JsRule::Prec { content, .. }
        | JsRule::PrecLeft { content, .. }
        | JsRule::PrecRight { content, .. }
        | JsRule::PrecDynamic { content, .. } = rule
        {
            rule = content;
        }
        rule
    }

    fn child_field(rule: &JsRule) -> Option<(&str, &JsRule)> {
        match Self::without_precedence(rule) {
            JsRule::Field { name, content } => Some((name, content)),
            _ => None,
        }
    }

    /// Do not let a transparent helper put two labels on the same child.
    /// A named rule creates its own owner. In a multi-child sequence the
    /// caller can still bind distinct children to independent fields.
    fn field_for_child(&mut self, name: &str, content: &JsRule) -> Result<FieldId> {
        let mut pending = Vec::new();
        let mut next = Some(content);
        while let Some(rule) = next {
            match Self::without_precedence(rule) {
                JsRule::Field { name: inner, .. } => anyhow::bail!(
                    "unsupported nested FIELD '{inner}' inside '{name}' in grammar '{}': one child cannot carry two direct field labels",
                    self.grammar_js.name
                ),
                JsRule::Choice { members } => pending.extend(members.iter().rev()),
                JsRule::Seq { members } if members.len() == 1 => pending.push(&members[0]),
                JsRule::Repeat { content }
                | JsRule::Repeat1 { content }
                | JsRule::Optional { value: content } => pending.push(content),
                _ => {}
            }
            next = pending.pop();
        }
        self.get_or_create_field(name)
    }

    fn child_symbol(
        &mut self,
        grammar: &mut Grammar,
        member: &JsRule,
    ) -> Result<(Symbol, Option<FieldId>)> {
        if let Some((name, content)) = Self::child_field(member) {
            let field = self.field_for_child(name, content)?;
            Ok((self.rule_to_symbol(grammar, content)?, Some(field)))
        } else {
            Ok((self.rule_to_symbol(grammar, member)?, None))
        }
    }

    pub(super) fn seq_to_rhs_and_fields(
        &mut self,
        grammar: &mut Grammar,
        members: &[JsRule],
    ) -> Result<RhsAndFields> {
        let mut rhs = Vec::new();
        let mut fields = Vec::new();

        for (index, member) in members.iter().enumerate() {
            match Self::child_field(member) {
                Some((name, content)) => {
                    let field_id = self.field_for_child(name, content)?;
                    let symbol = self.rule_to_symbol(grammar, content).with_context(|| {
                        format!("failed to convert SEQ member {index} (FIELD '{name}')")
                    })?;
                    let position = rhs.len();
                    rhs.push(symbol);
                    if !is_generated_tuple_field_name(name) {
                        fields.push((field_id, position));
                    }
                }
                None => {
                    let symbol = self
                        .rule_to_symbol(grammar, member)
                        .with_context(|| format!("failed to convert SEQ member {index}"))?;
                    rhs.push(symbol);
                }
            }
        }

        Ok((rhs, fields))
    }

    /// Only declarations with one direct lexical body can be inlined. A
    /// nested choice or optional may reuse an LHS for several productions.
    fn token_for_wrapped_rule(
        &mut self,
        grammar: &mut Grammar,
        id: SymbolId,
        name: &str,
    ) -> Result<Option<SymbolId>> {
        if let Some(&token_id) = self.token_symbols.get(&id) {
            return Ok(Some(token_id));
        }
        let guard_keywords = grammar.word_token.is_some_and(|word| word != id)
            && !self.grammar_js.extras.iter().any(
                |extra| matches!(extra, JsRule::Symbol {name: extra_name} if extra_name == name),
            );
        let Some((LexicalLeaf::Single(pattern), metadata)) = self
            .grammar_js
            .rules
            .get(name)
            .and_then(|rule| Self::leaf_pattern(rule, guard_keywords))
        else {
            return Ok(None);
        };
        let referring = std::mem::replace(&mut self.in_extra, self.extra_rules.contains(name));
        let token_id = self.make_leaf_token(grammar, pattern, metadata)?;
        self.in_extra = referring;
        self.token_symbols.insert(id, token_id);
        Ok(Some(token_id))
    }

    fn lower_lexical_leaf(
        &mut self,
        grammar: &mut Grammar,
        rule: &JsRule,
    ) -> Result<Vec<SymbolId>> {
        // Removing the wrapper would admit extras between its children
        // and lose the priority or adjacency of the token as a whole.
        let (leaf, metadata) = Self::leaf_pattern(rule, grammar.word_token.is_some()).context(
            "unsupported lexical wrapper: use a nonempty literal, an emittable pattern, a flat lexical sequence, a literal choice, or repeat1 of one ASCII character",
        )?;
        match leaf {
            LexicalLeaf::Single(pattern) => {
                Ok(vec![self.make_leaf_token(grammar, pattern, metadata)?])
            }
            LexicalLeaf::Keywords(words) => words
                .into_iter()
                .map(|word| {
                    self.make_leaf_token(grammar, TokenPattern::String(word), metadata.clone())
                })
                .collect(),
        }
    }

    fn leaf_pattern(rule: &JsRule, guard_keywords: bool) -> Option<(LexicalLeaf, LexicalMetadata)> {
        // Keep the exact matchers and their established token names. The
        // general automaton covers every other complete token expression.
        Self::exact_leaf_pattern(rule, guard_keywords).or_else(|| lexical::token_expression(rule))
    }

    fn exact_leaf_pattern(
        mut rule: &JsRule,
        guard_keywords: bool,
    ) -> Option<(LexicalLeaf, LexicalMetadata)> {
        let mut metadata = LexicalMetadata::default();
        loop {
            match rule {
                JsRule::Token { content } => {
                    metadata.lexical_priority = TOKEN_WRAPPER_PRIORITY;
                    rule = content;
                }
                JsRule::ImmediateToken { content } => {
                    metadata.immediate = true;
                    rule = content;
                }
                JsRule::String { value } => {
                    return Some((
                        LexicalLeaf::Single(TokenPattern::String(value.clone())),
                        metadata,
                    ));
                }
                JsRule::Pattern { value } => {
                    return Some((
                        LexicalLeaf::Single(TokenPattern::Regex(value.clone())),
                        metadata,
                    ));
                }
                JsRule::Seq { members } | JsRule::Choice { members }
                    if metadata != LexicalMetadata::default() && !members.is_empty() =>
                {
                    let leaf = if matches!(rule, JsRule::Choice { .. }) {
                        Self::literal_choice(members, guard_keywords)?
                    } else {
                        LexicalLeaf::Single(Self::lexical_sequence(members)?)
                    };
                    // Admit the complete expression through the actual native
                    // matcher. Never substitute syntax rules or drop a member.
                    if let LexicalLeaf::Single(pattern) = &leaf
                        && adze_tablegen::lexer_gen::unsupported_pattern_reason(pattern, false)
                            .is_some()
                    {
                        return None;
                    }
                    return Some((leaf, metadata));
                }
                // Only a lexical repeat is one greedy token. An unwrapped
                // repeat must still lower to the syntax list and its fields.
                JsRule::Repeat1 { content } if metadata != LexicalMetadata::default() => {
                    let JsRule::String { value } = content.as_ref() else {
                        return None;
                    };
                    if value.len() != 1 || !value.is_ascii() {
                        return None;
                    }
                    let pattern = format!("[{}]+", regex::escape(value));
                    return Some((LexicalLeaf::Single(TokenPattern::Regex(pattern)), metadata));
                }
                _ => return None,
            }
        }
    }

    fn literal_choice(members: &[JsRule], guard_keywords: bool) -> Option<LexicalLeaf> {
        let mut values = members
            .iter()
            .map(|member| match member {
                JsRule::String { value } if !value.is_empty() => Some(value.as_str()),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        let mut unique = indexmap::IndexSet::new();
        values.retain(|word| unique.insert(*word));
        if let [value] = values.as_slice() {
            return Some(LexicalLeaf::Single(TokenPattern::String(
                (*value).to_owned(),
            )));
        }
        if guard_keywords {
            return Some(LexicalLeaf::Keywords(
                values.into_iter().map(str::to_owned).collect(),
            ));
        }
        // The native regex matcher tries alternatives from left to right.
        // Literal choices are one token and must consume the longest prefix.
        values.sort_by_key(|s| std::cmp::Reverse(s.len()));
        Some(LexicalLeaf::Single(TokenPattern::Regex(
            values
                .into_iter()
                .map(regex::escape)
                .collect::<Vec<_>>()
                .join("|"),
        )))
    }

    fn lexical_sequence(members: &[JsRule]) -> Option<TokenPattern> {
        if let Some(literals) = members
            .iter()
            .map(|member| match member {
                JsRule::String { value } if !value.is_empty() => Some(value.as_str()),
                _ => None,
            })
            .collect::<Option<String>>()
        {
            return Some(TokenPattern::String(literals));
        }
        let mut pattern = String::new();
        for member in members {
            match member {
                JsRule::String { value } if !value.is_empty() => {
                    pattern.push_str(&regex::escape(value));
                }
                // Keep the native ASCII digit atom recognizable by the
                // fractional-number matcher. Scope every other regex so
                // alternation and flags cannot escape the member.
                JsRule::Pattern { value } if matches!(value.as_str(), r"[0-9]+" | r"\d+") => {
                    pattern.push_str("[0-9]+");
                }
                JsRule::Pattern { value } => {
                    let atom = TokenPattern::Regex(value.clone());
                    if adze_tablegen::lexer_gen::unsupported_pattern_reason(&atom, false).is_some()
                    {
                        return None;
                    }
                    pattern.push_str("(?:");
                    pattern.push_str(value);
                    pattern.push(')');
                }
                _ => return None,
            }
        }
        Some(TokenPattern::Regex(pattern))
    }

    fn add_rule(
        &mut self,
        grammar: &mut Grammar,
        lhs: SymbolId,
        rhs: Vec<Symbol>,
        precedence: Option<PrecedenceKind>,
        associativity: Option<Associativity>,
    ) -> Result<()> {
        self.add_rule_with_fields(grammar, lhs, rhs, precedence, associativity, Vec::new())
    }

    fn add_rule_with_fields(
        &mut self,
        grammar: &mut Grammar,
        lhs: SymbolId,
        rhs: Vec<Symbol>,
        precedence: Option<PrecedenceKind>,
        associativity: Option<Associativity>,
        fields: Vec<(FieldId, usize)>,
    ) -> Result<()> {
        eprintln!("Debug: Adding rule for SymbolId({}) -> {:?}", lhs.0, rhs);

        // Check if an identical rule already exists
        let duplicate_exists = grammar.rules.get(&lhs).is_some_and(|existing_rules| {
            existing_rules.iter().any(|r| {
                r.rhs == rhs
                    && r.precedence == precedence
                    && r.associativity == associativity
                    && r.fields == fields
            })
        });

        if duplicate_exists {
            eprintln!(
                "Debug: Skipping duplicate rule for SymbolId({}) -> {:?}",
                lhs.0, rhs
            );
            return Ok(());
        }

        self.push_rule(grammar, lhs, rhs, precedence, associativity, fields)
    }

    fn push_rule(
        &mut self,
        grammar: &mut Grammar,
        lhs: SymbolId,
        rhs: Vec<Symbol>,
        precedence: Option<PrecedenceKind>,
        associativity: Option<Associativity>,
        fields: Vec<(FieldId, usize)>,
    ) -> Result<()> {
        // The authoritative map is built once in final LHS group order.
        let production_id = self.allocate_rule(&fields, precedence)?;
        // All emitters converge here after duplicate elimination, including
        // precedence and choice arms. Keep the physical binding in the
        // optional's present arm and record the actual owning alternative.
        let alternative = grammar.rules.get(&lhs).map_or(0, Vec::len);
        for (position, symbol) in rhs.iter().enumerate() {
            let Symbol::NonTerminal(helper) = symbol else {
                continue;
            };
            let Some(origin) = grammar.optional_origins.get(helper) else {
                continue;
            };
            let Some(present) = grammar
                .rules
                .get(helper)
                .and_then(|rules| rules.get(origin.present_alternative))
            else {
                continue;
            };
            for &(field, child) in &present.fields {
                if child == 0 {
                    grammar
                        .optional_field_origins
                        .push(adze_ir::OptionalFieldOrigin {
                            source_rule: adze_ir::SourceRuleId {
                                owner: lhs,
                                alternative,
                            },
                            source_rhs_position: position,
                            lowered_rhs_position: position,
                            field,
                            helper: *helper,
                        });
                }
            }
        }
        grammar.add_rule(Rule {
            lhs,
            rhs,
            precedence,
            associativity,
            fields,
            production_id,
        });
        Ok(())
    }

    fn get_or_create_field(&mut self, name: &str) -> Result<FieldId> {
        if let Some(&id) = self.fields.get(name) {
            return Ok(id);
        }
        let id = u16::try_from(self.next_field_id)
            .map(FieldId)
            .map_err(|_| FieldSpaceExhausted {
                grammar: self.grammar_js.name.clone(),
                requested: self.next_field_id + 1,
                maximum: usize::from(u16::MAX) + 1,
            })?;
        self.fields.insert(name.to_owned(), id);
        self.next_field_id += 1;
        Ok(id)
    }

    /// Equal texts or equal patterns share a token if their lexer flags agree.
    /// The lexer returns one token for a piece of input, so a second token for
    /// the same pattern could never be shifted. The rule that holds the token,
    /// not the token, tells its uses apart. A pattern and a text stay separate.
    /// So does the pattern of an extra: a token is either skipped or required.
    fn make_leaf_token(
        &mut self,
        grammar: &mut Grammar,
        pattern: TokenPattern,
        metadata: LexicalMetadata,
    ) -> Result<SymbolId> {
        let (is_pattern, value) = match &pattern {
            TokenPattern::String(value) => (false, value),
            TokenPattern::Regex(value) => (true, value),
        };
        let key = (
            is_pattern,
            value.clone(),
            metadata.immediate,
            metadata.lexical_priority,
        );
        let name = match &pattern {
            TokenPattern::String(value) => value.clone(),
            TokenPattern::Regex(value) => hidden_pattern_token_name(value),
        };
        validate_token_pattern(&name, &pattern)
            .with_context(|| format!("invalid lexical pattern for token '{name}'"))?;
        // Inline literals have quoted display names. Once a declaration
        // shares the exact literal and lexer flags, the declared spelling
        // wins in either visit order, without changing its token ID.
        let shared = !(is_pattern && self.in_extra);
        if let Some(&id) = self.leaf_tokens.get(&key).filter(|_| shared) {
            grammar
                .tokens
                .get_mut(&id)
                .context("missing shared token")?
                .name = name;
            return Ok(id);
        }
        if let TokenPattern::Regex(value) = &pattern {
            regex::Regex::new(value)
                .map_err(|error| adze_ir::LexicalPatternError {
                    owner: name.clone(),
                    pattern: value.clone(),
                    message: format!("invalid regex: {error}"),
                })
                .with_context(|| format!("invalid lexical pattern for token '{name}'"))?;
        }

        let id = self.alloc_symbol_id()?;
        if shared {
            self.leaf_tokens.insert(key, id);
        }
        let metadata = if is_pattern {
            metadata
        } else {
            literal_metadata(metadata)
        };
        if metadata != LexicalMetadata::default() {
            grammar.set_lexical_metadata(id, metadata);
        }
        grammar.tokens.insert(
            id,
            Token {
                name,
                pattern,
                fragile: false,
            },
        );
        Ok(id)
    }
}

/// A text wins over a pattern that matches the same length, also over one in
/// `token(...)`, as in Tree-sitter and in imported grammars. A shared pattern has the position of its first
/// use, so declaration order alone could read a keyword as a name.
fn literal_metadata(mut metadata: LexicalMetadata) -> LexicalMetadata {
    metadata.lexical_priority += TOKEN_WRAPPER_PRIORITY + 1;
    metadata
}

fn is_generated_tuple_field_name(name: &str) -> bool {
    let Some((prefix, suffix)) = name.rsplit_once('_') else {
        return false;
    };

    !prefix.is_empty()
        && prefix
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_uppercase())
        && suffix.chars().all(|ch| ch.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_convert_production_limit_returns_typed_error() {
        let mut source = GrammarJs::new("production_boundary".to_string());
        source.rules.insert("root".to_string(), JsRule::Blank);

        let mut converter = GrammarJsConverter::new(source.clone());
        converter.next_production_id = usize::from(u16::MAX);
        let grammar = converter.convert().expect("last production ID fits");
        let rule = grammar.rules.values().flatten().next().expect("root rule");
        assert_eq!(rule.production_id, ProductionId(u16::MAX));

        let mut converter = GrammarJsConverter::new(source);
        converter.next_production_id = usize::from(u16::MAX) + 1;
        let err = converter.convert().expect_err("production ID exceeds u16");
        assert!(
            matches!(
                err.downcast_ref::<adze_ir::GrammarError>(),
                Some(adze_ir::GrammarError::ProductionSpaceExhausted)
            ),
            "{err:#}"
        );
    }

    #[test]
    fn extra_pattern_suffix_is_validated_before_prefix_rewrite() {
        let mut grammar_js = GrammarJs::new("extra_suffix".to_string());
        grammar_js.extras.push(JsRule::Symbol {
            name: "comment".to_string(),
        });
        grammar_js.rules.insert(
            "comment".to_string(),
            JsRule::Seq {
                members: vec![
                    JsRule::String {
                        value: "//".to_string(),
                    },
                    JsRule::Pattern {
                        value: "a)|b(".to_string(),
                    },
                ],
            },
        );
        let err = GrammarJsConverter::new(grammar_js)
            .convert()
            .expect_err("malformed suffix must be rejected on its own");
        assert!(
            err.to_string()
                .contains("invalid lexical pattern in extra 'comment'"),
            "{err:#}"
        );
    }

    #[test]
    fn converter_symbol_exhaustion_returns_typed_error_not_panic() {
        let mut grammar_js = GrammarJs::new("importer_capacity".to_string());
        for i in 0..65_536u32 {
            grammar_js.rules.insert(format!("rule_{i}"), JsRule::Blank);
        }
        let err = GrammarJsConverter::new(grammar_js)
            .convert()
            .expect_err("capacity must fail as Err, not panic");
        assert!(
            err.to_string().contains("symbol ID space exhausted"),
            "{err:#}"
        );
        assert!(matches!(
            err.downcast_ref::<adze_ir::GrammarError>(),
            Some(adze_ir::GrammarError::SymbolSpaceExhausted)
        ));
    }

    #[test]
    fn test_simple_conversion() {
        let mut grammar_js = GrammarJs::new("test".to_string());

        grammar_js.rules.insert(
            "expression".to_string(),
            JsRule::Choice {
                members: vec![
                    JsRule::Symbol {
                        name: "number".to_string(),
                    },
                    JsRule::Symbol {
                        name: "identifier".to_string(),
                    },
                ],
            },
        );

        grammar_js.rules.insert(
            "number".to_string(),
            JsRule::Pattern {
                value: r"\d+".to_string(),
            },
        );

        grammar_js.rules.insert(
            "identifier".to_string(),
            JsRule::Pattern {
                value: r"[a-zA-Z]+".to_string(),
            },
        );

        let converter = GrammarJsConverter::new(grammar_js);
        let grammar = converter.convert().unwrap();

        assert_eq!(grammar.name, "test");
        assert!(!grammar.rules.is_empty());
        assert!(!grammar.tokens.is_empty());
    }

    #[test]
    fn string_wrapper_symbols_lower_to_terminals_when_referenced() {
        let mut grammar_js = GrammarJs::new("string_wrapper".to_string());

        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Seq {
                members: vec![JsRule::Symbol {
                    name: "keyword_if".to_string(),
                }],
            },
        );
        grammar_js.rules.insert(
            "keyword_if".to_string(),
            JsRule::String {
                value: "if".to_string(),
            },
        );

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        let source_file = grammar
            .rule_names
            .iter()
            .find_map(|(id, name)| (name == "source_file").then_some(*id))
            .expect("source_file symbol should exist");
        let keyword_if = grammar
            .rule_names
            .iter()
            .find_map(|(id, name)| (name == "keyword_if").then_some(*id))
            .expect("keyword_if symbol should exist");
        let if_token = grammar
            .tokens
            .iter()
            .find_map(|(id, token)| (token.name == "if").then_some(*id))
            .expect("literal token should exist");

        let source_rule = grammar
            .rules
            .get(&source_file)
            .and_then(|rules| rules.first())
            .expect("source_file rule should exist");

        assert_eq!(source_rule.rhs, vec![Symbol::Terminal(if_token)]);
        assert!(
            !source_rule.rhs.contains(&Symbol::NonTerminal(keyword_if)),
            "string leaf wrappers must not hide token lookahead behind nonterminals"
        );
    }

    #[test]
    fn fielded_seq_preserves_fields_on_lowered_token_symbols() {
        let mut grammar_js = GrammarJs::new("fielded_seq".to_string());

        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Seq {
                members: vec![JsRule::Symbol {
                    name: "pair".to_string(),
                }],
            },
        );
        grammar_js.rules.insert(
            "pair".to_string(),
            JsRule::Seq {
                members: vec![
                    JsRule::Field {
                        name: "left".to_string(),
                        content: Box::new(JsRule::Symbol {
                            name: "pair_left".to_string(),
                        }),
                    },
                    JsRule::Field {
                        name: "right".to_string(),
                        content: Box::new(JsRule::Symbol {
                            name: "pair_right".to_string(),
                        }),
                    },
                ],
            },
        );
        grammar_js.rules.insert(
            "pair_left".to_string(),
            JsRule::Pattern {
                value: r"\d+".to_string(),
            },
        );
        grammar_js.rules.insert(
            "pair_right".to_string(),
            JsRule::String {
                value: "+".to_string(),
            },
        );

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        let pair = grammar
            .rule_names
            .iter()
            .find_map(|(id, name)| (name == "pair").then_some(*id))
            .expect("pair symbol should exist");
        let pair_left = grammar
            .rule_names
            .iter()
            .find_map(|(id, name)| (name == "pair_left").then_some(*id))
            .expect("pair_left symbol should exist");
        let pair_right = grammar
            .rule_names
            .iter()
            .find_map(|(id, name)| (name == "pair_right").then_some(*id))
            .expect("pair_right symbol should exist");
        let left = grammar
            .fields
            .iter()
            .find_map(|(id, name)| (name == "left").then_some(*id))
            .expect("left field should exist");
        let right = grammar
            .fields
            .iter()
            .find_map(|(id, name)| (name == "right").then_some(*id))
            .expect("right field should exist");

        let pair_rule = grammar
            .rules
            .get(&pair)
            .and_then(|rules| rules.first())
            .expect("pair rule should exist");

        assert!(
            matches!(
                pair_rule.rhs.as_slice(),
                [Symbol::Terminal(_), Symbol::Terminal(_)]
            ),
            "token-backed field wrapper references should keep parser productions terminal-backed"
        );
        assert_eq!(pair_rule.fields, vec![(left, 0), (right, 1)]);

        let left_rule = grammar
            .rules
            .get(&pair_left)
            .and_then(|rules| rules.first())
            .expect("pair_left rule should exist");
        assert!(
            matches!(left_rule.rhs.as_slice(), [Symbol::Terminal(_)]),
            "field wrapper rules should still lower to terminal-backed productions"
        );
        let right_rule = grammar
            .rules
            .get(&pair_right)
            .and_then(|rules| rules.first())
            .expect("pair_right rule should exist");
        assert!(
            matches!(right_rule.rhs.as_slice(), [Symbol::Terminal(_)]),
            "field wrapper rules should still lower to terminal-backed productions"
        );
    }

    #[test]
    fn fielded_seq_skips_generated_tuple_field_metadata() {
        let mut grammar_js = GrammarJs::new("generated_tuple_fields".to_string());

        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Seq {
                members: vec![JsRule::Symbol {
                    name: "expr".to_string(),
                }],
            },
        );
        grammar_js.rules.insert(
            "expr".to_string(),
            JsRule::Seq {
                members: vec![
                    JsRule::Field {
                        name: "Expr_Add_0".to_string(),
                        content: Box::new(JsRule::Pattern {
                            value: r"\d+".to_string(),
                        }),
                    },
                    JsRule::Field {
                        name: "Expr_Add_1".to_string(),
                        content: Box::new(JsRule::String {
                            value: "+".to_string(),
                        }),
                    },
                ],
            },
        );

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        let expr = grammar
            .rule_names
            .iter()
            .find_map(|(id, name)| (name == "expr").then_some(*id))
            .expect("expr symbol should exist");
        let expr_rule = grammar
            .rules
            .get(&expr)
            .and_then(|rules| rules.first())
            .expect("expr rule should exist");

        assert!(
            expr_rule.fields.is_empty(),
            "generated tuple field names are extraction scaffolding and should not alter existing generated AST tree shape"
        );
    }

    #[test]
    fn pattern_wrapper_tokens_keep_human_readable_hidden_names() {
        let mut grammar_js = GrammarJs::new("pattern_wrapper".to_string());

        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Seq {
                members: vec![JsRule::Symbol {
                    name: "identifier".to_string(),
                }],
            },
        );
        grammar_js.rules.insert(
            "identifier".to_string(),
            JsRule::Pattern {
                value: r"[a-z]+".to_string(),
            },
        );

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        let token = grammar
            .tokens
            .values()
            .find(|token| matches!(&token.pattern, TokenPattern::Regex(pattern) if pattern == r"[a-z]+"))
            .expect("wrapped pattern token should exist");

        assert_eq!(
            token.name, "_/[a-z]+/",
            "wrapped pattern tokens should remain hidden while preserving a diagnostic name"
        );
    }
}
