//! Lower an evaluated Tree-sitter grammar to flat productions.
//!
//! This follows the preparation steps of `tree-sitter generate`: extract
//! tokens, give repetitions their own hidden rules, substitute inline rules
//! and expand every choice into separate productions. The parser generator
//! then sees the alternatives, precedence levels, fields and aliases that
//! Tree-sitter would see. Helper rules for options or nested sequences would
//! instead add decisions, and so conflicts, that the author never declared.

use super::converter::{FieldSpaceExhausted, imported_token};
use super::{GrammarJs, NAMED_LEVELS, NamedEntry, NamedPrecedences, RESERVED_SETS, Rule as JsRule};
use adze_glr_core::{Level, ProductionPrecedence, RankedEntry, StepPrecedences};
use adze_ir::{
    AliasSequence, Associativity, ConflictDeclaration, ConflictResolution, ExternalToken, FieldId,
    Grammar, LexicalMetadata, PrecedenceKind, ProductionId, Rule, Symbol, SymbolId, Token,
    TokenPattern,
};
use adze_tablegen::lexer_gen::{LEXICAL_PRECEDENCE_STEP, LONGEST_MATCH_PREFIX};
use anyhow::{Context, Result, bail, ensure};
use indexmap::{IndexMap, IndexSet};
use regex_syntax::hir::{Hir, HirKind};
use std::collections::{HashMap, HashSet};

#[cfg(test)]
mod limit_tests;
mod twin_order;

/// Alternatives of one rule after expanding its choices. A method of
/// Objective-C has more than 4,096.
const MAX_PRODUCTIONS: usize = 1 << 16;
/// Inline rules may refer to each other, but only to this depth.
const MAX_INLINE_DEPTH: usize = 32;
/// Children of one production, as in the generated tables.
const MAX_STEPS: usize = u8::MAX as usize;
/// Expressions expanded for the whole grammar, counting every inlined copy.
const MAX_EXPANSIONS: usize = 1 << 20;
/// Bytes of a pattern that can match nothing.
const MAX_NULLABLE_PATTERN: usize = 512;

/// Children copied into new alternatives that count as one expansion.
const COPIES_PER_EXPANSION: usize = 16;

/// One child of a production.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Step {
    symbol: Symbol,
    fields: Vec<FieldId>,
    alias: Option<Alias>,
    precedence: Option<i32>,
    associativity: Option<Associativity>,
    /// The `reserved` set for a word in this place.
    reserved: usize,
}

#[derive(Debug, Clone, PartialEq)]
struct Alias {
    name: String,
    named: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
struct Production {
    steps: Vec<Step>,
    dynamic_precedence: i32,
}

/// Annotations that enclose the expression being expanded.
#[derive(Clone, Default)]
struct Annotations {
    precedence: Option<i32>,
    associativity: Option<Associativity>,
    alias: Option<Alias>,
    fields: Vec<FieldId>,
    dynamic: i32,
    reserved: usize,
}

/// What Tree-sitter's generator needs to see the same grammar.
#[derive(Clone, Debug, Default)]
pub(crate) struct Origin {
    /// The `grammar.json` text that the flat grammar comes from.
    pub(crate) document: String,
    /// The names of patterns inside rules: the generator's and the one here.
    pub(crate) patterns: HashMap<String, String>,
}

/// Flat productions with the precedence of each step.
pub(crate) struct FlatGrammar {
    pub(crate) origin: Origin,
    pub(crate) grammar: Grammar,
    pub(crate) steps: StepPrecedences,
    /// Pairs of tokens that no parser state may offer together. The first one
    /// can end inside the second, which Tree-sitter reads on in that place.
    pub(crate) interrupted: Vec<(SymbolId, SymbolId)>,
    /// Hidden tokens that stand for an extra with parts, each with the token
    /// that begins the extra.
    pub(crate) openings: Vec<(SymbolId, SymbolId)>,
    /// Tokens whose declared pattern also matches nothing at all.
    pub(crate) nullable: Vec<SymbolId>,
}

struct Lowering<'a> {
    source: &'a GrammarJs,
    grammar: Grammar,
    steps: StepPrecedences,
    /// Rules that own productions, including rules added for repetitions.
    rules: HashMap<String, SymbolId>,
    externals: HashMap<String, SymbolId>,
    /// Tokens with a part of a higher priority, and that priority.
    ranked_parts: Vec<(SymbolId, i16)>,
    /// Rules whose whole body is a token used nowhere else.
    lexical: HashMap<String, SymbolId>,
    tokens: HashMap<String, SymbolId>,
    /// Tokens whose declared pattern also matches nothing at all.
    nullable: IndexSet<SymbolId>,
    /// The number right behind each token, for a hidden copy of it.
    copies: IndexMap<SymbolId, SymbolId>,
    /// See [`FlatGrammar::openings`].
    openings: Vec<(SymbolId, SymbolId)>,
    /// The rule that adds an empty node to such a token.
    emptiable: HashMap<SymbolId, SymbolId>,
    /// The token for a NUL character, with the empty rule that replaces it at
    /// the end of the input.
    nul: Option<(SymbolId, SymbolId)>,
    fields: IndexMap<String, FieldId>,
    repeats: HashMap<String, SymbolId>,
    pending: Vec<(SymbolId, JsRule)>,
    aliases: IndexMap<Alias, Symbol>,
    inline: IndexSet<String>,
    next_symbol: usize,
    rule_count: usize,
    expansions: usize,
}

impl std::hash::Hash for Step {
    /// Alternatives rarely differ in their associativity alone, so equality
    /// decides that case.
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.symbol.hash(state);
        self.fields.hash(state);
        self.alias.hash(state);
        self.precedence.hash(state);
        self.reserved.hash(state);
    }
}

impl std::hash::Hash for Alias {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.name.hash(state);
        self.named.hash(state);
    }
}
impl Eq for Alias {}

impl Alias {
    /// The name in an alias sequence. Quotes select a literal, so that it
    /// stays apart from a node kind of the same spelling.
    fn reference(&self) -> String {
        if self.named {
            self.name.clone()
        } else {
            format!("\"{}\"", self.name)
        }
    }
}

/// Convert an evaluated grammar to the generator's representation.
pub(crate) fn lower(source: &GrammarJs, ranks: &NamedPrecedences) -> Result<FlatGrammar> {
    source
        .validate()
        .context("grammar.js source validation failed")?;
    let source = &without_unused_rules(source);
    let start = source
        .rules
        .keys()
        .next()
        .context("a grammar needs at least one rule")?
        .clone();
    let mut lowering = Lowering::new(source);
    lowering.run(&start, ranks)?;
    lowering.steps.orderings = ranks
        .lists()
        .iter()
        .filter(|list| {
            list.iter().all(|entry| match entry {
                NamedEntry::Rule(name) => source.rules.contains_key(name),
                NamedEntry::Level(_) => true,
            })
        })
        .map(|list| {
            list.iter()
                .filter_map(|entry| match entry {
                    NamedEntry::Level(name) => Some(RankedEntry::Named(*name)),
                    // An inline rule or a token has no production of its own.
                    NamedEntry::Rule(name) => {
                        lowering.rules.get(name).copied().map(RankedEntry::Rule)
                    }
                })
                .collect()
        })
        .collect();
    for words in ranks.reserved() {
        let set = words.iter().map(|word| lowering.reserved_word(word));
        let set = set.collect::<Result<_>>()?;
        lowering.steps.reserved.push(set);
    }
    Ok(FlatGrammar {
        origin: Origin {
            document: String::new(),
            patterns: lowering.pattern_names()?,
        },
        interrupted: lowering.interrupted(),
        openings: lowering.openings,
        nullable: lowering.nullable.into_iter().collect(),
        grammar: lowering.grammar,
        steps: lowering.steps,
    })
}

