//! Extras that consist of several tokens, such as the comments of Rust.
//!
//! The lexer returns the first token of such an extra, wherever a comment is
//! allowed. That token names a state in which only the extra can be parsed.
//! The parse of the extra runs above the stack of the outer parse, which then
//! treats the finished node like any other extra.

use super::helpers::advance_point;
use super::progress::ProgressBudget;
use super::timeout::ParseTimeout;
#[cfg(all(feature = "glr", feature = "pure-rust"))]
use super::types::Nodes;
use super::types::{Children, StackEntry, Subtree};
use super::{Action, Parser, Point, TSLanguage, TSStateId, TSSymbol, Token};
#[cfg(all(feature = "query", feature = "pure-rust"))]
use crate::__private::public_symbol_id_for_index;
#[cfg(all(feature = "glr", feature = "pure-rust"))]
use crate::lex::native_callback::LexContext;
use crate::lex::native_callback::is_separator;

/// A complete extra and where it ends.
pub(super) struct ParsedExtra {
    pub(super) tree: Subtree,
    pub(super) position: usize,
    /// One past the last byte that decided it.
    pub(super) settled: usize,
}

/// The kinds of the extras with parts, as documents name them.
#[cfg(all(feature = "query", feature = "pure-rust"))]
pub(crate) fn extra_rules(language: &TSLanguage) -> Vec<adze_ir::SymbolId> {
    let parser = Parser::new();
    let mut found = Vec::new();
    for token in 0..language.token_count + language.external_token_count {
        let token = TSSymbol::try_from(token).ok();
        if let Some(inside) = token.and_then(|token| parser.extra_start(language, token)) {
            let rules = parser.extra_rules(language, inside);
            found.extend(rules.map(|rule| public_symbol_id_for_index(language, rule)));
        }
    }
    found
}

impl Parser {
    /// The state in which the extra that `symbol` opens is parsed. A token
    /// that is an extra by itself has none.
    pub(super) fn extra_start(&self, language: &TSLanguage, symbol: TSSymbol) -> Option<TSStateId> {
        if !self.is_extra_symbol(language, symbol) {
            return None;
        }
        // Other extras stay in the initial state, unless a rule can begin with
        // one. The text can end only after a complete extra.
        let Action::Shift(inside) = self.get_action(language, 0, symbol) else {
            return None;
        };
        (inside != 0 && self.extra_rules(language, inside).next().is_some()).then_some(inside)
    }

    /// The rules of the extras that are parsed from the state `inside`.
    fn extra_rules(
        &self,
        language: &TSLanguage,
        inside: TSStateId,
    ) -> impl Iterator<Item = TSSymbol> {
        let rules = language.token_count..language.symbol_count;
        let rules = rules.filter_map(|rule| TSSymbol::try_from(rule).ok());
        rules.filter(move |&rule| {
            self.get_goto(language, inside, rule).is_some_and(|state| {
                let action = self.get_action(language, state, language.eof_symbol);
                matches!(action, Action::Accept)
            })
        })
    }

    /// [`Self::extra_start`], which looks through many gotos, once for each symbol.
    pub(super) fn known_extra_start(
        &self,
        known: &mut Vec<(TSSymbol, Option<TSStateId>)>,
        language: &TSLanguage,
        symbol: TSSymbol,
    ) -> Option<TSStateId> {
        if !self.is_extra_symbol(language, symbol) {
            return None;
        }
        if let Some((_, start)) = known.iter().find(|known| known.0 == symbol) {
            return *start;
        }
        let start = self.extra_start(language, symbol);
        known.push((symbol, start));
        start
    }

    /// Parse one extra from `state`. `opening` is the token that was found at
    /// `position`. Returns `None`, and leaves the parser as it was, if the
    /// text is no such extra.
    pub(super) fn parse_extra(
        &mut self,
        language: &'static TSLanguage,
        source: &[u8],
        state: TSStateId,
        opening: &Token,
        (position, point): (usize, Point),
        timeout: &ParseTimeout,
    ) -> Option<ParsedExtra> {
        let outer = std::mem::take(&mut self.stack);
        let external = self
            .lexer
            .as_ref()
            .and_then(|lexer| lexer.external.as_ref());
        let committed = external.and_then(|external| external.committed.clone());
        self.stack.push(StackEntry::base(state, position, point));
        let found = self.run_extra(language, source, opening, timeout);
        self.stack.clear();
        self.stack = outer;
        if found.is_none()
            && let Some(external) = self
                .lexer
                .as_mut()
                .and_then(|lexer| lexer.external.as_mut())
        {
            external.committed = committed;
            external.pending = None;
        }
        found
    }

