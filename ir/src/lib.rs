// IR crate should be safe - no unsafe needed for grammar representation
#![forbid(unsafe_code)]
#![cfg_attr(feature = "strict_docs", deny(missing_docs))]
#![cfg_attr(not(feature = "strict_docs"), warn(missing_docs))]

//! Grammar Intermediate Representation for Adze
//! This module provides GLR-aware data structures for representing grammars

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::fmt;

mod symbol_walk;

/// Error types and Result alias for IR operations.
pub mod error;
/// Error types for grammar IR operations.
pub use error::{IrError, Result as IrResult};

/// Grammar optimization utilities
pub mod optimizer;
/// Grammar optimization utilities and statistics.
pub use optimizer::{GrammarOptimizer, OptimizationStats, optimize_grammar};

/// Grammar validation utilities
pub mod validation;
/// Grammar validation types and results.
pub use validation::{GrammarValidator, ValidationError, ValidationResult, ValidationWarning};

/// Debug macros for development
pub mod debug_macros;
/// Symbol registry for managing grammar symbols
pub mod symbol_registry;
/// Symbol registry for deterministic ID assignment.
pub use symbol_registry::{SymbolInfo, SymbolRegistry};
/// Builder API for programmatically constructing grammars
pub mod builder;
/// Lexical metadata and pattern validation for the generated-lexer contract.
pub mod lexical;
/// Lexical metadata types and validation helpers.
pub use lexical::{
    AFTER_SEPARATOR, LexicalMetadata, LexicalPatternError, SEPARATOR_PRIORITY,
    TOKEN_WRAPPER_PRIORITY, compare_lexical_priority, sorted_lexical_metadata,
    validate_token_pattern,
};
/// Compiler-significant start-symbol and wrapper-token identity metadata.
pub mod compiler_identity;
/// Compiler identity metadata types and helpers.
pub use compiler_identity::{
    WrapperTokenRelation, remap_compiler_identity, sorted_wrapper_token_relations,
};

/// Allocation-time optional helper and source field provenance.
pub mod field_origin;
pub use field_origin::{OptionalFieldOrigin, OptionalOrigin, SourceRuleId};
mod repeat_field_origin;
// Internal producer seam shared with compiler crates, not a supported document API.
#[doc(hidden)]
pub use repeat_field_origin::{RepeatFieldOrigin, RepeatKind, remap_repeat_field_origins};

/// Core grammar representation supporting all Tree-sitter features including GLR
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Grammar {
    /// Grammar name
    pub name: String,
    /// Production rules indexed by left-hand side symbol
    pub rules: IndexMap<SymbolId, Vec<Rule>>,
    /// Token definitions
    pub tokens: IndexMap<SymbolId, Token>,
    /// Precedence declarations
    pub precedences: Vec<Precedence>,
    /// Conflict resolution declarations
    pub conflicts: Vec<ConflictDeclaration>,
    /// External scanner tokens
    pub externals: Vec<ExternalToken>,
    /// Extra tokens (e.g., whitespace, comments)
    pub extras: Vec<SymbolId>,
    /// Field names maintained in lexicographic order
    pub fields: IndexMap<FieldId, String>,
    /// Supertype symbols
    pub supertypes: Vec<SymbolId>,
    /// Rules to inline during generation
    pub inline_rules: Vec<SymbolId>,
    /// Alias sequences for productions
    pub alias_sequences: IndexMap<ProductionId, AliasSequence>,
    /// Total many-to-one map from rule IDs to production IDs (#980).
    ///
    /// A [`RuleId`] is the dense flattened index of [`all_rules`](Grammar::all_rules)
    /// in insertion order; a [`ProductionId`] is a grammar-local production
    /// slot that distinct rules may legitimately share. The map is a
    /// derived cache: rebuild it with
    /// [`refresh_production_ids`](Grammar::refresh_production_ids) after
    /// mutating rules outside the builder/normalize/optimize boundaries.
    pub production_ids: IndexMap<RuleId, ProductionId>,
    /// Maximum alias sequence length
    pub max_alias_sequence_length: usize,
    /// Maps symbol IDs to rule names
    pub rule_names: IndexMap<SymbolId, String>,
    /// Centralized symbol registry
    pub symbol_registry: Option<SymbolRegistry>,
    /// Authoritative word-token symbol for keyword-versus-identifier resolution.
    #[serde(default)]
    pub word_token: Option<SymbolId>,
    /// Per-token lexical metadata (immediate flag, lexical priority).
    #[serde(default)]
    pub lexical_metadata: IndexMap<SymbolId, LexicalMetadata>,
    /// Authoritative start symbol declared at grammar-definition or import time.
    #[serde(default)]
    pub start_symbol: Option<SymbolId>,
    /// Producer-declared document root, distinct from the analysis start when needed.
    /// Always serialize the Option slot, including None, for positional formats.
    /// Older map-based inputs may omit it and retain the absent default.
    #[serde(default)]
    pub document_start_symbol: Option<SymbolId>,
    /// Explicit pattern-wrapper nonterminal to backing-token relations.
    #[serde(default)]
    pub wrapper_token_relations: IndexMap<SymbolId, SymbolId>,
    /// Explicit optional carriers recorded by their allocating producer.
    /// Always serialize the collection slot, including empty, for positional formats.
    #[serde(default)]
    pub optional_origins: IndexMap<SymbolId, OptionalOrigin>,
    /// Source field occurrences lowered inside an optional carrier.
    /// Missing map-based inputs retain the empty default for both provenance fields.
    /// Always serialize this slot as well, including an empty collection.
    #[serde(default)]
    pub optional_field_origins: Vec<OptionalFieldOrigin>,
    /// Source field occurrences lowered into a recursive repeat carrier,
    /// retained by normalization. An empty repeat is zero occurrences; it is
    /// not an Empty/None occurrence. Missing map-based inputs retain empty.
    #[serde(default)]
    pub repeat_field_origins: Vec<RepeatFieldOrigin>,
}

