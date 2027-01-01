//! Number the symbols and pack the tables as Tree-sitter does.
//!
//! This is `render.rs` of `tree-sitter-generate` with arrays in place of C text.
//! Some orders in a parser follow the C identifiers of its symbols, so they
//! exist here too, though only to sort by them.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use rustc_hash::{FxHashMap, FxHashSet};
use thiserror::Error;

use super::{
    build_tables::Tables,
    grammars::VariableType,
    lexer::{self, LexerTables},
    lookup::{InternalError, InternalResult},
    node_types::ChildType,
    prepare_grammar::PreparedGrammar,
    rules::{Alias, Symbol, SymbolType, TokenSet},
    strpool::{StrId, StrPool},
    tables::{ActionListId, FieldLocation, GotoAction, ParseAction, ParseState},
};

/// States with more entries than this have a full row in the parse table.
const SMALL_STATE_THRESHOLD: usize = 64;

#[derive(Debug, Error, PartialEq, Eq)]
pub(crate) enum LayoutError {
    /// A table is too large for the number format it has in a `TSLanguage`.
    #[error("the parser has {count} {what}, but Tree-sitter's tables hold at most {limit}")]
    TooLarge {
        what: &'static str,
        count: usize,
        limit: usize,
    },
    #[error(transparent)]
    Internal(#[from] InternalError),
}

/// One element of `ts_parse_actions`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseActionEntry {
    /// The start of a list of `count` actions.
    List {
        /// How many of the next elements belong to the list.
        count: u8,
        /// Whether a token from an older tree can stand here without lexing.
        reusable: bool,
    },
    /// Read the token and go on in `state`.
    Shift {
        /// The next state.
        state: u16,
        /// The token is an extra, so the state stays the same.
        extra: bool,
        /// The token goes on with a repetition that a reduction would end.
        repetition: bool,
    },
    /// Join the last children into one node.
    Reduce {
        /// The symbol of the node.
        symbol: u16,
        /// How many children it has, without extras.
        child_count: u8,
        /// Which of several readings is the better one.
        dynamic_precedence: i16,
        /// The row with the fields and aliases of the children.
        production_id: u16,
    },
    /// The document is complete.
    Accept,
    /// The token starts recovery.
    Recover,
}

/// The `TSSymbolMetadata` of a symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs, reason = "the names are those of Tree-sitter's C header")]
pub struct SymbolMetadata {
    pub visible: bool,
    pub named: bool,
    pub supertype: bool,
}

/// A part of an entry table, as in `TSMapSlice`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(missing_docs, reason = "the names are those of Tree-sitter's C header")]
pub struct MapSlice {
    pub index: u16,
    pub length: u16,
}

/// A field of a child, as in `TSFieldMapEntry`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs, reason = "the names are those of Tree-sitter's C header")]
pub struct FieldEntry {
    pub field_id: u16,
    pub child_index: u8,
    pub inherited: bool,
}

/// The content of a `TSLanguage` of ABI version 15.
///
/// Each member holds what the member of the same name in Tree-sitter's
/// `parser.h` points to. An empty table stands for a null pointer.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
#[allow(missing_docs, reason = "the names are those of Tree-sitter's C header")]
pub struct LanguageTables {
    pub name: String,
    pub symbol_count: u32,
    pub alias_count: u32,
    pub token_count: u32,
    pub external_token_count: u32,
    pub state_count: u32,
    pub large_state_count: u32,
    pub production_id_count: u32,
    pub field_count: u32,
    pub max_alias_sequence_length: u16,
    pub parse_table: Vec<u16>,
    pub small_parse_table: Vec<u16>,
    pub small_parse_table_map: Vec<u32>,
    pub parse_actions: Vec<ParseActionEntry>,
    pub symbol_names: Vec<String>,
    /// The names of the fields from number 1 on.
    pub field_names: Vec<String>,
    pub field_map_slices: Vec<MapSlice>,
    pub field_map_entries: Vec<FieldEntry>,
    pub symbol_metadata: Vec<SymbolMetadata>,
    pub public_symbol_map: Vec<u16>,
    pub alias_map: Vec<u16>,
    pub alias_sequences: Vec<u16>,
    /// `lex_state`, `external_lex_state` and `reserved_word_set_id` by state.
    pub lex_modes: Vec<[u16; 3]>,
    /// What `lex_fn` does.
    pub lexer: LexerTables,
    /// What `keyword_lex_fn` does, for a grammar with a `word`.
    pub keyword_lexer: Option<LexerTables>,
    pub keyword_capture_token: u16,
    pub external_scanner_states: Vec<bool>,
    pub external_scanner_symbol_map: Vec<u16>,
    pub primary_state_ids: Vec<u16>,
    pub reserved_words: Vec<u16>,
    pub max_reserved_word_set_size: u16,
    pub supertype_symbols: Vec<u16>,
    /// By symbol number, up to the last supertype.
    pub supertype_map_slices: Vec<MapSlice>,
    pub supertype_map_entries: Vec<u16>,
    /// The version of the grammar.
    pub version: (u8, u8, u8),
    /// Symbols that have the same alias everywhere. The tables above only know
    /// that name. This is not in Tree-sitter's output.
    pub renamed: Vec<RenamedSymbol>,
}

