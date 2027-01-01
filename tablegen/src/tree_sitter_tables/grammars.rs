use rustc_hash::FxHashMap;

use crate::tree_sitter_tables::{
    node_types::ChildType,
    rules::{Alias, AliasMap, Associativity, Precedence, RuleId, RulePool, SymbolType},
    strpool::StrId,
};

use super::{
    nfa::Nfa,
    rules::{Symbol, TokenSet},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum VariableType {
    Hidden,
    Auxiliary,
    Anonymous,
    Named,
}

#[derive(Clone, Copy)]
pub(crate) struct Variable {
    pub(crate) name: StrId,
    pub(crate) root: RuleId,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(crate) enum PrecedenceEntry {
    Name(StrId),
    Symbol(StrId),
}

/// The parsed grammar.
#[derive(Default)]
pub(crate) struct InputGrammar {
    pub(crate) pool: RulePool,
    pub(crate) name: StrId,
    pub(crate) variables: Vec<Variable>,
    pub(crate) external_roots: Vec<RuleId>,
    pub(crate) extra_roots: Vec<RuleId>,
    pub(crate) reserved_sets: Vec<ReservedWordContext>,
    pub(crate) supertype_names: Vec<StrId>,
    pub(crate) conflict_names: Vec<Vec<StrId>>,
    pub(crate) inline_names: Vec<StrId>,
    pub(crate) word_name: Option<StrId>,
    pub(crate) precedence_orderings: Vec<Vec<PrecedenceEntry>>,
}

#[derive(Clone)]
pub(crate) struct ReservedWordContext {
    pub(crate) name: StrId,
    pub(crate) roots: Vec<RuleId>,
}

// Extracted lexical grammar

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct LexicalVariable {
    pub(crate) name: StrId,
    pub(crate) kind: VariableType,
    pub(crate) implicit_precedence: i32,
    pub(crate) start_state: u32,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct LexicalGrammar {
    pub(crate) nfa: Nfa,
    pub(crate) variables: Vec<LexicalVariable>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub(crate) struct ProductionStep {
    pub(crate) sym_index: u32,
    pub(crate) prec_val: i32,
    pub(crate) alias: u32,
    pub(crate) field: u32,
    pub(crate) reserved: u16,
    pub(crate) flags: u8,
}

const _: () = assert!(std::mem::size_of::<ProductionStep>() == 20);

#[rustfmt::skip]
impl ProductionStep {
    // `FStep::flags` bit layout
    //     - 0-2 kind (`SymbolType`)
    //     - 3-4 precedence tag (None 00, Integer 01, Name 10)
    //     - 5-6 associativity  (None 00, Left 01, Right 10)
    //     - 7   alias `is_named`
    const KIND_MASK: u8    = 0b0000_0111;
    const PREC_INTEGER: u8 = 0b0000_1000;
    const PREC_NAME: u8    = 0b0001_0000;
    const PREC_MASK: u8    = 0b0001_1000;
    const ASSOC_LEFT: u8   = 0b0010_0000;
    const ASSOC_RIGHT: u8  = 0b0100_0000;
    const ASSOC_MASK: u8   = 0b0110_0000;
    const ALIAS_NAMED: u8  = 0b1000_0000;

    /// `FStep::reserved` sentinel, meaning no reserved word set at all. Only the augmented
    /// start production carries it, and it must never index the reserved-sets table.
    pub(crate) const NO_RESERVED_WORDS: u16 = u16::MAX;
}

impl ProductionStep {
    /// Pack a production step's components into its flat `FStep` representation.
    #[must_use]
    pub(crate) fn pack(
        symbol: Symbol,
        prec: Precedence,
        assoc: Option<Associativity>,
        alias: Option<Alias>,
        field: Option<StrId>,
        reserved: u16,
    ) -> Self {
        let mut step = Self {
            sym_index: symbol.index,
            reserved,
            flags: symbol.kind as u8,
            ..Default::default()
        };
        step.set_precedence(prec);
        step.set_associativity(assoc);
        step.set_alias(alias);
        step.set_field(field);
        step
    }

    #[must_use]
    pub(crate) const fn symbol(self) -> Symbol {
        Symbol {
            kind: match self.flags & Self::KIND_MASK {
                0 => SymbolType::External,
                1 => SymbolType::End,
                2 => SymbolType::EndOfNonTerminalExtra,
                3 => SymbolType::Terminal,
                _ => SymbolType::NonTerminal,
            },
            index: self.sym_index,
        }
    }

    #[must_use]
    pub(crate) const fn precedence(self) -> Precedence {
        match self.flags & Self::PREC_MASK {
            Self::PREC_INTEGER => Precedence::Integer(self.prec_val),
            Self::PREC_NAME => Precedence::Name(StrId::from_raw(self.prec_val as u32)),
            _ => Precedence::None,
        }
    }

    pub(crate) const fn set_precedence(&mut self, prec: Precedence) {
        let (bits, val) = match prec {
            Precedence::None => (0, 0),
            Precedence::Integer(n) => (Self::PREC_INTEGER, n),
            Precedence::Name(sid) => (Self::PREC_NAME, sid.raw() as i32),
        };
        self.prec_val = val;
        self.flags = (self.flags & !Self::PREC_MASK) | bits;
    }

    #[must_use]
    pub(crate) const fn associativity(self) -> Option<Associativity> {
        match self.flags & Self::ASSOC_MASK {
            Self::ASSOC_LEFT => Some(Associativity::Left),
            Self::ASSOC_RIGHT => Some(Associativity::Right),
            _ => None,
        }
    }

    pub(crate) const fn set_associativity(&mut self, assoc: Option<Associativity>) {
        let bits = match assoc {
            None => 0,
            Some(Associativity::Left) => Self::ASSOC_LEFT,
            Some(Associativity::Right) => Self::ASSOC_RIGHT,
        };
        self.flags = (self.flags & !Self::ASSOC_MASK) | bits;
    }

    #[must_use]
    pub(crate) fn alias(self) -> Option<Alias> {
        (self.alias != 0).then(|| Alias {
            value: StrId::from_raw(self.alias),
            is_named: self.flags & Self::ALIAS_NAMED != 0,
        })
    }

    pub(crate) fn set_alias(&mut self, alias: Option<Alias>) {
        self.alias = alias.map_or(0, |a| a.value.raw());
        self.set_alias_named(alias.is_some_and(|a| a.is_named));
    }

    pub(crate) const fn set_alias_named(&mut self, named: bool) {
        self.flags = (self.flags & !Self::ALIAS_NAMED) | if named { Self::ALIAS_NAMED } else { 0 };
    }

    #[must_use]
    pub(crate) fn field(self) -> Option<StrId> {
        (self.field != 0).then(|| StrId::from_raw(self.field))
    }

    pub(crate) fn set_field(&mut self, field: Option<StrId>) {
        self.field = field.map_or(0, StrId::raw);
    }

    pub(crate) fn child_type(&self, default_aliases: &AliasMap) -> ChildType {
        if let Some(alias) = self.alias() {
            ChildType::Aliased(alias)
        } else if let Some(alias) = default_aliases.get(&self.symbol()) {
            ChildType::Aliased(*alias)
        } else {
            ChildType::Normal(self.symbol())
        }
    }
}

// Extracted syntax grammar

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct ReservedWordSetId(pub u32);

impl std::fmt::Display for ReservedWordSetId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// A flattened production consisting of a step range, its dynamic precedence, and
/// whether its reduce action is gated on end-of-input lookahead.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Production {
    pub(crate) steps_start: u32,
    pub(crate) steps_len: u32,
    pub(crate) dynamic_precedence: i32,
    /// True when the production was written ending in `eof()`. The reduce
    /// action for this production is only emitted under the end-of-input
    /// lookahead, never as a shift.
    pub(crate) requires_eof_lookahead: bool,
}

impl Production {
    #[must_use]
    pub(crate) const fn step_range(self) -> std::ops::Range<usize> {
        self.steps_start as usize..(self.steps_start + self.steps_len) as usize
    }
}

/// Flattened output: one backing store of steps, productions as `[start, len)`
/// ranges into it, and per-variable production ranges.
#[derive(Clone, Default)]
pub(crate) struct ProductionStore {
    pub(crate) steps: Vec<ProductionStep>,
    pub(crate) productions: Vec<Production>,
    pub(crate) var_prods: Vec<(u32, u32)>,
}

#[derive(Debug, Default)]
pub(crate) struct InlinedProductionMap {
    pub(crate) map: FxHashMap<(u32, u32), Vec<u32>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SyntaxVariable {
    pub(crate) name: StrId,
    pub(crate) kind: VariableType,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExternalToken {
    pub(crate) name: StrId,
    pub(crate) kind: VariableType,
    pub(crate) corresponding_internal_token: Option<Symbol>,
}

#[derive(Debug, Default)]
pub(crate) struct SyntaxGrammar {
    pub(crate) variables: Vec<SyntaxVariable>,
    pub(crate) extra_symbols: Vec<Symbol>,
    pub(crate) expected_conflicts: Vec<Vec<Symbol>>,
    pub(crate) external_tokens: Vec<ExternalToken>,
    pub(crate) supertype_symbols: Vec<Symbol>,
    pub(crate) variables_to_inline: Vec<Symbol>,
    pub(crate) word_token: Option<Symbol>,
    pub(crate) precedence_orderings: Vec<Vec<PrecedenceEntry>>,
    pub(crate) reserved_word_sets: Vec<TokenSet>,

    pub(crate) steps: Vec<ProductionStep>,
    pub(crate) productions: Vec<Production>,
    pub(crate) var_prods: Vec<(u32, u32)>,
}

impl SyntaxGrammar {
    #[must_use]
    pub(crate) fn production(&self, id: u32) -> ProdRef<'_> {
        let p = self.productions[id as usize];
        ProdRef {
            steps: &self.steps[p.step_range()],
            dynamic_precedence: p.dynamic_precedence,
            requires_eof_lookahead: p.requires_eof_lookahead,
        }
    }

    /// The pooled production ids belonging to a variable
    #[must_use]
    pub(crate) fn variable_prod_ids(&self, variable_index: usize) -> std::ops::Range<u32> {
        let (start, end) = self.var_prods[variable_index];
        start..end
    }
}

/// A production in the pooled [`SyntaxGrammar`] storage
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProdRef<'a> {
    pub(crate) steps: &'a [ProductionStep],
    pub(crate) dynamic_precedence: i32,
    pub(crate) requires_eof_lookahead: bool,
}

impl ProdRef<'_> {
    #[must_use]
    pub(crate) fn first_symbol(&self) -> Option<Symbol> {
        self.steps.first().map(|s| s.symbol())
    }
}

impl VariableType {
    #[must_use]
    pub(crate) fn is_visible(self) -> bool {
        self == Self::Named || self == Self::Anonymous
    }
}

impl LexicalGrammar {
    pub(crate) fn variable_indices_for_nfa_states<'a>(
        &'a self,
        state_ids: &'a [u32],
    ) -> impl Iterator<Item = usize> + 'a {
        let mut prev = None;
        state_ids.iter().filter_map(move |state_id| {
            let variable_id = self.variable_index_for_nfa_state(*state_id);
            if prev == Some(variable_id) {
                None
            } else {
                prev = Some(variable_id);
                prev
            }
        })
    }

    #[must_use]
    pub(crate) fn variable_index_for_nfa_state(&self, state_id: u32) -> usize {
        // The NFA is built in reverse (accept state first, entry state last), so
        // each variable's `start_state` is the last (highest) NFA state allocated
        // for it. These values are monotonically increasing, so we can binary
        // search for the first variable whose start_state >= state_id.
        self.variables.partition_point(|v| v.start_state < state_id)
    }
}

impl SyntaxVariable {
    #[must_use]
    pub(crate) fn is_auxiliary(&self) -> bool {
        self.kind == VariableType::Auxiliary
    }

    #[must_use]
    pub(crate) fn is_hidden(&self) -> bool {
        self.kind == VariableType::Hidden || self.kind == VariableType::Auxiliary
    }
}

impl InlinedProductionMap {
    #[must_use]
    pub(crate) fn inlined_prod_ids(&self, prod_id: u32, step_index: u32) -> Option<&[u32]> {
        self.map.get(&(prod_id, step_index)).map(Vec::as_slice)
    }
}
