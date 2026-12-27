use crate::canonical::Core;
use crate::lr_items::RuleIndex;
use adze_ir::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum Assoc {
    Left,
    Right,
    None,
}

#[derive(Copy, Clone, Debug)]
struct TokPrec {
    prec: i16,
    assoc: Assoc,
}

#[derive(Copy, Clone, Debug)]
struct RulePrec {
    prec: Option<i16>,
    assoc: Assoc,
}

pub(super) struct PrecTables {
    // table-indexed; entries 0..token_count-1 may be Some(..); others None
    tok_prec_by_index: Vec<Option<TokPrec>>,
    // dense RuleId -> precedence and associativity (#1060). Precedence is
    // per-syntax-rule: distinct rules may share one ProductionId (metadata
    // identity), so production slots must never key this table.
    rule_prec: Vec<RulePrec>,
    // Declared level of every terminal in an explicitly ranked rule, keyed by
    // dense syntax rule and the dot position immediately after the terminal.
    // `[` in `Expr "[" Expr "]"` competes at the rule's level even though `]`
    // is the rule's last terminal.
    shift_levels: BTreeMap<usize, BTreeMap<(RuleId, usize), i16>>,
    // Terminals that end rules at different levels. They have no single
    // default for an unranked rule to inherit.
    overloaded: BTreeSet<usize>,
    // Levels written on a rule, without the inherited ones in `rule_prec`.
    explicit: BTreeMap<RuleId, i16>,
}

pub(super) fn build_prec_tables(
    grammar: &Grammar,
    symbol_to_index: &BTreeMap<SymbolId, usize>,
    token_count: u32,
    rule_count: u32,
) -> PrecTables {
    use adze_ir::{Associativity, PrecedenceKind};

    debug_assert!(rule_count > 0, "rule_count must be positive");

    let mut tok_prec_by_index = vec![None; symbol_to_index.len()];
    let mut shift_levels = BTreeMap::<usize, BTreeMap<_, _>>::new();
    let mut overloaded = BTreeSet::new();
    let mut explicit_levels = BTreeMap::new();

    let mut set_tok_prec = |tok_idx: usize, new: TokPrec| {
        if tok_idx >= tok_prec_by_index.len() {
            return;
        }
        tok_prec_by_index[tok_idx] = match tok_prec_by_index[tok_idx] {
            None => Some(new),
            Some(old) => {
                if new.prec != old.prec {
                    overloaded.insert(tok_idx);
                }
                Some(if new.prec > old.prec { new } else { old })
            }
        };
    };

    let mut rule_prec = vec![
        RulePrec {
            prec: None,
            assoc: Assoc::None,
        };
        rule_count as usize
    ];

    for (rule_id, rule) in grammar.all_rules_with_ids() {
        let rid = rule_id.0 as usize;
        if rid >= rule_count as usize {
            continue;
        }

        let explicit = rule.precedence.and_then(|p| {
            if let PrecedenceKind::Static(level) = p {
                Some(level)
            } else {
                None
            }
        });

        let rule_assoc = rule
            .associativity
            .map(|assoc| match assoc {
                Associativity::Left => Assoc::Left,
                Associativity::Right => Assoc::Right,
                Associativity::None => Assoc::None,
            })
            .unwrap_or(Assoc::None);

        if let Some(level) = explicit {
            explicit_levels.insert(rule_id, level);
            let mut last_terminal = None;
            for (pos, sym) in rule.rhs.iter().enumerate() {
                // An external token can share a column with a regular one.
                if let Symbol::Terminal(id) | Symbol::External(id) = sym
                    && let Some(&tok_idx) = symbol_to_index.get(id)
                {
                    shift_levels
                        .entry(tok_idx)
                        .or_default()
                        .insert((rule_id, pos + 1), level);
                    if matches!(sym, Symbol::Terminal(_)) {
                        last_terminal = Some(tok_idx);
                    }
                }
            }

            // Only the last terminal lends its level to unranked rules.
            if let Some(tok_idx) = last_terminal {
                set_tok_prec(
                    tok_idx,
                    TokPrec {
                        prec: level,
                        assoc: rule_assoc,
                    },
                );
            }
        }

        rule_prec[rid] = RulePrec {
            prec: explicit,
            assoc: rule_assoc,
        };
    }

    for (rule_id, rule) in grammar.all_rules_with_ids() {
        let rid = rule_id.0 as usize;
        if rid >= rule_count as usize {
            continue;
        }

        if rule_prec[rid].prec.is_some() {
            continue;
        }

        // Keep the rightmost ranked terminal, skipping unranked punctuation.
        // An overloaded operator has no single default to inherit.
        let ranked = rule.rhs.iter().rev().find_map(|sym| {
            let Symbol::Terminal(id) = sym else {
                return None;
            };
            let &idx = symbol_to_index.get(id)?;
            if idx >= token_count as usize {
                return None;
            }
            tok_prec_by_index[idx].map(|level| (idx, level))
        });
        if let Some((idx, derived)) = ranked
            && !overloaded.contains(&idx)
        {
            rule_prec[rid] = RulePrec {
                prec: Some(derived.prec),
                assoc: derived.assoc,
            };
        }
    }

    PrecTables {
        tok_prec_by_index,
        rule_prec,
        shift_levels,
        overloaded,
        explicit: explicit_levels,
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub(super) enum PrecDecision {
    PreferShift,
    PreferReduce,
    Error,
    NoInfo,
}

/// Items on both sides of one shift.
#[derive(Copy, Clone)]
pub(super) struct ShiftItems<'a> {
    pub(super) source: &'a [(Core, usize)],
    pub(super) shifted: &'a [(Core, usize)],
    pub(super) rules: &'a RuleIndex<'a>,
}

impl ShiftItems<'_> {
    /// Rules already in progress that `rule` can begin the next child of.
    ///
    /// `+` in `Op -> "+"` continues `Expr -> Expr . Op Expr`, so that rule's
    /// level decides the shift. A rule that would only start here is skipped.
    fn enclosing(&self, rule: RuleId) -> BTreeSet<RuleId> {
        let mut found = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut pending: Vec<_> = self
            .rules
            .get(rule)
            .map(|rule| rule.lhs)
            .into_iter()
            .collect();
        while let Some(lhs) = pending.pop() {
            if !seen.insert(lhs) {
                continue;
            }
            for &((rule_id, position), _) in self.source {
                let Some(parent) = self.rules.get(rule_id) else {
                    continue;
                };
                if parent.rhs.get(position) != Some(&Symbol::NonTerminal(lhs)) {
                    continue;
                }
                if position == 0 {
                    pending.push(parent.lhs);
                } else {
                    found.insert(rule_id);
                }
            }
        }
        found
    }
}