impl Grammar {
    /// Release this grammar without recursively dropping its symbol trees.
    ///
    /// Use this when manually constructing deeply nested composite symbols,
    /// including after a rejected normalization. Ordinary Rust drop still
    /// recurses through the public `Vec` and `Box` fields. A custom destructor
    /// on those public types would prevent callers from moving fields out.
    ///
    /// ```
    /// use adze_ir::{Grammar, Symbol, builder::GrammarBuilder};
    /// let mut g: Grammar = GrammarBuilder::new("deep")
    ///     .token("a", "a").rule("root", vec!["a"]).start("root").try_build()?;
    /// let root = g.start_symbol().unwrap();
    /// let item = &mut g.rules.get_mut(&root).unwrap()[0].rhs[0];
    /// *item = (0..4096).fold(item.clone(), |s, _| Symbol::Sequence(vec![s]));
    /// let result = g.try_normalize();
    /// g.drop_iterative();
    /// assert_eq!(result?.len(), 1);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn drop_iterative(self) {
        let rhs = self.rules.into_values().flatten().flat_map(|r| r.rhs);
        let optional = self
            .optional_origins
            .into_values()
            .map(|origin| origin.present);
        let repeated = self
            .repeat_field_origins
            .into_iter()
            .map(|origin| origin.item);
        symbol_walk::discard(rhs.chain(optional).chain(repeated));
    }

    /// Add a rule to the grammar
    pub fn add_rule(&mut self, rule: Rule) {
        self.rules.entry(rule.lhs).or_default().push(rule);
    }

    /// Get all rules for a given LHS symbol
    pub fn get_rules_for_symbol(&self, symbol: SymbolId) -> Option<&Vec<Rule>> {
        self.rules.get(&symbol)
    }

    /// Iterate over all rules in the grammar
    pub fn all_rules(&self) -> impl Iterator<Item = &Rule> {
        self.rules.values().flat_map(|rules| rules.iter())
    }

    /// Rebuild [`production_ids`](Self::production_ids) from the current
    /// rules so the `RuleId -> ProductionId` map is total (#980).
    ///
    /// `RuleId(index)` denotes the `index`-th rule of
    /// [`all_rules`](Self::all_rules). The mapping is many-to-one:
    /// production IDs are grammar-local slots and are never renumbered.
    pub fn refresh_production_ids(&mut self) -> Result<(), GrammarError> {
        let entries: Vec<(RuleId, ProductionId)> = self
            .all_rules()
            .enumerate()
            .map(|(index, rule)| {
                let rule_id = u16::try_from(index)
                    .map(RuleId)
                    .map_err(|_| GrammarError::RuleSpaceExhausted)?;
                Ok((rule_id, rule.production_id))
            })
            .collect::<Result<_, GrammarError>>()?;
        self.production_ids.clear();
        self.production_ids.extend(entries);
        Ok(())
    }

    /// First production slot shared by rules whose field/alias metadata
    /// disagree, if any (#980 PR3). Sharing a slot is legitimate only when
    /// every sharing rule carries identical `fields` and, when an alias
    /// sequence is recorded for the slot, every sharing rule has the same
    /// RHS length as that sequence; otherwise a consumer that inverts the
    /// slot to one rule's metadata would pick arbitrarily.
    pub(crate) fn conflicting_production_share(&self) -> Option<(ProductionId, Vec<RuleId>)> {
        let mut groups: IndexMap<ProductionId, Vec<(RuleId, &Rule)>> = IndexMap::new();
        for (index, rule) in self.all_rules().enumerate() {
            // Rules beyond the dense RuleId domain cannot be named in a
            // conflict report; skip them rather than panicking (#985).
            let Some(rule_id) = u16::try_from(index).ok().map(RuleId) else {
                continue;
            };
            groups
                .entry(rule.production_id)
                .or_default()
                .push((rule_id, rule));
        }
        for (production_id, sharing) in groups {
            if sharing.len() < 2 {
                continue;
            }
            let first = sharing[0].1;
            let fields_conflict = sharing.iter().any(|(_, rule)| rule.fields != first.fields);
            let alias_conflict = self.alias_sequences.get(&production_id).is_some_and(|seq| {
                sharing
                    .iter()
                    .any(|(_, rule)| rule.rhs.len() != seq.aliases.len())
            });
            if fields_conflict || alias_conflict {
                return Some((
                    production_id,
                    sharing.into_iter().map(|(rule_id, _)| rule_id).collect(),
                ));
            }
        }
        None
    }

    /// Rule denoted by a dense [`RuleId`], when in range (#1060).
    /// Rule identity is this index; it is never inferred from
    /// [`ProductionId`] metadata, which distinct rules may share.
    pub fn rule_by_id(&self, rule_id: RuleId) -> Option<&Rule> {
        self.all_rules().nth(usize::from(rule_id.0))
    }

    /// All rules paired with their dense [`RuleId`]s, in rule order (#1060).
    pub fn all_rules_with_ids(&self) -> impl Iterator<Item = (RuleId, &Rule)> {
        self.all_rules()
            .enumerate()
            .filter_map(|(index, rule)| u16::try_from(index).ok().map(|id| (RuleId(id), rule)))
    }

    /// Dense [`RuleId`]s of every rule with this LHS, in rule order.
    pub fn rule_ids_for_symbol(&self, symbol: SymbolId) -> Vec<RuleId> {
        self.all_rules_with_ids()
            .filter(|(_, rule)| rule.lhs == symbol)
            .map(|(rule_id, _)| rule_id)
            .collect()
    }

    /// Production slot for one rule, when `rule_id` is in the current
    /// rule domain. Refresh with
    /// [`refresh_production_ids`](Self::refresh_production_ids) after
    /// mutating rules directly.
    pub fn production_id_for_rule(&self, rule_id: RuleId) -> Option<ProductionId> {
        self.production_ids.get(&rule_id).copied()
    }

    /// Every rule that shares one production slot, in rule order. This is
    /// the legitimate reverse direction of the many-to-one map; a
    /// production must never be inverted to a single rule.
    pub fn rule_ids_for_production(
        &self,
        production_id: ProductionId,
    ) -> impl Iterator<Item = RuleId> + '_ {
        self.production_ids
            .iter()
            .filter(move |(_, candidate)| **candidate == production_id)
            .map(|(rule_id, _)| *rule_id)
    }

    /// Get the start symbol for this grammar.
    ///
    /// Returns the declared symbol only if its rule bucket contains a
    /// production with that left-hand side. Use [`Self::explicit_start_symbol`]
    /// to inspect the declaration even when it cannot be resolved.
    pub fn start_symbol(&self) -> Option<SymbolId> {
        self.start_symbol.filter(|start| {
            self.rules
                .get(start)
                .is_some_and(|rules| rules.iter().any(|rule| rule.lhs == *start))
        })
    }

    fn validate_declared_start(&self) -> Result<(), GrammarError> {
        if let Some(start) = self.explicit_start_symbol()
            && self.start_symbol().is_none()
        {
            return Err(GrammarError::UnresolvedSymbol(start));
        }
        Ok(())
    }

    /// Find a symbol by its name in rule_names
    pub fn find_symbol_by_name(&self, name: &str) -> Option<SymbolId> {
        for (symbol_id, symbol_name) in &self.rule_names {
            if symbol_name == name {
                return Some(*symbol_id);
            }
        }
        None
    }

    /// Build or get the symbol registry, propagating typed capacity errors.
    ///
    /// A failed construction leaves the cache unchanged. Cached registries
    /// originate from private construction or validated deserialization.
    pub fn try_get_or_build_registry(&mut self) -> Result<&SymbolRegistry, GrammarError> {
        match self.symbol_registry {
            Some(ref registry) => Ok(registry),
            None => {
                let registry = self.try_build_registry()?;
                Ok(self.symbol_registry.insert(registry))
            }
        }
    }

    /// Build or get the symbol registry.
    ///
    /// This legacy infallible entry point can panic on capacity exhaustion.
    /// Fallible callers should use [`Self::try_get_or_build_registry`].
    pub fn get_or_build_registry(&mut self) -> &SymbolRegistry {
        match self.symbol_registry {
            Some(ref registry) => registry,
            None => {
                let registry = self.build_registry();
                self.symbol_registry.insert(registry)
            }
        }
    }

    /// Check for empty string terminals (separate from main validate)
    #[must_use = "validation result must be checked"]
    pub fn check_empty_terminals(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();

        // Check for empty string terminals
        for (id, token) in &self.tokens {
            match &token.pattern {
                TokenPattern::String(s) if s.is_empty() => {
                    errors.push(format!(
                        "Token '{}' (id={}) has empty string pattern",
                        token.name, id.0
                    ));
                }
                TokenPattern::Regex(r) if r.is_empty() => {
                    errors.push(format!(
                        "Token '{}' (id={}) has empty regex pattern",
                        token.name, id.0
                    ));
                }
                _ => {}
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    /// Build a new symbol registry from the grammar, returning a typed
    /// capacity error instead of panicking or wrapping on exhaustion (#985).
    ///
    /// # Errors
    /// Returns [`GrammarError::SymbolSpaceExhausted`] without caching
    /// anything when the grammar's distinct names exceed the `SymbolId`
    /// domain; identical valid input registers identically.
    pub fn try_build_registry(&self) -> Result<SymbolRegistry, GrammarError> {
        let mut registry = SymbolRegistry::new();

        // Sort tokens deterministically: underscore-prefixed last
        let mut token_entries: Vec<_> = self.tokens.iter().collect();
        token_entries.sort_by(|(_, left), (_, right)| {
            left.name
                .starts_with('_')
                .cmp(&right.name.starts_with('_'))
                .then_with(|| left.name.cmp(&right.name))
        });

        // Register all tokens
        for (symbol_id, token) in token_entries {
            let metadata = SymbolMetadata {
                visible: !token.name.starts_with('_'),
                named: false,
                hidden: self.extras.contains(symbol_id),
                terminal: true,
            };
            registry.try_register(&token.name, metadata)?;
        }

        // Sort non-terminals deterministically
        // Preserve the registration order for matching labels. An unrelated
        // rule_names entry on a scanner ID is not a second declaration.
        let ignored_labels: std::collections::HashSet<_> = self
            .externals
            .iter()
            .filter(|external| {
                self.rule_names
                    .get(&external.symbol_id)
                    .is_some_and(|label| label != external.kind_name(self))
            })
            .map(|external| external.symbol_id)
            .collect();
        let mut rule_entries: Vec<_> = self
            .rule_names
            .iter()
            .filter(|(id, _)| !ignored_labels.contains(*id))
            .collect();
        rule_entries.sort_by_key(|(_, name)| *name);

        // Register all non-terminals
        for (symbol_id, name) in rule_entries {
            if !self.tokens.contains_key(symbol_id) {
                let metadata = SymbolMetadata {
                    visible: !name.starts_with('_'),
                    named: true,
                    hidden: name.starts_with('_'),
                    terminal: false,
                };
                registry.try_register(name, metadata)?;
            }
        }

        // Register externals
        for external in &self.externals {
            // The scanner declaration can be shadowed by a syntax rule.
            // Register its distinct kind without replacing the rule's facts.
            let name = external.kind_name(self);
            let private = name != external.name;
            let metadata = SymbolMetadata {
                visible: !private,
                named: false,
                hidden: private,
                terminal: true,
            };
            registry.try_register(name, metadata)?;
        }

        Ok(registry)
    }

    /// Build a new symbol registry from the grammar
    ///
    /// # Panics
    /// Panics only when the `SymbolId` domain is exhausted; use
    /// [`try_build_registry`](Self::try_build_registry) for the typed-error
    /// form.
    pub fn build_registry(&self) -> SymbolRegistry {
        self.try_build_registry()
            .unwrap_or_else(|error| panic!("symbol registry construction failed: {error}"))
    }
}

/// Grammar rule supporting GLR multiple actions per state
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    /// Left-hand side symbol
    pub lhs: SymbolId,
    /// Right-hand side symbols
    pub rhs: Vec<Symbol>,
    /// Precedence if specified
    pub precedence: Option<PrecedenceKind>,
    /// Associativity if specified
    pub associativity: Option<Associativity>,
    /// Field to position mapping
    pub fields: Vec<(FieldId, usize)>,
    /// Production ID
    pub production_id: ProductionId,
}

/// Precedence supporting both static and dynamic precedence (PREC_DYNAMIC)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrecedenceKind {
    /// Static precedence
    Static(i16),
    /// Dynamic precedence
    Dynamic(i16),
}

/// Token with fragile flag for lexical vs parse conflicts
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    /// Token name
    pub name: String,
    /// Token pattern (string or regex)
    pub pattern: TokenPattern,
    /// TSFragile flag for lexical vs parse conflicts
    pub fragile: bool,
}

/// Token pattern representation
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TokenPattern {
    /// String literal pattern
    String(String),
    /// Regular expression pattern
    Regex(String),
}

/// Grammar symbol types
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Symbol {
    /// Terminal symbol
    Terminal(SymbolId),
    /// Non-terminal symbol
    NonTerminal(SymbolId),
    /// External scanner symbol
    External(SymbolId),
    /// Optional symbol (zero or one)
    Optional(Box<Symbol>),
    /// Zero or more repetitions
    Repeat(Box<Symbol>),
    /// One or more repetitions
    RepeatOne(Box<Symbol>),
    /// Choice between symbols
    Choice(Vec<Symbol>),
    /// Sequence of symbols
    Sequence(Vec<Symbol>),
    /// Empty production
    Epsilon,
}

/// Alias sequence for node renaming
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AliasSequence {
    /// Aliases for each position
    pub aliases: Vec<Option<String>>,
}

