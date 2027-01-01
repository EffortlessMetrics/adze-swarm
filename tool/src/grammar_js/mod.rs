//! Grammar.js compatibility layer for parsing Tree-sitter grammar definitions
//!
//! This module provides parsing and conversion of JavaScript-based grammar.js files
//! to Adze's internal representation.

use anyhow::{Context, Result, bail};
use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub mod converter;
pub mod evaluator;
mod flatten;
pub(crate) use flatten::{FlatGrammar, Origin};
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
pub use evaluator::{EvaluatedGrammar, evaluate_grammar_js, evaluate_grammar_js_file};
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
            return Err(converter::WordError::Missing(word.clone()).into());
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

/// A grammar that has been read from `grammar.js`.
pub(crate) enum Imported {
    /// Productions flattened as Tree-sitter does, with step precedence.
    Flat(Box<FlatGrammar>),
    /// Productions from the declaration converter, which adds helper rules.
    Declarations(Box<adze_ir::Grammar>),
}

/// Read `grammar.js` source and lower it for the parser generator. The path is
/// where the source came from, and its modules are found from there.
///
/// The evaluator follows the grammar's own constants and helper functions.
/// Source it cannot evaluate goes to the older declaration readers, which
/// also know a few helpers that a grammar may use without defining them. They
/// skip statements they don't know, so a grammar that throws goes no further.
pub(crate) fn import_grammar_js(source: &str, path: &Path) -> Result<Imported> {
    let unevaluated = match evaluator::evaluate(source, Some(path)) {
        Ok(grammar) => {
            return import_grammar_json(grammar.document)
                .map(|flat| Imported::Flat(Box::new(flat)))
                .context("Failed to convert grammar.js to IR");
        }
        Err(error) => error,
    };
    GrammarJsConverter::new(read_declarations(source, unevaluated)?)
        .convert()
        .map(|grammar| Imported::Declarations(Box::new(grammar)))
        .context("Failed to convert grammar.js to IR")
}

/// Lower the `grammar.json` document that `tree-sitter generate` writes.
pub(crate) fn import_grammar_json(document: Value) -> Result<FlatGrammar> {
    let text = document.to_string();
    let (grammar, ranks) = from_evaluated(document)?;
    let mut flat = flatten::lower(&grammar, &ranks)?;
    flat.origin.document = text;
    Ok(flat)
}

/// Read the declarations of `grammar.js` without converting them.
pub(crate) fn read_grammar_js(source: &str, path: &Path) -> Result<GrammarJs> {
    match evaluator::evaluate(source, Some(path)) {
        Ok(grammar) => from_evaluated(grammar.document).map(|(grammar, _)| grammar),
        Err(error) => read_declarations(source, error),
    }
}

/// Read source that the evaluator refused with the older readers.
fn read_declarations(source: &str, unevaluated: anyhow::Error) -> Result<GrammarJs> {
    if unevaluated.is::<evaluator::Stopped>() {
        return Err(unevaluated);
    }
    match GrammarJsParserV3::new(source.to_owned()).parse() {
        Ok(grammar) => Ok(grammar),
        // V2 may recognize another supported declaration. If neither does, the
        // evaluator knows best why, and V3 may know what it does not support.
        Err(first) => parse_grammar_js_v2(source).map_err(|_| {
            let first = format!("{first:#}");
            if first.starts_with(parser_v2::NO_GRAMMAR) {
                unevaluated.context("Failed to evaluate grammar.js")
            } else {
                unevaluated.context(format!(
                    "Failed to evaluate grammar.js (the static reader reported: {first})"
                ))
            }
        }),
    }
}

/// Translate the parts of an evaluated document that [`Rule`] cannot hold.
fn from_evaluated(mut document: Value) -> Result<(GrammarJs, NamedPrecedences)> {
    check_roles(&document)?;
    // First, so that a reserved word still names the same token as its rule.
    rank_wide_levels(&mut document);
    let ranks = NamedPrecedences::read(&document)?;
    if let Some(rules) = document.get_mut("rules").and_then(Value::as_object_mut) {
        for (name, rule) in rules {
            simplify(rule, &ranks).with_context(|| format!("in rule '{name}'"))?;
        }
    }
    if let Some(extras) = document.get_mut("extras").and_then(Value::as_array_mut) {
        for extra in extras {
            simplify(extra, &ranks).context("in extras")?;
        }
    }
    if let Some(object) = document.as_object_mut() {
        object.remove("precedences");
        object.remove("reserved");
    }
    Ok((from_json(&document)?, ranks))
}

