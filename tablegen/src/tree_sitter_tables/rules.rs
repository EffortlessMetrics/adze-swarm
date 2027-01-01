//! Flat, pool-indexed rule IR for the grammar backend.
//!
//! Nodes live in one append-only arena and reference children by index, so passes
//! are iterative pool walks with in-place rewrites.

use crate::tree_sitter_tables::{
    bitvec::{BitVec, SetBitsIter},
    grammars::VariableType,
    lookup::{InternalError, InternalResult, Lookup, try_any},
    strpool::{StrId, StrPool},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum SymbolType {
    External = 0,
    End = 1,
    EndOfNonTerminalExtra = 2,
    Terminal = 3,
    NonTerminal = 4,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Associativity {
    Left,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub(crate) struct Alias {
    pub(crate) value: StrId,
    pub(crate) is_named: bool,
}

impl Alias {
    #[must_use]
    pub(crate) const fn kind(self) -> VariableType {
        if self.is_named {
            VariableType::Named
        } else {
            VariableType::Anonymous
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub(crate) enum Precedence {
    #[default]
    None,
    Integer(i32),
    Name(StrId),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct MetadataParams {
    pub(crate) precedence: Precedence,
    pub(crate) associativity: Option<Associativity>,
    pub(crate) dynamic_precedence: i32,
    pub(crate) alias: Option<Alias>,
    pub(crate) field: Option<StrId>,
    pub(crate) is_token: bool,
    pub(crate) is_main_token: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Symbol {
    pub(crate) kind: SymbolType,
    pub(crate) index: u32,
}

impl Symbol {
    #[must_use]
    pub(crate) fn is_terminal(self) -> bool {
        self.kind == SymbolType::Terminal
    }

    #[must_use]
    pub(crate) fn is_non_terminal(self) -> bool {
        self.kind == SymbolType::NonTerminal
    }

    #[must_use]
    pub(crate) fn is_external(self) -> bool {
        self.kind == SymbolType::External
    }

    #[must_use]
    pub(crate) fn is_eof(self) -> bool {
        self.kind == SymbolType::End
    }

    #[must_use]
    pub(crate) const fn non_terminal(index: usize) -> Self {
        Self {
            kind: SymbolType::NonTerminal,
            index: index as u32,
        }
    }

    #[must_use]
    pub(crate) const fn terminal(index: usize) -> Self {
        Self {
            kind: SymbolType::Terminal,
            index: index as u32,
        }
    }

    #[must_use]
    pub(crate) const fn external(index: usize) -> Self {
        Self {
            kind: SymbolType::External,
            index: index as u32,
        }
    }

    #[must_use]
    pub(crate) const fn end() -> Self {
        Self {
            kind: SymbolType::End,
            index: 0,
        }
    }

    #[must_use]
    pub(crate) const fn end_of_nonterminal_extra() -> Self {
        Self {
            kind: SymbolType::EndOfNonTerminalExtra,
            index: 0,
        }
    }
}

/// A pooled rule node.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Rule {
    Blank,
    String(StrId),
    Pattern(StrId, StrId),
    NamedSymbol(StrId),
    Sym { kind: SymbolType, index: u32 },
    Seq(RuleIdRange),
    Choice(RuleIdRange),
    Repeat(RuleId),
    Eof,
    Metadata { params: ParamsId, rule: RuleId },
    Reserved { rule: RuleId, ctx: StrId },
}

const _: () = assert!(std::mem::size_of::<Rule>() <= 12);

impl From<Symbol> for Rule {
    fn from(value: Symbol) -> Self {
        Self::Sym {
            kind: value.kind,
            index: value.index,
        }
    }
}

impl Rule {
    pub(crate) const fn symbol(self) -> Option<Symbol> {
        match self {
            Self::Sym { kind, index } => Some(Symbol { kind, index }),
            _ => None,
        }
    }
}

/// The arena: nodes, their pooled children/params, and the string interner.
/// Storage is append-only, passes rewrite nodes in place and may orphan subtrees.
#[derive(Clone, Default)]
pub(crate) struct RulePool {
    nodes: Vec<Rule>,
    children: Vec<RuleId>,
    params: Vec<MetadataParams>,
    str_pool: StrPool,
}

impl RulePool {
    pub(crate) fn node(&self, id: RuleId) -> InternalResult<Rule> {
        self.nodes.at(id.0, "rule").copied()
    }

    pub(crate) fn set_node(&mut self, id: RuleId, node: Rule) -> InternalResult<()> {
        *self.nodes.at_mut(id.0, "rule")? = node;
        Ok(())
    }

    pub(crate) fn push_node(&mut self, node: Rule) -> RuleId {
        let id = RuleId(self.nodes.len() as u32);
        self.nodes.push(node);
        id
    }

    pub(crate) fn child_slice(&self, range: RuleIdRange) -> InternalResult<&[RuleId]> {
        self.children.part(range.as_range(), "child of a rule")
    }

    pub(crate) fn push_children(&mut self, ids: &[RuleId]) -> RuleIdRange {
        let start = self.children.len() as u32;
        self.children.extend_from_slice(ids);
        RuleIdRange {
            start,
            len: ids.len() as u32,
        }
    }

    pub(crate) fn params(&self, id: ParamsId) -> InternalResult<MetadataParams> {
        self.params.at(id.0, "metadata of a rule").copied()
    }

    pub(crate) fn push_params(&mut self, params: MetadataParams) -> ParamsId {
        let id = ParamsId(self.params.len() as u32);
        self.params.push(params);
        id
    }

    fn metadata_with(&mut self, content: RuleId, f: impl FnOnce(&mut MetadataParams)) -> RuleId {
        // A rule that does not exist is an error for the one who reads it.
        if let Some(Rule::Metadata { params, .. }) = self.nodes.get(content.index())
            && let Some(p) = self.params.get_mut(params.0 as usize)
            && !p.is_token
        {
            f(p);
            return content;
        }
        let mut p = MetadataParams::default();
        f(&mut p);
        let params = self.push_params(p);
        self.push_node(Rule::Metadata {
            params,
            rule: content,
        })
    }

    pub(crate) fn blank(&mut self) -> RuleId {
        self.push_node(Rule::Blank)
    }

    pub(crate) fn string(&mut self, value: StrId) -> RuleId {
        self.push_node(Rule::String(value))
    }

    pub(crate) fn pattern(&mut self, value: StrId, flags: StrId) -> RuleId {
        self.push_node(Rule::Pattern(value, flags))
    }

    pub(crate) fn named_symbol(&mut self, name: StrId) -> RuleId {
        self.push_node(Rule::NamedSymbol(name))
    }

    pub(crate) fn field(&mut self, name: StrId, content: RuleId) -> RuleId {
        self.metadata_with(content, |p| p.field = Some(name))
    }

    pub(crate) fn alias(&mut self, content: RuleId, value: StrId, is_named: bool) -> RuleId {
        self.metadata_with(content, |p| p.alias = Some(Alias { value, is_named }))
    }

    pub(crate) fn token(&mut self, content: RuleId) -> RuleId {
        self.metadata_with(content, |p| p.is_token = true)
    }

    pub(crate) fn immediate_token(&mut self, content: RuleId) -> RuleId {
        self.metadata_with(content, |p| {
            p.is_token = true;
            p.is_main_token = true;
        })
    }

    pub(crate) fn prec(&mut self, value: Precedence, content: RuleId) -> RuleId {
        self.metadata_with(content, |p| p.precedence = value)
    }

    pub(crate) fn prec_left(&mut self, value: Precedence, content: RuleId) -> RuleId {
        self.metadata_with(content, |p| {
            p.associativity = Some(Associativity::Left);
            p.precedence = value;
        })
    }

    pub(crate) fn prec_right(&mut self, value: Precedence, content: RuleId) -> RuleId {
        self.metadata_with(content, |p| {
            p.associativity = Some(Associativity::Right);
            p.precedence = value;
        })
    }

    pub(crate) fn prec_dynamic(&mut self, value: i32, content: RuleId) -> RuleId {
        self.metadata_with(content, |p| p.dynamic_precedence = value)
    }

    pub(crate) fn repeat(&mut self, content: RuleId) -> RuleId {
        self.push_node(Rule::Repeat(content))
    }

    pub(crate) fn eof(&mut self) -> RuleId {
        self.push_node(Rule::Eof)
    }

    pub(crate) fn seq(&mut self, ids: &[RuleId]) -> RuleId {
        let range = self.push_children(ids);
        self.push_node(Rule::Seq(range))
    }

    /// Flatten nested choices and de-dup structurally, keeping a `Choice` node
    /// event for a single element
    pub(crate) fn choice(&mut self, ids: &[RuleId]) -> InternalResult<RuleId> {
        let mut elements: Vec<RuleId> = Vec::with_capacity(ids.len());
        self.push_alternatives(ids, &mut elements)?;
        let range = self.push_children(&elements);
        Ok(self.push_node(Rule::Choice(range)))
    }

    /// Add the alternatives in `ids` to `elements`. Nested choices are taken
    /// apart, and an alternative that `elements` has already is left out.
    pub(crate) fn push_alternatives(
        &self,
        ids: &[RuleId],
        elements: &mut Vec<RuleId>,
    ) -> InternalResult<()> {
        let mut stack: Vec<RuleId> = Vec::with_capacity(ids.len());
        stack.extend(ids.iter().rev());
        while let Some(id) = stack.pop() {
            if let Rule::Choice(range) = self.node(id)? {
                stack.extend(self.child_slice(range)?.iter().rev());
            } else if !try_any(&*elements, |&other| self.subtree_eq(other, id))? {
                elements.push(id);
            }
        }
        Ok(())
    }

    pub(crate) fn reserved(&mut self, content: RuleId, ctx: StrId) -> RuleId {
        self.push_node(Rule::Reserved { rule: content, ctx })
    }

    #[inline]
    #[must_use]
    pub(crate) fn intern(&mut self, s: &str) -> StrId {
        self.str_pool.intern(s)
    }

    #[inline]
    #[must_use]
    pub(crate) fn resolve(&self, id: StrId) -> &str {
        self.str_pool.resolve(id)
    }

    #[must_use]
    pub(crate) fn into_interner(self) -> StrPool {
        self.str_pool
    }

    pub(crate) fn subtree_hash(&self, root: RuleId) -> InternalResult<u64> {
        use std::hash::{Hash, Hasher};
        let mut hasher = rustc_hash::FxHasher::default();
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let node = self.node(id)?;
            std::mem::discriminant(&node).hash(&mut hasher);
            match node {
                Rule::Blank | Rule::Eof => {}
                Rule::String(s) | Rule::NamedSymbol(s) => s.hash(&mut hasher),
                Rule::Pattern(p, f) => {
                    p.hash(&mut hasher);
                    f.hash(&mut hasher);
                }
                Rule::Sym { kind, index } => {
                    (kind as u8).hash(&mut hasher);
                    index.hash(&mut hasher);
                }
                Rule::Seq(range) | Rule::Choice(range) => {
                    hasher.write_u32(range.len);
                    stack.extend(self.child_slice(range)?.iter().rev());
                }
                Rule::Repeat(inner) => stack.push(inner),
                Rule::Metadata { params, rule } => {
                    let p = self.params(params)?;
                    (p.precedence, p.associativity, p.dynamic_precedence).hash(&mut hasher);
                    p.alias.map(|a| (a.value, a.is_named)).hash(&mut hasher);
                    (p.field, p.is_token, p.is_main_token).hash(&mut hasher);
                    stack.push(rule);
                }
                Rule::Reserved { rule, ctx } => {
                    ctx.hash(&mut hasher);
                    stack.push(rule);
                }
            }
        }
        Ok(hasher.finish())
    }

    pub(crate) fn subtree_eq(&self, a: RuleId, b: RuleId) -> InternalResult<bool> {
        let mut stack = vec![(a, b)];
        while let Some((a, b)) = stack.pop() {
            match (self.node(a)?, self.node(b)?) {
                (Rule::Blank, Rule::Blank) | (Rule::Eof, Rule::Eof) => {}
                (Rule::String(x), Rule::String(y))
                | (Rule::NamedSymbol(x), Rule::NamedSymbol(y)) => {
                    if x != y {
                        return Ok(false);
                    }
                }
                (Rule::Pattern(p1, f1), Rule::Pattern(p2, f2)) => {
                    if p1 != p2 || f1 != f2 {
                        return Ok(false);
                    }
                }
                (n1 @ Rule::Sym { .. }, n2 @ Rule::Sym { .. }) => {
                    if n1 != n2 {
                        return Ok(false);
                    }
                }
                (Rule::Seq(r1), Rule::Seq(r2)) | (Rule::Choice(r1), Rule::Choice(r2)) => {
                    if r1.len != r2.len {
                        return Ok(false);
                    }
                    stack.extend(
                        self.child_slice(r1)?
                            .iter()
                            .copied()
                            .zip(self.child_slice(r2)?.iter().copied()),
                    );
                }
                (Rule::Repeat(i1), Rule::Repeat(i2)) => stack.push((i1, i2)),
                #[rustfmt::skip]
                (Rule::Metadata { params: p1, rule: r1 }, Rule::Metadata { params: p2, rule: r2 }) => {
                    if self.params(p1)? != self.params(p2)? {
                        return Ok(false);
                    }
                    stack.push((r1, r2));
                }
                (Rule::Reserved { rule: r1, ctx: c1 }, Rule::Reserved { rule: r2, ctx: c2 }) => {
                    if c1 != c2 {
                        return Ok(false);
                    }
                    stack.push((r1, r2));
                }
                _ => return Ok(false),
            }
        }
        Ok(true)
    }

    /// Whether the subtree at `id` can only match the empty string.
    pub(crate) fn subtree_matches_empty_str(&self, id: RuleId) -> InternalResult<bool> {
        match self.node(id)? {
            Rule::String(sid) => Ok(self.resolve(sid).is_empty()),
            Rule::Metadata { rule, .. } | Rule::Repeat(rule) | Rule::Reserved { rule, .. } => {
                self.subtree_matches_empty_str(rule)
            }
            Rule::Choice(range) => try_any(self.child_slice(range)?, |&child| {
                self.subtree_matches_empty_str(child)
            }),
            Rule::Seq(range) => {
                let can_match_more = try_any(self.child_slice(range)?, |&child| {
                    Ok(!self.subtree_matches_empty_str(child)?)
                })?;
                Ok(!can_match_more)
            }
            _ => Ok(false),
        }
    }

    /// Check if a rule is referenced by another rule.
    ///
    /// This function is used to determine if a variable is used in a given rule,
    /// and `is_external` indicates if the rule is an external, and if it is,
    /// to not assume that a named symbol that is equal to itself means it's being referenced.
    ///
    /// For example, if we have an external rule **and** a normal rule both called `foo`,
    /// `foo` should not be thought of as directly used unless it's used within another rule.
    pub(crate) fn rule_is_referenced(
        &self,
        id: RuleId,
        target: StrId,
        is_external: bool,
    ) -> InternalResult<bool> {
        match self.node(id)? {
            Rule::NamedSymbol(name) => Ok(name == target && !is_external),
            Rule::Choice(range) | Rule::Seq(range) => try_any(self.child_slice(range)?, |&child| {
                self.rule_is_referenced(child, target, false)
            }),
            Rule::Metadata { rule, .. } | Rule::Reserved { rule, .. } => {
                self.rule_is_referenced(rule, target, is_external)
            }
            Rule::Repeat(inner) => self.rule_is_referenced(inner, target, false),
            Rule::Blank | Rule::Eof | Rule::String(_) | Rule::Pattern(..) | Rule::Sym { .. } => {
                Ok(false)
            }
        }
    }

    /// Append every `NamedSymbol` name reachable in `id` to `out`. If
    /// `skip_top_level` is true, a `NamedSymbol` at the root of `id` is
    /// ignored (used for externals entries, which name themselves).
    pub(crate) fn collect_referenced_ids(
        &self,
        id: RuleId,
        skip_top_level: bool,
        out: &mut Vec<StrId>,
    ) -> InternalResult<()> {
        match self.node(id)? {
            Rule::NamedSymbol(name) => {
                if !skip_top_level {
                    out.push(name);
                }
            }
            Rule::Choice(range) | Rule::Seq(range) => {
                for &c in self.child_slice(range)? {
                    self.collect_referenced_ids(c, false, out)?;
                }
            }
            Rule::Metadata { rule, .. } | Rule::Reserved { rule, .. } => {
                self.collect_referenced_ids(rule, skip_top_level, out)?;
            }
            Rule::Repeat(inner) => self.collect_referenced_ids(inner, false, out)?,
            Rule::Blank | Rule::Eof | Rule::String(_) | Rule::Pattern(..) | Rule::Sym { .. } => {}
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct RuleId(u32);

impl RuleId {
    #[must_use]
    pub(crate) const fn index(self) -> usize {
        self.0 as usize
    }
}

/// Index into [`RulePool::params`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct ParamsId(u32);

/// A `[start, start + len)` slice of [`RulePool::children`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct RuleIdRange {
    pub(crate) start: u32,
    pub(crate) len: u32,
}

impl RuleIdRange {
    #[must_use]
    pub(crate) const fn as_range(self) -> std::ops::Range<usize> {
        self.start as usize..(self.start + self.len) as usize
    }
}

// Because tokens are represented as small (~400 max) unsigned integers,
// sets of tokens can be efficiently represented as bit vectors with each
// index corresponding to a token, and each value representing whether or not
// the token is present in the set.
#[derive(Default, Clone, PartialEq, Eq, Hash)]
pub(crate) struct TokenSet {
    terminal_bits: BitVec,
    external_bits: BitVec,
    eof: bool,
    end_of_nonterminal_extra: bool,
}

impl std::fmt::Debug for TokenSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl PartialOrd for TokenSet {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for TokenSet {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.terminal_bits
            .cmp(&other.terminal_bits)
            .then_with(|| self.external_bits.cmp(&other.external_bits))
            .then_with(|| self.eof.cmp(&other.eof))
            .then_with(|| {
                self.end_of_nonterminal_extra
                    .cmp(&other.end_of_nonterminal_extra)
            })
    }
}

impl TokenSet {
    #[must_use]
    pub(crate) const fn new() -> Self {
        Self {
            terminal_bits: BitVec::new(),
            external_bits: BitVec::new(),
            eof: false,
            end_of_nonterminal_extra: false,
        }
    }

    #[must_use]
    pub(crate) fn with_capacity(n_terminals: usize, n_externals: usize) -> Self {
        Self {
            terminal_bits: BitVec::with_capacity(n_terminals),
            external_bits: BitVec::with_capacity(n_externals),
            eof: false,
            end_of_nonterminal_extra: false,
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = Symbol> + '_ {
        SetBitsIter::new(self.terminal_bits.as_slice())
            .map(Symbol::terminal)
            .chain(SetBitsIter::new(self.external_bits.as_slice()).map(Symbol::external))
            .chain(if self.eof { Some(Symbol::end()) } else { None })
            .chain(if self.end_of_nonterminal_extra {
                Some(Symbol::end_of_nonterminal_extra())
            } else {
                None
            })
    }

    pub(crate) fn terminals(&self) -> impl Iterator<Item = Symbol> + '_ {
        SetBitsIter::new(self.terminal_bits.as_slice()).map(Symbol::terminal)
    }

    /// A set of these symbols, which must be tokens.
    pub(crate) fn from_tokens(tokens: impl IntoIterator<Item = Symbol>) -> InternalResult<Self> {
        let mut result = Self::new();
        for token in tokens {
            result.insert(token)?;
        }
        Ok(result)
    }

    /// The set of the first `count` terminals.
    pub(crate) fn all_terminals(count: usize) -> Self {
        let mut result = Self::with_capacity(count, 0);
        for index in 0..count {
            result.insert_terminal(index);
        }
        result
    }

    /// Whether the set has this symbol. A non-terminal is in no set.
    #[inline]
    #[must_use]
    pub(crate) fn contains(&self, symbol: Symbol) -> bool {
        match symbol.kind {
            SymbolType::NonTerminal => false,
            SymbolType::Terminal => self.terminal_bits.contains(symbol.index as usize),
            SymbolType::External => self.external_bits.contains(symbol.index as usize),
            SymbolType::End => self.eof,
            SymbolType::EndOfNonTerminalExtra => self.end_of_nonterminal_extra,
        }
    }

    #[inline]
    #[must_use]
    pub(crate) fn contains_terminal(&self, index: usize) -> bool {
        self.terminal_bits.contains(index)
    }

    /// Raw u64 word slice backing the terminal bitset.
    #[inline]
    #[must_use]
    pub(crate) fn terminal_bits_words(&self) -> &[u64] {
        self.terminal_bits.as_slice()
    }

    pub(crate) fn insert_terminal(&mut self, index: usize) {
        self.terminal_bits.insert(index);
    }

    pub(crate) fn insert(&mut self, other: Symbol) -> InternalResult<()> {
        match other.kind {
            SymbolType::NonTerminal => {
                return Err(InternalError::Broken(
                    "a non-terminal is in a set of tokens",
                ));
            }
            SymbolType::Terminal => self.insert_terminal(other.index as usize),
            SymbolType::External => self.external_bits.insert(other.index as usize),
            SymbolType::End => self.eof = true,
            SymbolType::EndOfNonTerminalExtra => self.end_of_nonterminal_extra = true,
        }
        Ok(())
    }

    /// Returns whether the symbol was in the set.
    pub(crate) fn remove(&mut self, other: Symbol) -> bool {
        let vec = match other.kind {
            SymbolType::NonTerminal => return false,
            SymbolType::Terminal => &mut self.terminal_bits,
            SymbolType::External => &mut self.external_bits,
            SymbolType::End => {
                return if self.eof {
                    self.eof = false;
                    true
                } else {
                    false
                };
            }
            SymbolType::EndOfNonTerminalExtra => {
                return if self.end_of_nonterminal_extra {
                    self.end_of_nonterminal_extra = false;
                    true
                } else {
                    false
                };
            }
        };
        vec.remove(other.index as usize)
    }

    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        !self.eof
            && !self.end_of_nonterminal_extra
            && self.terminal_bits.is_empty()
            && self.external_bits.is_empty()
    }

    #[must_use]
    pub(crate) fn len(&self) -> usize {
        usize::from(self.eof)
            + usize::from(self.end_of_nonterminal_extra)
            + self.terminal_bits.count()
            + self.external_bits.count()
    }

    pub(crate) fn insert_all_terminals(&mut self, other: &Self) -> bool {
        self.terminal_bits.insert_all(&other.terminal_bits)
    }

    fn insert_all_externals(&mut self, other: &Self) -> bool {
        self.external_bits.insert_all(&other.external_bits)
    }

    pub(crate) fn insert_all(&mut self, other: &Self) -> bool {
        let mut result = false;
        if other.eof {
            result |= !self.eof;
            self.eof = true;
        }
        if other.end_of_nonterminal_extra {
            result |= !self.end_of_nonterminal_extra;
            self.end_of_nonterminal_extra = true;
        }
        result |= self.insert_all_terminals(other);
        result |= self.insert_all_externals(other);
        result
    }
}

pub(crate) type AliasMap = std::collections::BTreeMap<Symbol, Alias>;