/// Precedence declaration
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Precedence {
    /// Precedence level
    pub level: i16,
    /// Associativity for this level
    pub associativity: Associativity,
    /// Symbols at this precedence level
    pub symbols: Vec<SymbolId>,
}

/// Associativity for conflict resolution
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Associativity {
    /// Left associative
    Left,
    /// Right associative
    Right,
    /// Non-associative
    None,
}

/// Conflict declaration for GLR handling
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictDeclaration {
    /// Conflicting symbols
    pub symbols: Vec<SymbolId>,
    /// Conflict resolution strategy
    pub resolution: ConflictResolution,
}

/// How to resolve conflicts
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConflictResolution {
    /// Resolve by precedence
    Precedence(PrecedenceKind),
    /// Resolve by associativity
    Associativity(Associativity),
    /// Allow GLR fork/merge
    GLR,
}

/// External token declaration
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalToken {
    /// External token name
    pub name: String,
    /// Symbol ID for the external token
    pub symbol_id: SymbolId,
}

impl ExternalToken {
    fn private_kind(id: SymbolId) -> String {
        format!("_adze_external_{}", id.0)
    }

    /// Return the syntax kind for this scanner declaration in `grammar`.
    ///
    /// The declaration name is authoritative. When a syntax rule owns that
    /// name, the grammar builder records a private kind for the scanner ID.
    /// Trailing underscores disambiguate it from user names. Require both
    /// the matching ID and the rule owner, even for deserialized grammars.
    pub fn kind_name<'a>(&'a self, grammar: &'a Grammar) -> &'a str {
        if let Some(label) = grammar.rule_names.get(&self.symbol_id)
            && label != &self.name
            && label.starts_with("_adze_external_")
            && label.trim_end_matches('_') == Self::private_kind(self.symbol_id)
            && grammar.all_rules().any(|rule| {
                rule.lhs != self.symbol_id && grammar.rule_names.get(&rule.lhs) == Some(&self.name)
            })
        {
            return label;
        }
        &self.name
    }
}

// Type-safe IDs
/// Symbol identifier
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SymbolId(pub u16);

/// Rule identifier
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct RuleId(pub u16);

/// State identifier
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct StateId(pub u16);

/// Field identifier
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FieldId(pub u16);

/// Production identifier
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ProductionId(pub u16);

// Display implementations for debugging
impl fmt::Display for SymbolId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Symbol({})", self.0)
    }
}

impl fmt::Display for RuleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Rule({})", self.0)
    }
}

impl fmt::Display for StateId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "State({})", self.0)
    }
}

impl fmt::Display for FieldId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Field({})", self.0)
    }
}

impl fmt::Display for ProductionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Production({})", self.0)
    }
}

/// Metadata for a symbol in the language
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolMetadata {
    /// Whether the symbol is visible
    pub visible: bool,
    /// Whether the symbol is named
    pub named: bool,
    /// Whether the symbol is hidden
    pub hidden: bool,
    /// Whether the symbol is a terminal
    pub terminal: bool,
}

/// Grammar validation and processing
impl Grammar {
    /// Create a new empty grammar
    pub fn new(name: String) -> Self {
        Self {
            name,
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
        }
    }

    /// Extract IR from procedural macro data
    #[must_use = "parsing result must be checked"]
    pub fn from_macro_output(data: &str) -> Result<Self, GrammarError> {
        // This will be implemented to parse the output from adze macros
        serde_json::from_str(data).map_err(GrammarError::ParseError)
    }

    /// Best-effort registered name for a symbol: the rule, token, or
    /// external name a producer retained. Builders record referenced names
    /// even when no rule defines them, so a typo'd reference often still
    /// resolves to the author's intended spelling; hand-built grammars may
    /// have no name at all.
    fn symbol_name_hint(&self, id: SymbolId) -> Option<String> {
        if let Some(name) = self.rule_names.get(&id) {
            return Some(name.clone());
        }
        if let Some(token) = self.tokens.get(&id) {
            return Some(token.name.clone());
        }
        self.externals
            .iter()
            .find(|ext| ext.symbol_id == id)
            .map(|ext| ext.name.clone())
    }

    /// Build the context-rich error for a dangling rule/token reference.
    /// Still fail-closed like [`GrammarError::UnresolvedSymbol`]; only the
    /// diagnostic names the referencing rule and grammar.
    fn unresolved_symbol_in_rule(
        &self,
        referencing_rule: SymbolId,
        symbol: SymbolId,
    ) -> GrammarError {
        let rule_label = match self.symbol_name_hint(referencing_rule) {
            Some(name) => format!("{referencing_rule} ('{name}')"),
            None => format!("{referencing_rule}"),
        };
        let missing_label = match self.symbol_name_hint(symbol) {
            Some(name) => format!("{symbol} ('{name}')"),
            None => format!("{symbol}"),
        };
        let message = format!(
            "Unresolved symbol reference {missing_label} in rule {rule_label} of grammar '{}': no rule or token defines it",
            self.name
        );
        GrammarError::UnresolvedSymbolInRule {
            symbol,
            symbol_name: self.symbol_name_hint(symbol),
            referencing_rule,
            referencing_rule_name: self.symbol_name_hint(referencing_rule),
            grammar: self.name.clone(),
            message,
        }
    }

    /// Build the context-rich error for a dangling external-token reference.
    fn unresolved_external_in_rule(
        &self,
        referencing_rule: SymbolId,
        symbol: SymbolId,
    ) -> GrammarError {
        let rule_label = match self.symbol_name_hint(referencing_rule) {
            Some(name) => format!("{referencing_rule} ('{name}')"),
            None => format!("{referencing_rule}"),
        };
        let message = format!(
            "Unresolved external symbol reference {symbol} in rule {rule_label} of grammar '{}': no external scanner token defines it",
            self.name
        );
        GrammarError::UnresolvedExternalSymbolInRule {
            symbol,
            referencing_rule,
            referencing_rule_name: self.symbol_name_hint(referencing_rule),
            grammar: self.name.clone(),
            message,
        }
    }

    /// Check grammar consistency. Rule references and extras must resolve,
    /// including forward references tolerated by [`Self::try_normalize`].
    /// Both paths check that input symbols and rule owners have distinct roles.
    /// Emission may impose additional layout restrictions.
    #[must_use = "validation result must be checked"]
    pub fn validate(&self) -> Result<(), GrammarError> {
        self.validate_declared_start()?;
        // Validate field name ordering (must be lexicographic)
        let mut field_names: Vec<_> = self.fields.values().collect();
        field_names.sort();
        let expected_order: Vec<_> = self.fields.values().collect();
        if field_names != expected_order {
            return Err(GrammarError::InvalidFieldOrdering);
        }

        // Reject production shares whose field/alias metadata conflict (#980 PR3)
        if let Some((production_id, rule_ids)) = self.conflicting_production_share() {
            return Err(GrammarError::ConflictingProductionShare {
                production_id,
                rule_ids,
            });
        }

        // Alias sequences are positional for every owning rule, not only
        // shared productions: a stale length designates wrong children (#981).
        for (production_id, sequence) in &self.alias_sequences {
            for rule in self
                .all_rules()
                .filter(|rule| rule.production_id == *production_id)
            {
                if rule.rhs.len() != sequence.aliases.len() {
                    return Err(GrammarError::AliasLengthMismatch {
                        production_id: *production_id,
                        alias_len: sequence.aliases.len(),
                        rhs_len: rule.rhs.len(),
                    });
                }
            }
        }

        if let Some(start) = self.document_start_symbol
            && !self.rules.contains_key(&start)
        {
            return Err(GrammarError::UnresolvedSymbol(start));
        }

        self.validate_reference_categories(true)
    }

    /// Apply grammar transformations for better table generation
    pub fn optimize(&mut self) {
        // Remove unused rules
        // Inline simple rules where beneficial
        // Optimize precedence declarations
        // This will be implemented based on Tree-sitter's optimization strategies
        // Infallible boundary: an over-capacity grammar keeps its prior map.
        let _ = self.refresh_production_ids();
    }

    /// Every symbol identity this grammar already carries, across all
    /// categories that share the `SymbolId(u16)` space (#978).
    fn occupied_symbol_ids(&self) -> Vec<bool> {
        fn mark(occupied: &mut [bool], id: SymbolId) {
            occupied[id.0 as usize] = true;
        }
        fn mark_symbol(occupied: &mut [bool], root: &Symbol) {
            for symbol in symbol_walk::walk(root) {
                if let Symbol::Terminal(id) | Symbol::NonTerminal(id) | Symbol::External(id) =
                    symbol
                {
                    mark(occupied, *id);
                }
            }
        }

        let mut occupied = vec![false; usize::from(u16::MAX) + 1];
        // SymbolId(0) is reserved for EOF and is never handed out.
        occupied[0] = true;
        for (lhs, rules) in &self.rules {
            mark(&mut occupied, *lhs);
            for rule in rules {
                // The bucket key need not be the rule's owner; expansion
                // rebuilds the map from each rule's own `lhs`.
                mark(&mut occupied, rule.lhs);
                for symbol in &rule.rhs {
                    mark_symbol(&mut occupied, symbol);
                }
            }
        }
        for id in self.tokens.keys() {
            mark(&mut occupied, *id);
        }
        for external in &self.externals {
            mark(&mut occupied, external.symbol_id);
        }
        for id in self.rule_names.keys() {
            mark(&mut occupied, *id);
        }
        for id in self
            .extras
            .iter()
            .chain(&self.supertypes)
            .chain(&self.inline_rules)
        {
            mark(&mut occupied, *id);
        }
        if let Some(start) = self.document_start_symbol {
            mark(&mut occupied, start);
        }
        if let Some(start) = self.start_symbol {
            mark(&mut occupied, start);
        }
        if let Some(word) = self.word_token {
            mark(&mut occupied, word);
        }
        for id in self.lexical_metadata.keys() {
            mark(&mut occupied, *id);
        }
        for (wrapper, backing) in &self.wrapper_token_relations {
            mark(&mut occupied, *wrapper);
            mark(&mut occupied, *backing);
        }
        for precedence in &self.precedences {
            for id in &precedence.symbols {
                mark(&mut occupied, *id);
            }
        }
        for conflict in &self.conflicts {
            for id in &conflict.symbols {
                mark(&mut occupied, *id);
            }
        }
        if let Some(registry) = &self.symbol_registry {
            for (_, info) in registry.iter() {
                mark(&mut occupied, info.id);
            }
        }
        // Retained lowering provenance names carriers and source owners by
        // SymbolId. A fresh helper on one of those IDs would overwrite or
        // impersonate the record, even when no rule defines the ID any more.
        for (carrier, origin) in &self.optional_origins {
            mark(&mut occupied, *carrier);
            mark_symbol(&mut occupied, &origin.present);
        }
        for origin in &self.optional_field_origins {
            mark(&mut occupied, origin.source_rule.owner);
            mark(&mut occupied, origin.helper);
        }
        for origin in &self.repeat_field_origins {
            mark(&mut occupied, origin.source_rule.owner);
            mark(&mut occupied, origin.entry_helper);
            mark(&mut occupied, origin.helper);
            mark_symbol(&mut occupied, &origin.item);
        }
        occupied
    }

