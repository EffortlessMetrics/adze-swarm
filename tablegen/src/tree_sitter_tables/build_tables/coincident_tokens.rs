use crate::tree_sitter_tables::{
    bitvec::BitMatrix, grammars::LexicalGrammar, lookup::InternalResult, rules::Symbol,
    tables::ParseTable,
};

pub(crate) struct CoincidentTokenIndex {
    /// Bit `(a, b)` is set iff tokens `a` and `b` are coincident in some parse state.
    pub(crate) coincident: BitMatrix,
    /// Bit `(a, b)` is set iff tokens `a` and `b` are coincident in some parse state
    /// where the grammar's word token is _not_ a valid lookahead. Allows for fast
    /// answers to "do all states containing this pair also contain the word token?".
    without_word: BitMatrix,
}

impl CoincidentTokenIndex {
    pub(crate) fn new<T>(
        table: &ParseTable<T>,
        lexical_grammar: &LexicalGrammar,
        word_token: Option<Symbol>,
    ) -> InternalResult<Self> {
        let n = lexical_grammar.variables.len();
        let mut result = Self {
            coincident: BitMatrix::new(n, n),
            without_word: BitMatrix::new(n, n),
        };
        // Pre-collect terminal indices up front rather than continuously recomputing within the
        // loop below.
        let mut terminal_indices = Vec::new();
        for state in &table.states {
            terminal_indices.clear();
            terminal_indices.extend(
                state
                    .terminal_entries
                    .keys()
                    .filter(|s| s.is_terminal())
                    .map(|s| s.index as usize),
            );
            let has_word = word_token.is_some_and(|w| state.terminal_entries.contains_key(&w));
            for &a in &terminal_indices {
                result.coincident.insert_all(a, &terminal_indices)?;
                if !has_word {
                    result.without_word.insert_all(a, &terminal_indices)?;
                }
            }
        }
        Ok(result)
    }

    pub(crate) fn all_coincident_states_have_word(
        &self,
        a: Symbol,
        b: Symbol,
    ) -> InternalResult<bool> {
        let (a, b) = (a.index as usize, b.index as usize);
        Ok(!self.without_word.contains(a, b)?)
    }

    pub(crate) fn contains(&self, a: Symbol, b: Symbol) -> InternalResult<bool> {
        self.coincident.contains(a.index as usize, b.index as usize)
    }
}