/// What the grammar calls a symbol that no tree shows under that name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenamedSymbol {
    /// The number of the symbol.
    pub number: u16,
    /// The name of its rule, or its text.
    pub name: String,
    /// How its nodes would look without the alias.
    pub metadata: SymbolMetadata,
}

/// The C identifier and the number of a symbol or alias.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Id {
    identifier: String,
    number: u16,
}

/// The actions in the order in which the states first use them.
#[derive(Default)]
struct ActionTable {
    offsets: FxHashMap<ActionListId, usize>,
    lists: Vec<ActionListId>,
    length: usize,
}

impl ActionTable {
    fn offset(&mut self, id: ActionListId, tables: &Tables) -> InternalResult<usize> {
        if let Some(offset) = self.offsets.get(&id) {
            return Ok(*offset);
        }
        let offset = self.length;
        self.offsets.insert(id, offset);
        self.lists.push(id);
        self.length += 1 + tables.parse_table.action_lists.get(id)?.len();
        Ok(offset)
    }
}

impl LayoutError {
    pub(crate) const fn new(what: &'static str, count: usize, limit: usize) -> Self {
        Self::TooLarge { what, count, limit }
    }
}

pub(crate) struct Layout {
    tables: Tables,
    grammar: PreparedGrammar,
    supertypes: BTreeMap<Symbol, Vec<ChildType>>,
    symbol_ids: FxHashMap<Symbol, Id>,
    alias_ids: FxHashMap<Alias, Id>,
    /// Aliases that are not the name of any symbol.
    unique_aliases: Vec<Alias>,
    public_symbols: FxHashMap<Symbol, Symbol>,
    field_names: Vec<StrId>,
}

impl Layout {
    pub(crate) fn new(
        tables: Tables,
        grammar: PreparedGrammar,
        supertypes: BTreeMap<Symbol, Vec<ChildType>>,
    ) -> Self {
        Self {
            tables,
            grammar,
            supertypes,
            symbol_ids: FxHashMap::default(),
            alias_ids: FxHashMap::default(),
            unique_aliases: Vec::new(),
            public_symbols: FxHashMap::default(),
            field_names: Vec::new(),
        }
    }