    /// Whether a symbol contains a choice with no alternatives. Such a
    /// choice would get a helper symbol with no rule, leaving its owner
    /// with a reference that nothing defines.
    fn contains_empty_choice(symbol: &Symbol) -> bool {
        symbol_walk::walk(symbol).any(|s| matches!(s, Symbol::Choice(items) if items.is_empty()))
    }

    /// Check declared roles before helper expansion (#1059). A partial
    /// grammar may still have forward references. Only [`Self::validate`]
    /// requires definitions for them.
    fn validate_reference_categories(&self, require_definitions: bool) -> Result<(), GrammarError> {
        // Only a rule's lhs needs a GOTO column. A bucket may be empty
        // or contain a rule owned by a different symbol. The native builder
        // also supplies unit rules for declared pattern wrappers with no
        // productions. Account for both ends of each such rule before
        // validating references, including nested lexical extras.
        let mut owners: std::collections::HashSet<_> =
            self.all_rules().map(|rule| rule.lhs).collect();
        // Check both the current buckets and the ones normalization will
        // produce by regrouping on lhs. A foreign rule can move away and
        // expose a pending wrapper. A second normalization must not be the
        // first time a conflicting declaration is detected.
        let pending: IndexMap<_, _> = self
            .wrapper_token_relations
            .iter()
            .filter(|(wrapper, _)| {
                !owners.contains(*wrapper) || self.rules.get(*wrapper).is_none_or(Vec::is_empty)
            })
            .map(|(&id, &token)| (id, token))
            .collect();
        owners.extend(pending.keys().copied());
        let mut scanners = std::collections::HashSet::new();
        for external in &self.externals {
            let id = external.symbol_id;
            if owners.contains(&id) || !scanners.insert(id) {
                return Err(GrammarError::ConflictError(format!(
                    "grammar '{}', scanner '{}' uses symbol {}. Give every scanner slot a distinct ID separate from rule owners",
                    self.name, external.name, id.0
                )));
            }
        }
        let is_input = |id| self.tokens.contains_key(&id) || scanners.contains(&id);
        // Preflight of an extra runs before wrapper production synthesis.
        // Unlike an ordinary syntax rule, a pending wrapper used as an
        // extra needs a backing token, not just a scanner slot.
        let is_declared_extra = |id| {
            is_input(id)
                || match pending.get(&id) {
                    Some(token) => self.tokens.contains_key(token),
                    None => owners.contains(&id),
                }
        };
        let zero = SymbolId(0);
        if self.extras.contains(&zero) && !is_declared_extra(zero) {
            return Err(GrammarError::ConflictError(format!(
                "grammar '{}', extra symbol 0 denotes EOF. Declare the extra with a distinct symbol ID",
                self.name
            )));
        }
        for rule in self.all_rules() {
            let mismatch = |id, referenced_as, defined_as| GrammarError::SymbolCategoryMismatch {
                symbol: id,
                referencing_rule: rule.lhs,
                referenced_as,
                defined_as,
            };
            for item in rule.rhs.iter().flat_map(symbol_walk::walk) {
                let (id, kind) = match item {
                    Symbol::NonTerminal(id) if !owners.contains(id) => {
                        if self.tokens.contains_key(id) {
                            return Err(mismatch(*id, "nonterminal", "token"));
                        }
                        if scanners.contains(id) {
                            return Err(mismatch(*id, "nonterminal", "external token"));
                        }
                        if require_definitions {
                            return Err(self.unresolved_symbol_in_rule(rule.lhs, *id));
                        }
                        continue;
                    }
                    Symbol::Terminal(id)
                        if owners.contains(id) && !self.tokens.contains_key(id) =>
                    {
                        return Err(mismatch(*id, "terminal", "rule"));
                    }
                    Symbol::Terminal(id) => (*id, "a terminal"),
                    Symbol::External(id) => (*id, "an external token"),
                    _ => continue,
                };
                let reason = if owners.contains(&id) {
                    "the same ID belongs to a rule owner"
                } else if id == zero && !is_input(id) {
                    "unregistered symbol 0 denotes EOF"
                } else {
                    if matches!(item, Symbol::External(_))
                        && !scanners.contains(&id)
                        && (require_definitions || self.tokens.contains_key(&id))
                    {
                        return Err(self.unresolved_external_in_rule(rule.lhs, id));
                    }
                    if require_definitions && !is_input(id) {
                        return Err(self.unresolved_symbol_in_rule(rule.lhs, id));
                    }
                    continue;
                };
                return Err(GrammarError::ConflictError(format!(
                    "grammar '{}', rule {} uses symbol {} as {kind}, but {reason}. Declare the input with a distinct symbol ID",
                    self.name, rule.lhs.0, id.0
                )));
            }
        }
        // A lexical wrapper may be a rule. During partial normalization,
        // preserve reservations for extras whose definitions are still to come.
        if require_definitions
            && let Some(id) = self
                .extras
                .iter()
                .copied()
                .find(|id| !is_declared_extra(*id))
        {
            return Err(GrammarError::ConflictError(format!(
                "grammar '{}', extra symbol {} has no definition. Declare a token, scanner, rule or token-backed wrapper for it",
                self.name, id.0
            )));
        }
        for (wrapper, token) in pending {
            let reason = if owners.contains(&token) {
                "the same ID belongs to a rule owner"
            } else if token == zero && !is_input(token) {
                "unregistered symbol 0 denotes EOF"
            } else {
                if require_definitions && !is_input(token) {
                    return Err(self.unresolved_symbol_in_rule(wrapper, token));
                }
                continue;
            };
            return Err(GrammarError::ConflictError(format!(
                "grammar '{}', wrapper {} consumes token {}, but {reason}. Declare the input with a distinct symbol ID",
                self.name, wrapper.0, token.0
            )));
        }
        Ok(())
    }

    /// Normalize complex symbols by creating auxiliary rules, returning a
    /// typed error instead of panicking, wrapping, or colliding when the
    /// symbol ID space cannot supply a free helper (#978).
    ///
    /// Helpers take unoccupied IDs from the band above the maximum
    /// occupied ID, falling back to the lowest unoccupied IDs when that
    /// band would leave the ID space; the reserved EOF id `SymbolId(0)`
    /// is never handed out, so identical input normalizes identically.
    ///
    /// # Errors
    ///
    /// Returns [`GrammarError::SymbolSpaceExhausted`] before mutating the
    /// grammar when fewer free IDs remain than helpers required, and
    /// [`GrammarError::ProductionSpaceExhausted`] before mutating the
    /// grammar when fewer free production slots remain than helper rules
    /// require. A grammar that needs no helper rules succeeds even when
    /// the production maximum is already saturated.
    /// Returns [`GrammarError::RuleSpaceExhausted`] when the rule count
    /// (before or after helper expansion) exceeds the dense `RuleId`
    /// domain; the grammar is left unchanged.
    ///
    /// Returns [`GrammarError::UnresolvedSymbol`] when the explicit analysis
    /// start has no production. Grammars without an explicit start are admitted.
    ///
    /// Returns [`GrammarError::SymbolCategoryMismatch`] when a rule names a
    /// rule-only ID as a terminal or an input-only ID as a nonterminal.
    /// Returns [`GrammarError::ConflictError`] for a consumed rule owner with
    /// token metadata, a rule used as an external token, duplicate scanner IDs,
    /// scanner slots on rule owners, or undeclared zero as input or an extra.
    /// Returns [`GrammarError::UnresolvedExternalSymbolInRule`] when a token
    /// used as an external input has no scanner slot. Forward references to
    /// unassigned nonzero IDs are left to [`Self::validate`].
    ///
    /// Returns [`GrammarError::EmptyChoice`] when a right-hand side contains
    /// a choice with no alternatives, at any nesting depth.
    ///
    /// Source rules keep their bucket order and dense [`RuleId`]s; helper
    /// rules are appended after them, so the first rule stays first.
    ///
    /// Normalization is atomic: every fallible exit leaves the grammar
    /// unchanged, including a late allocation failure after nested
    /// rewrites duplicated demand across helper rules (#1059).
    pub fn try_normalize(&mut self) -> Result<Vec<Rule>, GrammarError> {
        let origins = self.normalize_recording_repeat_fields()?;
        symbol_walk::discard(origins.into_iter().map(|origin| origin.item));
        Ok(self.rules.values().flatten().cloned().collect())
    }

