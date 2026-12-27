use super::rule_body::{dynamic_score, static_level};
use super::{GrammarJsConverter, JsRule, RhsAndFields};
use adze_ir::{Associativity, Grammar, Symbol, SymbolId};
use anyhow::Result;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

// The outer key is the authored alternative. The inner key is the
// physical child position after a top-level sequence is flattened.
type ChoiceSlots = BTreeMap<usize, BTreeMap<usize, SymbolId>>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ChoiceSite {
    Rule,
    Nested,
    Field,
}

#[derive(Default)]
struct WrapperUses {
    count: usize,
    ranks: Ranks,
}

// An inner annotation need not survive sequence lowering. Carry all the
// enclosing levels, retaining only whether there can be more than one.
#[derive(Clone, Copy, Default)]
enum Ranks {
    #[default]
    Unranked,
    Single(i32),
    Multiple,
}

impl Ranks {
    fn union(self, other: Self) -> Self {
        match (self, other) {
            (Self::Unranked, rank) | (rank, Self::Unranked) => rank,
            (Self::Single(a), Self::Single(b)) if a == b => self,
            _ => Self::Multiple,
        }
    }
}

// A single named terminal can occur in many separately labelled arms.
// Keep its normalized spelling once, including flattened token sequences.
#[derive(Default)]
pub(super) struct WrapperIndex {
    uses: HashMap<String, WrapperUses>,
    literals: HashMap<String, (String, adze_ir::LexicalMetadata)>,
}

