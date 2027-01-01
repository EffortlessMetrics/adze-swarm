use std::{
    cmp::Ordering,
    hash::{BuildHasherDefault, Hash, Hasher},
    iter,
};

use indexmap::IndexSet;
use rustc_hash::{FxHashMap, FxHasher};

use crate::tree_sitter_tables::{
    grammars::{ProdRef, ProductionStep, ReservedWordSetId, SyntaxGrammar},
    lookup::{InternalError, InternalResult, Lookup},
    rules::{Associativity, Precedence, Symbol, SymbolType, TokenSet},
    strpool::StrPool,
};

const START_STEPS: [ProductionStep; 1] = [ProductionStep {
    sym_index: 0,
    prec_val: 0,
    alias: 0,
    field: 0,
    reserved: ProductionStep::NO_RESERVED_WORDS,
    flags: SymbolType::NonTerminal as u8,
}];

pub(crate) const START_PRODUCTION_ID: u32 = u32::MAX;

const fn start_production() -> ProdRef<'static> {
    ProdRef {
        steps: &START_STEPS,
        dynamic_precedence: 0,
        requires_eof_lookahead: false,
    }
}

/// Precomputed identity keys for one `(production, dot)` pair.
///
/// `cmp` is the rank of the content tuple `Ord` compared (dynamic precedence,
/// `requires_eof_lookahead`, length, precedence/associativity at the dot, then
/// completed steps' aliases and fields and remaining steps in full). Equal ranks
/// hold _exactly_ when the tuple is equal, so it doubles as the equality class
/// for items without preceding inherited fields. `eq_with_syms` subdivides `cmp`
/// by the completed steps' symbols, which participate in equality only when
/// `has_preceding_inherited_fields` is set.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct DotKeys {
    pub(crate) cmp: u32,
    pub(crate) eq_with_syms: u32,
}

/// The keys of a production from some dot on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ItemKeys<'a> {
    /// The keys at the dot itself.
    dot: DotKeys,
    /// One for each step that is still to come.
    rest: &'a [DotKeys],
}

impl<'a> ItemKeys<'a> {
    fn new(keys: &'a [DotKeys]) -> InternalResult<Self> {
        match keys.split_first() {
            Some((&dot, rest)) => Ok(Self { dot, rest }),
            None => Err(InternalError::Broken(
                "an item is past the end of its production",
            )),
        }
    }
}

/// Identity keys for every `(production, dot)` in a grammar (all grammar productions,
/// every inlined production, and the augmented start production).
pub(crate) struct ItemKeyMap {
    keys: Vec<Box<[DotKeys]>>,
    start: Box<[DotKeys]>,
}

impl ItemKeyMap {
    pub(crate) fn new(grammar: &SyntaxGrammar, str_pool: &StrPool) -> InternalResult<Self> {
        let productions = iter::once(Ok(start_production()))
            .chain((0..grammar.productions.len() as u32).map(|id| grammar.production(id)))
            .collect::<InternalResult<Vec<ProdRef>>>()?;

        let contents = productions
            .iter()
            .enumerate()
            .flat_map(|(slot, &production)| {
                let steps = production.steps.iter().copied();
                let previous = iter::once(None).chain(steps.map(Some));
                previous
                    .enumerate()
                    .map(move |(dot, previous)| ItemContent {
                        slot,
                        production,
                        dot,
                        previous,
                        str_pool,
                    })
            })
            .collect::<Vec<_>>();
        let mut contents = contents.iter().collect::<Vec<_>>();
        contents.sort_unstable();

        let mut slot_keys = productions
            .iter()
            .map(|production| vec![DotKeys::default(); production.steps.len() + 1])
            .map(Vec::into_boxed_slice)
            .collect::<Vec<_>>();
        // Dense ids in sorted order: equal content shares an id, distinct content gets the next up
        let mut cmp_id = 0;
        let mut previous = None;
        // Each cmp class is refined by preceding symbols: read only under
        // `has_preceding_inherited_fields`.
        let mut sym_classes = FxHashMap::default();
        for content in contents {
            if previous.is_some_and(|previous| previous != content) {
                cmp_id += 1;
            }
            previous = Some(content);

            let completed_steps = content.production.steps.iter().take(content.dot);
            let syms = completed_steps.map(|s| s.symbol()).collect::<Vec<_>>();
            let next = sym_classes.len() as u32;
            *slot_keys
                .at_mut(content.slot, "production")?
                .at_mut(content.dot, "step of a production")? = DotKeys {
                cmp: cmp_id,
                eq_with_syms: *sym_classes.entry((cmp_id, syms)).or_insert(next),
            };
        }

        let mut slot_keys = slot_keys.into_iter();
        let start = slot_keys.next().unwrap_or_default();
        Ok(Self {
            keys: slot_keys.collect(),
            start,
        })
    }