    /// Normalize and return allocation-time origins for direct source fields
    /// on `Repeat(item)` and `RepeatOne(item)`. Atomic items and nested
    /// composite items (`Choice`/`Optional`/`Repeat`/`RepeatOne`/`Sequence`
    /// inside `Repeat`) are recorded opaquely; recording grants no
    /// projection admission. Epsilon-only items and fields introduced by
    /// later rewrites are not covered.
    /// Already-normalized input yields no new origins; an empty result is not
    /// a certificate that the grammar has no repeated fields.
    ///
    /// The grammar result is identical to [`Self::try_normalize`]. The returned
    /// origins are newly recorded by this invocation; the same records are
    /// also retained on [`Self::repeat_field_origins`] for later compiler
    /// stages. Native rules do not change.
    ///
    /// # Errors
    ///
    /// As for [`Self::try_normalize`]; no origins escape a failed normalization.
    #[doc(hidden)]
    pub fn try_normalize_with_repeat_field_origins(
        &mut self,
    ) -> Result<Vec<RepeatFieldOrigin>, GrammarError> {
        self.normalize_recording_repeat_fields()
    }

    /// Whether a repeat item can produce at least one child: epsilon-only
    /// sequences, choices and wrappers expand to no child and cannot
    /// designate an occurrence.
    fn repeat_item_has_child(symbol: &Symbol) -> bool {
        symbol_walk::walk(symbol).any(|s| {
            matches!(
                s,
                Symbol::Terminal(_) | Symbol::NonTerminal(_) | Symbol::External(_)
            )
        })
    }

    fn normalize_recording_repeat_fields(
        &mut self,
    ) -> Result<Vec<RepeatFieldOrigin>, GrammarError> {
        // Expansion rebuilds the map from each rule's lhs. A map key
        // alone cannot establish that the declared start will survive.
        self.validate_declared_start()?;

        // A reference must name its symbol through a category the grammar
        // defines for it; refuse a mismatch before allocating anything (#1059).
        self.validate_reference_categories(false)?;

        // A choice with no alternative has no helper rule to stand for it;
        // refuse it before allocating anything (#979).
        if let Some(rule) = self
            .all_rules()
            .find(|rule| rule.rhs.iter().any(Self::contains_empty_choice))
        {
            return Err(GrammarError::EmptyChoice { lhs: rule.lhs });
        }

        let mut repeat_fields = Vec::new();
        let repeat_fields_ref = &mut repeat_fields;
        // SymbolId(0) is reserved in occupied_symbol_ids, so helpers never
        // collide with EOF even for legacy grammars using 0 as an LHS (#1059).
        let mut occupied = self.occupied_symbol_ids();
        // Dense RuleIds cannot name more than u16::MAX + 1 rules (#985):
        // reject before any mutation instead of panicking at refresh.
        if self.all_rules().count() > usize::from(u16::MAX) + 1 {
            return Err(GrammarError::RuleSpaceExhausted);
        }
        let (helpers_needed, production_slots_needed) =
            symbol_walk::demand(self.all_rules().flat_map(|rule| &rule.rhs));
        // The allocator below never reuses a slot: fresh production IDs
        // run strictly above the maximum in use, so the free capacity is
        // the range above that maximum, or the whole `u16` range when the
        // grammar has no rules yet.
        let max_production_id = self.all_rules().map(|rule| rule.production_id.0).max();
        let free = occupied.iter().filter(|taken| !**taken).count();
        if helpers_needed.0 > free {
            return Err(GrammarError::SymbolSpaceExhausted);
        }
        let free_production_slots: usize = match max_production_id {
            Some(max) => usize::from(u16::MAX - max),
            None => usize::from(u16::MAX) + 1,
        };
        if production_slots_needed.0 > free_production_slots {
            return Err(GrammarError::ProductionSpaceExhausted);
        }
        // Metadata-only token entries may share a rule's ID. Helpers
        // avoid every occupied ID, including those entries (#978).
        // Allocation order is a deterministic function of the occupied
        // set: helpers first take the band above the maximum occupied ID
        // (offset by 1000, the historical auxiliary band), and only when
        // that band would leave the `u16` space do they fall back to the
        // lowest unoccupied IDs. Either way a helper is always actually
        // unoccupied, never the reserved EOF ID, and identical input
        // yields identical helpers.
        let max_occupied = occupied.iter().rposition(|taken| *taken).unwrap_or(0) as u32;
        let mut aux_cursor = max_occupied + 1000;
        let mut aux_fallback_cursor: u32 = 1;
        // A field positioned on a sequence that expands to zero children
        // has no normalized child to designate (#981); reject before
        // mutating anything.
        for rules in self.rules.values() {
            for rule in rules {
                for (_, position) in &rule.fields {
                    if let Some(Symbol::Sequence(_)) = rule.rhs.get(*position)
                        && symbol_walk::sequence_width(&rule.rhs[*position]) == 0
                    {
                        return Err(GrammarError::FieldOnEmptySequence { lhs: rule.lhs });
                    }
                }
            }
        }
        let mut next_aux = move |occupied: &mut [bool]| -> Result<SymbolId, GrammarError> {
            while aux_cursor <= u32::from(u16::MAX) {
                let candidate = aux_cursor;
                aux_cursor += 1;
                if !occupied[candidate as usize] {
                    occupied[candidate as usize] = true;
                    return Ok(SymbolId(
                        u16::try_from(candidate).map_err(|_| GrammarError::SymbolSpaceExhausted)?,
                    ));
                }
            }
            while aux_fallback_cursor <= u32::from(u16::MAX) {
                let candidate = aux_fallback_cursor;
                aux_fallback_cursor += 1;
                if !occupied[candidate as usize] {
                    occupied[candidate as usize] = true;
                    return Ok(SymbolId(
                        u16::try_from(candidate).map_err(|_| GrammarError::SymbolSpaceExhausted)?,
                    ));
                }
            }
            Err(GrammarError::SymbolSpaceExhausted)
        };

        // Helper rules get fresh production slots (#980 PR3): each helper
        // alternative is a distinct rule, so it must not collapse into the
        // shared ProductionId(0) slot. Slots stay shareable elsewhere; this
        // only stops normalize() from manufacturing an ambiguous share.
        // The capacity pre-check above guarantees these slots fit in
        // `u16`, so the fallible step below is unreachable unless the
        // counter drifts from the allocator. It stays typed so a fallible
        // API never panics.
        let mut next_production_id: u32 = max_production_id.map_or(0, |max| u32::from(max) + 1);
        let mut fresh_production_id = move || -> Result<ProductionId, GrammarError> {
            let id = u16::try_from(next_production_id)
                .map(ProductionId)
                .map_err(|_| GrammarError::ProductionSpaceExhausted)?;
            next_production_id += 1;
            Ok(id)
        };

        // Stage the multi-pass expansion transactionally (#1059): each
        // pass clears and rebuilds the rule map, so an allocation failure
        // after the first pass must restore the pre-call rules instead of
        // leaking partial helpers. The preflight above is exact, so this
        // restore is unreachable on current demand accounting; it guards
        // against future accounting drift.
        let saved = self.clone();
        if let Err(error) = self.expand_complex_symbols(
            &mut occupied,
            &mut next_aux,
            &mut fresh_production_id,
            Some(repeat_fields_ref),
        ) {
            self.repeat_field_origins.extend(repeat_fields);
            std::mem::replace(self, saved).drop_iterative();
            return Err(error);
        }

        self.max_alias_sequence_length = self.max_alias_sequence_length.max(
            self.alias_sequences
                .values()
                .map(|sequence| sequence.aliases.len())
                .max()
                .unwrap_or(0),
        );
        // Return all rules for compatibility (though caller probably doesn't need this)
        // Helper expansion may push the count over the RuleId domain even
        // when the input fit; restore the pre-call grammar on that error.
        if let Err(error) = self.refresh_production_ids() {
            self.repeat_field_origins.extend(repeat_fields);
            std::mem::replace(self, saved).drop_iterative();
            return Err(error);
        }
        saved.drop_iterative();
        // Retain newly recorded sites for later stages. An already-normalized
        // grammar records none here and keeps its earlier retained records;
        // a later normalization with new sites must accumulate, not replace.
        let new_origins: Vec<_> = repeat_fields
            .iter()
            .filter(|origin| !self.repeat_field_origins.contains(origin))
            .cloned()
            .collect();
        self.repeat_field_origins.extend(new_origins);
        Ok(repeat_fields)
    }