/// Refuse a member of the wrong type. The reader of Adze's own grammar JSON
/// ignores some of these.
fn check_roles(document: &Value) -> Result<()> {
    if !document.get("rules").is_some_and(Value::is_object) {
        bail!("`rules` must be an object");
    }
    let rows = |role: &str| match document.get(role) {
        None => Ok(Default::default()),
        Some(Value::Array(rows)) => Ok(rows.as_slice()),
        Some(_) => bail!("`{role}` must be an array"),
    };
    rows("extras")?;
    rows("externals")?;
    if !rows("precedences")?.iter().all(Value::is_array) {
        bail!("`precedences` must be an array of arrays");
    }
    let names = |rows: &[Value]| rows.iter().all(Value::is_string);
    for role in ["inline", "supertypes"] {
        if !names(rows(role)?) {
            bail!("`{role}` must be an array of rule names");
        }
    }
    let named_groups = |row: &Value| row.as_array().is_some_and(|row| names(row));
    if !rows("conflicts")?.iter().all(named_groups) {
        bail!("`conflicts` must be an array of arrays of rule names");
    }
    Ok(())
}

/// Named levels sit above every number that a parse table can hold, so that
/// they fit the integer level of [`Rule::Prec`].
pub(crate) const NAMED_LEVELS: i32 = 1 << 20;

/// The same for the `reserved` sets, which are no levels. A `prec` from here on
/// names the set for the words inside it.
pub(crate) const RESERVED_SETS: i32 = 1 << 21;

/// The `precedences` lists of a grammar, from tightest to loosest.
#[derive(Debug, Default)]
pub(crate) struct NamedPrecedences {
    names: IndexSet<String>,
    lists: Vec<Vec<NamedEntry>>,
    reserved: IndexMap<String, Vec<Rule>>,
    /// Whether each external token is listed by its text or pattern.
    unnamed_externals: Vec<bool>,
}

#[derive(Debug)]
pub(crate) enum NamedEntry {
    /// Index of the name.
    Level(u16),
    /// Every production of a rule.
    Rule(String),
}

impl NamedPrecedences {
    fn read(document: &Value) -> Result<Self> {
        let mut result = Self::default();
        let lists = document.get("precedences").and_then(Value::as_array);
        for list in lists.into_iter().flatten().filter_map(Value::as_array) {
            let mut entries = Vec::with_capacity(list.len());
            for entry in list {
                let text = |key| entry.get(key).and_then(Value::as_str).map(str::to_owned);
                entries.push(match (text("value"), text("name")) {
                    (Some(name), None) => {
                        let index = result.names.insert_full(name).0;
                        NamedEntry::Level(u16::try_from(index).context("too many precedences")?)
                    }
                    (None, Some(rule)) => NamedEntry::Rule(rule),
                    _ => bail!("`precedences` must list names and rules"),
                });
            }
            result.lists.push(entries);
        }
        let sets = document.get("reserved").and_then(Value::as_object);
        for (name, words) in sets.into_iter().flatten() {
            let words = words
                .as_array()
                .context("a `reserved` set must be an array")?;
            let words = words.iter().map(|word| {
                let mut word = word.clone();
                simplify(&mut word, &result)?;
                json_converter::parse_rule(&word)
            });
            let words = words.collect::<Result<_>>();
            let words = words.with_context(|| format!("in the `reserved` set '{name}'"))?;
            result.reserved.insert(name.clone(), words);
        }
        let externals = document.get("externals").and_then(Value::as_array);
        let externals = externals.into_iter().flatten();
        result.unnamed_externals = externals.map(|row| row.get("value").is_some()).collect();
        Ok(result)
    }

    /// The words of each `reserved` set.
    pub(crate) fn reserved(&self) -> impl Iterator<Item = &[Rule]> {
        self.reserved.values().map(Vec::as_slice)
    }

    /// Whether the external token at `index` is listed by its text or pattern.
    pub(crate) fn is_unnamed_external(&self, index: usize) -> bool {
        self.unnamed_externals.get(index) == Some(&true)
    }

    pub(crate) fn lists(&self) -> &[Vec<NamedEntry>] {
        &self.lists
    }

    fn level(&self, name: &str) -> Result<i32> {
        let index = self
            .names
            .get_index_of(name)
            .with_context(|| format!("Unknown precedence name: {name}"))?;
        Ok(NAMED_LEVELS + i32::try_from(index)?)
    }
}