    pub(crate) fn tables(
        mut self,
        name: String,
        version: (u8, u8, u8),
    ) -> Result<LanguageTables, LayoutError> {
        self.number_symbols()?;
        self.map_public_symbols();
        self.number_aliases_and_fields()?;

        let symbols = &self.tables.parse_table.symbols;
        let productions = &self.tables.parse_table.production_infos;
        let states = &self.tables.parse_table.states;
        // Small rows are smaller only if few symbols are valid.
        let threshold = SMALL_STATE_THRESHOLD.min(symbols.len() / 2);
        let large_state_count = states
            .iter()
            .enumerate()
            .take_while(|(i, state)| {
                *i <= 1
                    || state.terminal_entries.len() + state.nonterminal_entries.len() > threshold
            })
            .count();

        let mut actions = ActionTable::default();
        // The first list says that a symbol is not valid. It is always empty.
        actions.offset(ActionListId::new(0, false), &self.tables)?;
        let parse_table = self.parse_table(large_state_count, &mut actions)?;
        let (small_parse_table, small_parse_table_map) =
            self.small_parse_table(large_state_count, &mut actions)?;
        let parse_actions = self.parse_actions(&actions)?;

        let (field_map_slices, field_map_entries) = self.field_maps()?;
        let (reserved_words, max_reserved_word_set_size, reserved_sets) = self.reserved_words()?;
        let (supertype_symbols, supertype_map_slices, supertype_map_entries) =
            self.supertype_maps()?;
        let alias_width = self.tables.parse_table.max_aliased_production_length;
        let alias_sequences = productions
            .iter()
            .flat_map(|production| {
                let mut row = production.alias_sequence.iter();
                (0..alias_width).map(move |_| row.next().copied().flatten())
            })
            .map(|alias| alias.map_or(0, |alias| self.alias_number(alias)))
            .collect();

        let lex_modes = states
            .iter()
            .zip(reserved_sets)
            .map(|(state, reserved_set)| {
                if state.is_end_of_non_terminal_extra() {
                    // No token can follow, so the parser does not call the lexer.
                    return Ok([u16::MAX, 0, 0]);
                }
                Ok([
                    small(state.lex_state_id as usize, "lexer states")?,
                    small(
                        state.external_lex_state_id as usize,
                        "external lexer states",
                    )?,
                    reserved_set,
                ])
            })
            .collect::<Result<_, LayoutError>>()?;

        let accept = |symbol: Symbol| self.number(symbol);
        let character_sets = &self.tables.large_character_sets;
        let lexer = lexer::build(&self.tables.main_lex_table, character_sets, accept)?;
        let word = self.grammar.syntax_grammar.word_token;
        let keyword_lexer = word
            .map(|_| lexer::build(&self.tables.keyword_lex_table, character_sets, accept))
            .transpose()?;

        let externals = &self.grammar.syntax_grammar.external_tokens;
        let external_scanner_symbol_map = externals
            .iter()
            .enumerate()
            .map(|(i, token)| {
                let internal = token.corresponding_internal_token;
                self.number(internal.unwrap_or_else(|| Symbol::external(i)))
            })
            .collect();
        let external_scanner_states = self
            .tables
            .parse_table
            .external_lex_states
            .iter()
            .flat_map(|set| (0..externals.len()).map(|i| set.contains(Symbol::external(i))))
            .collect();

        let token_count = symbols
            .iter()
            .filter(|symbol| self.is_token(**symbol))
            .count();
        let (symbol_names, symbol_metadata) = self.symbol_names();
        let public_symbol_map = self
            .tables
            .parse_table
            .symbols
            .iter()
            .map(|symbol| self.public_number(*symbol))
            .chain(
                self.unique_aliases
                    .iter()
                    .map(|alias| self.alias_number(*alias)),
            )
            .collect();

        Ok(LanguageTables {
            name,
            symbol_count: symbols.len() as u32,
            alias_count: self.unique_aliases.len() as u32,
            token_count: token_count as u32,
            external_token_count: externals.len() as u32,
            state_count: states.len() as u32,
            large_state_count: large_state_count as u32,
            production_id_count: productions.len() as u32,
            field_count: self.field_names.len() as u32,
            max_alias_sequence_length: small(alias_width, "children in one rule")?,
            parse_table,
            small_parse_table,
            small_parse_table_map,
            parse_actions,
            symbol_names,
            renamed: self.renamed(),
            field_names: self.resolve(&self.field_names),
            field_map_slices,
            field_map_entries,
            symbol_metadata,
            public_symbol_map,
            alias_map: self.non_terminal_alias_map()?,
            alias_sequences,
            lex_modes,
            lexer,
            keyword_lexer,
            keyword_capture_token: word.map_or(0, |word| self.number(word)),
            external_scanner_states,
            external_scanner_symbol_map,
            primary_state_ids: self.primary_state_ids()?,
            reserved_words,
            max_reserved_word_set_size,
            supertype_symbols,
            supertype_map_slices,
            supertype_map_entries,
            version,
        })
    }

    fn resolve(&self, names: &[StrId]) -> Vec<String> {
        let pool = &self.grammar.str_pool;
        names
            .iter()
            .map(|name| pool.resolve(*name).to_string())
            .collect()
    }

    /// The number of a symbol. Every symbol in a table has one.
    fn number(&self, symbol: Symbol) -> u16 {
        self.symbol_ids.get(&symbol).map_or(0, |id| id.number)
    }

    fn public_number(&self, symbol: Symbol) -> u16 {
        self.number(self.public_symbols.get(&symbol).copied().unwrap_or(symbol))
    }

    fn alias_number(&self, alias: Alias) -> u16 {
        self.alias_ids.get(&alias).map_or(0, |id| id.number)
    }

    fn is_token(&self, symbol: Symbol) -> bool {
        let externals = &self.grammar.syntax_grammar.external_tokens;
        symbol.is_terminal()
            || symbol.is_eof()
            || symbol.is_external()
                && externals
                    .get(symbol.index as usize)
                    .is_some_and(|token| token.corresponding_internal_token.is_none())
    }