/// Drop the rules that nothing refers to, and every role that names one, as
/// `tree-sitter generate` does. They would otherwise affect which tokens have
/// a name of their own.
fn without_unused_rules(source: &GrammarJs) -> GrammarJs {
    fn visit<'a>(rule: &'a JsRule, pending: &mut Vec<&'a str>) {
        if let JsRule::Symbol { name } = rule {
            pending.push(name);
        }
        for child in children(rule) {
            visit(child, pending);
        }
    }
    let mut pending: Vec<&str> = Vec::new();
    pending.extend(source.rules.keys().next().map(String::as_str));
    pending.extend(source.word.as_deref());
    for extra in &source.extras {
        visit(extra, &mut pending);
    }
    let mut used = IndexSet::new();
    while let Some(name) = pending.pop() {
        if used.insert(name)
            && let Some(body) = source.rules.get(name)
        {
            visit(body, &mut pending);
        }
    }
    let mut result = source.clone();
    result.rules.retain(|name, _| used.contains(name.as_str()));
    let kept = |name: &String| result.rules.contains_key(name);
    result.inline.retain(kept);
    result.supertypes.retain(kept);
    result.conflicts.retain(|group| group.iter().all(kept));
    result
}

/// What a hidden rule repeats, if it is one repetition. It is its own helper.
fn own_repetition<'r>(name: &str, body: &'r JsRule) -> Option<&'r JsRule> {
    match body {
        JsRule::Repeat1 { content } if name.starts_with('_') => Some(content),
        _ => None,
    }
}

impl<'a> Lowering<'a> {
    fn new(source: &'a GrammarJs) -> Self {
        // A hidden rule that is one repetition becomes a rule that refers to
        // itself, and Tree-sitter's `expand_repeats` then doesn't inline it.
        let inlined = |name: &&String| {
            let body = source.rules.get(*name);
            body.is_none_or(|body| own_repetition(name, body).is_none())
        };
        Self {
            source,
            grammar: Grammar::new(source.name.clone()),
            steps: StepPrecedences::default(),
            rules: HashMap::new(),
            externals: HashMap::new(),
            ranked_parts: Vec::new(),
            lexical: HashMap::new(),
            tokens: HashMap::new(),
            nullable: IndexSet::new(),
            copies: IndexMap::new(),
            openings: Vec::new(),
            emptiable: HashMap::new(),
            nul: None,
            fields: IndexMap::new(),
            repeats: HashMap::new(),
            pending: Vec::new(),
            aliases: IndexMap::new(),
            inline: source.inline.iter().filter(inlined).cloned().collect(),
            next_symbol: 1,
            rule_count: 0,
            expansions: 0,
        }
    }
}