    /// The keys for a production of this grammar with the dot before step `dot`.
    pub(crate) fn keys_for(&self, id: u32, dot: u32) -> InternalResult<ItemKeys<'_>> {
        let keys = if id == START_PRODUCTION_ID {
            &self.start
        } else {
            self.keys.at(id, "production")?
        };
        ItemKeys::new(keys.get(dot as usize..).unwrap_or_default())
    }
}

/// The content tuple that `ParseItem`'s `Ord` (and flagless `Eq`) observe, evaluated on
/// `(production, dot)` directly. Ranking the set of all keys by this order makes
/// the dense `cmp` order-preserving. Item ordering only ever compares same-dot pairs,
/// and the dot comparison keeps the order total across dots so ranks are well defined.
struct ItemContent<'a> {
    /// The number of the production in `ItemKeyMap::new`.
    slot: usize,
    production: ProdRef<'a>,
    dot: usize,
    /// The step before the dot.
    previous: Option<ProductionStep>,
    str_pool: &'a StrPool,
}

impl Eq for ItemContent<'_> {}

impl ItemContent<'_> {
    fn prec(&self) -> Precedence {
        self.previous
            .map_or(Precedence::None, ProductionStep::precedence)
    }

    fn assoc(&self) -> Option<Associativity> {
        self.previous.and_then(ProductionStep::associativity)
    }

    fn prec_cmp(&self, a: Precedence, b: Precedence) -> Ordering {
        match (a, b) {
            (Precedence::None, Precedence::None) => Ordering::Equal,
            (Precedence::Integer(a), Precedence::Integer(b)) => a.cmp(&b),
            (Precedence::Name(a), Precedence::Name(b)) => {
                self.str_pool.resolve(a).cmp(self.str_pool.resolve(b))
            }
            (Precedence::None, _) | (Precedence::Integer(_), Precedence::Name(_)) => Ordering::Less,
            (_, Precedence::None) | (Precedence::Name(_), Precedence::Integer(_)) => {
                Ordering::Greater
            }
        }
    }

    fn alias_cmp(&self, a: ProductionStep, b: ProductionStep) -> Ordering {
        let key = |step: ProductionStep| {
            step.alias()
                .map(|alias| (self.str_pool.resolve(alias.value), alias.is_named))
        };
        key(a).cmp(&key(b))
    }

    fn field_cmp(&self, a: ProductionStep, b: ProductionStep) -> Ordering {
        let key = |step: ProductionStep| step.field().map(|field| self.str_pool.resolve(field));
        key(a).cmp(&key(b))
    }

    fn step_cmp(&self, a: ProductionStep, b: ProductionStep) -> Ordering {
        a.symbol()
            .cmp(&b.symbol())
            .then_with(|| self.prec_cmp(a.precedence(), b.precedence()))
            .then_with(|| a.associativity().cmp(&b.associativity()))
            .then_with(|| self.alias_cmp(a, b))
            .then_with(|| self.field_cmp(a, b))
            .then_with(|| a.reserved.cmp(&b.reserved))
    }
}

impl Ord for ItemContent<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.production
            .dynamic_precedence
            .cmp(&other.production.dynamic_precedence)
            .then_with(|| {
                self.production
                    .requires_eof_lookahead
                    .cmp(&other.production.requires_eof_lookahead)
            })
            .then_with(|| {
                self.production
                    .steps
                    .len()
                    .cmp(&other.production.steps.len())
            })
            .then_with(|| self.prec_cmp(self.prec(), other.prec()))
            .then_with(|| self.assoc().cmp(&other.assoc()))
            .then_with(|| self.dot.cmp(&other.dot))
            .then_with(|| {
                let steps = self.production.steps.iter().zip(other.production.steps);
                for (i, (&sa, &sb)) in steps.enumerate() {
                    let o = if i < self.dot {
                        self.alias_cmp(sa, sb).then_with(|| self.field_cmp(sa, sb))
                    } else {
                        self.step_cmp(sa, sb)
                    };
                    if o != Ordering::Equal {
                        return o;
                    }
                }
                Ordering::Equal
            })
    }
}