    /// `assign_symbol_id` and the numbers of `enum ts_symbol_identifiers`.
    fn number_symbols(&mut self) -> Result<(), LayoutError> {
        let mut used = FxHashSet::default();
        let mut next = 1;
        for &symbol in &self.tables.parse_table.symbols {
            let (identifier, number) = if symbol == Symbol::end() {
                ("ts_builtin_sym_end".to_string(), 0)
            } else {
                let (name, kind) = self.metadata(symbol);
                let prefix = match kind {
                    VariableType::Auxiliary => "aux_sym",
                    VariableType::Anonymous => "anon_sym",
                    VariableType::Hidden | VariableType::Named => "sym",
                };
                let base = format!("{prefix}_{}", self.sanitize(name));
                let mut identifier = base.clone();
                let mut suffix = 1;
                while used.contains(&identifier) {
                    suffix += 1;
                    identifier = format!("{base}{suffix}");
                }
                next += 1;
                (identifier, next - 1)
            };
            used.insert(identifier.clone());
            let number = small(number, "symbols")?;
            self.symbol_ids.insert(symbol, Id { identifier, number });
        }
        if let Some(end) = self.symbol_ids.get(&Symbol::end()).cloned() {
            self.symbol_ids
                .insert(Symbol::end_of_nonterminal_extra(), end);
        }
        Ok(())
    }

    /// Give symbols that look the same one number in the public interface.
    fn map_public_symbols(&mut self) {
        let symbols = &self.tables.parse_table.symbols;
        let aliases = &self.grammar.default_aliases;
        for &symbol in symbols {
            let mut mapping = symbol;
            if let Some(alias) = aliases.get(&symbol) {
                // A symbol that has the name by itself comes first, and then the
                // alias with the lowest number.
                for &other in symbols {
                    if let Some(other_alias) = aliases.get(&other) {
                        if other < mapping && other_alias == alias {
                            mapping = other;
                        }
                    } else if self.metadata(other) == (alias.value, alias.kind()) {
                        mapping = other;
                        break;
                    }
                }
            } else if symbol.is_terminal() {
                // `"("` and `token.immediate("(")` are two tokens with one name.
                let metadata = self.metadata(symbol);
                let twin = symbols
                    .iter()
                    .copied()
                    .find(|other| self.metadata(*other) == metadata);
                if let Some(twin) = twin
                    && self.public_symbols.get(&twin) != Some(&symbol)
                {
                    mapping = twin;
                }
            }
            self.public_symbols.insert(symbol, mapping);
        }
    }

    fn number_aliases_and_fields(&mut self) -> Result<(), LayoutError> {
        let pool = &self.grammar.str_pool;
        for production in &self.tables.parse_table.production_infos {
            for &field in production.field_map.keys() {
                let text = pool.resolve(field);
                if let Err(i) = self
                    .field_names
                    .binary_search_by(|other| pool.resolve(*other).cmp(text))
                {
                    self.field_names.insert(i, field);
                }
            }
            for &alias in production.alias_sequence.iter().flatten() {
                if self.alias_ids.contains_key(&alias) {
                    continue;
                }
                let id = if let Some(symbol) = self.symbols_for_alias(alias).next() {
                    let public = self.public_symbols.get(&symbol).copied().unwrap_or(symbol);
                    self.symbol_ids.get(&public).cloned()
                } else {
                    let order = |other: &Alias| {
                        pool.resolve(other.value)
                            .cmp(pool.resolve(alias.value))
                            .then_with(|| other.is_named.cmp(&alias.is_named))
                    };
                    if let Err(i) = self.unique_aliases.binary_search_by(order) {
                        self.unique_aliases.insert(i, alias);
                    }
                    let prefix = if alias.is_named {
                        "alias_sym"
                    } else {
                        "anon_alias_sym"
                    };
                    let identifier = format!("{prefix}_{}", self.sanitize(alias.value));
                    Some(Id {
                        identifier,
                        number: 0,
                    })
                };
                if let Some(id) = id {
                    self.alias_ids.insert(alias, id);
                }
            }
        }
        for (i, alias) in self.unique_aliases.iter().enumerate() {
            let number = small(self.tables.parse_table.symbols.len() + i, "symbols")?;
            if let Some(id) = self.alias_ids.get_mut(alias) {
                id.number = number;
            }
        }
        Ok(())
    }