/// Only arms with the same complete sequence can collapse. Nested
/// nonterminals allocated per occurrence already have distinct IDs.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum ChildKey<'a> {
    Literal(Cow<'a, str>, bool, i16),
    Pattern(&'a str),
    Named(&'a str),
    Displayed(&'a str),
    Empty,
}

impl GrammarJsConverter {
    // An LR state can also shift the same literal through another owner,
    // e.g. root -> pair | "x" ":" "b", with pair's choice starting in x.
    // Conservatively count all uses once rather than trying to reconstruct
    // parser states here. A unit wrapper declaration alone is not a use.
    pub(super) fn wrapper_index(source: &super::GrammarJs) -> WrapperIndex {
        use super::LexicalLeaf;
        use adze_ir::TokenPattern;

        let mut uses: HashMap<_, _> = source
            .wrapper_token_relations
            .iter()
            .filter(|(name, _)| source.has_explicit_wrapper_relation(name))
            .map(|(_, key)| (key.clone(), WrapperUses::default()))
            .collect();
        if uses.is_empty() {
            return WrapperIndex::default();
        }
        let literals: HashMap<_, _> = source
            .rules
            .iter()
            .filter_map(|(name, body)| {
                let (LexicalLeaf::Single(TokenPattern::String(key)), flags) =
                    Self::leaf_pattern(body, false)?
                else {
                    return None;
                };
                Some((name.clone(), (key, flags)))
            })
            .collect();
        let mut work = Vec::new();
        for (name, body) in &source.rules {
            // A direct token declaration adds no competing reduction.
            // An explicitly related *syntax* rule can still own a rank,
            // e.g. low = prec(1, "x") next to a rank-2 alternative.
            if source.has_explicit_wrapper_relation(name)
                && matches!(
                    body,
                    JsRule::String { .. }
                        | JsRule::Pattern { .. }
                        | JsRule::Token { .. }
                        | JsRule::ImmediateToken { .. }
                )
            {
                continue;
            }
            work.push((body, Ranks::Unranked));
            while let Some((child, ranked)) = work.pop() {
                let mut count = |key: &str| {
                    if let Some(usage) = uses.get_mut(key) {
                        usage.count += 1;
                        usage.ranks = usage.ranks.union(ranked);
                    }
                };
                match child {
                    JsRule::Symbol { name } => {
                        if let Some(key) = source.wrapper_token_relations.get(name) {
                            count(key);
                        } else if !matches!(ranked, Ranks::Unranked)
                            && let Some((key, _)) = literals.get(name)
                        {
                            // A named lexical rule may inline at a ranked use.
                            count(key);
                        }
                    }
                    JsRule::String { value } => count(value),
                    JsRule::Token { content } | JsRule::ImmediateToken { content } => {
                        // A lexical sequence such as token(seq("x", "y")) can
                        // shift the same interned terminal as token("xy").
                        // Count that terminal once, not its source fragments.
                        match Self::leaf_pattern(child, true).map(|(leaf, _)| leaf) {
                            Some(LexicalLeaf::Single(TokenPattern::String(value))) => count(&value),
                            Some(LexicalLeaf::Keywords(words)) => {
                                for word in words {
                                    count(&word);
                                }
                            }
                            Some(LexicalLeaf::Single(TokenPattern::Regex(_))) => {}
                            None => work.push((content, ranked)),
                        }
                    }
                    JsRule::Seq { members } | JsRule::Choice { members } => {
                        // An entire sequence can also rank a terminal used
                        // in a competing unit reduction, including its suffix.
                        work.extend(members.iter().map(|child| (child, ranked)));
                    }
                    JsRule::Prec { value, content }
                    | JsRule::PrecLeft { value, content }
                    | JsRule::PrecRight { value, content }
                    | JsRule::PrecDynamic { value, content } => {
                        work.push((content, ranked.union(Ranks::Single(*value))))
                    }
                    JsRule::Optional { value: content }
                    | JsRule::Field { content, .. }
                    | JsRule::Repeat { content }
                    | JsRule::Repeat1 { content }
                    | JsRule::Alias { content, .. } => {
                        work.push((content, ranked));
                    }
                    JsRule::Blank | JsRule::Pattern { .. } => {}
                }
            }
        }
        WrapperIndex { uses, literals }
    }

    // Match how make_leaf_token interns literals. Independent named regex
    // declarations have their own tokens even when their text agrees.
    fn choice_child_key<'a>(&'a self, child: &'a JsRule) -> Option<ChildKey<'a>> {
        use super::LexicalLeaf;
        use adze_ir::TokenPattern;

        let literal = |body| {
            let (LexicalLeaf::Single(TokenPattern::String(value)), flags) =
                Self::leaf_pattern(body, false)?
            else {
                return None;
            };
            Some(ChildKey::Literal(
                Cow::Owned(value),
                flags.immediate,
                flags.lexical_priority,
            ))
        };
        match Self::without_precedence(child) {
            JsRule::Symbol { name } => Some(
                self.wrappers
                    .literals
                    .get(name)
                    .map(|(value, flags)| {
                        ChildKey::Literal(
                            Cow::Borrowed(value),
                            flags.immediate,
                            flags.lexical_priority,
                        )
                    })
                    .unwrap_or(ChildKey::Named(name)),
            ),
            JsRule::Pattern { value } => Some(ChildKey::Pattern(value)),
            JsRule::Blank => Some(ChildKey::Empty),
            leaf @ (JsRule::String { .. }
            | JsRule::Token { .. }
            | JsRule::ImmediateToken { .. }) => literal(leaf),
            _ => None,
        }
    }

    /// Preserve distinct declared wrappers only where complete alternatives
    /// would otherwise inline to the same symbols and fields. Factoring a
    /// common prefix into separate wrappers can create a reduce/reduce
    /// conflict before a later literal tells the two alternatives apart.
    pub(super) fn choice_wrapper_slots(
        &self,
        members: &[JsRule],
        site: ChoiceSite,
    ) -> Result<ChoiceSlots> {
        if self.grammar_js.wrapper_token_relations.is_empty() {
            return Ok(ChoiceSlots::new());
        }
        let mut groups = BTreeMap::new();
        'alternative: for (alternative, member) in members.iter().enumerate() {
            let (children, sequence) = match Self::without_precedence(member) {
                JsRule::Seq { members } => (members.as_slice(), true),
                child => (std::slice::from_ref(child), false),
            };
            let mut shape = Vec::with_capacity(children.len());
            let mut wrappers = Vec::new();
            for (position, child) in children.iter().enumerate() {
                let (field, content) = match Self::child_field(child) {
                    Some((name, content))
                        if sequence && super::is_generated_tuple_field_name(name) =>
                    {
                        (None, content)
                    }
                    Some((name, content)) => (Some(name), content),
                    None => (None, child),
                };
                let Some(mut key) = self.choice_child_key(content) else {
                    continue 'alternative;
                };
                if let JsRule::Symbol { name } = Self::without_precedence(content)
                    && self.grammar_js.has_explicit_wrapper_relation(name)
                {
                    let id = self.symbol_names.get(name).copied().ok_or_else(|| {
                        anyhow::anyhow!("explicit choice wrapper '{name}' has no declared rule")
                    })?;
                    let token = self
                        .grammar_js
                        .wrapper_token_relations
                        .get(name)
                        .ok_or_else(|| {
                            anyhow::anyhow!("missing terminal of explicit wrapper '{name}'")
                        })?;
                    let interned = match &key {
                        ChildKey::Literal(_, immediate, priority) => Some((*immediate, *priority)),
                        _ => None,
                    };
                    wrappers.push((position, id, token, interned));
                    // The generated extractor dispatches a single field by label
                    // and displayed kind. Distinct token IDs (even a literal and
                    // a regex) can display the same kind. Preserve the declared
                    // wrapper in that case too, without factoring shared prefixes.
                    if children.len() == 1 {
                        key = ChildKey::Displayed(token);
                    }
                }
                shape.push((field, key));
            }
            if !wrappers.is_empty() {
                // A static rank belongs to the completed rule. Even for one
                // child, moving the decision into A -> x and B -> x would
                // put unranked reductions ahead of the ranked alternatives.
                let rank = match member {
                    // field(name, choice(...)) owns the binding and lowers
                    // its members as symbols, without an outer rule rank.
                    _ if site == ChoiceSite::Field => None,
                    JsRule::Prec { value, .. } => Some(("prec", value)),
                    JsRule::PrecLeft { value, .. } => Some(("prec.left", value)),
                    JsRule::PrecRight { value, .. } => Some(("prec.right", value)),
                    JsRule::PrecDynamic { value, .. } if site == ChoiceSite::Nested => {
                        Some(("prec.dynamic", value))
                    }
                    _ => None,
                };
                let positions = groups
                    .entry((sequence, rank, shape))
                    .or_insert_with(BTreeMap::new);
                for (position, id, token, interned) in wrappers {
                    positions
                        .entry((position, token))
                        .or_insert_with(Vec::new)
                        .push((alternative, id, interned));
                }
            }
        }
        let mut retain = ChoiceSlots::new();
        for ((sequence, rank, _), positions) in groups {
            for ((position, token), occurrences) in positions {
                let Some(usage) = self.wrappers.uses.get(token) else {
                    continue;
                };
                // A shift can need the suffix of a complete sequence. Two
                // different static levels also disable rank inheritance on
                // the shared literal, so two unranked wrapper reductions
                // would turn a unique winner into a tie. Equal display
                // names on independent regex terminals cannot cause this.
                let mut terminals = std::collections::BTreeSet::new();
                let shared_literal = occurrences
                    .iter()
                    .filter_map(|(_, _, key)| *key)
                    .any(|key| !terminals.insert(key));
                if (sequence
                    || rank.is_some()
                    || (shared_literal && matches!(usage.ranks, Ranks::Multiple)))
                    && usage.count != occurrences.len()
                {
                    continue;
                }
                if let Some((_, first, _)) = occurrences.first()
                    && occurrences.iter().any(|(_, id, _)| id != first)
                {
                    for (alternative, id, _) in occurrences {
                        retain.entry(alternative).or_default().insert(position, id);
                    }
                }
            }
        }
        Ok(retain)
    }

    pub(super) fn convert_choice_rule(
        &mut self,
        grammar: &mut Grammar,
        lhs: SymbolId,
        members: &[JsRule],
    ) -> Result<()> {
        self.convert_choice_members(grammar, lhs, members, false)
    }

    pub(super) fn convert_choice_members(
        &mut self,
        grammar: &mut Grammar,
        lhs: SymbolId,
        members: &[JsRule],
        nested: bool,
    ) -> Result<()> {
        let site = if nested {
            ChoiceSite::Nested
        } else {
            ChoiceSite::Rule
        };
        let slots = self.choice_wrapper_slots(members, site)?;
        for (index, member) in members.iter().enumerate() {
            let retained = slots.get(&index);
            if nested && retained.is_none() {
                // Keep the anonymous helper's epsilon representation,
                // token declarations and recursive lowering of complex arms.
                if matches!(member, JsRule::Blank) {
                    self.push_rule(grammar, lhs, vec![Symbol::Epsilon], None, None, Vec::new())?;
                } else {
                    self.convert_rule_body(grammar, member, lhs)
                        .map_err(|e| e.context("failed to convert nested CHOICE member"))?;
                }
                continue;
            }
            let (body, precedence, associativity) = match member {
                JsRule::Prec { value, content } => (&**content, Some(static_level(*value)?), None),
                JsRule::PrecLeft { value, content } => (
                    &**content,
                    Some(static_level(*value)?),
                    Some(Associativity::Left),
                ),
                JsRule::PrecRight { value, content } => (
                    &**content,
                    Some(static_level(*value)?),
                    Some(Associativity::Right),
                ),
                JsRule::PrecDynamic { value, content } if nested => {
                    (&**content, Some(dynamic_score(*value)?), None)
                }
                _ => (member, None, None),
            };
            let (rhs, fields) =
                self.choice_member_rhs(grammar, body, retained)
                    .map_err(|error| {
                        error.context(format!("failed to convert CHOICE member {index}"))
                    })?;
            if !rhs.is_empty() {
                self.add_rule_with_fields(grammar, lhs, rhs, precedence, associativity, fields)?;
            }
        }
        Ok(())
    }

    pub(super) fn choice_member_rhs(
        &mut self,
        grammar: &mut Grammar,
        member: &JsRule,
        retained: Option<&BTreeMap<usize, SymbolId>>,
    ) -> Result<RhsAndFields> {
        let body = if retained.is_some() {
            Self::without_precedence(member)
        } else {
            member
        };
        if let JsRule::Seq { members } = body {
            let (mut rhs, fields) = self.seq_to_rhs_and_fields(grammar, members)?;
            if let Some(slots) = retained {
                for (&position, &id) in slots {
                    let child = rhs.get_mut(position).ok_or_else(|| {
                        anyhow::anyhow!("choice wrapper at missing child position {position}")
                    })?;
                    *child = Symbol::NonTerminal(id);
                }
            }
            return Ok((rhs, fields));
        }
        if let Some(&id) = retained.and_then(|slots| slots.get(&0)) {
            let fields = match Self::child_field(member) {
                Some((name, content)) => vec![(self.field_for_child(name, content)?, 0)],
                None => Vec::new(),
            };
            return Ok((vec![Symbol::NonTerminal(id)], fields));
        }
        if let JsRule::Symbol { name } = Self::without_precedence(member)
            && self.grammar_js.has_explicit_wrapper_relation(name)
        {
            // A declared wrapper is semantic variant identity (ADR 0003).
            let symbol = self.symbol_names.get(name).copied().ok_or_else(|| {
                anyhow::anyhow!("explicit choice wrapper '{name}' has no declared rule")
            })?;
            return Ok((vec![Symbol::NonTerminal(symbol)], Vec::new()));
        }
        let (symbol, field) = self.child_symbol(grammar, member)?;
        Ok((vec![symbol], field.into_iter().map(|id| (id, 0)).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;

    #[test]
    fn named_choice_keys_borrow_even_a_flattened_literal_across_all_uses() {
        use super::ChildKey;
        use std::borrow::Cow;

        let mut source = GrammarJs::new("choice_keys".into());
        let prefix = "x".repeat(8192);
        source.rules.insert(
            "A".into(),
            JsRule::Token {
                content: Box::new(JsRule::Seq {
                    members: vec![
                        JsRule::String {
                            value: prefix.clone(),
                        },
                        JsRule::String { value: "y".into() },
                    ],
                }),
            },
        );
        source
            .wrapper_token_relations
            .insert("A".into(), format!("{prefix}y"));
        let converter = GrammarJsConverter::new(source);
        let symbol = JsRule::Symbol { name: "A".into() };
        let declared = &converter.wrappers.literals["A"].0;
        assert_eq!(declared, &format!("{prefix}y"));
        for _ in 0..1024 {
            assert!(matches!(
                converter.choice_child_key(&symbol),
                Some(ChildKey::Literal(Cow::Borrowed(value), _, _))
                    if std::ptr::eq(value, declared.as_str())
            ));
        }
    }
    use crate::grammar_js::{GrammarJs, Rule as JsRule};
    use adze_ir::{Associativity, PrecedenceKind, Symbol};

    /// Build a grammar from a single `source_file` rule body, driving the
    /// converter via its public entry point so we exercise the helpers under
    /// realistic state.
    fn convert_source(rule: JsRule) -> adze_ir::Grammar {
        let mut grammar_js = GrammarJs::new("test".to_string());
        grammar_js.rules.insert("source_file".to_string(), rule);
        GrammarJsConverter::new(grammar_js).convert().unwrap()
    }

    fn source_file_id(grammar: &adze_ir::Grammar) -> adze_ir::SymbolId {
        grammar
            .rule_names
            .iter()
            .find_map(|(id, name)| (name == "source_file").then_some(*id))
            .expect("source_file should exist")
    }

    #[test]
    fn choice_with_two_symbol_members_emits_two_rules() {
        let mut grammar_js = GrammarJs::new("test".to_string());
        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Choice {
                members: vec![
                    JsRule::Symbol {
                        name: "a".to_string(),
                    },
                    JsRule::Symbol {
                        name: "b".to_string(),
                    },
                ],
            },
        );
        grammar_js.rules.insert(
            "a".to_string(),
            JsRule::Pattern {
                value: r"\d+".to_string(),
            },
        );
        grammar_js.rules.insert(
            "b".to_string(),
            JsRule::Pattern {
                value: r"[a-z]+".to_string(),
            },
        );

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        let source_file = source_file_id(&grammar);
        let rules = grammar.rules.get(&source_file).expect("rules exist");
        assert_eq!(rules.len(), 2, "each choice member yields one rule");
        assert!(rules.iter().all(|r| r.rhs.len() == 1));
        assert!(rules.iter().all(|r| r.precedence.is_none()));
        assert!(rules.iter().all(|r| r.associativity.is_none()));
    }

    #[test]
    fn singleton_fields_survive_choice_and_precedence_lowering() {
        let field = |value: &str| JsRule::Field {
            name: "value".into(),
            content: Box::new(JsRule::String {
                value: value.into(),
            }),
        };
        let grammar = convert_source(JsRule::Choice {
            members: vec![
                field("A"),
                JsRule::PrecRight {
                    value: 3,
                    content: Box::new(field("B")),
                },
                JsRule::String { value: "-".into() },
            ],
        });
        let rules = &grammar.rules[&source_file_id(&grammar)];
        assert_eq!(rules.len(), 3);
        for (rule, expected) in rules.iter().zip(["A", "B", "-"]) {
            let [Symbol::Terminal(token)] = rule.rhs.as_slice() else {
                panic!("the choice member must stay a single token");
            };
            assert_eq!(
                grammar.tokens[token].pattern,
                adze_ir::TokenPattern::String(expected.into())
            );
        }
        let field_id = grammar
            .fields
            .iter()
            .find(|(_, name)| name.as_str() == "value")
            .map(|(id, _)| *id)
            .unwrap();
        assert_eq!(rules[0].fields, [(field_id, 0)]);
        assert_eq!(rules[1].fields, [(field_id, 0)]);
        assert_eq!(rules[1].precedence, Some(PrecedenceKind::Static(3)));
        assert_eq!(rules[1].associativity, Some(Associativity::Right));
        assert!(rules[2].fields.is_empty());
    }

    #[test]
    fn choice_with_empty_members_emits_no_rules() {
        let grammar = convert_source(JsRule::Choice { members: vec![] });
        let source_file = source_file_id(&grammar);
        // No choice members means no rules added for source_file.
        assert!(
            grammar
                .rules
                .get(&source_file)
                .is_none_or(|rules| rules.is_empty())
        );
    }

    #[test]
    fn choice_member_prec_attaches_static_precedence_without_assoc() {
        let mut grammar_js = GrammarJs::new("test".to_string());
        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Choice {
                members: vec![JsRule::Prec {
                    value: 7,
                    content: Box::new(JsRule::Symbol {
                        name: "a".to_string(),
                    }),
                }],
            },
        );
        grammar_js.rules.insert(
            "a".to_string(),
            JsRule::Pattern {
                value: r"\d+".to_string(),
            },
        );

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        let source_file = source_file_id(&grammar);
        let rule = &grammar.rules[&source_file][0];
        assert_eq!(rule.precedence, Some(PrecedenceKind::Static(7)));
        assert_eq!(rule.associativity, None);
    }

    #[test]
    fn choice_member_prec_left_attaches_left_associativity() {
        let mut grammar_js = GrammarJs::new("test".to_string());
        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Choice {
                members: vec![JsRule::PrecLeft {
                    value: 3,
                    content: Box::new(JsRule::Symbol {
                        name: "a".to_string(),
                    }),
                }],
            },
        );
        grammar_js.rules.insert(
            "a".to_string(),
            JsRule::Pattern {
                value: r"\d+".to_string(),
            },
        );

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        let source_file = source_file_id(&grammar);
        let rule = &grammar.rules[&source_file][0];
        assert_eq!(rule.precedence, Some(PrecedenceKind::Static(3)));
        assert_eq!(rule.associativity, Some(Associativity::Left));
    }

    #[test]
    fn choice_member_prec_right_attaches_right_associativity() {
        let mut grammar_js = GrammarJs::new("test".to_string());
        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Choice {
                members: vec![JsRule::PrecRight {
                    value: 5,
                    content: Box::new(JsRule::Symbol {
                        name: "a".to_string(),
                    }),
                }],
            },
        );
        grammar_js.rules.insert(
            "a".to_string(),
            JsRule::Pattern {
                value: r"\d+".to_string(),
            },
        );

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        let source_file = source_file_id(&grammar);
        let rule = &grammar.rules[&source_file][0];
        assert_eq!(rule.precedence, Some(PrecedenceKind::Static(5)));
        assert_eq!(rule.associativity, Some(Associativity::Right));
    }

    #[test]
    fn precedence_outside_the_table_range_is_refused() {
        type Wrap = fn(i32, Box<JsRule>) -> JsRule;
        let wraps: [(Wrap, i32, i32); 4] = [
            (
                |value, content| JsRule::Prec { value, content },
                -32768,
                32767,
            ),
            (
                |value, content| JsRule::PrecLeft { value, content },
                -32768,
                32767,
            ),
            (
                |value, content| JsRule::PrecRight { value, content },
                -32768,
                32767,
            ),
            (
                |value, content| JsRule::PrecDynamic { value, content },
                -128,
                127,
            ),
        ];
        let convert = |rule: JsRule| {
            let mut grammar_js = GrammarJs::new("test".to_string());
            grammar_js.rules.insert("source_file".into(), rule);
            GrammarJsConverter::new(grammar_js).convert()
        };
        let leaf = |value: &str| JsRule::String {
            value: value.into(),
        };
        for (wrap, low, high) in wraps {
            for nested in [false, true] {
                let rule = |value| {
                    let content = JsRule::Seq {
                        members: vec![leaf("a"), leaf("b")],
                    };
                    let ranked = wrap(value, Box::new(content));
                    if nested {
                        let choice = JsRule::Choice {
                            members: vec![ranked, leaf("c")],
                        };
                        JsRule::Seq {
                            members: vec![leaf("d"), choice],
                        }
                    } else {
                        ranked
                    }
                };
                for value in [low, high] {
                    convert(rule(value)).expect("limits are accepted");
                }
                for value in [low - 1, high + 1] {
                    let error = format!("{:#}", convert(rule(value)).unwrap_err());
                    assert!(
                        error.contains(&format!("{value} is out of range")),
                        "{error}"
                    );
                }
            }
        }
    }

    #[test]
    fn dynamic_scores_stay_apart_from_static_levels_and_unscored_rules() {
        let pair = || {
            Box::new(JsRule::Seq {
                members: vec![
                    JsRule::Symbol { name: "a".into() },
                    JsRule::Symbol { name: "a".into() },
                ],
            })
        };
        let mut grammar_js = GrammarJs::new("test".to_string());
        for (name, rule) in [
            (
                "source_file",
                JsRule::Seq {
                    members: ["plain", "scored", "lowered", "twin"]
                        .map(|name| JsRule::Symbol { name: name.into() })
                        .into(),
                },
            ),
            ("plain", *pair()),
            (
                "scored",
                JsRule::PrecDynamic {
                    value: 1,
                    content: pair(),
                },
            ),
            (
                "lowered",
                JsRule::PrecDynamic {
                    value: -1,
                    content: pair(),
                },
            ),
            (
                "twin",
                JsRule::PrecDynamic {
                    value: 1,
                    content: pair(),
                },
            ),
            ("a", JsRule::Pattern { value: "a+".into() }),
        ] {
            grammar_js.rules.insert(name.into(), rule);
        }

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        let rule = |name| &grammar.rules[&grammar.find_symbol_by_name(name).unwrap()][0];
        assert_eq!(rule("plain").precedence, None);
        assert_eq!(rule("scored").precedence, Some(PrecedenceKind::Dynamic(1)));
        assert_eq!(
            rule("lowered").precedence,
            Some(PrecedenceKind::Dynamic(-1))
        );
        // A production slot carries one score for every rule that shares it.
        assert_eq!(rule("scored").production_id, rule("twin").production_id);
        assert_ne!(rule("scored").production_id, rule("plain").production_id);
        assert_ne!(rule("scored").production_id, rule("lowered").production_id);
    }

    #[test]
    fn choice_member_prec_with_seq_inlines_sequence_into_rhs() {
        let mut grammar_js = GrammarJs::new("test".to_string());
        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Choice {
                members: vec![JsRule::Prec {
                    value: 2,
                    content: Box::new(JsRule::Seq {
                        members: vec![
                            JsRule::Symbol {
                                name: "a".to_string(),
                            },
                            JsRule::Symbol {
                                name: "b".to_string(),
                            },
                        ],
                    }),
                }],
            },
        );
        grammar_js.rules.insert(
            "a".to_string(),
            JsRule::Pattern {
                value: r"\d+".to_string(),
            },
        );
        grammar_js.rules.insert(
            "b".to_string(),
            JsRule::Pattern {
                value: r"[a-z]+".to_string(),
            },
        );

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        let source_file = source_file_id(&grammar);
        let rule = &grammar.rules[&source_file][0];
        // The Seq members are inlined into the rhs (length 2), not wrapped.
        assert_eq!(rule.rhs.len(), 2);
        assert_eq!(rule.precedence, Some(PrecedenceKind::Static(2)));
    }

    #[test]
    fn choice_member_prec_with_empty_seq_emits_no_rule() {
        // Empty Seq -> rhs empty -> falls through; rule_to_symbol on Seq returns None.
        let grammar = convert_source(JsRule::Choice {
            members: vec![JsRule::Prec {
                value: 1,
                content: Box::new(JsRule::Seq { members: vec![] }),
            }],
        });
        let source_file = source_file_id(&grammar);
        assert!(
            grammar
                .rules
                .get(&source_file)
                .is_none_or(|rules| rules.is_empty())
        );
    }

    #[test]
    fn choice_member_seq_with_members_emits_rule() {
        let mut grammar_js = GrammarJs::new("test".to_string());
        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Choice {
                members: vec![JsRule::Seq {
                    members: vec![
                        JsRule::Symbol {
                            name: "a".to_string(),
                        },
                        JsRule::Symbol {
                            name: "b".to_string(),
                        },
                    ],
                }],
            },
        );
        grammar_js.rules.insert(
            "a".to_string(),
            JsRule::Pattern {
                value: r"\d+".to_string(),
            },
        );
        grammar_js.rules.insert(
            "b".to_string(),
            JsRule::Pattern {
                value: r"[a-z]+".to_string(),
            },
        );

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        let source_file = source_file_id(&grammar);
        let rule = &grammar.rules[&source_file][0];
        assert_eq!(rule.rhs.len(), 2);
        assert!(rule.precedence.is_none());
        assert!(rule.associativity.is_none());
    }

    #[test]
    fn choice_member_empty_seq_emits_no_rule() {
        let grammar = convert_source(JsRule::Choice {
            members: vec![JsRule::Seq { members: vec![] }],
        });
        let source_file = source_file_id(&grammar);
        assert!(
            grammar
                .rules
                .get(&source_file)
                .is_none_or(|rules| rules.is_empty())
        );
    }

    #[test]
    fn choice_fallthrough_with_string_member_emits_terminal_rule() {
        // String falls through to the `_` arm, which calls rule_to_symbol.
        let grammar = convert_source(JsRule::Choice {
            members: vec![JsRule::String {
                value: "x".to_string(),
            }],
        });
        let source_file = source_file_id(&grammar);
        let rule = &grammar.rules[&source_file][0];
        assert_eq!(rule.rhs.len(), 1);
        assert!(matches!(rule.rhs[0], Symbol::Terminal(_)));
    }

    #[test]
    fn choice_fallthrough_with_unresolvable_blank_emits_epsilon_rule() {
        // After #829, rule_to_symbol handles Choice([Blank]) by creating
        // an auxiliary non-terminal with an Epsilon production.
        let grammar = convert_source(JsRule::Choice {
            members: vec![JsRule::Blank],
        });
        // The Choice handler creates a _choice_aux_N non-terminal with
        // an Epsilon production. Verify at least one Epsilon rule exists.
        assert!(
            grammar.rules.values().any(|rules| {
                rules
                    .iter()
                    .any(|r| r.rhs.len() == 1 && matches!(r.rhs[0], adze_ir::Symbol::Epsilon))
            }),
            "Choice([Blank]) should produce an Epsilon rule"
        );
    }
}