#[inline]
pub(super) fn decide_with_precedence(
    lookahead_tok_idx: usize,
    reduce_rule_id: u16,
    prec: &PrecTables,
    shift: Option<ShiftItems<'_>>,
) -> PrecDecision {
    if reduce_rule_id as usize >= prec.rule_prec.len() {
        return PrecDecision::NoInfo;
    }

    let rulep = prec.rule_prec[reduce_rule_id as usize];

    // An unranked rule shifts at the terminal's default level, if it has one.
    let overloaded = prec.overloaded.contains(&lookahead_tok_idx);
    let default = if overloaded {
        None
    } else {
        prec.tok_prec_by_index
            .get(lookahead_tok_idx)
            .copied()
            .flatten()
            .map(|token| token.prec)
    };

    // Only kernel items in the destination actually shifted this terminal.
    // A prefix '-' must not lend its stronger precedence to an infix '-'.
    // Preserve the usual highest level when several such rules are viable.
    // The default takes part only when an unranked rule can really shift.
    let levels = prec.shift_levels.get(&lookahead_tok_idx);
    let mut declared = None;
    let mut unranked = false;
    let mut compete = |level: Option<i16>| match level {
        Some(level) => declared = declared.max(Some(level)),
        None => unranked = true,
    };
    if let Some(shift) = shift {
        for &((rule_id, position), _) in shift.shifted {
            if position == 0 {
                continue;
            }
            let own = levels
                .and_then(|levels| levels.get(&(rule_id, position)))
                .copied();
            // A rule that starts at this token competes for the rule in
            // progress, so its own level counts only if that one has none.
            let enclosing = if position == 1 {
                shift.enclosing(rule_id)
            } else {
                BTreeSet::new()
            };
            if enclosing.is_empty() {
                compete(own);
            }
            for parent in enclosing {
                compete(prec.explicit.get(&parent).copied().or(own));
            }
        }
    }
    let shift = if unranked || declared.is_none() {
        declared.max(default)
    } else {
        declared
    };
    let (Some(shift), Some(reduce)) = (shift, rulep.prec) else {
        return PrecDecision::NoInfo;
    };

    use core::cmp::Ordering::*;
    match (shift.cmp(&reduce), rulep.assoc) {
        // A shift of a token that no rule ranks cannot lose to the reduction
        // just because a ranked rule shares its column. An overloaded token
        // has levels, so the viable one still decides.
        (Less | Equal, _) if unranked && default.is_none() && !overloaded => PrecDecision::NoInfo,
        (Greater, _) => PrecDecision::PreferShift,
        (Less, _) => PrecDecision::PreferReduce,
        (Equal, Assoc::Left) => PrecDecision::PreferReduce,
        (Equal, Assoc::Right) => PrecDecision::PreferShift,
        (Equal, Assoc::None) => PrecDecision::Error,
    }
}