    /// The entries of a state with tokens first, in the order of `C`'s output.
    fn sorted_tokens(&self, state: &ParseState) -> Vec<(u16, Symbol, ActionListId)> {
        let entries = state.terminal_entries.iter();
        let mut entries: Vec<_> = entries
            .map(|(symbol, id)| (self.number(*symbol), *symbol, *id))
            .collect();
        // The end of an extra rule has the number of the end of the document, but
        // C sorts it first, because it has no number of its own.
        entries.sort_unstable_by_key(|(number, symbol, _)| {
            (*symbol != Symbol::end_of_nonterminal_extra(), *number)
        });
        entries
    }

    fn parse_table(
        &self,
        large_state_count: usize,
        actions: &mut ActionTable,
    ) -> Result<Vec<u16>, LayoutError> {
        let width = self.tables.parse_table.symbols.len();
        let mut table = vec![0; width * large_state_count];
        let states = self.tables.parse_table.states.iter().enumerate();
        for ((i, state), row) in states.zip(table.chunks_exact_mut(width.max(1))) {
            let mut set = |symbol: u16, value: u16| {
                if let Some(cell) = row.get_mut(usize::from(symbol)) {
                    *cell = value;
                }
            };
            for (symbol, action) in &state.nonterminal_entries {
                set(self.number(*symbol), goto(*action, i)?);
            }
            for (number, _, id) in self.sorted_tokens(state) {
                set(number, action_offset(actions.offset(id, &self.tables)?)?);
            }
        }
        Ok(table)
    }

    fn small_parse_table(
        &self,
        large_state_count: usize,
        actions: &mut ActionTable,
    ) -> Result<(Vec<u16>, Vec<u32>), LayoutError> {
        let mut table = Vec::new();
        let mut map = Vec::new();
        let states = self.tables.parse_table.states.iter().enumerate();
        for (i, state) in states.skip(large_state_count) {
            map.push(u32::try_from(table.len()).map_err(|_| {
                LayoutError::new("parse table entries", table.len(), u32::MAX as usize)
            })?);
            // Many symbols of a state have the same value, which is stored once.
            let mut groups = FxHashMap::<(u16, SymbolType), Vec<Symbol>>::default();
            for (_, symbol, id) in self.sorted_tokens(state) {
                let value = action_offset(actions.offset(id, &self.tables)?)?;
                let group = groups.entry((value, SymbolType::Terminal)).or_default();
                group.push(symbol);
            }
            for (symbol, action) in &state.nonterminal_entries {
                let value = goto(*action, i)?;
                let group = groups.entry((value, SymbolType::NonTerminal)).or_default();
                group.push(*symbol);
            }
            let mut groups: Vec<_> = groups.into_iter().collect();
            groups.sort_unstable_by_key(|((value, kind), symbols)| {
                (symbols.len(), *kind, *value, symbols.first().copied())
            });
            table.push(small(groups.len(), "groups in one state")?);
            for ((value, _), mut symbols) in groups {
                symbols.sort_unstable();
                table.push(value);
                table.push(small(symbols.len(), "symbols")?);
                table.extend(symbols.into_iter().map(|symbol| self.number(symbol)));
            }
        }
        Ok((table, map))
    }

    fn parse_actions(&self, actions: &ActionTable) -> Result<Vec<ParseActionEntry>, LayoutError> {
        if actions.length >= usize::from(u16::MAX) {
            let limit = usize::from(u16::MAX) - 1;
            return Err(LayoutError::new("parse actions", actions.length, limit));
        }
        let mut table = Vec::with_capacity(actions.length);
        for id in &actions.lists {
            let list = self.tables.parse_table.action_lists.get(*id)?;
            table.push(ParseActionEntry::List {
                count: fit(list.len(), "actions for one token", u8::MAX.into())?,
                reusable: id.reusable(),
            });
            for action in list {
                table.push(match *action {
                    ParseAction::Accept => ParseActionEntry::Accept,
                    ParseAction::Recover => ParseActionEntry::Recover,
                    ParseAction::ShiftExtra => ParseActionEntry::Shift {
                        state: 0,
                        extra: true,
                        repetition: false,
                    },
                    ParseAction::Shift {
                        state,
                        is_repetition,
                    } => ParseActionEntry::Shift {
                        state: small(state as usize, "states")?,
                        extra: false,
                        repetition: is_repetition,
                    },
                    ParseAction::Reduce {
                        symbol,
                        child_count,
                        dynamic_precedence,
                        production_id,
                    } => ParseActionEntry::Reduce {
                        symbol: self.number(symbol),
                        child_count: fit(
                            child_count.into(),
                            "children in one rule",
                            u8::MAX.into(),
                        )?,
                        // C cuts the number off in the same way.
                        dynamic_precedence: dynamic_precedence as i16,
                        production_id,
                    },
                });
            }
        }
        Ok(table)
    }

