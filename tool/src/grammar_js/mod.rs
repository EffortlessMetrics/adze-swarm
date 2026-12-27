//! Grammar.js compatibility layer for parsing Tree-sitter grammar definitions
//!
//! This module provides parsing and conversion of JavaScript-based grammar.js files
//! to Adze's internal representation.

use anyhow::{Result, bail};
use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub mod converter;
/// Recognize common grammar helpers and expand them into rule expressions.
pub mod helpers;
pub mod imported_identity;
pub mod json_converter;
pub mod parser;
pub mod parser_v2;
/// Regression tests for the second-generation grammar importer.
pub mod parser_v2_test;
/// Read supported `grammar.js` declarations and precedence constants.
pub mod parser_v3;

pub use converter::GrammarJsConverter;
pub use helpers::hidden_pattern_token_name;
pub use imported_identity::infer_imported_compiler_identity;
pub use parser::parse_grammar_js;
pub use parser_v2::parse_grammar_js_v2;
pub use parser_v3::GrammarJsParserV3;

/// Represents a Tree-sitter grammar.js file structure
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrammarJs {
    /// The name of the language
    pub name: String,

    /// The word token (typically an identifier). Point this at the
    /// lexical declaration itself. A syntax rule with several alternatives
    /// or a nonterminal alias cannot supply a single keyword boundary.
    pub word: Option<String>,

    /// Rules that should be made inline
    pub inline: Vec<String>,

    /// Conflict sets
    pub conflicts: Vec<Vec<String>>,

    /// Extra tokens (usually whitespace and comments)
    pub extras: Vec<Rule>,

    /// External tokens defined in external scanner
    pub externals: Vec<ExternalToken>,

    /// Precedence levels
    pub precedences: Vec<Vec<(String, i32)>>,

    /// Grammar rules
    pub rules: IndexMap<String, Rule>,

    /// Supertypes for the grammar
    pub supertypes: Vec<String>,

    /// Explicit start symbol from `#[adze::language]` or imported grammar metadata.
    #[serde(default)]
    pub start_symbol: Option<String>,
    /// Explicit producer-owned document root, if different from analysis start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_start_symbol: Option<String>,

    /// Pattern/string rule to backing-token relations, declared or import-inferred.
    #[serde(default)]
    pub wrapper_token_relations: IndexMap<String, String>,

    /// Relations inferred solely as imported leaf token bindings.
    ///
    /// These names do not request semantic intermediate wrappers in CHOICE.
    /// Persist this provenance so a JSON round trip cannot turn a binding into
    /// an explicit declaration. Empty legacy/default metadata remains explicit.
    #[serde(default, skip_serializing_if = "IndexSet::is_empty")]
    pub inferred_wrapper_rules: IndexSet<String>,
}

/// A rule expression as declared in the source grammar.
///
/// The variants describe the author's intent. The converter preserves
/// `token` priority and `token.immediate` metadata on strings, patterns,
/// `repeat1` of a single ASCII character, flat string or pattern
/// sequences and literal choices. Each alternative must fit one supported
/// native matcher. With a declared word, the lexer checks each literal in
/// a keyword choice against the full word. An explicit regex retains its
/// own match boundaries. For example, `token(seq(/[0-9]+/, '.', /[0-9]+/))`
/// consumes `12.5` as one token. The literal dot cannot match `x`, and
/// grammar extras cannot split the token. More complex wrappers fail
/// conversion if the lexer cannot match the whole expression.
///
/// Check representative inputs with the generated parser. Preserving
/// metadata alone does not establish how each engine handles extras.
/// Dynamic precedence scores a whole rule or a member of a nested choice.
/// Conversion drops it anywhere else.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Rule {
    /// A literal string
    #[serde(rename = "STRING")]
    String {
        /// Exact text to match, without the JavaScript string delimiters.
        value: String,
    },

    /// A regular expression pattern
    #[serde(rename = "PATTERN")]
    Pattern {
        /// Regular expression source without the surrounding slashes.
        value: String,
    },

    /// A reference to another rule
    #[serde(rename = "SYMBOL")]
    Symbol {
        /// Referenced rule name, such as `identifier` for `$.identifier`.
        name: String,
    },

    /// A blank rule (no content)
    #[serde(rename = "BLANK")]
    Blank,

    /// A sequence of rules
    #[serde(rename = "SEQ")]
    Seq {
        /// Elements in the order they must match.
        members: Vec<Rule>,
    },

    /// A choice between rules
    #[serde(rename = "CHOICE")]
    Choice {
        /// Alternatives in declaration order.
        members: Vec<Rule>,
    },

    /// An optional rule
    #[serde(rename = "OPTIONAL")]
    Optional {
        /// Expression that may occur once or be absent.
        value: Box<Rule>,
    },

    /// Zero or more repetitions
    #[serde(rename = "REPEAT")]
    Repeat {
        /// Expression matched by each occurrence, if any.
        content: Box<Rule>,
    },

    /// One or more repetitions
    #[serde(rename = "REPEAT1")]
    Repeat1 {
        /// Expression required once and repeated for subsequent occurrences.
        content: Box<Rule>,
    },

    /// A request to match a token without intervening extras
    #[serde(rename = "IMMEDIATE_TOKEN")]
    ImmediateToken {
        /// Expression passed to `token.immediate(...)`.
        content: Box<Rule>,
    },

    /// A request to treat an expression as one lexical token
    #[serde(rename = "TOKEN")]
    Token {
        /// Expression passed to `token(...)`.
        content: Box<Rule>,
    },

    /// Rule with precedence
    #[serde(rename = "PREC")]
    Prec {
        /// Requested static precedence for resolving conflicts during generation.
        value: i32,
        /// Expression to which the precedence applies.
        content: Box<Rule>,
    },

    /// Rule with dynamic precedence
    #[serde(rename = "PREC_DYNAMIC")]
    PrecDynamic {
        /// Requested precedence contribution for comparing parses at runtime.
        value: i32,
        /// Expression carrying the dynamic precedence.
        content: Box<Rule>,
    },

    /// Rule with left associativity
    #[serde(rename = "PREC_LEFT")]
    PrecLeft {
        /// Precedence level at which left associativity breaks ties.
        value: i32,
        /// Expression that groups to the left.
        content: Box<Rule>,
    },

    /// Rule with right associativity
    #[serde(rename = "PREC_RIGHT")]
    PrecRight {
        /// Precedence level at which right associativity breaks ties.
        value: i32,
        /// Expression that groups to the right.
        content: Box<Rule>,
    },

    /// Aliased rule
    #[serde(rename = "ALIAS")]
    Alias {
        /// Expression matched under the alias.
        content: Box<Rule>,
        /// Replacement node kind requested by the grammar.
        value: String,
        /// Whether the alias denotes a named node.
        named: bool,
    },

    /// Field assignment
    #[serde(rename = "FIELD")]
    Field {
        /// Field label on the parent, such as `left` in a binary expression.
        name: String,
        /// Expression supplying the field value.
        content: Box<Rule>,
    },
}