    /// Expand complex symbols pass by pass, rebuilding the rule map until
    /// none remain. The caller restores rules, aliases and origin metadata
    /// together when this returns an error (#1059).
    fn expand_complex_symbols(
        &mut self,
        occupied: &mut [bool],
        next_aux: &mut impl FnMut(&mut [bool]) -> Result<SymbolId, GrammarError>,
        fresh_production_id: &mut impl FnMut() -> Result<ProductionId, GrammarError>,
        mut repeat_fields: Option<&mut Vec<RepeatFieldOrigin>>,
    ) -> Result<(), GrammarError> {
        // We need to keep processing until no complex symbols remain
        loop {
            let mut found_complex = false;
            let alias_snapshot = std::mem::take(&mut self.alias_sequences);
            let mut remapped_aliases: IndexMap<ProductionId, AliasSequence> = IndexMap::new();
            let mut all_rules = Vec::new();
            // Helper rules allocated in this pass. They join the rule map
            // after every existing rule, so source buckets keep their order
            // and their dense RuleIds, and a grammar relying on the legacy
            // first-rule start keeps that start (#979, #980).
            let mut helper_rules: Vec<Rule> = Vec::new();

            // An empty bucket reserves its ID but contributes no production.
            // Keep it across passes without giving it a dense RuleId.
            let mut reserved_ids = Vec::new();
            // Move each RHS into this pass. A deeply nested sequence may
            // take many passes to flatten. Cloning its full tail at every
            // step is quadratic and would also drop that tail each time.
            for (lhs, rules) in self.rules.drain(..) {
                if rules.is_empty() {
                    reserved_ids.push(lhs);
                }
                all_rules.extend(rules.into_iter().enumerate());
            }

            // A positional error can leave deep tails in this rule, later
            // rules or new helpers. Return ownership of all three to the
            // transaction for iterative cleanup on rollback.
            let mut alias_error = None;
            for (alternative, mut rule) in all_rules {
                if alias_error.is_some() {
                    self.add_rule(rule);
                    continue;
                }
                let mut new_origins = Vec::new();
                let mut new_rhs = Vec::new();
                // Normalized range each source RHS position expands to in
                // this pass; positional field metadata is remapped through
                // it below so fields keep their semantic children (#981).
                let mut field_ranges: Vec<std::ops::Range<usize>> =
                    Vec::with_capacity(rule.rhs.len());

                let mut final_rhs_width = 0;
                for (source_position, symbol) in rule.rhs.into_iter().enumerate() {
                    let lowered_rhs_position = final_rhs_width;
                    if repeat_fields.is_some() {
                        final_rhs_width += symbol_walk::sequence_width(&symbol);
                    }
                    let range_start = new_rhs.len();
                    match symbol {
                        Symbol::Optional(inner) => {
                            found_complex = true;
                            // Create aux rule: aux -> inner | ε
                            let aux_id = next_aux(occupied)?;

                            for (field, position) in &rule.fields {
                                if *position == source_position {
                                    new_origins.push(OptionalFieldOrigin {
                                        source_rule: SourceRuleId {
                                            owner: rule.lhs,
                                            alternative,
                                        },
                                        source_rhs_position: source_position,
                                        lowered_rhs_position: range_start,
                                        field: *field,
                                        helper: aux_id,
                                    });
                                }
                            }
                            self.optional_origins.insert(
                                aux_id,
                                OptionalOrigin {
                                    present: (*inner).clone(),
                                    present_alternative: 0,
                                    empty_alternative: 1,
                                },
                            );

                            // aux -> inner (recursively normalize the inner symbol)
                            let inner_rule = Rule {
                                lhs: aux_id,
                                rhs: vec![*inner],
                                precedence: None,
                                associativity: None,
                                fields: vec![],
                                production_id: fresh_production_id()?,
                            };
                            helper_rules.push(inner_rule);

                            // aux -> ε
                            helper_rules.push(Rule {
                                lhs: aux_id,
                                rhs: vec![Symbol::Epsilon],
                                precedence: None,
                                associativity: None,
                                fields: vec![],
                                production_id: fresh_production_id()?,
                            });

                            new_rhs.push(Symbol::NonTerminal(aux_id));
                        }
                        Symbol::Repeat(inner) => {
                            found_complex = true;
                            // Create aux rule: aux -> aux inner | ε
                            let aux_id = next_aux(occupied)?;

                            // Capture at allocation, not by recognizing a normalized
                            // rule or guessing the meaning of its public name.
                            // Atomic and nested-composite items are both
                            // recorded opaquely; epsilon-only items record
                            // nothing. Recording is not projection admission:
                            // composite items fail closed downstream.
                            if let Some(origins) = repeat_fields.as_deref_mut()
                                && Self::repeat_item_has_child(&inner)
                            {
                                for &(field, _) in rule
                                    .fields
                                    .iter()
                                    .filter(|(_, pos)| *pos == source_position)
                                {
                                    origins.push(RepeatFieldOrigin {
                                        source_rule: SourceRuleId {
                                            owner: rule.lhs,
                                            alternative,
                                        },
                                        source_rhs_position: source_position,
                                        lowered_rhs_position,
                                        field,
                                        entry_helper: aux_id,
                                        helper: aux_id,
                                        item: (*inner).clone(),
                                        kind: RepeatKind::ZeroOrMore,
                                        recursive_alternative: 0,
                                        empty_alternative: 1,
                                    });
                                }
                            }

                            // aux -> aux inner (recursively normalize)
                            helper_rules.push(Rule {
                                lhs: aux_id,
                                rhs: vec![Symbol::NonTerminal(aux_id), *inner],
                                precedence: None,
                                associativity: None,
                                fields: vec![],
                                production_id: fresh_production_id()?,
                            });

                            // aux -> ε
                            helper_rules.push(Rule {
                                lhs: aux_id,
                                rhs: vec![Symbol::Epsilon],
                                precedence: None,
                                associativity: None,
                                fields: vec![],
                                production_id: fresh_production_id()?,
                            });

                            new_rhs.push(Symbol::NonTerminal(aux_id));
                        }
                        Symbol::RepeatOne(inner) => {
                            found_complex = true;
                            // Create aux rule: aux -> aux inner | inner
                            let aux_id = next_aux(occupied)?;

                            // Same allocation-time capture as Repeat, but the
                            // second alternative is a single occurrence, not
                            // zero: RepeatOne admits one or several, never zero.
                            if let Some(origins) = repeat_fields.as_deref_mut()
                                && Self::repeat_item_has_child(&inner)
                            {
                                for &(field, _) in rule
                                    .fields
                                    .iter()
                                    .filter(|(_, pos)| *pos == source_position)
                                {
                                    origins.push(RepeatFieldOrigin {
                                        source_rule: SourceRuleId {
                                            owner: rule.lhs,
                                            alternative,
                                        },
                                        source_rhs_position: source_position,
                                        lowered_rhs_position,
                                        field,
                                        entry_helper: aux_id,
                                        helper: aux_id,
                                        item: (*inner).clone(),
                                        kind: RepeatKind::OneOrMore,
                                        recursive_alternative: 0,
                                        empty_alternative: 1,
                                    });
                                }
                            }

                            // aux -> aux inner
                            helper_rules.push(Rule {
                                lhs: aux_id,
                                rhs: vec![Symbol::NonTerminal(aux_id), (*inner).clone()],
                                precedence: None,
                                associativity: None,
                                fields: vec![],
                                production_id: fresh_production_id()?,
                            });

                            // aux -> inner
                            helper_rules.push(Rule {
                                lhs: aux_id,
                                rhs: vec![*inner],
                                precedence: None,
                                associativity: None,
                                fields: vec![],
                                production_id: fresh_production_id()?,
                            });

                            new_rhs.push(Symbol::NonTerminal(aux_id));
                        }
                        Symbol::Choice(choices) => {
                            found_complex = true;
                            // Create aux rules: aux -> choice1 | choice2 | ...
                            let aux_id = next_aux(occupied)?;

                            for choice in choices {
                                helper_rules.push(Rule {
                                    lhs: aux_id,
                                    rhs: vec![choice],
                                    precedence: None,
                                    associativity: None,
                                    fields: vec![],
                                    production_id: fresh_production_id()?,
                                });
                            }

                            new_rhs.push(Symbol::NonTerminal(aux_id));
                        }
                        Symbol::Sequence(seq) => {
                            found_complex = true;
                            // Flatten sequence into the current rule
                            new_rhs.extend(seq);
                        }
                        other => new_rhs.push(other),
                    }
                    field_ranges.push(range_start..new_rhs.len());
                }
                for origin in &mut self.optional_field_origins {
                    if origin.source_rule.owner == rule.lhs
                        && origin.source_rule.alternative == alternative
                        && let Some(range) = field_ranges.get(origin.lowered_rhs_position)
                    {
                        origin.lowered_rhs_position = range.start;
                    }
                }
                self.optional_field_origins.extend(new_origins);

                if !rule.fields.is_empty() {
                    // Remap each field through this pass's expansion: a
                    // field on a flattened sequence designates every child
                    // the sequence expanded to; other fields shift with
                    // their child. Unknown positions are left for
                    // validation to reject.
                    let mut remapped = Vec::new();
                    for (field_id, position) in &rule.fields {
                        match field_ranges.get(*position) {
                            Some(range) => {
                                for new_position in range.clone() {
                                    remapped.push((*field_id, new_position));
                                }
                            }
                            None => remapped.push((*field_id, *position)),
                        }
                    }
                    rule.fields = remapped;
                }

                // Remap positional aliases through the same origin ranges (#981).
                if let Some(sequence) = alias_snapshot.get(&rule.production_id) {
                    // Sequences longer than this RHS with a real alias are
                    // stored metadata for a shared production; they have no
                    // position in this rule to remap, so preserve them
                    // verbatim. An all-None longer sequence carries no
                    // positional information, so it falls through and is
                    // reconciled to this rule's new RHS length below.
                    if sequence.aliases.len() > field_ranges.len()
                        && sequence.aliases.iter().any(Option::is_some)
                    {
                        remapped_aliases
                            .entry(rule.production_id)
                            .or_insert_with(|| sequence.clone());
                        rule.rhs = new_rhs;
                        self.add_rule(rule);
                        continue;
                    }
                    let mut aliases = vec![None; new_rhs.len()];
                    for (position, alias) in sequence.aliases.iter().enumerate() {
                        let Some(range) = field_ranges.get(position) else {
                            continue;
                        };
                        if alias.is_some() {
                            if range.len() != 1 {
                                alias_error = Some(GrammarError::AliasOnExpandedSequence {
                                    lhs: rule.lhs,
                                    production_id: rule.production_id,
                                });
                                break;
                            }
                            aliases[range.start] = alias.clone();
                        }
                    }
                    // The remapped vector stays exactly `new_rhs.len()` long:
                    // it is positional over the normalized children, which
                    // is what `validate()` requires (exact
                    // `rhs.len() == aliases.len()`) and what the ABI
                    // stride pads with zeros downstream. Trailing `None`
                    // entries are significant length information — dropping
                    // them would stale the sequence and fail validation —
                    // so no truncation happens here (#981).
                    let candidate = AliasSequence { aliases };
                    if let Some(existing) = remapped_aliases.get(&rule.production_id) {
                        if *existing != candidate {
                            alias_error = Some(GrammarError::AliasOnExpandedSequence {
                                lhs: rule.lhs,
                                production_id: rule.production_id,
                            });
                        }
                    } else {
                        remapped_aliases.insert(rule.production_id, candidate);
                    }
                }

                rule.rhs = new_rhs;
                self.add_rule(rule);
            }
            for helper_rule in helper_rules {
                self.add_rule(helper_rule);
            }
            if let Some(error) = alias_error {
                return Err(error);
            }
            for id in reserved_ids {
                self.rules.entry(id).or_default();
            }
            // Keep alias entries for productions with no rule in this pass.
            for (production_id, sequence) in alias_snapshot {
                remapped_aliases.entry(production_id).or_insert(sequence);
            }
            self.alias_sequences = remapped_aliases;

            // Only original, directly fielded source sites are in scope. A
            // helper/later pass has no independently retained source coordinate.
            repeat_fields = None;
            // If no complex symbols were found in this iteration, we're done
            if !found_complex {
                break;
            }
        }
        Ok(())
    }