    fn symbol_names(&self) -> (Vec<String>, Vec<SymbolMetadata>) {
        let symbols = self.tables.parse_table.symbols.iter().map(|symbol| {
            match self.grammar.default_aliases.get(symbol) {
                Some(alias) => (alias.value, visible(alias.is_named)),
                None => self.own_name(*symbol),
            }
        });
        let aliases = self
            .unique_aliases
            .iter()
            .map(|a| (a.value, visible(a.is_named)));
        let (names, metadata): (Vec<_>, Vec<_>) = symbols.chain(aliases).unzip();
        (self.resolve(&names), metadata)
    }

    /// The name of a symbol in the grammar.
    fn own_name(&self, symbol: Symbol) -> (StrId, SymbolMetadata) {
        let (name, kind) = self.metadata(symbol);
        let metadata = match kind {
            VariableType::Named => visible(true),
            VariableType::Anonymous => visible(false),
            VariableType::Hidden => SymbolMetadata {
                visible: false,
                named: true,
                supertype: (self.grammar.syntax_grammar.supertype_symbols).contains(&symbol),
            },
            VariableType::Auxiliary => SymbolMetadata {
                visible: false,
                named: false,
                supertype: false,
            },
        };
        (name, metadata)
    }

    fn renamed(&self) -> Vec<RenamedSymbol> {
        let symbols = self.tables.parse_table.symbols.iter();
        let mut renamed: Vec<_> = symbols
            .filter(|symbol| self.grammar.default_aliases.contains_key(symbol))
            .map(|symbol| {
                let (name, metadata) = self.own_name(*symbol);
                RenamedSymbol {
                    number: self.number(*symbol),
                    name: self.grammar.str_pool.resolve(name).to_string(),
                    metadata,
                }
            })
            .collect();
        renamed.sort_unstable_by_key(|symbol| symbol.number);
        renamed
    }

    /// The names that a rule can have beside its own, for queries.
    fn non_terminal_alias_map(&self) -> Result<Vec<u16>, LayoutError> {
        let grammar = &self.grammar.syntax_grammar;
        let mut aliases_by_symbol = BTreeMap::<Symbol, BTreeSet<&Id>>::new();
        for i in 0..grammar.variables.len() {
            for production in grammar.variable_productions(i)? {
                for step in production?.steps {
                    let symbol = step.symbol();
                    if let Some(alias) = step.alias()
                        && symbol.is_non_terminal()
                        && Some(&alias) != self.grammar.default_aliases.get(&symbol)
                        && self.symbol_ids.contains_key(&symbol)
                        && let Some(id) = self.alias_ids.get(&alias)
                    {
                        aliases_by_symbol.entry(symbol).or_default().insert(id);
                    }
                }
            }
        }
        let mut map = Vec::new();
        for (symbol, aliases) in aliases_by_symbol {
            map.push(self.number(symbol));
            map.push(small(1 + aliases.len(), "aliases of one rule")?);
            map.push(self.public_number(symbol));
            map.extend(aliases.iter().map(|id| id.number));
        }
        map.push(0);
        Ok(map)
    }

    /// For each state the first one that is the same for a query.
    fn primary_state_ids(&self) -> Result<Vec<u16>, LayoutError> {
        let mut first_by_core = FxHashMap::default();
        let states = self.tables.parse_table.states.iter().enumerate();
        states
            .map(|(i, state)| small(*first_by_core.entry(state.core_id).or_insert(i), "states"))
            .collect()
    }