/// Represents an external token
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalToken {
    /// Name declared in the grammar's external token list.
    pub name: String,
    /// Grammar symbol associated with the scanner token.
    pub symbol: String,
}

impl GrammarJs {
    /// Create a new empty grammar
    pub fn new(name: String) -> Self {
        Self {
            name,
            word: None,
            inline: Vec::new(),
            conflicts: Vec::new(),
            extras: Vec::new(),
            externals: Vec::new(),
            precedences: Vec::new(),
            rules: IndexMap::new(),
            supertypes: Vec::new(),
            start_symbol: None,
            document_start_symbol: None,
            wrapper_token_relations: IndexMap::new(),
            inferred_wrapper_rules: IndexSet::new(),
        }
    }

    /// Whether a backing-token relation was explicitly declared by the source.
    pub(crate) fn has_explicit_wrapper_relation(&self, name: &str) -> bool {
        self.wrapper_token_relations.contains_key(name)
            && !self.inferred_wrapper_rules.contains(name)
    }

    /// Validate the grammar structure
    pub fn validate(&self) -> Result<()> {
        for name in &self.inferred_wrapper_rules {
            if !self.wrapper_token_relations.contains_key(name) {
                bail!("inferred wrapper origin '{name}' has no token binding");
            }
        }
        // Check that all referenced symbols exist
        for (rule_name, rule) in &self.rules {
            self.validate_rule(rule, rule_name)?;
        }

        // Check that word token exists if specified
        if let Some(word) = &self.word
            && !self.rules.contains_key(word)
        {
            bail!("Word token '{}' not found in rules", word);
        }

        // Check inline rules exist
        for inline in &self.inline {
            if !self.rules.contains_key(inline) {
                bail!("Inline rule '{}' not found in rules", inline);
            }
        }

        // Check conflict rules exist
        for conflict_set in &self.conflicts {
            for rule in conflict_set {
                if !self.rules.contains_key(rule) {
                    bail!("Conflict rule '{}' not found in rules", rule);
                }
            }
        }

        Ok(())
    }

    fn validate_rule(&self, rule: &Rule, context: &str) -> Result<()> {
        match rule {
            Rule::Symbol { name } if !self.rules.contains_key(name) && !self.is_external(name) => {
                bail!("Symbol '{}' referenced in '{}' not found", name, context);
            }
            Rule::Symbol { .. } => {}
            Rule::Seq { members } | Rule::Choice { members } => {
                for member in members {
                    self.validate_rule(member, context)?;
                }
            }
            Rule::Optional { value }
            | Rule::Repeat { content: value }
            | Rule::Repeat1 { content: value }
            | Rule::ImmediateToken { content: value }
            | Rule::Token { content: value }
            | Rule::Prec { content: value, .. }
            | Rule::PrecDynamic { content: value, .. }
            | Rule::PrecLeft { content: value, .. }
            | Rule::PrecRight { content: value, .. } => {
                self.validate_rule(value, context)?;
            }
            Rule::Alias { content, .. } | Rule::Field { content, .. } => {
                self.validate_rule(content, context)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn is_external(&self, name: &str) -> bool {
        self.externals.iter().any(|ext| ext.name == name)
    }
}

/// Convert a JSON value to a GrammarJs structure
pub fn from_json(value: &Value) -> Result<GrammarJs> {
    // Use the Tree-sitter JSON converter
    json_converter::from_tree_sitter_json(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_grammar_validation() {
        let mut grammar = GrammarJs::new("test".to_string());

        // Add a simple rule
        grammar.rules.insert(
            "identifier".to_string(),
            Rule::Pattern {
                value: r"[a-zA-Z_]\w*".to_string(),
            },
        );

        // Valid reference
        grammar.rules.insert(
            "variable".to_string(),
            Rule::Symbol {
                name: "identifier".to_string(),
            },
        );

        assert!(grammar.validate().is_ok());

        // Invalid reference
        grammar.rules.insert(
            "invalid".to_string(),
            Rule::Symbol {
                name: "nonexistent".to_string(),
            },
        );

        assert!(grammar.validate().is_err());
    }
}