/// Any tie leaves this cell unresolved. Comparing only the running
/// winner misses a lower tie when a stronger rule appears between its
/// two members. Rule order can change when normalization emits helpers.
pub(super) fn decide_reduce_reduce(
    reductions: impl IntoIterator<Item = u16>,
    prec: &PrecTables,
) -> Option<u16> {
    let mut ranked = reductions.into_iter().map(|id| {
        let level = prec
            .rule_prec
            .get(usize::from(id))
            .and_then(|r| r.prec)
            .unwrap_or(0);
        (level, id)
    });
    let first = ranked.next()?;
    let Some(second) = ranked.next() else {
        return Some(first.1);
    };
    if first.0 == second.0 {
        return None;
    }
    // The common one- and two-reduction cells need no allocation.
    let mut best = first.max(second);
    let mut seen = std::collections::BTreeSet::new();
    for candidate in ranked {
        let level = candidate.0;
        if level == first.0 || level == second.0 || !seen.insert(level) {
            return None;
        }
        best = best.max(candidate);
    }
    Some(best.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, FirstFollowSets, ParseTable, build_lr1_automaton};
    use adze_ir::{
        Associativity, Grammar, PrecedenceKind, ProductionId, Rule, Symbol, SymbolId, Token,
        TokenPattern,
    };
    use adze_ir::{RuleId, StateId, Symbol::NonTerminal as Nt, Symbol::Terminal as T};

    // ---- helpers --------------------------------------------------------

    fn make_token(name: &str) -> Token {
        Token {
            name: name.to_string(),
            pattern: TokenPattern::String(name.to_string()),
            fragile: false,
        }
    }

    fn make_rule(
        lhs: SymbolId,
        rhs: Vec<Symbol>,
        prec: Option<PrecedenceKind>,
        assoc: Option<Associativity>,
        pid: u16,
    ) -> Rule {
        Rule {
            lhs,
            rhs,
            precedence: prec,
            associativity: assoc,
            fields: vec![],
            production_id: ProductionId(pid),
        }
    }

    /// Build a tiny test PrecTables directly without going through `build_prec_tables`,
    /// so individual decision helpers can be exercised in isolation. Zero
    /// denotes an absent entry only in this fixture. The grammar tests below
    /// also exercise explicitly declared zero precedence.
    fn tables_for_decision(rules: Vec<(i16, Assoc)>, tokens: Vec<(i16, Assoc)>) -> PrecTables {
        PrecTables {
            shift_levels: BTreeMap::new(),
            overloaded: BTreeSet::new(),
            explicit: BTreeMap::new(),
            tok_prec_by_index: tokens
                .into_iter()
                .map(|(prec, assoc)| {
                    if prec == 0 {
                        None
                    } else {
                        Some(TokPrec { prec, assoc })
                    }
                })
                .collect(),
            rule_prec: rules
                .into_iter()
                .map(|(prec, assoc)| RulePrec {
                    prec: (prec != 0).then_some(prec),
                    assoc,
                })
                .collect(),
        }
    }

    // ---- decide_with_precedence ----------------------------------------

    #[test]
    fn decide_with_precedence_out_of_range_rule_returns_no_info() {
        let prec = tables_for_decision(vec![(1, Assoc::Left)], vec![(1, Assoc::Left)]);
        assert_eq!(
            decide_with_precedence(0, 5, &prec, None),
            PrecDecision::NoInfo,
            "reduce_rule_id beyond rule_prec must yield NoInfo"
        );
    }

    #[test]
    fn decide_with_precedence_out_of_range_lookahead_returns_no_info() {
        let prec = tables_for_decision(vec![(1, Assoc::Left)], vec![(1, Assoc::Left)]);
        assert_eq!(
            decide_with_precedence(9, 0, &prec, None),
            PrecDecision::NoInfo,
            "lookahead_tok_idx beyond tok_prec_by_index must yield NoInfo"
        );
    }

    #[test]
    fn decide_with_precedence_zero_token_prec_returns_no_info() {
        // tokp.prec == 0 path: missing entry in tok_prec_by_index slot.
        let prec = tables_for_decision(vec![(2, Assoc::Left)], vec![(0, Assoc::Left)]);
        assert_eq!(
            decide_with_precedence(0, 0, &prec, None),
            PrecDecision::NoInfo
        );
    }

    #[test]
    fn decide_with_precedence_zero_rule_prec_returns_no_info() {
        let prec = tables_for_decision(vec![(0, Assoc::Left)], vec![(2, Assoc::Left)]);
        assert_eq!(
            decide_with_precedence(0, 0, &prec, None),
            PrecDecision::NoInfo
        );
    }

    #[test]
    fn decide_with_precedence_higher_token_prefers_shift() {
        let prec = tables_for_decision(vec![(1, Assoc::Left)], vec![(3, Assoc::Left)]);
        assert_eq!(
            decide_with_precedence(0, 0, &prec, None),
            PrecDecision::PreferShift
        );
    }

    #[test]
    fn decide_with_precedence_lower_token_prefers_reduce() {
        let prec = tables_for_decision(vec![(5, Assoc::Left)], vec![(2, Assoc::Left)]);
        assert_eq!(
            decide_with_precedence(0, 0, &prec, None),
            PrecDecision::PreferReduce
        );
    }

    #[test]
    fn decide_with_precedence_equal_left_assoc_prefers_reduce() {
        let prec = tables_for_decision(vec![(2, Assoc::Left)], vec![(2, Assoc::Left)]);
        assert_eq!(
            decide_with_precedence(0, 0, &prec, None),
            PrecDecision::PreferReduce
        );
    }

    #[test]
    fn decide_with_precedence_equal_right_assoc_prefers_shift() {
        let prec = tables_for_decision(vec![(2, Assoc::Right)], vec![(2, Assoc::Right)]);
        assert_eq!(
            decide_with_precedence(0, 0, &prec, None),
            PrecDecision::PreferShift
        );
    }

    #[test]
    fn decide_with_precedence_equal_none_assoc_returns_error() {
        let prec = tables_for_decision(vec![(2, Assoc::None)], vec![(2, Assoc::None)]);
        assert_eq!(
            decide_with_precedence(0, 0, &prec, None),
            PrecDecision::Error
        );
    }

    // ---- decide_reduce_reduce ------------------------------------------

    #[test]
    fn decide_reduce_reduce_higher_a_wins() {
        let prec = tables_for_decision(vec![(3, Assoc::Left), (1, Assoc::Left)], vec![]);
        assert_eq!(decide_reduce_reduce([0, 1], &prec), Some(0));
    }

    #[test]
    fn decide_reduce_reduce_higher_b_wins() {
        let prec = tables_for_decision(vec![(1, Assoc::Left), (3, Assoc::Left)], vec![]);
        assert_eq!(decide_reduce_reduce([0, 1], &prec), Some(1));
    }

    #[test]
    fn decide_reduce_reduce_equal_preserves_conflict() {
        let prec = tables_for_decision(vec![(2, Assoc::Left), (2, Assoc::Left)], vec![]);
        assert_eq!(decide_reduce_reduce([0, 1], &prec), None);
    }

    #[test]
    fn decide_reduce_reduce_out_of_bounds_preserves_conflict() {
        // Both ids out of range -> both default precs are 0 -> tie -> no resolution.
        let prec = tables_for_decision(vec![], vec![]);
        assert_eq!(decide_reduce_reduce([7, 4], &prec), None);
    }

    #[test]
    fn signed_reduce_precedence_preserves_every_tie_regardless_of_order() {
        let prec = tables_for_decision(
            [-3, 2, -3, 0, 1].map(|level| (level, Assoc::Left)).to_vec(),
            vec![],
        );
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            assert_eq!(decide_reduce_reduce(order, &prec), None);
            assert_eq!(
                decide_reduce_reduce(order.map(|id| if id == 2 { 3 } else { id }), &prec),
                Some(1)
            );
        }
        assert_eq!(decide_reduce_reduce([1, 3, 0, 4, 2], &prec), None);
    }

    // ---- build_prec_tables --------------------------------------------

    /// Build a grammar with the shape:
    ///   expr -> expr PLUS expr  (PrecedenceKind::Static(2), Associativity::Left, pid=0)
    ///   expr -> expr STAR expr  (PrecedenceKind::Static(3), Associativity::Right, pid=1)
    ///   expr -> NUM             (no explicit precedence,                          pid=2)
    fn arith_grammar() -> (Grammar, BTreeMap<SymbolId, usize>, u32, u32) {
        let expr = SymbolId(1);
        let plus = SymbolId(2);
        let star = SymbolId(3);
        let num = SymbolId(4);

        let mut grammar = Grammar::new("arith".to_string());
        grammar.tokens.insert(plus, make_token("plus"));
        grammar.tokens.insert(star, make_token("star"));
        grammar.tokens.insert(num, make_token("num"));

        grammar.rules.entry(expr).or_default().push(make_rule(
            expr,
            vec![
                Symbol::NonTerminal(expr),
                Symbol::Terminal(plus),
                Symbol::NonTerminal(expr),
            ],
            Some(PrecedenceKind::Static(2)),
            Some(Associativity::Left),
            0,
        ));
        grammar.rules.entry(expr).or_default().push(make_rule(
            expr,
            vec![
                Symbol::NonTerminal(expr),
                Symbol::Terminal(star),
                Symbol::NonTerminal(expr),
            ],
            Some(PrecedenceKind::Static(3)),
            Some(Associativity::Right),
            1,
        ));
        grammar.rules.entry(expr).or_default().push(make_rule(
            expr,
            vec![Symbol::Terminal(num)],
            None,
            None,
            2,
        ));

        // Symbol indexing: terminals are indexed first; non-terminal goes after token_count.
        let mut symbol_to_index = BTreeMap::new();
        symbol_to_index.insert(plus, 0usize);
        symbol_to_index.insert(star, 1usize);
        symbol_to_index.insert(num, 2usize);
        symbol_to_index.insert(expr, 3usize);

        let token_count: u32 = 3;
        let production_count: u32 = 3;

        (grammar, symbol_to_index, token_count, production_count)
    }

    #[test]
    fn build_prec_tables_produces_tables_with_expected_dimensions() {
        let (grammar, symbol_to_index, token_count, production_count) = arith_grammar();
        let tables = build_prec_tables(&grammar, &symbol_to_index, token_count, production_count);
        assert_eq!(tables.rule_prec.len(), production_count as usize);
        assert_eq!(tables.tok_prec_by_index.len(), symbol_to_index.len());
    }

    #[test]
    fn build_prec_tables_explicit_precedence_populates_rule_and_token_slot() {
        let (grammar, symbol_to_index, token_count, production_count) = arith_grammar();
        let tables = build_prec_tables(&grammar, &symbol_to_index, token_count, production_count);

        // Rule 0 (plus): precedence 2, left.
        assert_eq!(tables.rule_prec[0].prec, Some(2));
        assert_eq!(tables.rule_prec[0].assoc, Assoc::Left);

        // Rightmost terminal of rule 0 is `plus` at index 0.
        let plus_slot = tables.tok_prec_by_index[0].expect("plus must have token prec");
        assert_eq!(plus_slot.prec, 2);
        assert_eq!(plus_slot.assoc, Assoc::Left);
    }

    #[test]
    fn build_prec_tables_maps_right_associativity_for_star() {
        let (grammar, symbol_to_index, token_count, production_count) = arith_grammar();
        let tables = build_prec_tables(&grammar, &symbol_to_index, token_count, production_count);

        // Rule 1 (star): precedence 3, right.
        assert_eq!(tables.rule_prec[1].prec, Some(3));
        assert_eq!(tables.rule_prec[1].assoc, Assoc::Right);

        let star_slot = tables.tok_prec_by_index[1].expect("star must have token prec");
        assert_eq!(star_slot.prec, 3);
        assert_eq!(star_slot.assoc, Assoc::Right);
    }

    #[test]
    fn build_prec_tables_none_associativity_maps_to_assoc_none() {
        // A rule with explicit precedence but Associativity::None must surface as Assoc::None.
        let expr = SymbolId(1);
        let bang = SymbolId(2);

        let mut grammar = Grammar::new("none-assoc".to_string());
        grammar.tokens.insert(bang, make_token("bang"));
        grammar.rules.entry(expr).or_default().push(make_rule(
            expr,
            vec![Symbol::NonTerminal(expr), Symbol::Terminal(bang)],
            Some(PrecedenceKind::Static(4)),
            Some(Associativity::None),
            0,
        ));

        let mut symbol_to_index = BTreeMap::new();
        symbol_to_index.insert(bang, 0usize);
        symbol_to_index.insert(expr, 1usize);

        let tables = build_prec_tables(&grammar, &symbol_to_index, 1, 1);
        assert_eq!(tables.rule_prec[0].assoc, Assoc::None);
        assert_eq!(tables.rule_prec[0].prec, Some(4));
        let bang_slot = tables.tok_prec_by_index[0].expect("bang must have token prec");
        assert_eq!(bang_slot.assoc, Assoc::None);
    }

    #[test]
    fn build_prec_tables_rule_without_precedence_inherits_from_rightmost_terminal() {
        // Construct a grammar where one rule sets the terminal's prec and another rule
        // ending in the same terminal has no explicit precedence; the latter should
        // inherit through the rightmost-terminal lookup.
        let stmt = SymbolId(1);
        let op = SymbolId(2);

        let mut grammar = Grammar::new("inherit".to_string());
        grammar.tokens.insert(op, make_token("op"));

        // Rule 0: explicit Static(5) Left; rightmost terminal is `op`.
        grammar.rules.entry(stmt).or_default().push(make_rule(
            stmt,
            vec![Symbol::Terminal(op)],
            Some(PrecedenceKind::Static(5)),
            Some(Associativity::Left),
            0,
        ));
        // Rule 1: no explicit precedence; same rightmost terminal `op`.
        grammar.rules.entry(stmt).or_default().push(make_rule(
            stmt,
            vec![Symbol::NonTerminal(stmt), Symbol::Terminal(op)],
            None,
            None,
            1,
        ));

        let mut symbol_to_index = BTreeMap::new();
        symbol_to_index.insert(op, 0usize);
        symbol_to_index.insert(stmt, 1usize);

        let tables = build_prec_tables(&grammar, &symbol_to_index, 1, 2);
        // Rule 1 inherits from `op` token, which was set to (5, Left) by rule 0.
        assert_eq!(tables.rule_prec[1].prec, Some(5));
        assert_eq!(tables.rule_prec[1].assoc, Assoc::Left);
    }

    #[test]
    fn build_prec_tables_keys_by_rule_id_not_shared_production() {
        // #1060: two distinct syntax rules may share one ProductionId
        // (field/alias metadata identity). Precedence is per-syntax-rule,
        // so each dense RuleId keeps its own entry instead of
        // last-writer-wins on the shared slot.
        let a = SymbolId(1);
        let x = SymbolId(2);
        let y = SymbolId(3);

        let mut grammar = Grammar::new("shared".to_string());
        grammar.tokens.insert(x, make_token("x"));
        grammar.tokens.insert(y, make_token("y"));
        grammar.rules.entry(a).or_default().push(make_rule(
            a,
            vec![Symbol::Terminal(x)],
            Some(PrecedenceKind::Static(2)),
            Some(Associativity::Left),
            0,
        ));
        grammar.rules.entry(a).or_default().push(make_rule(
            a,
            vec![Symbol::Terminal(y)],
            Some(PrecedenceKind::Static(9)),
            Some(Associativity::Right),
            0, // shared production slot
        ));

        let mut symbol_to_index = BTreeMap::new();
        symbol_to_index.insert(x, 0usize);
        symbol_to_index.insert(y, 1usize);
        symbol_to_index.insert(a, 2usize);

        let tables = build_prec_tables(&grammar, &symbol_to_index, 2, 2);
        assert_eq!(tables.rule_prec[0].prec, Some(2));
        assert_eq!(tables.rule_prec[0].assoc, Assoc::Left);
        assert_eq!(tables.rule_prec[1].prec, Some(9));
        assert_eq!(tables.rule_prec[1].assoc, Assoc::Right);
    }

    #[test]
    fn build_prec_tables_keeps_sparse_production_explicit_precedence() {
        // #1060: a rule whose ProductionId exceeds the rule count (a sparse
        // metadata slot) must still contribute its explicit precedence
        // under its dense RuleId instead of being silently skipped.
        let a = SymbolId(1);
        let x = SymbolId(2);

        let mut grammar = Grammar::new("sparse".to_string());
        grammar.tokens.insert(x, make_token("x"));
        grammar.rules.entry(a).or_default().push(make_rule(
            a,
            vec![Symbol::Terminal(x)],
            Some(PrecedenceKind::Static(4)),
            Some(Associativity::Left),
            7, // sparse production slot
        ));

        let mut symbol_to_index = BTreeMap::new();
        symbol_to_index.insert(x, 0usize);
        symbol_to_index.insert(a, 1usize);

        let tables = build_prec_tables(&grammar, &symbol_to_index, 1, 1);
        assert_eq!(tables.rule_prec.len(), 1);
        assert_eq!(tables.rule_prec[0].prec, Some(4));
        assert_eq!(tables.rule_prec[0].assoc, Assoc::Left);
    }

    #[test]
    fn build_prec_tables_records_rule_with_sparse_production_id() {
        // #1060: precedence is keyed by dense RuleId, so a rule whose
        // production slot exceeds the rule count is recorded under its own
        // RuleId (no panic, no out-of-bounds write) instead of skipped.
        let expr = SymbolId(1);
        let plus = SymbolId(2);

        let mut grammar = Grammar::new("oob".to_string());
        grammar.tokens.insert(plus, make_token("plus"));
        grammar.rules.entry(expr).or_default().push(make_rule(
            expr,
            vec![Symbol::Terminal(plus)],
            Some(PrecedenceKind::Static(9)),
            Some(Associativity::Left),
            // production_id 7 exceeds the rule count but the rule is RuleId(0)
            7,
        ));

        let mut symbol_to_index = BTreeMap::new();
        symbol_to_index.insert(plus, 0usize);
        symbol_to_index.insert(expr, 1usize);

        let tables = build_prec_tables(&grammar, &symbol_to_index, 1, 1);
        // Table size still respects the rule count; the single rule slot
        // carries its explicit precedence.
        assert_eq!(tables.rule_prec.len(), 1);
        assert_eq!(tables.rule_prec[0].prec, Some(9));
        assert_eq!(tables.rule_prec[0].assoc, Assoc::Left);
        // The rightmost-terminal token slot is populated from the same rule.
        let plus_slot = tables.tok_prec_by_index[0].expect("plus must have token prec");
        assert_eq!(plus_slot.prec, 9);
        assert_eq!(plus_slot.assoc, Assoc::Left);
    }

    #[test]
    fn shared_terminal_uses_the_rule_that_can_shift_it() {
        let (expr, minus, number) = (SymbolId(3), SymbolId(1), SymbolId(2));
        for assoc in [Associativity::Left, Associativity::Right] {
            let mut grammar = Grammar::new("signed".into());
            grammar.tokens.insert(minus, make_token("-"));
            grammar.tokens.insert(number, make_token("n"));
            // Prefix and infix rules share metadata but have distinct RuleIds.
            grammar.rules.insert(
                expr,
                vec![
                    make_rule(
                        expr,
                        vec![Nt(expr), T(minus), Nt(expr)],
                        Some(PrecedenceKind::Static(1)),
                        Some(assoc),
                        0,
                    ),
                    make_rule(
                        expr,
                        vec![T(minus), Nt(expr)],
                        Some(PrecedenceKind::Static(3)),
                        None,
                        0,
                    ),
                    make_rule(expr, vec![T(number)], None, None, 1),
                ],
            );
            let first_follow = FirstFollowSets::compute(&grammar).unwrap();
            let table = build_lr1_automaton(&grammar, &first_follow).unwrap();
            let minus_shift = |state| shift(&table, state, minus);
            let after_expr = |state| table.goto(state, expr).expect("expression goto");
            let start = table.initial_state;
            let prefix = after_expr(minus_shift(start));
            let infix = minus_shift(after_expr(start));
            let complete = after_expr(infix);
            assert_eq!(table.actions(prefix, minus), &[Action::Reduce(RuleId(1))]);
            let expected = if assoc == Associativity::Left {
                Action::Reduce(RuleId(0))
            } else {
                Action::Shift(infix)
            };
            assert_eq!(table.actions(complete, minus), &[expected]);
        }
    }

    fn priority_rule(lhs: SymbolId, rhs: Vec<Symbol>, level: i16, pid: u16) -> Rule {
        make_rule(
            lhs,
            rhs,
            Some(PrecedenceKind::Static(level)),
            Some(Associativity::Left),
            pid,
        )
    }

    fn shift(table: &ParseTable, state: StateId, token: SymbolId) -> StateId {
        match table.actions(state, token) {
            [Action::Shift(target)] => *target,
            other => panic!("expected a single shift for {token:?}, got {other:?}"),
        }
    }

    #[test]
    fn unranked_trailing_punctuation_keeps_single_level_inheritance() {
        let (e, plus, colon, n) = (SymbolId(5), SymbolId(1), SymbolId(2), SymbolId(3));
        let mut g = Grammar::new("punctuation".into());
        for (id, text) in [(plus, "+"), (colon, ":"), (n, "n")] {
            g.tokens.insert(id, make_token(text));
        }
        g.rules.insert(
            e,
            vec![
                priority_rule(e, vec![Nt(e), T(plus), Nt(e)], 2, 0),
                make_rule(e, vec![Nt(e), T(plus), T(colon), Nt(e)], None, None, 1),
                make_rule(e, vec![T(n)], None, None, 2),
            ],
        );
        let table = build_lr1_automaton(&g, &FirstFollowSets::compute(&g).unwrap()).unwrap();
        let expr = table.goto(table.initial_state, e).unwrap();
        let delimiter = shift(&table, shift(&table, expr, plus), colon);
        let complete = table.goto(delimiter, e).unwrap();
        // n+:n+n has always grouped as (n+:n)+n.
        assert_eq!(table.actions(complete, plus), &[Action::Reduce(RuleId(1))]);
    }

    #[test]
    fn shared_operator_preserves_signed_and_zero_precedence() {
        let (e, minus, star, n) = (SymbolId(5), SymbolId(1), SymbolId(2), SymbolId(3));
        for (sub, mul, neg) in [
            (257, 2, 260),
            (-2, 1, 3),
            (0, -1, 2),
            (0, 1, 2),
            (i16::MIN, 0, i16::MAX),
        ] {
            let mut g = Grammar::new("levels".into());
            for (id, text) in [(minus, "-"), (star, "*"), (n, "n")] {
                g.tokens.insert(id, make_token(text));
            }
            g.rules.insert(
                e,
                vec![
                    priority_rule(e, vec![Nt(e), T(minus), Nt(e)], sub, 0),
                    priority_rule(e, vec![Nt(e), T(star), Nt(e)], mul, 1),
                    priority_rule(e, vec![T(minus), Nt(e)], neg, 2),
                    make_rule(e, vec![T(n)], None, None, 3),
                ],
            );
            let table = build_lr1_automaton(&g, &FirstFollowSets::compute(&g).unwrap()).unwrap();
            let expr = table.goto(table.initial_state, e).unwrap();
            let product = table.goto(shift(&table, expr, star), e).unwrap();
            let expected = if sub > mul {
                Action::Shift(shift(&table, expr, minus))
            } else {
                Action::Reduce(RuleId(1))
            };
            assert_eq!(table.actions(product, minus), &[expected], "{sub} vs {mul}");
        }
    }

    #[test]
    fn shared_operator_keeps_tied_reductions() {
        let (s, e, b, c) = (SymbolId(5), SymbolId(6), SymbolId(7), SymbolId(8));
        let (minus, n, x, y) = (SymbolId(1), SymbolId(2), SymbolId(3), SymbolId(4));
        let mut g = Grammar::new("tie".into());
        for (id, text) in [(minus, "-"), (n, "n"), (x, "x"), (y, "y")] {
            g.tokens.insert(id, make_token(text));
        }
        // S -> E | B '-' x | C '-' y. Only a later token distinguishes B from C.
        g.rules.insert(
            s,
            vec![
                make_rule(s, vec![Nt(e)], None, None, 0),
                make_rule(s, vec![Nt(b), T(minus), T(x)], None, None, 1),
                make_rule(s, vec![Nt(c), T(minus), T(y)], None, None, 2),
            ],
        );
        g.rules.insert(
            e,
            vec![
                priority_rule(e, vec![Nt(e), T(minus), Nt(e)], 1, 3),
                priority_rule(e, vec![T(minus), Nt(e)], 3, 4),
                make_rule(e, vec![T(n)], None, None, 5),
            ],
        );
        g.rules.insert(b, vec![priority_rule(b, vec![Nt(e)], 2, 6)]);
        g.rules.insert(c, vec![priority_rule(c, vec![Nt(e)], 2, 7)]);
        let table = build_lr1_automaton(&g, &FirstFollowSets::compute(&g).unwrap()).unwrap();
        let expr = table.goto(table.initial_state, e).unwrap();
        let actions = table.actions(expr, minus);
        assert_eq!(actions.len(), 2, "{actions:?}");
        for id in [6, 7] {
            assert!(actions.contains(&Action::Reduce(RuleId(id))), "{actions:?}");
        }
    }

    #[test]
    fn shared_operator_does_not_supply_an_unrelated_shift() {
        let (s, e, f) = (SymbolId(6), SymbolId(7), SymbolId(8));
        let (minus, n, star, colon, y) = (
            SymbolId(1),
            SymbolId(2),
            SymbolId(3),
            SymbolId(4),
            SymbolId(5),
        );
        let mut g = Grammar::new("unrelated".into());
        for (id, text) in [(minus, "-"), (n, "n"), (star, "*"), (colon, ":"), (y, "y")] {
            g.tokens.insert(id, make_token(text));
        }
        g.rules.insert(
            s,
            vec![
                make_rule(s, vec![Nt(e)], None, None, 0),
                make_rule(s, vec![Nt(f)], None, None, 1),
            ],
        );
        // The E rule that shifts '-' declares no level of its own.
        g.rules.insert(
            e,
            vec![
                make_rule(
                    e,
                    vec![Nt(e), T(minus), Nt(e), T(colon), Nt(e)],
                    None,
                    None,
                    2,
                ),
                priority_rule(e, vec![Nt(e), T(star), Nt(e)], 2, 3),
                make_rule(e, vec![T(n)], None, None, 4),
            ],
        );
        g.rules.insert(
            f,
            vec![
                priority_rule(f, vec![Nt(f), T(minus), Nt(f)], 1, 5),
                priority_rule(f, vec![T(minus), Nt(f)], 3, 6),
                make_rule(f, vec![T(y)], None, None, 7),
            ],
        );
        let table = build_lr1_automaton(&g, &FirstFollowSets::compute(&g).unwrap()).unwrap();
        let expr = table.goto(table.initial_state, e).unwrap();
        let product = table.goto(shift(&table, expr, star), e).unwrap();
        let actions = table.actions(product, minus);
        assert_eq!(actions.len(), 2, "{actions:?}");
        assert!(actions.contains(&Action::Reduce(RuleId(3))));
        assert!(actions.iter().any(|a| matches!(a, Action::Shift(_))));
    }

    #[test]
    fn indexing_and_calls_compete_at_their_declared_level() {
        let [plus, neg, n, open, close, e] = [1, 2, 3, 4, 5, 6].map(SymbolId);
        // Whether `n + n [` and `- n [` reduce first, for each postfix level.
        for (postfix, sum_reduces, neg_reduces) in
            [(1, true, true), (7, false, true), (9, false, false)]
        {
            let mut g = Grammar::new("postfix".into());
            for (id, text) in [(plus, "+"), (neg, "-"), (n, "n"), (open, "["), (close, "]")] {
                g.tokens.insert(id, make_token(text));
            }
            g.rules.insert(
                e,
                vec![
                    priority_rule(e, vec![Nt(e), T(plus), Nt(e)], 6, 0),
                    make_rule(
                        e,
                        vec![T(neg), Nt(e)],
                        Some(PrecedenceKind::Static(8)),
                        Some(Associativity::Right),
                        1,
                    ),
                    priority_rule(e, vec![Nt(e), T(open), Nt(e), T(close)], postfix, 2),
                    make_rule(e, vec![T(n)], None, None, 3),
                ],
            );
            let table = build_lr1_automaton(&g, &FirstFollowSets::compute(&g).unwrap()).unwrap();
            let start = table.initial_state;
            let expr = table.goto(start, e).unwrap();
            let sum = table.goto(shift(&table, expr, plus), e).unwrap();
            let negated = table.goto(shift(&table, start, neg), e).unwrap();
            for (state, rule, reduces) in [(sum, 0, sum_reduces), (negated, 1, neg_reduces)] {
                let actions = table.actions(state, open);
                if reduces {
                    assert_eq!(actions, &[Action::Reduce(RuleId(rule))], "level {postfix}");
                } else {
                    assert!(
                        matches!(actions, [Action::Shift(_)]),
                        "level {postfix}: {actions:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn conditional_groups_by_the_level_of_its_first_operator() {
        let [plus, question, colon, n, e] = [1, 2, 3, 4, 5].map(SymbolId);
        for assoc in [Associativity::Left, Associativity::Right] {
            let mut g = Grammar::new("conditional".into());
            for (id, text) in [(plus, "+"), (question, "?"), (colon, ":"), (n, "n")] {
                g.tokens.insert(id, make_token(text));
            }
            g.rules.insert(
                e,
                vec![
                    priority_rule(e, vec![Nt(e), T(plus), Nt(e)], 2, 0),
                    make_rule(
                        e,
                        vec![Nt(e), T(question), Nt(e), T(colon), Nt(e)],
                        Some(PrecedenceKind::Static(1)),
                        Some(assoc),
                        1,
                    ),
                    make_rule(e, vec![T(n)], None, None, 2),
                ],
            );
            let table = build_lr1_automaton(&g, &FirstFollowSets::compute(&g).unwrap()).unwrap();
            let expr = table.goto(table.initial_state, e).unwrap();
            let sum = table.goto(shift(&table, expr, plus), e).unwrap();
            assert_eq!(table.actions(sum, question), &[Action::Reduce(RuleId(0))]);

            let then = table.goto(shift(&table, expr, question), e).unwrap();
            let complete = table.goto(shift(&table, then, colon), e).unwrap();
            let nested = table.actions(complete, question);
            if assoc == Associativity::Left {
                assert_eq!(nested, &[Action::Reduce(RuleId(1))]);
            } else {
                assert!(matches!(nested, [Action::Shift(_)]), "{nested:?}");
            }
        }
    }

    #[test]
    fn inner_terminal_level_is_not_inherited_by_unranked_rules() {
        let [open, close, star, n, e] = [1, 2, 3, 4, 5].map(SymbolId);
        let mut g = Grammar::new("inner".into());
        for (id, text) in [(open, "["), (close, "]"), (star, "*"), (n, "n")] {
            g.tokens.insert(id, make_token(text));
        }
        g.rules.insert(
            e,
            vec![
                priority_rule(e, vec![Nt(e), T(open), Nt(e), T(close)], 9, 0),
                priority_rule(e, vec![Nt(e), T(star), Nt(e)], 2, 1),
                make_rule(e, vec![T(open), Nt(e)], None, None, 2),
                make_rule(e, vec![T(n)], None, None, 3),
            ],
        );
        let table = build_lr1_automaton(&g, &FirstFollowSets::compute(&g).unwrap()).unwrap();
        let prefix = shift(&table, table.initial_state, open);
        let complete = table.goto(prefix, e).unwrap();
        // The prefix rule declares nothing, so `*` stays open.
        assert_eq!(table.actions(complete, star).len(), 2);
    }

    #[test]
    fn extra_self_loop_does_not_borrow_a_level_from_its_state() {
        let [t, q, z, s, a] = [1, 2, 3, 4, 5].map(SymbolId);
        let mut g = Grammar::new("extra".into());
        for (id, text) in [(t, "t"), (q, "q"), (z, "z")] {
            g.tokens.insert(id, make_token(text));
        }
        g.extras.push(t);
        g.rules.insert(
            s,
            vec![
                make_rule(s, vec![Nt(a), T(t), T(q)], None, None, 0),
                priority_rule(s, vec![T(t), T(z)], 3, 1),
            ],
        );
        g.rules.insert(a, vec![priority_rule(a, vec![T(t)], 2, 2)]);
        let table = build_lr1_automaton(&g, &FirstFollowSets::compute(&g).unwrap()).unwrap();
        // `S -> t . z` waits here, but skipping an extra `t` does not
        // advance it. `t t q` needs the reduction.
        let state = shift(&table, table.initial_state, t);
        assert_eq!(table.actions(state, t), &[Action::Reduce(RuleId(2))]);
    }

    #[test]
    fn external_items_contribute_to_a_shared_shift_level() {
        let [plus, x, close, paren, n, e] = [1, 2, 3, 4, 5, 6].map(SymbolId);
        for external_first in [false, true] {
            let mut g = Grammar::new("external".into());
            for (id, text) in [(plus, "+"), (x, "x"), (close, "]"), (paren, ")"), (n, "n")] {
                g.tokens.insert(id, make_token(text));
            }
            g.externals.push(adze_ir::ExternalToken {
                name: "x".into(),
                symbol_id: x,
            });
            let mut suffixes = vec![
                priority_rule(e, vec![Nt(e), T(x), Nt(e), T(close)], 1, 1),
                priority_rule(e, vec![Nt(e), Symbol::External(x), Nt(e), T(paren)], 3, 2),
            ];
            if external_first {
                suffixes.reverse();
            }
            let mut rules = vec![priority_rule(e, vec![Nt(e), T(plus), Nt(e)], 2, 0)];
            rules.extend(suffixes);
            rules.push(make_rule(e, vec![T(n)], None, None, 3));
            g.rules.insert(e, rules);
            let table = build_lr1_automaton(&g, &FirstFollowSets::compute(&g).unwrap()).unwrap();
            let expr = table.goto(table.initial_state, e).unwrap();
            let sum = table.goto(shift(&table, expr, plus), e).unwrap();
            let actions = table.actions(sum, x);
            assert!(matches!(actions, [Action::Shift(_)]), "{actions:?}");
        }
    }

    // S -> A x c | a x b [1] [| a x] [| d x [3]], with A -> a [2].
    // Returns whether the state after a can shift and reduce on x.
    fn mixed_shift_levels(unranked: bool, default: bool, reverse: bool) -> (bool, bool) {
        let [a, x, b, c, d, s, reduced] = [1, 2, 3, 4, 5, 6, 7].map(SymbolId);
        let mut g = Grammar::new("mixed".into());
        for (id, text) in [(a, "a"), (x, "x"), (b, "b"), (c, "c"), (d, "d")] {
            g.tokens.insert(id, make_token(text));
        }
        let mut starts = vec![
            make_rule(s, vec![Nt(reduced), T(x), T(c)], None, None, 0),
            priority_rule(s, vec![T(a), T(x), T(b)], 1, 1),
        ];
        if unranked {
            starts.push(make_rule(s, vec![T(a), T(x)], None, None, 2));
        }
        if default {
            starts.push(priority_rule(s, vec![T(d), T(x)], 3, 3));
        }
        if reverse {
            starts.reverse();
        }
        g.rules.insert(s, starts);
        g.rules
            .insert(reduced, vec![priority_rule(reduced, vec![T(a)], 2, 4)]);
        let table = build_lr1_automaton(&g, &FirstFollowSets::compute(&g).unwrap()).unwrap();
        let actions = table.actions(shift(&table, table.initial_state, a), x);
        (
            actions.iter().any(|a| matches!(a, Action::Shift(_))),
            actions.iter().any(|a| matches!(a, Action::Reduce(_))),
        )
    }

    #[test]
    fn unranked_shift_is_not_hidden_by_a_lower_declared_level() {
        for reverse in [false, true] {
            // The unranked rule shifts at the default level 3.
            assert_eq!(mixed_shift_levels(true, true, reverse), (true, false));
            // Without it, only level 1 competes and the reduction wins.
            assert_eq!(mixed_shift_levels(false, true, reverse), (false, true));
            // With no default to compare, both readings stay.
            assert_eq!(mixed_shift_levels(true, false, reverse), (true, true));
            assert_eq!(mixed_shift_levels(false, false, reverse), (false, true));
        }
    }

    #[test]
    fn nested_operator_competes_at_the_level_of_the_rule_in_progress() {
        // E -> E O E [left 2] | n, O -> P, P -> +
        for default in [false, true] {
            let [plus, n, bang, e, o, p] = [1, 2, 3, 4, 5, 6].map(SymbolId);
            let mut g = Grammar::new("nested".into());
            for (id, text) in [(plus, "+"), (n, "n"), (bang, "!")] {
                g.tokens.insert(id, make_token(text));
            }
            let mut sum = priority_rule(e, vec![Nt(e), Nt(o), Nt(e)], 2, 0);
            sum.associativity = Some(Associativity::Left);
            let mut rules = vec![sum, make_rule(e, vec![T(n)], None, None, 1)];
            if default {
                // An unrelated rule gives `+` a stronger default level.
                rules.push(priority_rule(e, vec![T(bang), T(plus)], 9, 2));
            }
            g.rules.insert(e, rules);
            g.rules
                .insert(o, vec![make_rule(o, vec![Nt(p)], None, None, 3)]);
            g.rules
                .insert(p, vec![make_rule(p, vec![T(plus)], None, None, 4)]);
            let table = build_lr1_automaton(&g, &FirstFollowSets::compute(&g).unwrap()).unwrap();
            let left = table.goto(table.initial_state, e).unwrap();
            let sum = table.goto(table.goto(left, o).unwrap(), e).unwrap();
            let actions = table.actions(sum, plus);
            assert!(matches!(actions, [Action::Reduce(_)]), "{actions:?}");
        }
    }

    #[test]
    fn rule_that_only_starts_at_a_token_does_not_lend_its_level() {
        // E -> E E [1] | E + E [2] | E * E [5] | n. In n + n n, only the
        // juxtaposition is in progress at the last n. The product would
        // merely start there.
        let [plus, star, n, e] = [1, 2, 3, 4].map(SymbolId);
        let mut g = Grammar::new("start".into());
        for (id, text) in [(plus, "+"), (star, "*"), (n, "n")] {
            g.tokens.insert(id, make_token(text));
        }
        g.rules.insert(
            e,
            vec![
                priority_rule(e, vec![Nt(e), Nt(e)], 1, 0),
                priority_rule(e, vec![Nt(e), T(plus), Nt(e)], 2, 1),
                priority_rule(e, vec![Nt(e), T(star), Nt(e)], 5, 2),
                make_rule(e, vec![T(n)], None, None, 3),
            ],
        );
        let table = build_lr1_automaton(&g, &FirstFollowSets::compute(&g).unwrap()).unwrap();
        let left = table.goto(table.initial_state, e).unwrap();
        let sum = table.goto(shift(&table, left, plus), e).unwrap();
        let actions = table.actions(sum, n);
        assert!(matches!(actions, [Action::Reduce(_)]), "{actions:?}");
    }

    #[test]
    fn overloaded_token_still_compares_the_viable_level() {
        // E -> E - E [left 1] | - E [right 3] | E - E : E | n
        let [minus, colon, n, e] = [1, 2, 3, 4].map(SymbolId);
        for reverse in [false, true] {
            let mut g = Grammar::new("overloaded".into());
            for (id, text) in [(minus, "-"), (colon, ":"), (n, "n")] {
                g.tokens.insert(id, make_token(text));
            }
            let rank = |level| Some(PrecedenceKind::Static(level));
            let (left, right) = (Some(Associativity::Left), Some(Associativity::Right));
            let choice = vec![Nt(e), T(minus), Nt(e), T(colon), Nt(e)];
            let mut rules = vec![
                make_rule(e, vec![Nt(e), T(minus), Nt(e)], rank(1), left, 0),
                make_rule(e, vec![T(minus), Nt(e)], rank(3), right, 1),
                make_rule(e, choice, None, None, 2),
                make_rule(e, vec![T(n)], None, None, 3),
            ];
            if reverse {
                rules.reverse();
            }
            g.rules.insert(e, rules);
            let table = build_lr1_automaton(&g, &FirstFollowSets::compute(&g).unwrap()).unwrap();
            let start = table.initial_state;
            let left_operand = table.goto(start, e).unwrap();
            for operator in [
                shift(&table, left_operand, minus),
                shift(&table, start, minus),
            ] {
                let operand = table.goto(operator, e).unwrap();
                let actions = table.actions(operand, minus);
                assert!(matches!(actions, [Action::Reduce(_)]), "{actions:?}");
            }
        }
    }

    // S -> A d x | B d y | C d z [| E d w]. A and B have equal
    // precedence. Only C can accept the suffix d z. An unranked shift
    // on d gives no further information about which alternative to take.
    fn check_unresolved_suffix(with_shift: bool) {
        let [n, d, x, y, z, w, s, e, a, b, c] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11].map(SymbolId);
        let mut g = Grammar::new("suffix".into());
        for (id, text) in [(n, "n"), (d, "d"), (x, "x"), (y, "y"), (z, "z"), (w, "w")] {
            g.tokens.insert(id, make_token(text));
        }
        let mut starts = vec![
            make_rule(s, vec![Nt(a), T(d), T(x)], None, None, 0),
            make_rule(s, vec![Nt(b), T(d), T(y)], None, None, 1),
            make_rule(s, vec![Nt(c), T(d), T(z)], None, None, 2),
        ];
        if with_shift {
            starts.push(make_rule(s, vec![Nt(e), T(d), T(w)], None, None, 3));
        }
        g.rules.insert(s, starts);
        g.rules
            .insert(e, vec![make_rule(e, vec![T(n)], None, None, 4)]);
        let rank = Some(PrecedenceKind::Static(2));
        for (lhs, level, pid) in [(a, rank, 5), (b, rank, 6), (c, None, 7)] {
            g.rules
                .insert(lhs, vec![make_rule(lhs, vec![Nt(e)], level, None, pid)]);
        }

        let table = build_lr1_automaton(&g, &FirstFollowSets::compute(&g).unwrap()).unwrap();
        let state = table.goto(table.initial_state, e).unwrap();
        let actions = table.actions(state, d);
        assert_eq!(actions.len(), 3 + usize::from(with_shift), "{actions:?}");
        for (id, rule) in g.all_rules_with_ids() {
            if [a, b, c].contains(&rule.lhs) {
                assert!(actions.contains(&Action::Reduce(id)), "{actions:?}");
            }
        }
        assert_eq!(
            actions.iter().any(|a| matches!(a, Action::Shift(_))),
            with_shift
        );
    }

    #[test]
    fn tied_reductions_keep_a_later_suffix_without_a_shift() {
        check_unresolved_suffix(false);
    }

    #[test]
    fn tied_reductions_keep_a_later_suffix_with_an_unranked_shift() {
        check_unresolved_suffix(true);
    }
}