/// Precedence levels only have an order. Some grammars use numbers that a parse
/// table cannot hold, so number their levels anew from zero outwards. Levels
/// inside tokens rank the lexer's choices, and stay apart from the others.
fn rank_wide_levels(document: &mut Value) {
    const ROLES: [&str; 3] = ["rules", "extras", "reserved"];
    const TOKEN_LIMIT: i64 =
        (i16::MAX / adze_tablegen::lexer_gen::LEXICAL_PRECEDENCE_STEP - 1) as i64;
    for (in_token, limit) in [(false, i64::from(i16::MAX)), (true, TOKEN_LIMIT)] {
        let mut levels = BTreeSet::from([0]);
        for role in ROLES {
            if let Some(rules) = document.get_mut(role) {
                visit_levels(rules, in_token, false, &mut |level| {
                    levels.insert(*level);
                });
            }
        }
        if levels.iter().all(|level| (-limit..=limit).contains(level)) {
            continue;
        }
        let zero = levels.range(..0).count() as i64;
        let ranked: BTreeMap<i64, i64> = levels.into_iter().zip(-zero..).collect();
        for role in ROLES {
            if let Some(rules) = document.get_mut(role) {
                visit_levels(rules, in_token, false, &mut |level| {
                    *level = ranked.get(level).copied().unwrap_or(*level);
                });
            }
        }
    }
}

/// Visit the numeric static levels either inside or outside of tokens.
fn visit_levels(value: &mut Value, in_token: bool, inside: bool, visit: &mut impl FnMut(&mut i64)) {
    match value {
        Value::Array(members) => {
            for member in members {
                visit_levels(member, in_token, inside, visit);
            }
        }
        Value::Object(members) => {
            let kind = members.get("type").and_then(Value::as_str).unwrap_or("");
            let inside = inside || matches!(kind, "TOKEN" | "IMMEDIATE_TOKEN");
            if inside == in_token
                && matches!(kind, "PREC" | "PREC_LEFT" | "PREC_RIGHT")
                && let Some(level) = members.get_mut("value")
                && let Some(mut number) = level.as_i64()
            {
                visit(&mut number);
                *level = number.into();
            }
            for (_, member) in members {
                visit_levels(member, in_token, inside, visit);
            }
        }
        _ => {}
    }
}

fn simplify(rule: &mut Value, ranks: &NamedPrecedences) -> Result<()> {
    if rule.get("type").and_then(Value::as_str) == Some("RESERVED") {
        let name = rule.get("context_name").and_then(Value::as_str);
        let name = name.context("a reserved rule without the name of a set")?;
        let set = ranks.reserved.get_index_of(name);
        let set = set.with_context(|| format!("no such `reserved` set: '{name}'"))?;
        let value = RESERVED_SETS + i32::try_from(set)?;
        let content = rule.get_mut("content").context("empty reserved rule")?;
        simplify(content, ranks)?;
        let content = content.take();
        *rule = serde_json::json!({ "type": "PREC", "value": value, "content": content });
        return Ok(());
    }
    let kind = rule.get("type").and_then(Value::as_str).unwrap_or_default();
    if kind == "PATTERN" {
        let flags = rule.get("flags").and_then(Value::as_str).unwrap_or("");
        let insensitive = match flags {
            "" | "u" | "v" => false,
            "i" | "iu" | "iv" => true,
            _ => bail!("unsupported regular expression flags `{flags}`"),
        };
        if insensitive {
            let value = rule.get("value").and_then(Value::as_str).unwrap_or("");
            let value = format!("(?i){value}");
            *rule = serde_json::json!({ "type": "PATTERN", "value": value });
        }
        return Ok(());
    }
    if kind.starts_with("PREC")
        && let Some(level) = rule.get_mut("value")
    {
        if let Some(name) = level.as_str() {
            *level = ranks.level(name)?.into();
        } else if level.as_i64().is_none_or(|n| i16::try_from(n).is_err()) {
            // Larger numbers stand for named levels from here on.
            bail!("precedence {level} is out of range");
        }
    }
    if let Some(content) = rule.get_mut("content") {
        simplify(content, ranks)?;
    }
    if let Some(members) = rule.get_mut("members").and_then(Value::as_array_mut) {
        for member in members {
            simplify(member, ranks)?;
        }
    }
    Ok(())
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