    /// Normalize complex symbols by creating auxiliary rules.
    /// This expands Optional, Repeat, Choice, etc. into standard rules.
    ///
    /// # Panics
    ///
    /// Panics if [`Self::try_normalize`] returns a grammar error. Call that
    /// method directly to handle invalid input or exhausted IDs.
    pub fn normalize(&mut self) -> Vec<Rule> {
        self.try_normalize()
            .unwrap_or_else(|error| panic!("grammar normalization failed: {error}"))
    }
}

/// Grammar processing errors
#[derive(Debug, thiserror::Error)]
pub enum GrammarError {
    /// Failed to parse grammar
    #[error("Failed to parse grammar: {0}")]
    ParseError(#[from] serde_json::Error),

    /// Invalid field ordering
    #[error("Invalid field ordering - fields must be in lexicographic order")]
    InvalidFieldOrdering,

    /// Unresolved symbol reference
    #[error("Unresolved symbol reference: {0}")]
    UnresolvedSymbol(SymbolId),

    /// Unresolved symbol referenced by a rule, naming the referencing rule
    /// and grammar so an author can locate the mistake (#1130).
    ///
    /// Carries the same fail-closed semantics as [`GrammarError::UnresolvedSymbol`];
    /// only the diagnostic content is richer. Source spans are not carried:
    /// [`Rule`] retains no source location, so file/line
    /// resolution needs a wider IR change (tracked follow-up).
    #[error("{message}")]
    UnresolvedSymbolInRule {
        /// The referenced symbol that no rule or token defines.
        symbol: SymbolId,
        /// Best-effort recorded name of the missing symbol, when the
        /// producer retained one (e.g. a typo'd reference name).
        symbol_name: Option<String>,
        /// LHS of the rule containing the dangling reference.
        referencing_rule: SymbolId,
        /// Registered name of the referencing rule, when known.
        referencing_rule_name: Option<String>,
        /// Grammar that failed validation.
        grammar: String,
        /// Preformatted actionable diagnostic.
        message: String,
    },

    /// Unresolved external symbol reference
    #[error("Unresolved external symbol reference: {0}")]
    UnresolvedExternalSymbol(SymbolId),

    /// Unresolved external token referenced by a rule, naming the
    /// referencing rule and grammar (#1130). Same fail-closed semantics as
    /// [`GrammarError::UnresolvedExternalSymbol`]; spans are not carried
    /// (see [`GrammarError::UnresolvedSymbolInRule`]).
    #[error("{message}")]
    UnresolvedExternalSymbolInRule {
        /// The referenced external symbol that no external token defines.
        symbol: SymbolId,
        /// LHS of the rule containing the dangling reference.
        referencing_rule: SymbolId,
        /// Registered name of the referencing rule, when known.
        referencing_rule_name: Option<String>,
        /// Grammar that failed validation.
        grammar: String,
        /// Preformatted actionable diagnostic.
        message: String,
    },

    /// Rules sharing one production slot carry conflicting field/alias metadata
    #[error(
        "Production {production_id} is shared by rules {rule_ids:?} with conflicting field/alias metadata"
    )]
    ConflictingProductionShare {
        /// The ambiguously shared production slot
        production_id: ProductionId,
        /// Rules sharing the slot, in rule order
        rule_ids: Vec<RuleId>,
    },

    /// Conflict in grammar
    #[error("Conflict in grammar: {0}")]
    ConflictError(String),

    /// No unoccupied symbol ID remains for a normalization helper
    #[error("symbol ID space exhausted during normalization: no unoccupied SymbolId remains")]
    SymbolSpaceExhausted,

    /// No free production ID remains for a normalization helper rule
    #[error("production ID space exhausted during normalization: no free ProductionId remains")]
    ProductionSpaceExhausted,

    /// A field targets a sequence that expands to no children
    #[error("field on rule {lhs} targets an empty sequence; no child can be designated")]
    FieldOnEmptySequence {
        /// Rule whose field cannot be preserved
        lhs: SymbolId,
    },

    /// Rule count exceeds the dense `RuleId(u16)` domain (#985)
    #[error(
        "rule ID space exhausted during grammar construction: rule count exceeds the RuleId range"
    )]
    RuleSpaceExhausted,

    /// An alias targets a source position expanding to zero or many children (#981)
    #[error(
        "alias on rule {lhs} (production {production_id}) cannot be preserved through normalization expansion"
    )]
    AliasOnExpandedSequence {
        /// Rule whose alias cannot be preserved
        lhs: SymbolId,
        /// Production whose alias sequence is ambiguous
        production_id: ProductionId,
    },

    /// A rule references a symbol through a category the grammar does not
    /// define for it (#1059)
    #[error(
        "rule {referencing_rule} references {symbol} as a {referenced_as}, but the grammar defines it only as a {defined_as}"
    )]
    SymbolCategoryMismatch {
        /// The referenced symbol
        symbol: SymbolId,
        /// LHS of the rule containing the reference
        referencing_rule: SymbolId,
        /// Category the reference variant claims
        referenced_as: &'static str,
        /// Category the grammar actually defines for the symbol
        defined_as: &'static str,
    },

    /// A choice with no alternative has no normalized form (#979)
    #[error("rule {lhs} contains a choice with no alternatives; no helper rule can be generated")]
    EmptyChoice {
        /// Rule whose right-hand side contains the empty choice
        lhs: SymbolId,
    },

    /// An alias sequence does not describe its rule's RHS positions (#981)
    #[error(
        "alias sequence for production {production_id} has {alias_len} entries but a sharing rule has {rhs_len} RHS symbols"
    )]
    AliasLengthMismatch {
        /// Production with the stale alias sequence
        production_id: ProductionId,
        /// Recorded alias entries
        alias_len: usize,
        /// RHS length of a rule using the production
        rhs_len: usize,
    },

    /// Invalid precedence declaration
    #[error("Invalid precedence declaration: {0}")]
    InvalidPrecedence(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_grammar_creation() {
        let grammar = Grammar::new("test".to_string());
        assert_eq!(grammar.name, "test");
        assert!(grammar.rules.is_empty());
        assert!(grammar.tokens.is_empty());
        assert!(grammar.precedences.is_empty());
        assert!(grammar.conflicts.is_empty());
        assert!(grammar.externals.is_empty());
        assert!(grammar.fields.is_empty());
        assert!(grammar.supertypes.is_empty());
        assert!(grammar.inline_rules.is_empty());
        assert!(grammar.alias_sequences.is_empty());
        assert!(grammar.production_ids.is_empty());
        assert_eq!(grammar.max_alias_sequence_length, 0);
    }

    #[test]
    fn test_field_ordering_validation() {
        let mut grammar = Grammar::new("test".to_string());

        // Add fields in non-lexicographic order
        grammar.fields.insert(FieldId(1), "zebra".to_string());
        grammar.fields.insert(FieldId(0), "alpha".to_string());

        // Validation should fail
        assert!(grammar.validate().is_err());

        // Fix the ordering
        grammar.fields.clear();
        grammar.fields.insert(FieldId(0), "alpha".to_string());
        grammar.fields.insert(FieldId(1), "zebra".to_string());

        // Validation should now pass
        assert!(grammar.validate().is_ok());
    }

    #[test]
    fn test_symbol_id_display() {
        let symbol_id = SymbolId(42);
        assert_eq!(format!("{}", symbol_id), "Symbol(42)");

        let rule_id = RuleId(10);
        assert_eq!(format!("{}", rule_id), "Rule(10)");

        let state_id = StateId(5);
        assert_eq!(format!("{}", state_id), "State(5)");

        let field_id = FieldId(3);
        assert_eq!(format!("{}", field_id), "Field(3)");

        let production_id = ProductionId(7);
        assert_eq!(format!("{}", production_id), "Production(7)");
    }

    #[test]
    fn test_precedence_kinds() {
        let static_prec = PrecedenceKind::Static(5);
        let dynamic_prec = PrecedenceKind::Dynamic(10);

        match static_prec {
            PrecedenceKind::Static(level) => assert_eq!(level, 5),
            _ => panic!("Expected static precedence"),
        }

        match dynamic_prec {
            PrecedenceKind::Dynamic(level) => assert_eq!(level, 10),
            _ => panic!("Expected dynamic precedence"),
        }
    }

    #[test]
    fn test_symbol_types() {
        let terminal = Symbol::Terminal(SymbolId(1));
        let non_terminal = Symbol::NonTerminal(SymbolId(2));
        let external = Symbol::External(SymbolId(3));

        match terminal {
            Symbol::Terminal(SymbolId(1)) => {}
            _ => panic!("Expected terminal symbol"),
        }

        match non_terminal {
            Symbol::NonTerminal(SymbolId(2)) => {}
            _ => panic!("Expected non-terminal symbol"),
        }

        match external {
            Symbol::External(SymbolId(3)) => {}
            _ => panic!("Expected external symbol"),
        }

        // Test equality and hashing
        assert_eq!(terminal, Symbol::Terminal(SymbolId(1)));
        assert_ne!(terminal, non_terminal);

        let mut set = std::collections::HashSet::new();
        set.insert(terminal.clone());
        assert!(set.contains(&terminal));
        assert!(!set.contains(&non_terminal));
    }

    #[test]
    fn test_token_patterns() {
        let string_pattern = TokenPattern::String("hello".to_string());
        let regex_pattern = TokenPattern::Regex(r"\d+".to_string());

        match string_pattern {
            TokenPattern::String(s) => assert_eq!(s, "hello"),
            _ => panic!("Expected string pattern"),
        }

        match regex_pattern {
            TokenPattern::Regex(r) => assert_eq!(r, r"\d+"),
            _ => panic!("Expected regex pattern"),
        }
    }

    #[test]
    fn test_associativity() {
        let left = Associativity::Left;
        let right = Associativity::Right;
        let none = Associativity::None;

        assert_eq!(left, Associativity::Left);
        assert_eq!(right, Associativity::Right);
        assert_eq!(none, Associativity::None);

        assert_ne!(left, right);
        assert_ne!(left, none);
        assert_ne!(right, none);
    }

    #[test]
    fn test_conflict_resolution() {
        let precedence_resolution = ConflictResolution::Precedence(PrecedenceKind::Static(5));
        let associativity_resolution = ConflictResolution::Associativity(Associativity::Left);
        let glr_resolution = ConflictResolution::GLR;

        match precedence_resolution {
            ConflictResolution::Precedence(PrecedenceKind::Static(5)) => {}
            _ => panic!("Expected precedence resolution"),
        }

        match associativity_resolution {
            ConflictResolution::Associativity(Associativity::Left) => {}
            _ => panic!("Expected associativity resolution"),
        }

        match glr_resolution {
            ConflictResolution::GLR => {}
            _ => panic!("Expected GLR resolution"),
        }
    }

    #[test]
    fn test_grammar_with_rules_and_tokens() {
        let mut grammar = Grammar::new("test_grammar".to_string());

        // Add a rule: S -> NUMBER
        let rule = Rule {
            lhs: SymbolId(0),                         // S
            rhs: vec![Symbol::Terminal(SymbolId(1))], // NUMBER
            precedence: Some(PrecedenceKind::Static(1)),
            associativity: Some(Associativity::Left),
            fields: vec![(FieldId(0), 0)],
            production_id: ProductionId(0),
        };
        grammar.add_rule(rule);

        // Add a token
        let token = Token {
            name: "NUMBER".to_string(),
            pattern: TokenPattern::Regex(r"\d+".to_string()),
            fragile: false,
        };
        grammar.tokens.insert(SymbolId(1), token);

        // Add fields in correct order
        grammar.fields.insert(FieldId(0), "left".to_string());
        grammar.fields.insert(FieldId(1), "right".to_string());

        // Validation should pass
        match grammar.validate() {
            Ok(_) => {}
            Err(e) => panic!("Grammar validation failed: {:?}", e),
        }

        assert_eq!(grammar.rules.len(), 1);
        assert_eq!(grammar.tokens.len(), 1);
        assert_eq!(grammar.fields.len(), 2);
    }

    #[test]
    fn test_grammar_validation_unresolved_symbol() {
        let mut grammar = Grammar::new("test".to_string());

        // Add a rule that references a non-existent symbol
        let rule = Rule {
            lhs: SymbolId(0),
            rhs: vec![Symbol::Terminal(SymbolId(999))], // Non-existent symbol
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        };
        grammar.add_rule(rule);

        // Validation should fail
        assert!(grammar.validate().is_err());

        match grammar.validate() {
            Err(GrammarError::UnresolvedSymbolInRule {
                symbol,
                referencing_rule,
                grammar,
                ..
            }) => {
                assert_eq!(symbol, SymbolId(999));
                assert_eq!(referencing_rule, SymbolId(0));
                assert_eq!(grammar, "test");
            }
            _ => panic!("Expected unresolved symbol error"),
        }
    }

    #[test]
    fn test_grammar_validation_unresolved_external() {
        let mut grammar = Grammar::new("test".to_string());

        // Add a rule that references a non-existent external symbol
        let rule = Rule {
            lhs: SymbolId(0),
            rhs: vec![Symbol::External(SymbolId(999))], // Non-existent external
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        };
        grammar.add_rule(rule);

        // Validation should fail
        assert!(grammar.validate().is_err());

        match grammar.validate() {
            Err(GrammarError::UnresolvedExternalSymbolInRule {
                symbol,
                referencing_rule,
                grammar,
                ..
            }) => {
                assert_eq!(symbol, SymbolId(999));
                assert_eq!(referencing_rule, SymbolId(0));
                assert_eq!(grammar, "test");
            }
            _ => panic!("Expected unresolved external symbol error"),
        }
    }

    fn production_test_token(name: &str) -> Token {
        Token {
            name: name.to_string(),
            pattern: TokenPattern::String(name.to_string()),
            fragile: false,
        }
    }

    #[test]
    fn try_normalize_with_saturated_production_id_and_no_helpers_succeeds() {
        // A primitive grammar needs no fresh slots, so even a saturated
        // production maximum must succeed (the old eager `max + 1`
        // panicked here).
        let mut grammar = Grammar::new("saturated_primitive".to_string());
        grammar.add_rule(Rule {
            lhs: SymbolId(1),
            rhs: vec![Symbol::Terminal(SymbolId(2))],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(u16::MAX),
        });
        grammar
            .tokens
            .insert(SymbolId(2), production_test_token("a"));

        let rules = grammar
            .try_normalize()
            .expect("primitive grammar needing no helpers must succeed");
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].production_id, ProductionId(u16::MAX));
    }

    #[test]
    fn try_normalize_allocates_last_production_slot() {
        // One `Optional` needs exactly two fresh slots; with the maximum
        // at `u16::MAX - 2` the allocator must hand out the last slot
        // instead of failing.
        let mut grammar = Grammar::new("last_slot".to_string());
        grammar.add_rule(Rule {
            lhs: SymbolId(1),
            rhs: vec![Symbol::Optional(Box::new(Symbol::Terminal(SymbolId(2))))],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(u16::MAX - 2),
        });
        grammar
            .tokens
            .insert(SymbolId(2), production_test_token("a"));

        let rules = grammar
            .try_normalize()
            .expect("last free production slot must be usable");
        let mut slots: Vec<u16> = rules.iter().map(|rule| rule.production_id.0).collect();
        slots.sort_unstable();
        assert_eq!(
            slots,
            vec![u16::MAX - 2, u16::MAX - 1, u16::MAX],
            "helper slots must extend to the last slot"
        );
    }

    #[test]
    fn try_normalize_reports_production_exhaustion_without_mutating() {
        // The production space is saturated while the symbol space still
        // has room: one `Optional` needs two slots that cannot exist. The
        // failure must be the typed error and the grammar stays untouched.
        let mut grammar = Grammar::new("production_exhausted".to_string());
        grammar.add_rule(Rule {
            lhs: SymbolId(1),
            rhs: vec![Symbol::Optional(Box::new(Symbol::Terminal(SymbolId(2))))],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(u16::MAX),
        });
        grammar
            .tokens
            .insert(SymbolId(2), production_test_token("a"));
        let before = grammar.clone();

        let error = grammar
            .try_normalize()
            .expect_err("saturated production space must fail");
        assert!(
            matches!(error, GrammarError::ProductionSpaceExhausted),
            "unexpected error: {error:?}"
        );
        assert_eq!(
            error.to_string(),
            "production ID space exhausted during normalization: no free ProductionId remains"
        );
        assert_eq!(
            grammar, before,
            "exhaustion must not partially mutate the grammar"
        );
    }

    #[test]
    fn test_alias_sequence() {
        let alias_seq = AliasSequence {
            aliases: vec![Some("alias1".to_string()), None, Some("alias2".to_string())],
        };

        assert_eq!(alias_seq.aliases.len(), 3);
        assert_eq!(alias_seq.aliases[0], Some("alias1".to_string()));
        assert_eq!(alias_seq.aliases[1], None);
        assert_eq!(alias_seq.aliases[2], Some("alias2".to_string()));
    }

    #[test]
    fn test_external_token() {
        let external_token = ExternalToken {
            name: "HERE_STRING".to_string(),
            symbol_id: SymbolId(42),
        };

        assert_eq!(external_token.name, "HERE_STRING");
        assert_eq!(external_token.symbol_id, SymbolId(42));
    }

    #[test]
    fn test_precedence() {
        let precedence = Precedence {
            level: 10,
            associativity: Associativity::Right,
            symbols: vec![SymbolId(1), SymbolId(2), SymbolId(3)],
        };

        assert_eq!(precedence.level, 10);
        assert_eq!(precedence.associativity, Associativity::Right);
        assert_eq!(precedence.symbols.len(), 3);
        assert!(precedence.symbols.contains(&SymbolId(2)));
    }

    #[test]
    fn test_conflict_declaration() {
        let conflict = ConflictDeclaration {
            symbols: vec![SymbolId(1), SymbolId(2)],
            resolution: ConflictResolution::GLR,
        };

        assert_eq!(conflict.symbols.len(), 2);
        assert!(conflict.symbols.contains(&SymbolId(1)));
        assert!(conflict.symbols.contains(&SymbolId(2)));

        match conflict.resolution {
            ConflictResolution::GLR => {}
            _ => panic!("Expected GLR resolution"),
        }
    }
}