impl Lowering<'_> {
    fn run(&mut self, start: &str, ranks: &NamedPrecedences) -> Result<()> {
        let mut uses = HashMap::new();
        for body in self.source.rules.values() {
            count_tokens(body, &mut uses)?;
        }
        for (name, body) in &self.source.rules {
            if is_never(body) {
                ensure!(name != start, "start rule '{name}' matches nothing");
                continue;
            }
            // A hidden name says nothing about fixed text, so Tree-sitter keeps
            // the text as an anonymous node below the rule. An alias of the
            // rule shows it.
            let sole_token = name != start
                && is_token(body)
                && !(name.starts_with('_') && is_literal(body))
                && uses.get(&token_key(body)?).copied() == Some(1);
            if sole_token {
                ensure!(
                    !self.inline.contains(name),
                    "cannot inline '{name}' because it is a token"
                );
                continue;
            }
            if self.inline.contains(name) {
                ensure!(name != start, "cannot inline start rule '{name}'");
                continue;
            }
            let id = self.symbol()?;
            self.rules.insert(name.clone(), id);
            self.grammar.rule_names.insert(id, name.clone());
        }
        // The parser prefers the lower symbol when two parse stacks lex the
        // same text differently. Literals therefore come first, so that a
        // keyword is not read as an identifier. Every other token follows in
        // the order of its first use, because Tree-sitter gives a tie between
        // two patterns to the earlier one. C relies on that to read `#include`
        // as itself and not as any directive.
        for literal in [true, false] {
            let rules = self.source.rules.iter();
            for (name, body) in rules.filter(|(_, body)| !is_never(body)) {
                if self.rules.contains_key(name) || self.inline.contains(name) {
                    self.parts(body, literal)
                        .with_context(|| format!("in rule '{name}'"))?;
                } else if literal == is_literal(body) {
                    let id = if is_token(body) {
                        self.token(body, Some(name))?
                    } else {
                        let content = Box::new(body.clone());
                        self.token(&JsRule::Token { content }, Some(name))?
                    };
                    self.lexical.insert(name.clone(), id);
                }
            }
        }

        for (index, external) in self.source.externals.iter().enumerate() {
            let name = &external.name;
            ensure!(
                !self.rules.contains_key(name) && !self.inline.contains(name),
                "external token '{name}' is also a rule with parts. Only a token rule can stand in for it"
            );
            // The scanner and the lexer can offer the same token. The scanner
            // goes first, and the lexer covers what it declines.
            // An unnamed one is listed by its text or its pattern. The text of
            // another token can be equal to the name of this one.
            let is_unnamed = ranks.is_unnamed_external(index);
            let value = || name.clone();
            let text = token_key(&JsRule::String { value: value() })?;
            let pattern = token_key(&JsRule::Pattern { value: value() })?;
            let unnamed = || self.tokens.get(&text).or_else(|| self.tokens.get(&pattern));
            let internal = if is_unnamed {
                unnamed()
            } else {
                self.lexical.get(name)
            };
            let internal = internal.copied();
            let mut skipped = self.source.extras.iter().filter(|extra| {
                is_unnamed
                    && is_text(extra)
                    && token_key(extra).is_ok_and(|key| key == text || key == pattern)
            });
            let id = match (internal, skipped.next()) {
                (Some(id), _) => id,
                // The scanner can also offer what the parser skips.
                (None, Some(extra)) => {
                    let id = self.token(extra, None).context("invalid extra")?;
                    if let Some(token) = self.grammar.tokens.get_mut(&id)
                        && let TokenPattern::String(text) = &token.pattern
                    {
                        token.name = super::hidden_pattern_token_name(text);
                    }
                    id
                }
                (None, None) => self.symbol()?,
            };
            // Rules refer to the named one of two with equal names.
            if !(is_unnamed && self.externals.contains_key(name)) {
                self.externals.insert(name.clone(), id);
            }
            self.grammar.externals.push(ExternalToken {
                name: name.clone(),
                symbol_id: id,
            });
        }

        let start_id = *self.rules.get(start).context("missing start rule")?;
        self.grammar.set_start_symbol(start_id);
        for (name, body) in &self.source.rules {
            if let Some(&id) = self.rules.get(name) {
                self.define(id, name, body)?;
            }
        }
        while let Some((id, body)) = self.pending.pop() {
            let name = self.grammar.rule_names.get(&id).cloned();
            self.repeat_productions(id, &name.unwrap_or_default(), &body)?;
        }
        self.order_repeats()?;
        self.order_tokens()?;
        self.order_twins();
        self.declare_alias_kinds()?;
        self.roles()?;
        self.grammar.fields = self.fields.drain(..).map(|(name, id)| (id, name)).collect();
        self.grammar.refresh_production_ids()?;
        Ok(())
    }

    fn symbol(&mut self) -> Result<SymbolId> {
        let id = u16::try_from(self.next_symbol)
            .map_err(|_| adze_ir::GrammarError::SymbolSpaceExhausted)
            .with_context(|| {
                format!(
                    "grammar '{}' needs {} symbols, maximum {} (SymbolId 0 is reserved for EOF)",
                    self.source.name,
                    self.next_symbol,
                    u16::MAX
                )
            })?;
        self.next_symbol += 1;
        Ok(SymbolId(id))
    }

    /// A part of a token can rank above the token as a whole. That matters
    /// where a token of a rank in between ends inside it: Tree-sitter goes on,
    /// and Adze's lexer stops there. List these pairs.
    fn interrupted(&self) -> Vec<(SymbolId, SymbolId)> {
        if self.ranked_parts.is_empty() {
            return Vec::new();
        }
        let band = |id| {
            let priority = self.grammar.lexical_metadata_for(id).lexical_priority;
            priority.div_euclid(LEXICAL_PRECEDENCE_STEP)
        };
        let between = |other: SymbolId, whole: SymbolId| {
            let mut parts = self.ranked_parts.iter();
            parts.any(|&(id, above)| {
                let above = above.div_euclid(LEXICAL_PRECEDENCE_STEP);
                id == whole && band(other) > band(whole) && band(other) <= above
            })
        };
        adze_tablegen::lexer_gen::lexical_interference(&self.grammar)
            .into_iter()
            .filter(|&(other, whole)| between(other, whole))
            .collect()
    }

    fn token(&mut self, body: &JsRule, name: Option<&str>) -> Result<SymbolId> {
        let key = token_key(body)?;
        if let Some(&id) = self.tokens.get(&key) {
            return Ok(id);
        }
        let label = name.map_or_else(|| "token".to_owned(), |name| format!("token '{name}'"));
        let (pattern, mut metadata, above) = imported_token(body)
            .with_context(|| format!("{label} cannot be expressed as one automaton"))?;
        let (pattern, nullable) = consuming(pattern).with_context(|| label.clone())?;
        let pattern = if metadata.immediate {
            pattern
        } else {
            self.absorb_blank_lines(pattern)
        };
        let literal = matches!(pattern, TokenPattern::String(_));
        // Tree-sitter settles a tie between two matches of the same length in
        // this order: an immediate literal, a literal, an immediate pattern
        // and then every other pattern.
        metadata.lexical_priority += 2 * i16::from(literal) + i16::from(metadata.immediate);
        // Where the text begins with space, Tree-sitter returns the empty token
        // in front of it.
        metadata.immediate |= nullable;
        let (display, pattern) = match (name, pattern) {
            // The node kinds of a regex are named and those of a literal are
            // anonymous. Keep a declared literal such as `true` named.
            (Some(name), TokenPattern::String(text)) => (
                name.to_owned(),
                TokenPattern::Regex(format!("{LONGEST_MATCH_PREFIX}{}", regex::escape(&text))),
            ),
            (Some(name), pattern) => (name.to_owned(), pattern),
            // An unquoted leading underscore would hide the literal.
            (None, TokenPattern::String(text)) if text.starts_with('_') => {
                (format!("\"{text}\""), TokenPattern::String(text))
            }
            (None, TokenPattern::String(text)) => (text.clone(), TokenPattern::String(text)),
            (None, TokenPattern::Regex(text)) => (
                super::hidden_pattern_token_name(&text),
                TokenPattern::Regex(text),
            ),
        };
        if let Some(mut source) =
            adze_tablegen::lexer_gen::unsupported_pattern(name.unwrap_or("token"), &pattern)
        {
            // Report the pattern as the author wrote it.
            if let JsRule::Pattern { value } = body {
                source.pattern.clone_from(value);
            } else if let Some(text) = source.pattern.strip_prefix(LONGEST_MATCH_PREFIX) {
                source.pattern = text.to_owned();
            }
            bail!(adze_tablegen::TableGenError::UnsupportedLexerPattern {
                grammar: self.source.name.clone(),
                source,
            });
        }
        let id = self.symbol()?;
        if metadata != LexicalMetadata::default() {
            self.grammar.set_lexical_metadata(id, metadata);
        }
        if let Some(above) = above {
            self.ranked_parts.push((id, above));
        }
        self.grammar.tokens.insert(
            id,
            Token {
                name: display,
                pattern,
                fragile: false,
            },
        );
        self.tokens.insert(key, id);
        // Of two equal matches the token declared first wins, and
        // `structured_extra` can need a copy that ranks like this one.
        let named = |extra: &JsRule| matches!(extra, JsRule::Symbol { .. });
        if self.source.extras.iter().any(named) {
            let copy = self.symbol()?;
            self.copies.insert(id, copy);
        }
        if nullable {
            self.nullable.insert(id);
        }
        if matches!(body, JsRule::String { value } if value == "\0") {
            self.nul = Some((id, self.symbol()?));
        }
        Ok(id)
    }

    /// Tree-sitter skips whitespace inside the automaton of the next token. A
    /// token that can start with whitespace, such as the newline that ends a
    /// Go statement, therefore also takes the same characters before it.
    fn absorb_blank_lines(&self, pattern: TokenPattern) -> TokenPattern {
        let TokenPattern::Regex(text) = &pattern else {
            return pattern;
        };
        let expression = text.strip_prefix(LONGEST_MATCH_PREFIX).unwrap_or(text);
        // An extra may skip more than whitespace, such as C's `\s|\\\r?\n`.
        let skips_whitespace = self.source.extras.iter().any(|extra| {
            matches!(extra, JsRule::Pattern { value }
                if regex::Regex::new(&format!("^(?:{value})$"))
                    .is_ok_and(|extra| extra.is_match("\n") && extra.is_match(" ")))
        });
        let Ok(token) = regex::Regex::new(&format!("^(?:{expression})$")) else {
            return pattern;
        };
        if !skips_whitespace || expression == r"([\t-\r ])" {
            return pattern;
        }
        // A line break can also begin with its carriage return.
        let blanks: String = [("\n", "\\n"), ("\r", "\\r"), ("\t", "\\t"), (" ", " ")]
            .iter()
            .filter(|(blank, _)| token.is_match(blank) || token.is_match(&format!("{blank}\n")))
            .map(|(_, escaped)| *escaped)
            .collect();
        if blanks.is_empty() {
            return pattern;
        }
        TokenPattern::Regex(format!("{LONGEST_MATCH_PREFIX}[{blanks}]*(?:{expression})"))
    }

    /// Tree-sitter numbers the patterns inside each rule. A pattern keeps the
    /// name that it gets at its first place.
    fn pattern_names(&self) -> Result<HashMap<String, String>> {
        let mut names = HashMap::new();
        let mut seen = IndexSet::new();
        for (name, body) in &self.source.rules {
            let mut number = 0;
            let mut open = vec![body];
            while let Some(rule) = open.pop() {
                if !is_token(rule) {
                    open.extend(children(rule).iter().rev());
                    continue;
                }
                let key = token_key(rule)?;
                let is_text = match rule {
                    JsRule::Token { content } | JsRule::ImmediateToken { content } => {
                        matches!(**content, JsRule::String { .. })
                    }
                    rule => matches!(rule, JsRule::String { .. }),
                };
                let token = (self.tokens.get(&key)).and_then(|id| self.grammar.tokens.get(id));
                if seen.insert(key) && !is_text {
                    number += 1;
                    if let Some(token) = token {
                        names.insert(format!("{name}_token{number}"), token.name.clone());
                    }
                }
            }
        }
        Ok(names)
    }

    /// Register the tokens written inside `rule`, either its literals or the
    /// rest.
    fn parts(&mut self, rule: &JsRule, literal: bool) -> Result<()> {
        if is_token(rule) {
            let empty = matches!(rule, JsRule::String { value } if value.is_empty());
            if is_literal(rule) == literal && !empty {
                self.token(rule, None)?;
            }
            return Ok(());
        }
        for child in children(rule) {
            self.parts(child, literal)?;
        }
        Ok(())
    }

    fn define(&mut self, id: SymbolId, name: &str, body: &JsRule) -> Result<()> {
        // A visible repetition needs a hidden helper, or each element would
        // nest another node of this kind.
        if let Some(content) = own_repetition(name, body) {
            return self.repeat_productions(id, name, content);
        }
        let productions = self.expand(body, name)?;
        self.emit(id, name, productions)
    }

    fn repeat_productions(&mut self, id: SymbolId, name: &str, content: &JsRule) -> Result<()> {
        let elements = self.expand(content, name)?;
        self.steps.repetitions.insert(id);
        let mut productions = Vec::with_capacity(elements.len() * 2);
        for element in elements {
            ensure!(
                !element.steps.is_empty(),
                "rule '{name}' repeats an expression that can be empty"
            );
            let mut longer = element.clone();
            let first = Step {
                symbol: Symbol::NonTerminal(id),
                fields: Vec::new(),
                alias: None,
                precedence: None,
                associativity: None,
                reserved: 0,
            };
            longer.steps.insert(0, first);
            productions.push(element);
            productions.push(longer);
        }
        self.emit(id, name, productions)
    }

    fn emit(&mut self, id: SymbolId, name: &str, productions: Vec<Production>) -> Result<()> {
        for production in productions {
            let Production {
                steps,
                dynamic_precedence,
            } = production;
            let number = |value: i32| {
                i16::try_from(value)
                    .with_context(|| format!("precedence {value} in rule '{name}' is out of range"))
            };
            let level = |value: Option<i32>| -> Result<Level> {
                Ok(match value {
                    None => Level::Unranked,
                    Some(value) => match value.checked_sub(NAMED_LEVELS).map(u16::try_from) {
                        Some(Ok(name)) => Level::Named(name),
                        _ => Level::Number(number(value)?),
                    },
                })
            };
            let declared = ProductionPrecedence {
                steps: steps
                    .iter()
                    .map(|step| Ok((level(step.precedence)?, step.associativity)))
                    .collect::<Result<_>>()?,
                dynamic: number(dynamic_precedence)?,
            };
            // The automaton uses the steps. The rule keeps the score that the
            // generated module carries, or else the level of the production.
            let (whole, associativity) = declared.steps.last().copied().unwrap_or_default();
            let precedence = match whole {
                _ if declared.dynamic != 0 => PrecedenceKind::Dynamic(declared.dynamic),
                Level::Number(level) => PrecedenceKind::Static(level),
                Level::Unranked | Level::Named(_) => PrecedenceKind::Static(0),
            };
            // Every rule has its own metadata record here, so both ID ranges
            // run out at the same rule.
            let production_id = u16::try_from(self.rule_count)
                .map(ProductionId)
                .map_err(|_| adze_ir::GrammarError::RuleSpaceExhausted)
                .with_context(|| {
                    format!(
                        "grammar '{}' needs {} productions, maximum {}",
                        self.source.name,
                        self.rule_count + 1,
                        usize::from(u16::MAX) + 1
                    )
                })?;
            self.rule_count += 1;
            self.steps.productions.insert(production_id, declared);
            for (position, step) in steps.iter().enumerate() {
                if step.reserved != 0 {
                    let place = (production_id, position);
                    self.steps.reserved_steps.insert(place, step.reserved);
                }
            }
            if steps.iter().any(|step| step.alias.is_some()) {
                let aliases: Vec<_> = steps
                    .iter()
                    .map(|step| step.alias.as_ref().map(Alias::reference))
                    .collect();
                self.grammar.max_alias_sequence_length =
                    self.grammar.max_alias_sequence_length.max(aliases.len());
                self.grammar
                    .alias_sequences
                    .insert(production_id, AliasSequence { aliases });
                for step in &steps {
                    if let Some(alias) = &step.alias {
                        self.aliases
                            .entry(alias.clone())
                            .or_insert_with(|| step.symbol.clone());
                    }
                }
            }
            let fields = steps
                .iter()
                .enumerate()
                .flat_map(|(position, step)| {
                    step.fields.iter().map(move |field| (*field, position))
                })
                .collect();
            self.grammar.add_rule(Rule {
                lhs: id,
                rhs: steps.into_iter().map(|step| step.symbol).collect(),
                precedence: Some(precedence),
                associativity,
                fields,
                production_id,
            });
        }
        Ok(())
    }

    fn expand(&mut self, body: &JsRule, owner: &str) -> Result<Vec<Production>> {
        let productions = self.flatten(body, &Annotations::default(), true, owner, 0)?;
        let unique: IndexSet<Production> = productions.into_iter().collect();
        Ok(unique.into_iter().collect())
    }

    fn charge(&mut self, expansions: usize, owner: &str) -> Result<()> {
        self.expansions = self.expansions.saturating_add(expansions);
        ensure!(
            self.expansions <= MAX_EXPANSIONS,
            "rule '{owner}' takes the grammar past {MAX_EXPANSIONS} expanded expressions"
        );
        Ok(())
    }

    /// Expand `rule` into its alternatives. `at_end` records whether nothing
    /// follows it in the enclosing production.
    fn flatten(
        &mut self,
        rule: &JsRule,
        context: &Annotations,
        at_end: bool,
        owner: &str,
        inlined: usize,
    ) -> Result<Vec<Production>> {
        self.charge(1, owner)?;
        if let Some((set, content)) = reserved_set(rule) {
            let mut inner = context.clone();
            inner.reserved = set;
            return self.flatten(content, &inner, at_end, owner, inlined);
        }
        match rule {
            JsRule::Blank => Ok(vec![Production::default()]),
            JsRule::Choice { members } => {
                let mut all = Vec::new();
                for member in members {
                    all.extend(self.flatten(member, context, at_end, owner, inlined)?);
                    check_productions(all.len(), owner)?;
                }
                Ok(all)
            }
            JsRule::Optional { value } => {
                let mut all = self.flatten(value, context, at_end, owner, inlined)?;
                all.push(Production::default());
                Ok(all)
            }
            JsRule::Seq { members } => {
                let mut all = vec![Production::default()];
                for (index, member) in members.iter().enumerate() {
                    let last = at_end && index + 1 == members.len();
                    let next = self.flatten(member, context, last, owner, inlined)?;
                    check_productions(all.len().saturating_mul(next.len()), owner)?;
                    let longest = |list: &[Production]| {
                        list.iter().map(|one| one.steps.len()).max().unwrap_or(0)
                    };
                    let children = longest(&all) + longest(&next);
                    ensure!(
                        children <= MAX_STEPS,
                        "an alternative of rule '{owner}' has more than {MAX_STEPS} children"
                    );
                    // Both factors are small after the checks above.
                    let copies = all.len() * next.len() * children;
                    self.charge(copies / COPIES_PER_EXPANSION, owner)?;
                    all = all
                        .iter()
                        .flat_map(|left| next.iter().map(|right| join(left, right)))
                        .collect();
                }
                Ok(all)
            }
            JsRule::Repeat { content } => {
                let symbol = self.repeat(content, owner)?;
                let mut all = vec![single(symbol, context)];
                all.push(Production::default());
                Ok(all)
            }
            JsRule::Repeat1 { content } => {
                let symbol = self.repeat(content, owner)?;
                Ok(vec![single(symbol, context)])
            }
            JsRule::Prec { .. }
            | JsRule::PrecLeft { .. }
            | JsRule::PrecRight { .. }
            | JsRule::PrecDynamic { .. }
            | JsRule::Alias { .. }
            | JsRule::Field { .. } => {
                let (own, content) = self.annotations(rule)?;
                let mut inner = context.clone();
                inner.precedence = own.precedence.or(inner.precedence);
                inner.associativity = own.associativity.or(inner.associativity);
                inner.alias = own.alias.or(inner.alias);
                if !own.fields.is_empty() {
                    inner.fields = own.fields;
                }
                let mut all = self.flatten(content, &inner, at_end, owner, inlined)?;
                for production in &mut all {
                    // The outer of two equal magnitudes counts.
                    if own.dynamic.unsigned_abs() >= production.dynamic_precedence.unsigned_abs() {
                        production.dynamic_precedence = own.dynamic;
                    }
                    // The level of a production is that of its last child. A
                    // level that ends before the production does must not
                    // carry past its own last child.
                    if !at_end && let Some(last) = production.steps.last_mut() {
                        last.precedence = context.precedence;
                        last.associativity = context.associativity;
                    }
                }
                Ok(all)
            }
            // `choice()` matches nothing, so no alternative can hold the rule.
            JsRule::Symbol { name } if self.source.rules.get(name).is_some_and(is_never) => {
                Ok(Vec::new())
            }
            JsRule::Symbol { name } if self.inline.contains(name) => {
                ensure!(
                    inlined < MAX_INLINE_DEPTH,
                    "inline rule '{name}' refers to itself or nests more than {MAX_INLINE_DEPTH} levels"
                );
                let body = self
                    .source
                    .rules
                    .get(name)
                    .with_context(|| format!("missing inline rule '{name}'"))?;
                // The reference replaces the names inside an inline rule, and
                // supplies the level that its last child lacks.
                let mut all =
                    self.flatten(body, &Annotations::default(), true, owner, inlined + 1)?;
                for production in &mut all {
                    for step in &mut production.steps {
                        if context.alias.is_some() {
                            step.alias.clone_from(&context.alias);
                        }
                        if !context.fields.is_empty() {
                            step.fields.clone_from(&context.fields);
                        }
                    }
                    if let Some(last) = production.steps.last_mut() {
                        last.precedence = last.precedence.or(context.precedence);
                        last.associativity = last.associativity.or(context.associativity);
                    }
                }
                Ok(all)
            }
            JsRule::Symbol { name } => {
                let symbol = if let Some(&id) = self.rules.get(name) {
                    Symbol::NonTerminal(id)
                } else if let Some(&id) = self.lexical.get(name) {
                    Symbol::Terminal(id)
                } else if let Some(&id) = self.externals.get(name) {
                    Symbol::External(id)
                } else {
                    bail!("Symbol '{name}' referenced in '{owner}' not found");
                };
                self.token_or_nothing(symbol, Some(name), context)
            }
            JsRule::String { value } if value.is_empty() => Ok(vec![Production::default()]),
            JsRule::String { .. }
            | JsRule::Pattern { .. }
            | JsRule::Token { .. }
            | JsRule::ImmediateToken { .. } => {
                let id = self
                    .token(rule, None)
                    .with_context(|| format!("in rule '{owner}'"))?;
                self.token_or_nothing(Symbol::Terminal(id), None, context)
            }
        }
    }

    /// The generated lexer returns no empty tokens, so the grammar allows for
    /// their absence. A token with a kind of its own leaves an empty node.
    fn token_or_nothing(
        &mut self,
        symbol: Symbol,
        name: Option<&str>,
        context: &Annotations,
    ) -> Result<Vec<Production>> {
        let id = match symbol {
            Symbol::Terminal(id) if self.nullable.contains(&id) => id,
            Symbol::Terminal(id) if self.nul.is_some_and(|(token, _)| token == id) => {
                return self.nul_or_end(symbol, name, context);
            }
            _ => return Ok(vec![single(symbol, context)]),
        };
        let name = name.filter(|name| !name.starts_with('_'));
        if name.is_none() && context.alias.is_none() {
            return Ok(vec![single(symbol, context), Production::default()]);
        }
        let rule = match self.emptiable.get(&id) {
            Some(&rule) => rule,
            None => {
                let rule = self.symbol()?;
                self.emptiable.insert(id, rule);
                // The rule takes the name, and hides the token inside it.
                if let Some(token) = self.grammar.tokens.get_mut(&id) {
                    token.name = format!("_text_{}", rule.0);
                }
                let name = name.map_or_else(|| format!("_node_{}", rule.0), str::to_owned);
                self.grammar.rule_names.insert(rule, name.clone());
                let text = single(symbol, &Annotations::default());
                self.emit(rule, &name, vec![text, Production::default()])?;
                rule
            }
        };
        Ok(vec![single(Symbol::NonTerminal(rule), context)])
    }

    /// Tree-sitter's lexer reads a NUL character at the end of the input too.
    /// Go and Groovy end the last statement of a file this way.
    fn nul_or_end(
        &mut self,
        symbol: Symbol,
        name: Option<&str>,
        context: &Annotations,
    ) -> Result<Vec<Production>> {
        let Some((_, end)) = self.nul else {
            return Ok(vec![single(symbol, context)]);
        };
        if self.steps.ends.insert(end) {
            let rule = self.free_name("_end")?;
            self.grammar.rule_names.insert(end, rule.clone());
            self.emit(end, &rule, vec![Production::default()])?;
        }
        let mut at_end = context.clone();
        // The same node as for the character, which only a hidden name lacks.
        if at_end.alias.is_none() && name.is_none_or(|name| !name.starts_with('_')) {
            at_end.alias = Some(Alias {
                name: name.unwrap_or("\0").to_owned(),
                named: name.is_some(),
            });
        }
        let end = single(Symbol::NonTerminal(end), &at_end);
        Ok(vec![single(symbol, context), end])
    }

    /// Read the annotations written directly around one expression. They form
    /// one record in Tree-sitter, where an outer value replaces an inner one.
    fn annotations<'r>(&mut self, mut rule: &'r JsRule) -> Result<(Annotations, &'r JsRule)> {
        let mut found = Annotations::default();
        let mut dynamic = None;
        loop {
            let side = match rule {
                JsRule::PrecLeft { .. } => Some(Associativity::Left),
                JsRule::PrecRight { .. } => Some(Associativity::Right),
                _ => None,
            };
            rule = match rule {
                _ if reserved_set(rule).is_some() => break,
                JsRule::Prec { value, content }
                | JsRule::PrecLeft { value, content }
                | JsRule::PrecRight { value, content } => {
                    found.precedence = found.precedence.or(Some(*value));
                    found.associativity = found.associativity.or(side);
                    content
                }
                JsRule::PrecDynamic { value, content } => {
                    dynamic = dynamic.or(Some(*value));
                    content
                }
                JsRule::Alias {
                    content,
                    value,
                    named,
                } => {
                    found.alias.get_or_insert_with(|| Alias {
                        name: value.clone(),
                        named: *named,
                    });
                    content
                }
                JsRule::Field { name, content } => {
                    if found.fields.is_empty() {
                        found.fields.push(self.field(name)?);
                    }
                    content
                }
                _ => break,
            };
        }
        found.dynamic = dynamic.unwrap_or(0);
        Ok((found, rule))
    }

    /// The token of a word in a `reserved` set.
    fn reserved_word(&self, word: &JsRule) -> Result<SymbolId> {
        let known = match word {
            JsRule::Symbol { name } => {
                (self.lexical.get(name)).or_else(|| self.externals.get(name))
            }
            word => self.tokens.get(&token_key(word)?),
        };
        let name = || format!("reserved word {word:?} must be a token of the grammar");
        known.copied().with_context(name)
    }

    fn free_name(&self, base: &str) -> Result<String> {
        (1..)
            .map(|index| format!("{base}{index}"))
            .find(|name| {
                !self.source.rules.contains_key(name)
                    && !self.grammar.rule_names.values().any(|used| used == name)
            })
            .context("no free name for a helper rule")
    }

    /// Record the order of `extract_tokens`.
    fn order_tokens(&mut self) -> Result<()> {
        fn visit(
            rule: &JsRule,
            tokens: &HashMap<String, SymbolId>,
            found: &mut IndexSet<SymbolId>,
        ) -> Result<()> {
            if is_token(rule) {
                found.extend(tokens.get(&token_key(rule)?));
                return Ok(());
            }
            children(rule)
                .iter()
                .try_for_each(|child| visit(child, tokens, found))
        }
        let mut inner = IndexSet::new();
        for (name, body) in &self.source.rules {
            match self.lexical.get(name) {
                Some(&token) => {
                    inner.insert(token);
                }
                None => visit(body, &self.tokens, &mut inner)?,
            }
        }
        let external = self.grammar.externals.iter();
        let external = external.map(|external| external.symbol_id);
        let scanned = external.filter(|id| !inner.contains(id));
        self.steps.tokens = scanned.chain(inner.iter().copied()).collect();
        Ok(())
    }

    /// Put the helpers of repetitions behind the other rules, in the order of
    /// `expand_repeats`: by their first place in the grammar, and an inner one
    /// before the outer one. Tree-sitter breaks ties between readings by it.
    fn order_repeats(&mut self) -> Result<()> {
        fn visit(rule: &JsRule, found: &mut IndexSet<String>) -> Result<()> {
            if is_token(rule) {
                return Ok(());
            }
            for child in children(rule) {
                visit(child, found)?;
            }
            if let JsRule::Repeat { content } | JsRule::Repeat1 { content } = rule {
                found.insert(token_key(content)?);
            }
            Ok(())
        }
        let mut found = IndexSet::new();
        for (name, body) in &self.source.rules {
            visit(own_repetition(name, body).unwrap_or(body), &mut found)?;
        }
        let places = found.iter().enumerate();
        let places: HashMap<SymbolId, usize> = places
            .filter_map(|(place, key)| Some((*self.repeats.get(key)?, place)))
            .collect();
        // The sort is stable, so the declared rules keep their order.
        self.grammar
            .rules
            .sort_by_cached_key(|id, _| places.get(id).copied());
        Ok(())
    }

    fn repeat(&mut self, content: &JsRule, owner: &str) -> Result<Symbol> {
        let key = token_key(content)?;
        if let Some(&id) = self.repeats.get(&key) {
            return Ok(Symbol::NonTerminal(id));
        }
        let id = self.symbol()?;
        let base = format!("_{}_repeat", owner.trim_start_matches('_'));
        let name = self.free_name(&base)?;
        self.grammar.rule_names.insert(id, name);
        self.repeats.insert(key, id);
        self.pending.push((id, content.clone()));
        Ok(Symbol::NonTerminal(id))
    }

    fn field(&mut self, name: &str) -> Result<FieldId> {
        if let Some(&id) = self.fields.get(name) {
            return Ok(id);
        }
        let id =
            u16::try_from(self.fields.len())
                .map(FieldId)
                .map_err(|_| FieldSpaceExhausted {
                    grammar: self.source.name.clone(),
                    requested: self.fields.len() + 1,
                    maximum: usize::from(u16::MAX) + 1,
                })?;
        self.fields.insert(name.to_owned(), id);
        Ok(id)
    }

    /// An alias may introduce a node kind that nothing produces. The parse
    /// table still needs a symbol for it, so give a named kind an unreachable
    /// rule and an anonymous one a literal that no rule uses.
    fn declare_alias_kinds(&mut self) -> Result<()> {
        for (alias, symbol) in std::mem::take(&mut self.aliases) {
            let literal = |token: &Token| matches!(token.pattern, TokenPattern::String(_));
            let mut tokens = self.grammar.tokens.values();
            let reference = alias.reference();
            let declared = if alias.named {
                tokens.any(|token| token.name == alias.name && !literal(token))
                    || self
                        .grammar
                        .rule_names
                        .values()
                        .any(|name| *name == alias.name)
                    || self.externals.contains_key(&alias.name)
            } else {
                tokens.any(|token| {
                    literal(token) && (token.name == alias.name || token.name == reference)
                })
            };
            if declared {
                continue;
            }
            let id = self.symbol()?;
            if !alias.named {
                // A declared token with this text is a named node, so it
                // cannot stand in.
                let hidden = alias.name.starts_with('_');
                let token = Token {
                    name: if hidden {
                        reference
                    } else {
                        alias.name.clone()
                    },
                    pattern: TokenPattern::String(alias.name),
                    fragile: false,
                };
                self.grammar.tokens.insert(id, token);
                continue;
            }
            self.grammar.rule_names.insert(id, alias.name.clone());
            let step = Step {
                symbol,
                fields: Vec::new(),
                alias: None,
                precedence: None,
                associativity: None,
                reserved: 0,
            };
            let production = Production {
                steps: vec![step],
                dynamic_precedence: 0,
            };
            self.emit(id, &alias.name, vec![production])?;
        }
        Ok(())
    }

    /// Skip an extra that has parts, such as Rust's comments. The parser
    /// recognizes one by its first token, and then parses `extra` from there.
    fn structured_extra(&mut self, extra: SymbolId) -> Result<()> {
        let mut inside = IndexSet::from([extra]);
        let mut openings = IndexSet::new();
        let mut next = 0;
        while let Some(&rule) = inside.get_index(next) {
            next += 1;
            for alternative in self.grammar.rules.get(&rule).into_iter().flatten() {
                match alternative.rhs.first() {
                    Some(Symbol::NonTerminal(first)) => {
                        inside.insert(*first);
                    }
                    Some(Symbol::Terminal(id) | Symbol::External(id)) => {
                        openings.insert(*id);
                    }
                    _ => bail!("it must begin with a token"),
                }
            }
        }
        for opening in openings {
            let scanned = self
                .grammar
                .externals
                .iter()
                .any(|e| e.symbol_id == opening);
            let id = if scanned {
                opening
            } else {
                // Inside the extra this token is an ordinary child, so a
                // hidden copy of it stands for the whole extra.
                let mut token = self
                    .grammar
                    .tokens
                    .get(&opening)
                    .cloned()
                    .context("it must begin with a token")?;
                let metadata = self.grammar.lexical_metadata_for(opening);
                let id = match self.copies.shift_remove(&opening) {
                    Some(id) => id,
                    None => self.symbol()?,
                };
                self.openings.push((id, opening));
                token.name = format!("_extra_{}", id.0);
                self.grammar.tokens.insert(id, token);
                self.grammar.set_lexical_metadata(id, metadata);
                id
            };
            self.steps.structured_extras.push((id, extra));
            self.grammar.extras.push(id);
        }
        Ok(())
    }

    fn roles(&mut self) -> Result<()> {
        if let Some(word) = &self.source.word {
            let id = self.lexical.get(word).copied().with_context(|| {
                format!("word rule '{word}' must be a token that no other rule repeats")
            })?;
            self.grammar.word_token = Some(id);
        }
        let separator = || LexicalMetadata {
            immediate: false,
            lexical_priority: adze_ir::SEPARATOR_PRIORITY,
        };
        let required: HashSet<SymbolId> = self
            .grammar
            .all_rules()
            .flat_map(|rule| &rule.rhs)
            .filter_map(|child| match child {
                Symbol::Terminal(id) => Some(*id),
                _ => None,
            })
            .collect();
        for extra in &self.source.extras {
            // With an alias it is white space, even if a rule also uses the
            // same token.
            if let JsRule::Alias { content, .. } = extra
                && is_text(content)
            {
                let known = self.grammar.tokens.len();
                let mut id = self.token(content, None).context("invalid extra")?;
                let mut token =
                    (self.grammar.tokens.get(&id).cloned()).context("an extra must be a token")?;
                if self.grammar.tokens.len() == known {
                    id = self.symbol()?;
                }
                if let TokenPattern::String(text) = &token.pattern {
                    token.name = super::hidden_pattern_token_name(text);
                }
                self.grammar.tokens.insert(id, token);
                self.grammar.set_lexical_metadata(id, separator());
                self.grammar.extras.push(id);
                continue;
            }
            if let JsRule::Symbol { name } = extra
                && let Some(&rule) = self.rules.get(name)
            {
                self.structured_extra(rule)
                    .with_context(|| format!("invalid extra '{name}'"))?;
                continue;
            }
            let mut id = match extra {
                JsRule::Symbol { name } => self
                    .lexical
                    .get(name)
                    .or_else(|| self.externals.get(name))
                    .copied()
                    .with_context(|| format!("extra '{name}' must be a token"))?,
                body if is_text(body) => {
                    let known = self.grammar.tokens.len();
                    let id = if is_token(body) {
                        self.token(body, None)
                    } else {
                        let content = Box::new(body.clone());
                        self.token(&JsRule::Token { content }, None)
                    }
                    .context("invalid extra")?;
                    // An extra without a name is skipped like whitespace. It
                    // is only a node where a rule uses the same token.
                    if self.grammar.tokens.len() > known
                        && let Some(token) = self.grammar.tokens.get_mut(&id)
                        && let TokenPattern::String(text) = &token.pattern
                    {
                        token.name = super::hidden_pattern_token_name(text);
                    }
                    let scanned = |id| self.grammar.externals.iter().any(|e| e.symbol_id == id);
                    if !required.contains(&id) && !scanned(id) {
                        self.grammar.set_lexical_metadata(id, separator());
                    }
                    id
                }
                _ => bail!("an extra must be a token or the name of one"),
            };
            // The parser skips every extra. A token that a rule also requires
            // therefore gets a second symbol to skip. The lexer prefers the
            // first one, which it only offers where the rule can take it. A
            // token of the scanner has one symbol, and each state decides.
            if required.contains(&id)
                && !self.grammar.externals.iter().any(|e| e.symbol_id == id)
                && let Some(token) = self.grammar.tokens.get(&id).cloned()
            {
                // It stays a token, so a scanner is asked again after it.
                let metadata = self.grammar.lexical_metadata_for(id);
                id = self.symbol()?;
                self.grammar.tokens.insert(id, token);
                self.grammar.set_lexical_metadata(id, metadata);
            }
            if !self.grammar.extras.contains(&id) {
                self.grammar.extras.push(id);
            }
        }
        for group in &self.source.conflicts {
            let symbols: Vec<_> = group
                .iter()
                .filter_map(|name| self.rules.get(name).copied())
                .collect();
            if !symbols.is_empty() {
                self.grammar.conflicts.push(ConflictDeclaration {
                    symbols,
                    resolution: ConflictResolution::GLR,
                });
            }
        }
        for name in &self.source.supertypes {
            // An inline supertype never appears in a tree.
            if self.inline.contains(name) {
                continue;
            }
            let id = self.rules.get(name).copied().with_context(|| {
                format!("supertype '{name}' must be a rule that is not a token")
            })?;
            self.grammar.supertypes.push(id);
        }
        Ok(())
    }
}