impl PartialOrd for ItemContent<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for ItemContent<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

/// A [`ParseItem`] represents an in-progress match of a single production in a grammar.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ParseItem<'a> {
    /// The index of the parent rule within the grammar.
    pub(crate) variable_index: u32,
    /// The number of symbols that have already been matched.
    pub(crate) step_index: u32,
    /// The id of the production being matched.
    pub(crate) prod_id: u32,
    /// The `production`'s identity keys from `step_index` on.
    pub(crate) keys: ItemKeys<'a>,
    /// A boolean indicating whether any of the already-matched children were
    /// hidden nodes and had fields. Ordinarily, a parse item's behavior is not
    /// affected by the symbols of its preceding children; it only needs to
    /// keep track of their fields and aliases.
    ///
    /// Take for example these two items:
    ///   X -> a b • c
    ///   X -> a g • c
    ///
    /// They can be considered equivalent, for the purposes of parse table
    /// generation, because they entail the same actions. But if this flag is
    /// true, then the item's set of inherited fields may depend on the specific
    /// symbols of its preceding children.
    pub(crate) has_preceding_inherited_fields: bool,
}

/// Interned lookahead set. An index into a [`LookaheadPool`]. Ids are canonical,
/// so id equality is equivalent to underlying [`TokenSet`] equality.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct LookaheadSetId(u32);

impl Default for LookaheadSetId {
    fn default() -> Self {
        LookaheadSetPool::EMPTY
    }
}

/// Interner for lookahead [`TokenSet`]s. Item-set entries store ids.
pub(crate) struct LookaheadSetPool {
    sets: IndexSet<TokenSet, BuildHasherDefault<FxHasher>>,
    union_memo: FxHashMap<(LookaheadSetId, LookaheadSetId), LookaheadSetId>,
    insert_memo: FxHashMap<(LookaheadSetId, Symbol), LookaheadSetId>,
}

impl LookaheadSetPool {
    pub(crate) const EMPTY: LookaheadSetId = LookaheadSetId(0);

    pub(crate) fn new() -> Self {
        let mut pool = Self {
            sets: IndexSet::default(),
            union_memo: FxHashMap::default(),
            insert_memo: FxHashMap::default(),
        };
        let empty = pool.intern(TokenSet::new());
        debug_assert_eq!(empty, Self::EMPTY);
        pool
    }

    #[inline]
    pub(crate) fn get(&self, id: LookaheadSetId) -> InternalResult<&TokenSet> {
        self.sets
            .get_index(id.0 as usize)
            .ok_or(InternalError::Broken("a set of lookaheads is missing"))
    }

    pub(crate) fn intern(&mut self, set: TokenSet) -> LookaheadSetId {
        let (index, _) = self.sets.insert_full(set);
        LookaheadSetId(index as u32)
    }

    pub(crate) fn intern_ref(&mut self, set: &TokenSet) -> LookaheadSetId {
        if let Some(index) = self.sets.get_index_of(set) {
            return LookaheadSetId(index as u32);
        }
        self.intern(set.clone())
    }

    pub(crate) fn singleton(&mut self, symbol: Symbol) -> InternalResult<LookaheadSetId> {
        self.insert(Self::EMPTY, symbol)
    }

    pub(crate) fn insert(
        &mut self,
        id: LookaheadSetId,
        symbol: Symbol,
    ) -> InternalResult<LookaheadSetId> {
        if self.get(id)?.contains(symbol) {
            return Ok(id);
        }
        if let Some(&result) = self.insert_memo.get(&(id, symbol)) {
            return Ok(result);
        }
        let mut set = self.get(id)?.clone();
        set.insert(symbol)?;
        let result = self.intern(set);
        self.insert_memo.insert((id, symbol), result);
        Ok(result)
    }