    fn run_extra(
        &mut self,
        language: &'static TSLanguage,
        source: &[u8],
        opening: &Token,
        timeout: &ParseTimeout,
    ) -> Option<ParsedExtra> {
        // A scanner is not asked again for a token that it already returned.
        // A token of the lexer has another symbol inside the extra.
        let ready = |token: &Token| token.is_external.then_some(*token);
        let mut next = ready(opening);
        // Extras can hold extras. Each begins at one of these stack entries.
        let mut begins = vec![0];
        // The rest of an extra can also match blanks. A token that opens another
        // extra there includes them, as in a Lua line of `-- --`.
        let mut blanks = None;
        let mut settled = 0;
        let mut progress = ProgressBudget::new(1);
        loop {
            let (depth, top) = (self.stack.len(), self.stack.last()?);
            let (state, position, point) = (top.state, top.position, top.point);
            progress.admit_iteration(position, depth).ok()?;
            if timeout.expired() || self.cancelled() {
                return None;
            }
            let given = next.is_some();
            let token = next
                .take()
                .unwrap_or_else(|| self.lex_token(language, state, position));
            settled = settled.max(token.settled);
            let mut target = None;
            if !token.is_invalid && token.symbol != language.eof_symbol {
                target = match self.get_action(language, state, token.symbol) {
                    Action::Shift(target) => Some(target),
                    Action::Error if token.is_extra => Some(state),
                    _ => None,
                };
            }
            // What follows an extra never decides where it ends. So a state
            // that can end one does, unless a part of the extra comes next.
            let action = self.get_action(language, state, language.eof_symbol);
            // The rest can be a token that matches no text. Another extra right
            // here still belongs to this one, as in a Julia line of `##`.
            let nested = token.padding == 0
                && target == Some(state)
                && self.extra_start(language, token.symbol).is_some()
                && self.shifts_token(language, state);
            // White space behind a call in an interpolation ends nothing.
            let ends = !given
                && !nested
                && target.is_none_or(|target| target == state)
                && matches!(action, Action::Accept | Action::Reduce(_))
                && self.completes_extra(language, *begins.last()?);
            if ends && matches!(action, Action::Accept) {
                self.invalid_lexer_result = None;
                let top = self.stack.pop()?;
                let mut tree = top.subtree?;
                // What came last is part of it, see `nested`.
                if !top.pending.is_empty() {
                    self.nodes.extend(&mut tree, top.pending);
                }
                let children = self.nodes.children(tree.children);
                Self::include_child_bounds(&mut tree, children);
                self.stack.pop()?;
                begins.pop()?;
                let tree = Subtree {
                    is_extra: true,
                    ..tree
                };
                let Some(top) = self.stack.last_mut() else {
                    return Some(ParsedExtra {
                        tree,
                        position,
                        settled,
                    });
                };
                top.pending.push(tree);
                (top.position, top.point) = (position, point);
                continue;
            }
            let floor = begins.last()? + 1;
            if ends && let Action::Reduce(rule) = action {
                self.invalid_lexer_result = None;
                self.reduce_extra(language, rule, source, floor)?;
                continue;
            }
            if self.invalid_lexer_result.is_some() {
                return None;
            }
            let Some(target) = target else {
                // Another token inside the extra may still complete a part.
                let Action::Reduce(rule) = self.get_action(language, state, token.symbol) else {
                    return None;
                };
                if token.is_invalid || token.symbol == language.eof_symbol {
                    return None;
                }
                self.reduce_extra(language, rule, source, floor)?;
                continue;
            };
            let end = position.checked_add(token.length)?;
            let text = source.get(position..end)?;
            let is_extra = token.is_extra && target == state;
            if is_extra && let Some(inside) = self.extra_start(language, token.symbol) {
                next = ready(&token);
                begins.push(depth);
                self.stack.push(StackEntry::base(inside, position, point));
                continue;
            }
            self.commit_external_state(&token);
            let end_point = advance_point(point, text);
            let start = (
                position + token.padding,
                advance_point(point, text.get(..token.padding)?),
            );
            let opened = if is_extra { None } else { blanks.take() };
            let (start_byte, start_point) = opened.unwrap_or(start);
            let leaf = Subtree {
                symbol: token.symbol,
                children: Children::NONE,
                start_byte,
                end_byte: end,
                start_point,
                end_point,
                is_extra,
                is_error: false,
                is_missing: false,
                display_alias: None,
                field_id: None,
                promoted_from: None,
                reuse: None,
            };
            if is_extra {
                self.skip_extra(language, token.symbol, position..end);
                let top = self.stack.last_mut()?;
                if top.subtree.is_some() {
                    top.pending.push(leaf);
                } else if is_separator(language, leaf.symbol) {
                    blanks.get_or_insert((position, point));
                } else {
                    return None;
                }
                (top.position, top.point) = (end, end_point);
            } else {
                self.stack.push(StackEntry {
                    subtree: Some(leaf),
                    ..StackEntry::base(target, end, end_point)
                });
            }
        }
    }