/// Adjust a pattern to what Tree-sitter's lexer and this one both match, and
/// report whether the declared pattern could also match nothing.
///
/// The generated lexer only returns tokens that make progress, so an empty
/// match becomes an alternative of the rule instead.
fn consuming(pattern: TokenPattern) -> Result<(TokenPattern, bool)> {
    let TokenPattern::Regex(text) = &pattern else {
        return Ok((pattern, false));
    };
    let expression = text.strip_prefix(LONGEST_MATCH_PREFIX).unwrap_or(text);
    let Ok(declared) = regex_syntax::Parser::new().parse(expression) else {
        return Ok((pattern, false));
    };
    let mut hir = exact_counts(&declared);
    let nullable = hir.properties().minimum_len() == Some(0);
    if nullable {
        // The rewrite below repeats the rest of a sequence for each part.
        ensure!(
            text.len() <= MAX_NULLABLE_PATTERN,
            "a pattern that can match nothing is longer than {MAX_NULLABLE_PATTERN} bytes"
        );
        hir = nonempty(&hir);
    }
    if hir == declared {
        return Ok((pattern, false));
    }
    let pattern = TokenPattern::Regex(format!("{LONGEST_MATCH_PREFIX}{hir}"));
    Ok((pattern, nullable))
}

/// `tree-sitter generate` reads `x{2,}` as exactly two, and grammars rely on
/// it. In Go, `"\x00ab"` is one escape followed by two letters.
fn exact_counts(hir: &Hir) -> Hir {
    let all = |members: &[Hir]| members.iter().map(exact_counts).collect();
    match hir.kind() {
        HirKind::Repetition(repetition) => {
            let mut repetition = repetition.clone();
            if repetition.min > 1 && repetition.max.is_none() {
                repetition.max = Some(repetition.min);
            }
            repetition.sub = Box::new(exact_counts(&repetition.sub));
            Hir::repetition(repetition)
        }
        HirKind::Capture(group) => captured(group, exact_counts(&group.sub)),
        HirKind::Concat(members) => Hir::concat(all(members)),
        HirKind::Alternation(members) => Hir::alternation(all(members)),
        _ => hir.clone(),
    }
}