    pub(crate) fn union(
        &mut self,
        left: LookaheadSetId,
        right: LookaheadSetId,
    ) -> InternalResult<LookaheadSetId> {
        if left == right || right == Self::EMPTY {
            return Ok(left);
        }
        if left == Self::EMPTY {
            return Ok(right);
        }
        let key = (left.min(right), left.max(right));
        if let Some(&result) = self.union_memo.get(&key) {
            return Ok(result);
        }
        let mut set = self.get(key.0)?.clone();
        set.insert_all(self.get(key.1)?);
        let result = self.intern(set);
        self.union_memo.insert(key, result);
        Ok(result)
    }
}

/// Represents a set of in-progress matches of productions in a grammar.
///
/// For each in-progress match, a set of "lookaheads" (tokens that are allowed to
/// *follow* the in-progress rule) are included. This object corresponds directly
/// to a state in the final parse table.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(crate) struct ParseItemSet<'a> {
    pub(crate) entries: Vec<ParseItemSetEntry<'a>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParseItemSetEntry<'a> {
    pub(crate) item: ParseItem<'a>,
    pub(crate) lookaheads: LookaheadSetId,
    pub(crate) following_reserved_word_set: ReservedWordSetId,
}

/// A [`ParseItemSetCore`] is like a [`ParseItemSet`], but without the lookahead
/// information. Parse states with the same core are candidates for merging.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParseItemSetCore<'a> {
    pub(crate) entries: Vec<ParseItem<'a>>,
}

impl<'a> ParseItem<'a> {
    pub(crate) fn start(key_map: &'a ItemKeyMap) -> InternalResult<Self> {
        Ok(ParseItem {
            variable_index: u32::MAX,
            prod_id: START_PRODUCTION_ID,
            keys: key_map.keys_for(START_PRODUCTION_ID, 0)?,
            step_index: 0,
            has_preceding_inherited_fields: false,
        })
    }

    /// The production being matched.
    #[inline]
    pub(crate) fn production<'g>(&self, grammar: &'g SyntaxGrammar) -> InternalResult<ProdRef<'g>> {
        if self.prod_id == START_PRODUCTION_ID {
            Ok(start_production())
        } else {
            grammar.production(self.prod_id)
        }
    }

    pub(crate) fn step(&self, grammar: &SyntaxGrammar) -> InternalResult<Option<ProductionStep>> {
        let steps = self.production(grammar)?.steps;
        Ok(steps.get(self.step_index as usize).copied())
    }

    pub(crate) fn symbol(&self, grammar: &SyntaxGrammar) -> InternalResult<Option<Symbol>> {
        Ok(self.step(grammar)?.map(ProductionStep::symbol))
    }

    pub(crate) fn associativity(
        &self,
        grammar: &SyntaxGrammar,
    ) -> InternalResult<Option<Associativity>> {
        let step = self.prev_step(grammar)?;
        Ok(step.and_then(ProductionStep::associativity))
    }

    pub(crate) fn precedence(&self, grammar: &SyntaxGrammar) -> InternalResult<Precedence> {
        let step = self.prev_step(grammar)?;
        Ok(step.map_or(Precedence::None, ProductionStep::precedence))
    }

    fn prev_step(&self, grammar: &SyntaxGrammar) -> InternalResult<Option<ProductionStep>> {
        let Some(index) = self.step_index.checked_sub(1) else {
            return Ok(None);
        };
        let steps = self.production(grammar)?.steps;
        Ok(Some(*steps.at(index, "step of a production")?))
    }

    #[must_use]
    pub(crate) const fn is_done(&self) -> bool {
        self.keys.rest.is_empty()
    }

    #[must_use]
    pub(crate) const fn is_augmented(&self) -> bool {
        self.variable_index == u32::MAX
    }

    /// Create an item like this one, but advanced by one step.
    pub(crate) fn successor(&self) -> InternalResult<Self> {
        Ok(ParseItem {
            variable_index: self.variable_index,
            prod_id: self.prod_id,
            keys: ItemKeys::new(self.keys.rest)?,
            step_index: self.step_index + 1,
            has_preceding_inherited_fields: self.has_preceding_inherited_fields,
        })
    }

    /// Create an item identical to this one, but with a different production.
    /// This is used when dynamically "inlining" certain symbols in a production.
    pub(crate) fn substitute_production(
        &self,
        prod_id: u32,
        key_map: &'a ItemKeyMap,
    ) -> InternalResult<Self> {
        let mut result = *self;
        result.prod_id = prod_id;
        result.keys = key_map.keys_for(prod_id, self.step_index)?;
        Ok(result)
    }

    /// This item's identity keys at the current dot.
    #[must_use]
    const fn dot_keys(&self) -> DotKeys {
        self.keys.dot
    }
}