    /// Whether the extra that begins at the stack entry `begin` is complete if
    /// no more of it follows.
    fn completes_extra(&self, language: &TSLanguage, begin: usize) -> bool {
        let entries = self.stack.get(begin..).unwrap_or_default();
        let mut states: Vec<_> = entries.iter().map(|entry| entry.state).collect();
        // Rules without parts could go on forever.
        let mut progress = ProgressBudget::new(states.len());
        while progress.admit_iteration(0, states.len()).is_ok() {
            let Some(&state) = states.last() else {
                return false;
            };
            let rule = match self.get_action(language, state, language.eof_symbol) {
                Action::Accept => return true,
                Action::Reduce(rule) => rule,
                _ => return false,
            };
            let Some((symbol, length)) = self.rule_shape(language, rule) else {
                return false;
            };
            states.truncate(states.len().saturating_sub(length));
            let below = states.last();
            let Some(next) = below.and_then(|&below| self.get_goto(language, below, symbol)) else {
                return false;
            };
            states.push(next);
        }
        false
    }

    /// Whether `state` has another token to read before its rule ends.
    fn shifts_token(&self, language: &TSLanguage, state: TSStateId) -> bool {
        (0..language.token_count).any(|symbol| {
            TSSymbol::try_from(symbol).is_ok_and(|symbol| {
                matches!(self.get_action(language, state, symbol),
                    Action::Shift(target) if target != state)
            })
        })
    }

    fn reduce_extra(
        &mut self,
        language: &TSLanguage,
        rule: u16,
        source: &[u8],
        floor: usize,
    ) -> Option<()> {
        self.reduce(
            language,
            rule,
            source,
            floor,
            None,
            &mut |_, _, _, _, _, _| {},
        )
        .then_some(())
    }
}

/// Parses extras with parts for the GLR driver, which skips one token.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
pub(crate) struct ExtraParser {
    language: &'static TSLanguage,
    parser: Parser,
    loaded: bool,
}

/// A token that opens an extra, as the lexer or the scanner returned it.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
pub(crate) struct Opening {
    pub(crate) symbol: TSSymbol,
    pub(crate) range: std::ops::Range<usize>,
    pub(crate) is_external: bool,
}

#[cfg(all(feature = "glr", feature = "pure-rust"))]
impl ExtraParser {
    pub(crate) fn new(language: &'static TSLanguage) -> Self {
        Self {
            language,
            parser: Parser::new(),
            loaded: false,
        }
    }

    /// Whether `symbol` opens an extra with parts.
    pub(crate) fn opens(&self, symbol: TSSymbol) -> bool {
        self.parser.extra_start(self.language, symbol).is_some()
    }

    /// Parse the extra that `opening` begins. `scanner` is the state of the
    /// external scanner after that token, and becomes its state after the
    /// extra. Returns `None` if the text is no such extra, else its root and
    /// the nodes below it.
    pub(crate) fn parse(
        &mut self,
        input: &str,
        opening: &Opening,
        scanner: &mut Option<Vec<u8>>,
    ) -> Option<(Subtree, Nodes)> {
        let start = opening.range.start;
        let inside = self.parser.extra_start(self.language, opening.symbol)?;
        if !self.loaded {
            self.parser.set_language(self.language).ok()?;
            self.parser
                .start(input.as_bytes(), LexContext::GeneratedDriver);
            self.loaded = true;
        }
        self.parser.invalid_lexer_result = None;
        self.parser.nodes.clear();
        let lexer = self.parser.lexer.as_mut()?;
        lexer.adjacency.restart(start, false);
        if let Some(external) = &mut lexer.external {
            // Without its state, the scanner cannot continue from here.
            external.committed = Some(scanner.take()?);
            external.pending = None;
            external.declined = None;
        }
        let token = Token {
            is_external: opening.is_external,
            ..Token::internal(opening.symbol, opening.range.len(), true)
        };
        let extra = self.parser.parse_extra(
            self.language,
            input.as_bytes(),
            inside,
            &token,
            // The driver keeps byte offsets only.
            (start, Point::default()),
            &ParseTimeout::start(0),
        )?;
        let external = self.parser.lexer.as_ref()?.external.as_ref();
        *scanner = external.and_then(|external| external.committed.clone());
        Some((extra.tree, std::mem::take(&mut self.parser.nodes)))
    }
}