/// Captures mark authored patterns, so rewriting one must keep it.
fn captured(group: &regex_syntax::hir::Capture, sub: Hir) -> Hir {
    Hir::capture(regex_syntax::hir::Capture {
        sub: Box::new(sub),
        ..group.clone()
    })
}

/// The matches of `hir` that consume at least one byte.
fn nonempty(hir: &Hir) -> Hir {
    if hir.properties().minimum_len() != Some(0) {
        return hir.clone();
    }
    match hir.kind() {
        HirKind::Capture(group) => captured(group, nonempty(&group.sub)),
        HirKind::Alternation(members) => Hir::alternation(members.iter().map(nonempty).collect()),
        // Every member can be empty here. The first one that is not may start
        // at any position.
        HirKind::Concat(members) => Hir::alternation(
            (0..members.len())
                .map(|first| {
                    let rest = members.iter().skip(first + 1).cloned();
                    let head = members.get(first).map(nonempty);
                    Hir::concat(head.into_iter().chain(rest).collect())
                })
                .collect(),
        ),
        HirKind::Repetition(repetition) if repetition.max != Some(0) => {
            let mut rest = repetition.clone();
            rest.min = repetition.min.saturating_sub(1);
            rest.max = repetition.max.map(|max| max - 1);
            Hir::concat(vec![nonempty(&repetition.sub), Hir::repetition(rest)])
        }
        // Nothing but the empty string.
        _ => Hir::fail(),
    }
}