    fn field_maps(&self) -> Result<(Vec<MapSlice>, Vec<FieldEntry>), LayoutError> {
        if self.field_names.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let pool = &self.grammar.str_pool;
        let mut entries = Vec::new();
        let mut rows = FxHashMap::<Vec<(u16, FieldLocation)>, usize>::default();
        let mut slices = Vec::new();
        for production in &self.tables.parse_table.production_infos {
            let mut row = Vec::new();
            for (field, locations) in &production.field_map {
                let text = pool.resolve(*field);
                let found = self
                    .field_names
                    .binary_search_by(|other| pool.resolve(*other).cmp(text));
                let id = small(found.unwrap_or_default() + 1, "fields")?;
                row.extend(locations.iter().map(|location| (id, *location)));
            }
            row.sort_by_key(|(id, _)| *id);
            if row.is_empty() {
                slices.push(MapSlice::default());
                continue;
            }
            let length = small(row.len(), "fields in one rule")?;
            let index = if let Some(&index) = rows.get(&row) {
                index
            } else {
                let index = entries.len();
                for (field_id, location) in &row {
                    entries.push(FieldEntry {
                        field_id: *field_id,
                        child_index: fit(
                            location.index as usize,
                            "children in one rule",
                            u8::MAX.into(),
                        )?,
                        inherited: location.inherited,
                    });
                }
                rows.insert(row, index);
                index
            };
            let index = small(index, "field entries")?;
            slices.push(MapSlice { index, length });
        }
        Ok((slices, entries))
    }

    /// The sets, the size of the largest one and the number of each state's set.
    fn reserved_words(&self) -> Result<(Vec<u16>, u16, Vec<u16>), LayoutError> {
        let mut sets = vec![TokenSet::new()];
        let mut by_state = Vec::new();
        for state in &self.tables.parse_table.states {
            let known = sets.iter().position(|set| *set == state.reserved_words);
            let id = known.unwrap_or_else(|| {
                sets.push(state.reserved_words.clone());
                sets.len() - 1
            });
            by_state.push(small(id, "sets of reserved words")?);
        }
        let width = sets.iter().map(TokenSet::len).max().unwrap_or_default();
        let mut words = Vec::new();
        if sets.len() > 1 {
            for (i, set) in sets.iter().enumerate() {
                words.extend(set.iter().map(|token| self.number(token)));
                words.resize((i + 1) * width, 0);
            }
        }
        Ok((words, small(width, "reserved words")?, by_state))
    }

    #[expect(
        clippy::type_complexity,
        reason = "the three tables have names where this is called"
    )]
    fn supertype_maps(&self) -> Result<(Vec<u16>, Vec<MapSlice>, Vec<u16>), LayoutError> {
        let mut by_id = BTreeMap::<&Id, BTreeSet<&Id>>::new();
        for (supertype, subtypes) in &self.supertypes {
            let Some(id) = self.symbol_ids.get(supertype) else {
                continue;
            };
            let subtypes = subtypes.iter().flat_map(|subtype| match subtype {
                ChildType::Normal(symbol) => vec![self.symbol_ids.get(symbol)],
                ChildType::Aliased(alias) => match self.alias_ids.get(alias) {
                    Some(id) => vec![Some(id)],
                    None => self
                        .symbols_for_alias(*alias)
                        .map(|symbol| self.symbol_ids.get(&symbol))
                        .collect(),
                },
            });
            by_id
                .entry(id)
                .or_insert_with(|| subtypes.flatten().collect());
        }
        let mut symbols = Vec::new();
        let mut slices = Vec::new();
        let mut entries = Vec::new();
        for (supertype, subtypes) in by_id {
            symbols.push(supertype.number);
            let slot = usize::from(supertype.number);
            if slices.len() <= slot {
                slices.resize(slot + 1, MapSlice::default());
            }
            if let Some(slice) = slices.get_mut(slot) {
                *slice = MapSlice {
                    index: small(entries.len(), "subtypes")?,
                    length: small(subtypes.len(), "subtypes")?,
                };
            }
            entries.extend(subtypes.iter().map(|id| id.number));
        }
        Ok((symbols, slices, entries))
    }

    fn metadata(&self, symbol: Symbol) -> (StrId, VariableType) {
        let index = symbol.index as usize;
        let syntax = &self.grammar.syntax_grammar;
        let found = match symbol.kind {
            SymbolType::End | SymbolType::EndOfNonTerminalExtra => None,
            SymbolType::NonTerminal => syntax.variables.get(index).map(|v| (v.name, v.kind)),
            SymbolType::Terminal => {
                let variables = &self.grammar.lexical_grammar.variables;
                variables.get(index).map(|v| (v.name, v.kind))
            }
            SymbolType::External => syntax.external_tokens.get(index).map(|t| (t.name, t.kind)),
        };
        found.unwrap_or((StrPool::END_NAME_ID, VariableType::Hidden))
    }

    fn symbols_for_alias(&self, alias: Alias) -> impl Iterator<Item = Symbol> + '_ {
        let symbols = self.tables.parse_table.symbols.iter().copied();
        symbols.filter(
            move |symbol| match self.grammar.default_aliases.get(symbol) {
                Some(default_alias) => *default_alias == alias,
                None => self.metadata(*symbol) == (alias.value, alias.kind()),
            },
        )
    }

    /// The name as part of a C identifier.
    fn sanitize(&self, name: StrId) -> String {
        let name = self.grammar.str_pool.resolve(name);
        let mut result = String::with_capacity(name.len());
        for c in name.chars() {
            let word = match c {
                'a'..='z' | 'A'..='Z' | '0'..='9' | '_' => {
                    result.push(c);
                    continue;
                }
                ' ' if name.len() > 1 => continue,
                '\u{0080}'.. if c != '\u{FEFF}' => {
                    // Writing to a string cannot fail.
                    let _ = if c <= '\u{FFFF}' {
                        write!(result, "u{:04x}", c as u32)
                    } else {
                        write!(result, "U{:08x}", c as u32)
                    };
                    continue;
                }
                _ => character_name(c),
            };
            if !result.is_empty() && !result.ends_with('_') {
                result.push('_');
            }
            result += word;
        }
        result
    }
}