impl<'a> ParseItemSet<'a> {
    #[inline]
    pub(crate) fn insert(
        &mut self,
        item: ParseItem<'a>,
    ) -> InternalResult<&mut ParseItemSetEntry<'a>> {
        let index = match self.entries.binary_search_by(|e| e.item.cmp(&item)) {
            Err(i) => {
                self.entries.insert(
                    i,
                    ParseItemSetEntry {
                        item,
                        lookaheads: LookaheadSetPool::EMPTY,
                        following_reserved_word_set: ReservedWordSetId::default(),
                    },
                );
                i
            }
            Ok(i) => i,
        };
        self.entries.at_mut(index, "item of a state")
    }

    #[must_use]
    pub(crate) fn core(&self) -> ParseItemSetCore<'a> {
        ParseItemSetCore {
            entries: self.entries.iter().map(|e| e.item).collect(),
        }
    }
}

pub(crate) fn prec_display(prec: Precedence, str_pool: &StrPool) -> String {
    match prec {
        Precedence::None => "none".to_string(),
        Precedence::Integer(i) => i.to_string(),
        Precedence::Name(sid) => format!("'{}'", str_pool.resolve(sid)),
    }
}

impl Hash for ParseItem<'_> {
    fn hash<H: Hasher>(&self, hasher: &mut H) {
        hasher.write_u32(self.variable_index);
        hasher.write_u32(self.step_index);

        // The already-matched children don't play any role in the parse state for
        // this item, unless any of the following are true:
        //   * the children have fields
        //   * the children have aliases
        //   * the children are hidden and represent rules that have fields.
        // See the docs for `has_preceding_inherited_fields`.
        // Preceding symbols participate only in `eq_with_syms`.
        let keys = self.dot_keys();
        if self.has_preceding_inherited_fields {
            hasher.write_u8(1);
            hasher.write_u32(keys.eq_with_syms);
        } else {
            hasher.write_u8(0);
            hasher.write_u32(keys.cmp);
        }
    }
}

impl PartialEq for ParseItem<'_> {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        if self.variable_index != other.variable_index
            || self.step_index != other.step_index
            || self.has_preceding_inherited_fields != other.has_preceding_inherited_fields
        {
            return false;
        }

        if self.has_preceding_inherited_fields {
            self.dot_keys().eq_with_syms == other.dot_keys().eq_with_syms
        } else {
            self.dot_keys().cmp == other.dot_keys().cmp
        }
    }
}

impl Ord for ParseItem<'_> {
    #[inline]
    fn cmp(&self, other: &Self) -> Ordering {
        self.step_index
            .cmp(&other.step_index)
            .then_with(|| self.variable_index.cmp(&other.variable_index))
            .then_with(|| self.dot_keys().cmp.cmp(&other.dot_keys().cmp))
            .then_with(|| {
                self.has_preceding_inherited_fields
                    .cmp(&other.has_preceding_inherited_fields)
            })
            .then_with(|| {
                if self.has_preceding_inherited_fields {
                    self.dot_keys()
                        .eq_with_syms
                        .cmp(&other.dot_keys().eq_with_syms)
                } else {
                    Ordering::Equal
                }
            })
    }
}

impl PartialOrd for ParseItem<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Eq for ParseItem<'_> {}

impl Hash for ParseItemSet<'_> {
    fn hash<H: Hasher>(&self, hasher: &mut H) {
        hasher.write_usize(self.entries.len());
        for entry in &self.entries {
            entry.item.hash(hasher);
            entry.lookaheads.hash(hasher);
            entry.following_reserved_word_set.hash(hasher);
        }
    }
}

impl Hash for ParseItemSetCore<'_> {
    fn hash<H: Hasher>(&self, hasher: &mut H) {
        hasher.write_usize(self.entries.len());
        for item in &self.entries {
            item.hash(hasher);
        }
    }
}