/// Whether a rule is `choice()`. Markdown uses one to change the tokens that
/// Tree-sitter's lexer looks for.
fn is_never(rule: &JsRule) -> bool {
    matches!(rule, JsRule::Choice { members } if members.is_empty())
}

/// The number of the set that `reserved(name, rule)` names, and the rule.
fn reserved_set(rule: &JsRule) -> Option<(usize, &JsRule)> {
    let JsRule::Prec { value, content } = rule else {
        return None;
    };
    let set = value.checked_sub(RESERVED_SETS)?;
    Some((usize::try_from(set).ok()?, content))
}

fn check_productions(count: usize, owner: &str) -> Result<()> {
    ensure!(
        count <= MAX_PRODUCTIONS,
        "rule '{owner}' expands to more than {MAX_PRODUCTIONS} alternatives"
    );
    Ok(())
}

fn single(symbol: Symbol, context: &Annotations) -> Production {
    Production {
        steps: vec![Step {
            symbol,
            fields: context.fields.clone(),
            alias: context.alias.clone(),
            precedence: context.precedence,
            associativity: context.associativity,
            reserved: context.reserved,
        }],
        dynamic_precedence: 0,
    }
}

fn join(left: &Production, right: &Production) -> Production {
    let larger = if right.dynamic_precedence.unsigned_abs() > left.dynamic_precedence.unsigned_abs()
    {
        right.dynamic_precedence
    } else {
        left.dynamic_precedence
    };
    Production {
        steps: left.steps.iter().chain(&right.steps).cloned().collect(),
        dynamic_precedence: larger,
    }
}