fn visible(named: bool) -> SymbolMetadata {
    SymbolMetadata {
        visible: true,
        named,
        supertype: false,
    }
}

fn goto(action: GotoAction, state: usize) -> Result<u16, LayoutError> {
    match action {
        GotoAction::Goto(next) => small(next as usize, "states"),
        GotoAction::ShiftExtra => small(state, "states"),
    }
}

fn action_offset(offset: usize) -> Result<u16, LayoutError> {
    small(offset, "parse actions")
}

pub(crate) fn small(count: usize, what: &'static str) -> Result<u16, LayoutError> {
    fit(count, what, u16::MAX.into())
}

pub(crate) fn fit<T: TryFrom<usize>>(
    count: usize,
    what: &'static str,
    limit: usize,
) -> Result<T, LayoutError> {
    T::try_from(count).map_err(|_| LayoutError::new(what, count, limit))
}

/// The word for an ASCII character that C does not allow in an identifier.
fn character_name(c: char) -> &'static str {
    match c {
        ' ' => "SPACE",
        '~' => "TILDE",
        '`' => "BQUOTE",
        '!' => "BANG",
        '@' => "AT",
        '#' => "POUND",
        '$' => "DOLLAR",
        '%' => "PERCENT",
        '^' => "CARET",
        '&' => "AMP",
        '*' => "STAR",
        '(' => "LPAREN",
        ')' => "RPAREN",
        '-' => "DASH",
        '+' => "PLUS",
        '=' => "EQ",
        '{' => "LBRACE",
        '}' => "RBRACE",
        '[' => "LBRACK",
        ']' => "RBRACK",
        '\\' => "BSLASH",
        '|' => "PIPE",
        ':' => "COLON",
        ';' => "SEMI",
        '"' => "DQUOTE",
        '\'' => "SQUOTE",
        '<' => "LT",
        '>' => "GT",
        ',' => "COMMA",
        '.' => "DOT",
        '?' => "QMARK",
        '/' => "SLASH",
        '\n' => "LF",
        '\r' => "CR",
        '\t' => "TAB",
        '\u{0001}' => "SOH",
        '\u{0002}' => "STX",
        '\u{0003}' => "ETX",
        '\u{0004}' => "EOT",
        '\u{0005}' => "ENQ",
        '\u{0006}' => "ACK",
        '\u{0007}' => "BEL",
        '\u{0008}' => "BS",
        '\u{000b}' => "VTAB",
        '\u{000c}' => "FF",
        '\u{000e}' => "SO",
        '\u{000f}' => "SI",
        '\u{0010}' => "DLE",
        '\u{0011}' => "DC1",
        '\u{0012}' => "DC2",
        '\u{0013}' => "DC3",
        '\u{0014}' => "DC4",
        '\u{0015}' => "NAK",
        '\u{0016}' => "SYN",
        '\u{0017}' => "ETB",
        '\u{0018}' => "CAN",
        '\u{0019}' => "EM",
        '\u{001a}' => "SUB",
        '\u{001b}' => "ESC",
        '\u{001c}' => "FS",
        '\u{001d}' => "GS",
        '\u{001e}' => "RS",
        '\u{001f}' => "US",
        '\u{007F}' => "DEL",
        '\u{FEFF}' => "BOM",
        _ => "NULL",
    }
}