/// Whether the rule describes text only, with no part that is a node.
fn is_text(rule: &JsRule) -> bool {
    match rule {
        JsRule::Symbol { .. } | JsRule::Field { .. } | JsRule::Alias { .. } => false,
        _ => is_token(rule) || children(rule).iter().all(is_text),
    }
}

fn is_token(rule: &JsRule) -> bool {
    matches!(
        rule,
        JsRule::String { .. }
            | JsRule::Pattern { .. }
            | JsRule::Token { .. }
            | JsRule::ImmediateToken { .. }
    )
}

/// Equal expressions share one symbol, and `token('x')` is the same as `'x'`.
fn token_key(rule: &JsRule) -> Result<String> {
    let rule = match rule {
        JsRule::Token { content } if is_token(content) => content,
        rule => rule,
    };
    serde_json::to_string(rule).context("cannot identify a grammar expression")
}

/// Whether the token is fixed text, with or without precedence.
fn is_literal(rule: &JsRule) -> bool {
    match rule {
        JsRule::String { .. } => true,
        JsRule::Token { content }
        | JsRule::ImmediateToken { content }
        | JsRule::Prec { content, .. }
        | JsRule::PrecLeft { content, .. }
        | JsRule::PrecRight { content, .. } => is_literal(content),
        _ => false,
    }
}

fn count_tokens(rule: &JsRule, uses: &mut HashMap<String, usize>) -> Result<()> {
    if is_token(rule) {
        *uses.entry(token_key(rule)?).or_default() += 1;
        return Ok(());
    }
    for child in children(rule) {
        count_tokens(child, uses)?;
    }
    Ok(())
}

fn children(rule: &JsRule) -> &[JsRule] {
    match rule {
        JsRule::Seq { members } | JsRule::Choice { members } => members,
        JsRule::Optional { value: content }
        | JsRule::Repeat { content }
        | JsRule::Repeat1 { content }
        | JsRule::Prec { content, .. }
        | JsRule::PrecLeft { content, .. }
        | JsRule::PrecRight { content, .. }
        | JsRule::PrecDynamic { content, .. }
        | JsRule::Alias { content, .. }
        | JsRule::Field { content, .. }
        | JsRule::Token { content }
        | JsRule::ImmediateToken { content } => std::slice::from_ref(content),
        JsRule::String { .. } | JsRule::Pattern { .. } | JsRule::Symbol { .. } | JsRule::Blank => {
            &[]
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::grammar_js::{evaluate_grammar_js, import_grammar_json};

    #[test]
    fn test_unnamed_external_tokens_are_the_tokens_of_the_rules() {
        let source = r"module.exports = grammar({ name: 't',
            externals: $ => [/\n/, '}', $.other],
            rules: { a: $ => seq('{', '}', /\n/, $.other) } });";
        let flat = import_grammar_json(evaluate_grammar_js(source).unwrap()).unwrap();
        let internal = |id| flat.grammar.tokens.contains_key(id);
        let externals = flat.grammar.externals.iter();
        let found: Vec<_> = externals.map(|token| internal(&token.symbol_id)).collect();
        assert_eq!(found, [true, true, false]);
    }

    /// Perl's scanner has a token `prototype`, and Perl has a function
    /// `prototype`.
    #[test]
    fn test_a_named_external_token_is_not_the_text_that_equals_its_name() {
        let source = r"module.exports = grammar({ name: 't',
            externals: $ => [$.end, $.stop, 'go'],
            rules: { a: $ => seq('end', $.end, $.stop, 'go'), stop: _ => 'halt' } });";
        let flat = import_grammar_json(evaluate_grammar_js(source).unwrap()).unwrap();
        let internal = |id| flat.grammar.tokens.contains_key(id);
        let externals = flat.grammar.externals.iter();
        let found: Vec<_> = externals.map(|token| internal(&token.symbol_id)).collect();
        assert_eq!(found, [false, true, true]);
        for externals in ["$.end, 'end'", "'end', $.end"] {
            let source = format!(
                "module.exports = grammar({{ name: 't', externals: $ => [{externals}],
                    rules: {{ a: $ => choice(seq('x', $.end), seq('y', 'end')) }} }});"
            );
            let flat = import_grammar_json(evaluate_grammar_js(&source).unwrap()).unwrap();
            let rules = flat.grammar.rules.values().flatten();
            let scanned = rules.filter(|rule| {
                let last = rule.rhs.last();
                last.is_some_and(|symbol| {
                    matches!(symbol, adze_ir::Symbol::External(id) if !flat.grammar.tokens.contains_key(id))
                })
            });
            assert_eq!(scanned.count(), 1, "{externals}");
        }
    }

    #[test]
    fn test_a_reserved_set_needs_a_name_and_tokens() {
        let import = |sets: &str, name: &str| {
            let source = format!(
                "module.exports = grammar({{ name: 't', word: $ => $.w, reserved: {{ {sets} }},
                    rules: {{ a: $ => seq('if', reserved('{name}', $.w)), w: _ => /[a-z]+/ }} }});"
            );
            let flat = import_grammar_json(evaluate_grammar_js(&source)?)?;
            anyhow::Ok(flat.steps)
        };
        let steps = import("all: _ => ['if'], none: _ => []", "none").unwrap();
        let sizes: Vec<_> = steps.reserved.iter().map(|set| set.len()).collect();
        assert_eq!(sizes, [1, 0]);
        assert_eq!(steps.reserved_steps.into_values().collect::<Vec<_>>(), [1]);
        let error = |sets, name| format!("{:#}", import(sets, name).unwrap_err());
        let unknown = error("all: _ => ['if']", "other");
        assert!(
            unknown.contains("no such `reserved` set: 'other'"),
            "{unknown}"
        );
        let unused = error("all: _ => ['else']", "all");
        assert!(
            unused.contains("must be a token of the grammar"),
            "{unused}"
        );
    }

    #[test]
    fn test_a_reserved_word_keeps_the_level_of_its_token() {
        for level in [1, 100, 200, 40_000] {
            let source = format!(
                "module.exports = grammar({{ name: 't', word: $ => $.w,
                    reserved: {{ all: _ => [token(prec({level}, 'if'))] }},
                    rules: {{ a: $ => seq(token(prec({level}, 'if')), $.w), w: _ => /[a-z]+/ }} }});"
            );
            let flat = import_grammar_json(evaluate_grammar_js(&source).unwrap());
            let flat = flat.unwrap_or_else(|error| panic!("level {level}: {error:#}"));
            assert_eq!(flat.steps.reserved[0].len(), 1);
        }
    }

    #[test]
    fn test_the_outer_of_two_equal_dynamic_levels_counts() {
        let dynamic = |body: &str| {
            let source = format!(
                "module.exports = grammar({{ name: 't', rules: {{ a: $ => ['x'].map(_ => {body})[0] }} }});"
            );
            let flat = import_grammar_json(evaluate_grammar_js(&source).unwrap()).unwrap();
            let mut levels = flat.steps.productions.values().map(|entry| entry.dynamic);
            levels.find(|level| *level != 0).unwrap_or(0)
        };
        for (outer, inner, expected) in [(-1, 1, -1), (1, -1, 1), (1, 2, 2), (0, 1, 1)] {
            let body = format!("prec.dynamic({outer}, seq(prec.dynamic({inner}, 'a'), 'b'))");
            assert_eq!(dynamic(&body), expected, "{body}");
        }
    }
}
