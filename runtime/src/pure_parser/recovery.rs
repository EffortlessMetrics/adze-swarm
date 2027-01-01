//! Choose how to continue after a token the parser cannot use.
//!
//! One mistake should produce one error and leave the text around it intact.
//! Each possible repair is tried on a copy of the state numbers alone, and is
//! accepted when the parser can then read the next few tokens or finish. The
//! real stack changes only after a repair is chosen.

#[cfg(feature = "glr")]
use super::Lexer;
use super::helpers::{advance_point, append_sentinel};
use super::{Action, Parser, Point, StackEntry, Subtree, TSLanguage, TSStateId, TSSymbol, Token};
use crate::lex::native_callback::Adjacency;
use adze_glr_core::driver::{FREE_WORDS, after_lone_quote, free_text_sample};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// Tokens a repair must read before the text after it counts as understood.
const PROOF: usize = 3;
/// Table and lexer steps one parse may spend looking for repairs. Input that
/// uses it up still parses, but skips each bad token as it meets it.
const SEARCH_STEPS: usize = 1 << 19;
/// Bytes that a lexer reads for the price of one step. A pattern such as
/// `a+b` can read the whole input before it fails.
const BYTES_PER_STEP: usize = 64;
/// Bytes that naming whole tokens may read. Afterwards an unusable token is
/// all the text up to the next whitespace.
const SCANNED_BYTES: usize = 1 << 25;
/// Steps one error may take from that allowance.
const STEPS_PER_ERROR: usize = 1 << 14;
/// How far one error may discard input or finished stack entries.
const MAX_SKIPPED_TOKENS: usize = 32;
const MAX_DISCARDED_ENTRIES: usize = 64;
/// How far a guessed symbol is followed to see whether it takes the place of
/// one that is really there, as in an unknown setting before a known one.
const GUESS_TOKENS: usize = 8;
/// How far a missing symbol must let the parser read to be preferred to leaving
/// out the token, if leaving it out only leads to another mistake before that.
/// Without its `)`, a call takes the whole next line as more arguments.
const FAR_TOKENS: usize = 24;
/// What guessing a missing symbol costs next to discarding one token, when
/// the guess explains only part of what follows.
const INSERTION_COST: usize = 2;
/// The most symbols that one repair adds before the unusable token, such as a
/// whole missing `name = value ;`.
const MAX_INSERTED: usize = 6;
/// The same for leaving out only the unusable token.
const PARTIAL_SKIP_COST: usize = 2;
/// Extra cost of losing everything before the error.
const RESTART_COST: usize = 8;
/// Steps for closing the open parts of an unfinished input, spent at most
/// once because only the end of the input asks for it.
const CLOSING_STEPS: usize = 1 << 18;

/// What a trial could read.
struct Advance {
    tokens: usize,
    /// Start of the first token that it did not read.
    position: usize,
    point: Point,
    /// The parse was complete at the end of the input.
    finished: bool,
    adjacency: Adjacency,
}

/// The way past one unusable token.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Repair {
    /// Leave out the token.
    Skip,
    /// Something was left out before the token.
    Insert(TSSymbol),
    /// Something was left out at this place, before the white space in front of
    /// the token.
    InsertAt(TSSymbol, (usize, Point)),
    /// The token stands where this symbol belongs.
    Replace(TSSymbol),
    /// Several symbols were left out before the token or the end of the input.
    Complete(Vec<TSSymbol>),
    /// Give up the stack entries from `keep` and the input before `resume`,
    /// which may end in text that the grammar skips.
    Discard {
        keep: usize,
        resume: usize,
        adjacency: Adjacency,
    },
    /// The input would be finished without the separator that ends it.
    DropSeparator,
    /// Nothing helps at the end of input.
    Stop,
}

/// Search allowance and what was learned about the language.
#[derive(Debug, Default)]
pub(super) struct Recovery {
    spent: usize,
    /// Bytes read while naming whole tokens.
    scanned: usize,
    /// Every distinct way this language reads text, found at the first error.
    lex_modes: Option<Vec<TSStateId>>,
}

impl Recovery {
    pub(super) fn exhausted(&self) -> bool {
        self.spent >= SEARCH_STEPS
    }

    fn may_scan(&self) -> bool {
        self.scanned < SCANNED_BYTES
    }
}

/// The parser's state numbers without its nodes. Discarding shortens the
/// view of the real stack, so a trial never copies it.
#[derive(Clone, Debug, Default)]
struct Trial {
    kept: usize,
    added: Vec<TSStateId>,
}

impl Trial {
    fn state(&self, stack: &[StackEntry]) -> Option<TSStateId> {
        self.added.last().copied().or_else(|| {
            let index = self.kept.checked_sub(1)?;
            stack.get(index).map(|entry| entry.state)
        })
    }

    fn pop(&mut self, count: usize) -> Option<()> {
        let from_added = count.min(self.added.len());
        self.added.truncate(self.added.len() - from_added);
        self.kept = self.kept.checked_sub(count - from_added)?;
        Some(())
    }
}

/// Outcome of one table step on a trial.
enum Step {
    Shifted,
    Accepted,
    Refused,
}

/// The lexer broke its contract here. Only the parser itself reports that, so
/// no repair may read or skip past this place.
struct BrokenLexer;

impl Parser {
    /// Describe the unusable text at `position` as the reader sees it. A
    /// state reads only the tokens it can use, so ask every other state for
    /// the longest token here. Text that no state reads is taken as one run
    /// up to the next whitespace.
    pub(super) fn whole_unusable_token(
        &mut self,
        language: &TSLanguage,
        recovery: &mut Recovery,
        position: usize,
        token: Token,
    ) -> Token {
        if !token.is_invalid || position >= self.source_len() || language.lex_fn.is_none() {
            return token;
        }
        // A scanner's answer depends on what it read before, so only the
        // ordinary tokens can name text out of turn.
        let external = self.lexer.as_mut().and_then(|lexer| lexer.external.take());
        let token = self.whole_word(language, recovery, position, token);
        if let Some(lexer) = self.lexer.as_mut() {
            lexer.external = external;
        }
        token
    }

    fn whole_word(
        &mut self,
        language: &TSLanguage,
        recovery: &mut Recovery,
        position: usize,
        token: Token,
    ) -> Token {
        let source_len = self.source_len();
        let found = self.longest_token(language, recovery, position);
        if let Ok(Some(found)) = found {
            // Keep the invalid flag: this state still cannot use the token.
            return Token {
                is_invalid: true,
                ..found
            };
        }
        // Words that no token matches are separate mistakes.
        let spaces = self.is_space(position);
        let mut length = token.length;
        while position + length < source_len
            && !crate::parse_stop::requested()
            && self.is_space(position + length) == spaces
            // Without any allowance left, the whole word is one mistake.
            && (recovery.exhausted()
                || !recovery.may_scan()
                || matches!(
                    self.longest_token(language, recovery, position + length),
                    Ok(None)
                ))
        {
            let next = self.unreadable_width(position + length);
            if next == 0 {
                break;
            }
            length += next;
        }
        Token { length, ..token }
    }

    fn source_len(&self) -> usize {
        self.lexer
            .as_ref()
            .map_or(0, |lexer| lexer.input.len().saturating_sub(1))
    }

    fn is_space(&self, position: usize) -> bool {
        self.lexer
            .as_ref()
            .and_then(|lexer| lexer.input.get(position))
            .is_some_and(u8::is_ascii_whitespace)
    }

    fn unreadable_width(&self, position: usize) -> usize {
        self.lexer
            .as_ref()
            .and_then(|lexer| lexer.input.get(position..lexer.input.len() - 1))
            .map_or(0, crate::lex::native_callback::recovery_width)
    }

    /// Whether `token` can take lines after a mistake with it. That is free
    /// text, which no delimiter ends: the text inside
    /// a quotation or a template, or what follows a `}` inside one. Elsewhere
    /// such a token matches the rest of the input and would hide everything
    /// after a mistake. It shows by reading a [`free_text_sample`] to the end.
    /// Text in delimiters that spans lines does the same damage.
    fn hides_lines(
        &mut self,
        language: &TSLanguage,
        state: TSStateId,
        position: usize,
        token: Token,
    ) -> bool {
        let Some(lexer) = self.lexer.as_mut() else {
            return false;
        };
        let text = lexer.input.get(position..position + token.length);
        let text = text.unwrap_or_default();
        // A quote left out or written twice pairs up with one on a later line.
        if !token.is_extra
            && text
                .trim_ascii()
                .iter()
                .any(|byte| matches!(byte, b'\n' | b'\r'))
        {
            return true;
        }
        // A token that also reads bare words takes what follows a stray `,`
        // or `;` up to the end of the line, such as the text of a macro.
        let samples = [free_text_sample(text), FREE_WORDS.to_vec()];
        samples
            .iter()
            .any(|sample| self.reads_whole(language, state, token.symbol, sample))
    }

    /// Whether `state` reads all of `sample` as one `symbol`.
    fn reads_whole(
        &mut self,
        language: &TSLanguage,
        state: TSStateId,
        symbol: TSSymbol,
        sample: &[u8],
    ) -> bool {
        let Some(lexer) = self.lexer.as_mut() else {
            return false;
        };
        let input = std::mem::replace(&mut lexer.input, append_sentinel(sample));
        let mut steps = usize::MAX;
        // A broken result here says nothing about the real input.
        let read = self.try_lex(language, state, 0, &mut steps);
        if let Some(lexer) = self.lexer.as_mut() {
            lexer.input = input;
        }
        matches!(read, Ok(Some(read)) if read.symbol == symbol && read.length == sample.len())
    }

    /// Whether `trial` takes the rest of the line at `position` as free text, as
    /// after a guessed opening quote. Such a guess fits anything and swaps
    /// what is quoted and what is not up to the end of the input.
    fn opens_free_text(
        &mut self,
        language: &TSLanguage,
        trial: &Trial,
        position: usize,
        steps: &mut usize,
    ) -> bool {
        let Some(state) = trial.state(&self.stack) else {
            return false;
        };
        let Ok(Some(token)) = self.try_lex(language, state, position, steps) else {
            return false;
        };
        let Some(source) = self.lexer.as_ref().map(|lexer| &lexer.input) else {
            return false;
        };
        let end = (position + token.length).min(self.source_len());
        let text = source.get(position..end).unwrap_or_default();
        let rest = source.get(end..self.source_len()).unwrap_or_default();
        let next = rest.iter().find(|byte| !matches!(byte, b' ' | b'\t'));
        (text.contains(&b'\n') || matches!(next, None | Some(b'\r' | b'\n')))
            && !token.is_extra
            && !token.is_external
            && self.reads_whole(language, state, token.symbol, FREE_WORDS)
    }

    /// The longest token any state reads here, extras included and free text
    /// left out. This runs even after the step allowance is spent, because
    /// an error must name whole tokens. Only [`SCANNED_BYTES`] stops it.
    fn longest_token(
        &mut self,
        language: &TSLanguage,
        recovery: &mut Recovery,
        position: usize,
    ) -> Result<Option<Token>, BrokenLexer> {
        let modes = recovery
            .lex_modes
            .take()
            .unwrap_or_else(|| distinct_lex_modes(language));
        let mut best: Result<Option<Token>, BrokenLexer> = Ok(None);
        for &state in &modes {
            if !recovery.may_scan() || crate::parse_stop::requested() {
                break;
            }
            let mut unread = usize::MAX;
            let found = self.try_lex(language, state, position, &mut unread);
            let steps = usize::MAX - unread;
            recovery.spent += 1 + steps;
            recovery.scanned += (1 + steps) * BYTES_PER_STEP;
            match (found, &best) {
                (Ok(Some(found)), Ok(longest))
                    if longest.is_none_or(|longest| found.length > longest.length)
                        && !self.hides_lines(language, state, position, found) =>
                {
                    best = Ok(Some(found));
                }
                (Ok(_), _) => {}
                (Err(broken), _) => {
                    best = Err(broken);
                    break;
                }
            }
        }
        recovery.lex_modes = Some(modes);
        best
    }

    /// Read one token without letting a broken lexer result end the parse yet.
    /// The caller pays for the call itself, and this charges a long read.
    fn try_lex(
        &mut self,
        language: &TSLanguage,
        state: TSStateId,
        position: usize,
        steps: &mut usize,
    ) -> Result<Option<Token>, BrokenLexer> {
        let token = self.lex_token(language, state, position);
        let furthest = match crate::lex::lookahead::settled(position, self.source_len()) {
            usize::MAX => position + token.length,
            _ if token.is_external || position >= self.source_len() => position + token.length,
            furthest => furthest,
        };
        *steps = steps.saturating_sub(furthest.saturating_sub(position) / BYTES_PER_STEP);
        if self.invalid_lexer_result.take().is_some() {
            return Err(BrokenLexer);
        }
        let stays_inside = position + token.length <= self.source_len();
        Ok(
            (!token.is_invalid && (token.length > 0 || token.is_external) && stays_inside)
                .then_some(token),
        )
    }

    /// Drop the symbols that the stack cannot shift or accept after all. A
    /// state shared by several rules can reduce on a symbol that only one of
    /// them allows next.
    pub(super) fn keep_usable(&self, language: &TSLanguage, expected: &mut Vec<TSSymbol>) {
        let mut steps = STEPS_PER_ERROR;
        expected.retain(|&symbol| {
            let mut trial = Trial {
                kept: self.stack.len(),
                added: Vec::new(),
            };
            let step = self.trial_step(language, &mut trial, symbol, &mut steps);
            // Without steps left, the table's answer stands.
            steps == 0 || !matches!(step, Step::Refused)
        });
    }

    /// Choose the repair for `token`, which ends at `end`.
    pub(super) fn choose_repair(
        &mut self,
        language: &TSLanguage,
        recovery: &mut Recovery,
        expected: &[TSSymbol],
        position: usize,
        end: usize,
        point: Point,
    ) -> Repair {
        // A scanner that cannot save its state must not run ahead. Its token
        // without length belongs to the text after it, which is still unread.
        let fixed_scanner = self
            .lexer
            .as_ref()
            .and_then(|lexer| lexer.external.as_ref())
            .is_some_and(|external| external.committed.is_none());
        if language.lex_fn.is_none()
            || fixed_scanner
            || (end == position && position < self.source_len())
        {
            return if end > position {
                Repair::Skip
            } else {
                Repair::Stop
            };
        }
        let allowance = STEPS_PER_ERROR.min(SEARCH_STEPS.saturating_sub(recovery.spent));
        let mut steps = allowance;
        let repair = if end > position {
            self.repair_token(language, expected, position, end, point, &mut steps)
        } else {
            self.repair_end(language, position, point, &mut steps)
        };
        recovery.spent += allowance.saturating_sub(steps);
        repair
    }

    fn repair_token(
        &mut self,
        language: &TSLanguage,
        expected: &[TSSymbol],
        position: usize,
        end: usize,
        point: Point,
        steps: &mut usize,
    ) -> Repair {
        let whole = Trial {
            kept: self.stack.len(),
            added: Vec::new(),
        };
        let end_point = self.point_after(point, position, end);
        let (from, to) = ((position, point), (end, end_point));
        if let Some(repair) = self.far_repair(language, expected, &whole, from, to, steps) {
            return repair;
        }
        let skipped = self.progress(language, whole.clone(), end, end_point, steps);
        if skipped == PROOF {
            return Repair::Skip;
        }

        // The table lists symbols in grammar order, so equal repairs always
        // resolve to the same one.
        let mut insert = (0, None);
        let mut replace = None;
        for &symbol in expected {
            if symbol == language.eof_symbol {
                continue;
            }
            let mut trial = whole.clone();
            if !matches!(
                self.trial_step(language, &mut trial, symbol, steps),
                Step::Shifted
            ) || self.opens_free_text(language, &trial, position, steps)
            {
                continue;
            }
            let read = self.progress(language, trial.clone(), position, point, steps);
            if read > insert.0 {
                insert = (read, Some(symbol));
            }
            if insert.0 == PROOF {
                break;
            }
            if replace.is_none() && self.progress(language, trial, end, end_point, steps) == PROOF {
                replace = Some(symbol);
            }
        }
        if let (PROOF, Some(symbol)) = insert {
            let guess = (symbol, position, point);
            return self
                .without_guess(language, &whole, guess, end, steps)
                .unwrap_or(Repair::Insert(symbol));
        }
        if let Some(symbol) = replace
            && (self.stack.len() > 1 || !self.only_extras_follow(language, end, end_point, steps))
        {
            let guess = (symbol, end, end_point);
            return self
                .without_guess(language, &whole, guess, end, steps)
                .unwrap_or(Repair::Replace(symbol));
        }

        // An exhausted search has compared nothing fairly.
        if *steps == 0 {
            return Repair::Skip;
        }

        // Give up the least: input tokens skipped plus stack entries lost.
        // An unfinished part may have to go, such as the comma in `{a: 1,}`.
        let mut least: Option<(usize, usize, usize, Adjacency)> = None;
        let mut later_insert = None;
        let adjacency = self.adjacency();
        let (mut resume, mut resume_point) = (position, point);
        for skipped in 0..=MAX_SKIPPED_TOKENS {
            if *steps == 0 || least.is_some_and(|(cost, ..)| skipped >= cost) {
                break;
            }
            let limit = least.map_or(usize::MAX, |(cost, ..)| cost - skipped);
            // The whole stack was already tried on the text up to `end`.
            let all = whole.kept - usize::from(skipped < 2);
            if let Some((cost, keep)) =
                self.cheapest_discard(language, all, resume, resume_point, limit, steps)
            {
                least = Some((skipped + cost, keep, resume, self.adjacency()));
            }
            // Leaving out several tokens and then adding one is done in steps,
            // the first of which leaves out this token.
            let filled = skipped + INSERTION_COST;
            // An added symbol that lets the parser read beyond this token keeps
            // more, as when two statements in a row lack their `;`.
            if skipped > 0
                && insert.0 < 2
                && resume < self.source_len()
                && least.is_none_or(|(cost, ..)| filled < cost)
                && expected.iter().any(|&symbol| {
                    let mut trial = whole.clone();
                    symbol != language.eof_symbol
                        && matches!(
                            self.trial_step(language, &mut trial, symbol, steps),
                            Step::Shifted
                        )
                        && self.progress(language, trial, resume, resume_point, steps) == PROOF
                })
            {
                later_insert = Some(filled);
                break;
            }
            if resume >= self.source_len() {
                break;
            }
            let next = if skipped == 0 {
                end
            } else {
                *steps = steps.saturating_sub(1);
                match self.next_token_end(language, resume, steps) {
                    Ok(next) => next,
                    Err(BrokenLexer) => break,
                }
            };
            resume_point = self.point_after(resume_point, resume, next);
            resume = next;
        }
        self.set_adjacency(adjacency);
        // A longer part may be missing, if that loses less than giving up text.
        let cheapest = later_insert.or(least.map(|(cost, ..)| cost));
        let affordable = cheapest.map_or(MAX_INSERTED, |cost| {
            (cost.saturating_sub(1) / INSERTION_COST).min(MAX_INSERTED)
        });
        if affordable > 1
            && let Some(symbols) = self.missing_run(language, (position, point), affordable, steps)
        {
            return Repair::Complete(symbols);
        }
        if later_insert.is_some() {
            return Repair::Skip;
        }
        // Leaving out the token let the parser read on until the next mistake.
        if skipped > 0
            && skipped >= insert.0
            && least.is_none_or(|(cost, ..)| cost > PARTIAL_SKIP_COST)
        {
            return Repair::Skip;
        }
        // Reading at least the unusable token itself moves forward.
        if let Some(symbol) = insert.1
            && least.is_none_or(|(cost, ..)| cost >= INSERTION_COST)
        {
            return Repair::Insert(symbol);
        }
        least.map_or(Repair::Skip, |(_, keep, resume, adjacency)| {
            Repair::Discard {
                keep,
                resume,
                adjacency,
            }
        })
    }

    /// The repair after which the parser reads [`FAR_TOKENS`] or finishes. It
    /// leaves out the token, adds one symbol or leaves out the end of a
    /// quotation without a start.
    fn far_repair(
        &mut self,
        language: &TSLanguage,
        expected: &[TSSymbol],
        whole: &Trial,
        start: (usize, Point),
        end: (usize, Point),
        steps: &mut usize,
    ) -> Option<Repair> {
        let far = |read: Advance| read.finished || read.tokens == FAR_TOKENS;
        if far(self.advance(language, whole.clone(), end, FAR_TOKENS, steps)) {
            return Some(Repair::Skip);
        }
        // A line break can be a token for the scanner once a missing bracket is
        // there. So a symbol may also belong before the white space.
        let adjacency = self.adjacency();
        let line_end = self.line_end(start.0);
        for from in line_end.into_iter().chain([start]) {
            for &symbol in expected {
                let mut trial = whole.clone();
                if symbol == language.eof_symbol
                    || !matches!(
                        self.trial_step(language, &mut trial, symbol, steps),
                        Step::Shifted
                    )
                    || self.opens_free_text(language, &trial, from.0, steps)
                    // Between the quotes, white space can still be skipped.
                    || (from.0 < start.0
                        && self.opens_free_text(language, &trial, start.0, steps))
                {
                    continue;
                }
                if from.0 < start.0 {
                    self.set_adjacency(Adjacency::new(language));
                }
                let explains = far(self.advance(language, trial, from, FAR_TOKENS, steps));
                self.set_adjacency(adjacency);
                if explains {
                    return Some(if from.0 < start.0 {
                        Repair::InsertAt(symbol, from)
                    } else {
                        Repair::Insert(symbol)
                    });
                }
            }
        }
        if *steps == 0 {
            return None;
        }
        let source = self.lexer.as_ref().map(|lexer| lexer.input.as_slice())?;
        let resume = after_lone_quote(source, start.0)?;
        if resume <= end.0 || resume >= self.source_len() {
            return None;
        }
        let point = self.point_after(start.1, start.0, resume);
        far(self.advance(language, whole.clone(), (resume, point), FAR_TOKENS, steps)).then(|| {
            Repair::Discard {
                keep: whole.kept,
                resume,
                adjacency: self.adjacency(),
            }
        })
    }

    /// Where the white space in front of `position` starts, if it breaks the
    /// line and a scanner could read it.
    fn line_end(&self, position: usize) -> Option<(usize, Point)> {
        let lexer = self.lexer.as_ref()?;
        lexer.external.as_ref()?;
        let skipped = &self.stack.last()?.pending;
        let mut from = None;
        let mut end = position;
        for node in skipped.iter().rev() {
            let text = lexer.input.get(node.start_byte..node.end_byte)?;
            if !node.is_extra || node.end_byte != end || !text.trim_ascii().is_empty() {
                break;
            }
            end = node.start_byte;
            from = Some((node.start_byte, node.start_point));
        }
        let gap = lexer.input.get(end..position)?;
        from.filter(|_| gap.contains(&b'\n'))
    }

    /// The shortest run of two to `longest` symbols after which the parser reads
    /// on from the unusable token. A longer guess fits more text by chance, so
    /// it must explain more of what follows than one symbol does.
    fn missing_run(
        &mut self,
        language: &TSLanguage,
        (position, point): (usize, Point),
        longest: usize,
        steps: &mut usize,
    ) -> Option<Vec<TSSymbol>> {
        let whole = Trial {
            kept: self.stack.len(),
            added: Vec::new(),
        };
        let mut runs = vec![(whole, Vec::new())];
        for length in 1..=longest {
            let mut longer = Vec::new();
            for (trial, symbols) in runs {
                let state = trial.state(&self.stack)?;
                for symbol in self.get_expected_symbols(language, state) {
                    if *steps == 0 {
                        return None;
                    }
                    let mut next = trial.clone();
                    if symbol == language.eof_symbol
                        || !matches!(
                            self.trial_step(language, &mut next, symbol, steps),
                            Step::Shifted
                        )
                    {
                        continue;
                    }
                    let mut symbols = symbols.clone();
                    symbols.push(symbol);
                    // One missing symbol was already tried.
                    if length > 1 && !self.opens_free_text(language, &next, position, steps) {
                        let from = (position, point);
                        let read = self.advance(language, next.clone(), from, GUESS_TOKENS, steps);
                        if read.finished || read.tokens == GUESS_TOKENS {
                            return Some(symbols);
                        }
                    }
                    longer.push((next, symbols));
                }
            }
            runs = longer;
        }
        None
    }

    /// Leave out what a guessed symbol explains, if the parser then stops at a
    /// token that it could have read without the guess. The guess would turn
    /// that correct token into a second mistake.
    fn without_guess(
        &mut self,
        language: &TSLanguage,
        whole: &Trial,
        (symbol, position, point): (TSSymbol, usize, Point),
        end: usize,
        steps: &mut usize,
    ) -> Option<Repair> {
        let mut trial = whole.clone();
        if !matches!(
            self.trial_step(language, &mut trial, symbol, steps),
            Step::Shifted
        ) {
            return None;
        }
        let read = self.advance(language, trial, (position, point), GUESS_TOKENS, steps);
        if read.finished || read.tokens == GUESS_TOKENS || read.position < end {
            return None;
        }
        let (resume, point) = (read.position, read.point);
        let adjacency = self.adjacency();
        self.set_adjacency(read.adjacency);
        let rest = self.advance(language, whole.clone(), (resume, point), PROOF, steps);
        self.set_adjacency(adjacency);
        (rest.tokens == PROOF || (rest.finished && resume < self.source_len())).then_some(
            Repair::Discard {
                keep: whole.kept,
                resume,
                adjacency: read.adjacency,
            },
        )
    }

    /// Whether no token follows. A tree of guesses about one unusable token
    /// would say nothing about the source.
    fn only_extras_follow(
        &mut self,
        language: &TSLanguage,
        mut position: usize,
        mut point: Point,
        steps: &mut usize,
    ) -> bool {
        let state = self.stack.last().map_or(0, |entry| entry.state);
        while position < self.source_len() {
            if *steps == 0 {
                return false;
            }
            *steps -= 1;
            match self.try_lex(language, state, position, steps) {
                Ok(Some(token)) if token.is_extra => {
                    let end = position + token.length;
                    point = self.point_after(point, position, end);
                    position = end;
                }
                _ => return false,
            }
        }
        true
    }

    /// Where the text at `position` ends when it is skipped.
    fn next_token_end(
        &mut self,
        language: &TSLanguage,
        position: usize,
        steps: &mut usize,
    ) -> Result<usize, BrokenLexer> {
        let state = self.stack.last().map_or(0, |entry| entry.state);
        let token = self.try_lex(language, state, position, steps)?;
        if let Some(token) = &token
            && token.is_extra
        {
            self.skip_extra(language, token.symbol, position..position + token.length);
        }
        let length = token
            .filter(|token| token.length > 0)
            .map_or_else(|| self.unreadable_width(position), |token| token.length);
        Ok(position + length.max(1))
    }

    fn repair_end(
        &mut self,
        language: &TSLanguage,
        position: usize,
        point: Point,
        steps: &mut usize,
    ) -> Repair {
        // Without any accepted token there is nothing to finish.
        if self.stack.len() < 2 {
            return Repair::Stop;
        }
        // A separator with nothing after it is one item too many, provided
        // that the input was finished before it.
        let depth = self.stack.len();
        let separator = self
            .stack
            .last()
            .and_then(|entry| entry.subtree.as_ref())
            .is_some_and(|node| {
                node.children.is_empty()
                    && !node.is_error
                    && self
                        .lexer
                        .as_ref()
                        .and_then(|lexer| lexer.input.get(node.start_byte..node.end_byte))
                        .is_some_and(|text| matches!(text, b"," | b";"))
            });
        if separator {
            let mut before = Trial {
                kept: depth - 1,
                added: Vec::new(),
            };
            if matches!(
                self.trial_step(language, &mut before, language.eof_symbol, steps),
                Step::Accepted
            ) {
                return Repair::DropSeparator;
            }
        }
        // Deep nesting needs one symbol for every open part, which is too far
        // for an exhaustive search. Try the shortest completions first.
        let mut closing_steps = CLOSING_STEPS;
        let completion = self.completion(language, 0, steps).or_else(|| {
            // Then close the open parts one after another.
            self.completion(language, 1, &mut closing_steps)
        });
        if let Some(symbols) = completion {
            return Repair::Complete(symbols);
        }
        // Keep the finished part of the input rather than nothing.
        *steps = (*steps).max(MAX_DISCARDED_ENTRIES);
        let all = self.stack.len() - 1;
        match self.cheapest_discard(language, all, position, point, usize::MAX, steps) {
            Some((_, keep)) if keep > 1 => Repair::Discard {
                keep,
                resume: position,
                adjacency: self.adjacency(),
            },
            _ => Repair::Stop,
        }
    }

    /// Symbols that finish the input when added at its end. Each candidate
    /// costs its length plus `per_open_entry` for each entry that no added
    /// symbol has closed, and the cheapest is extended first.
    fn completion(
        &self,
        language: &TSLanguage,
        per_open_entry: usize,
        steps: &mut usize,
    ) -> Option<Vec<TSSymbol>> {
        // Each added symbol and the index of the one before it.
        let mut added: Vec<(Option<usize>, TSSymbol)> = Vec::new();
        let mut trials = vec![Trial {
            kept: self.stack.len(),
            added: Vec::new(),
        }];
        // Cost, open entries, trial, number of symbols and the last of them.
        let mut pending = BinaryHeap::from([Reverse((0, 0, 0, 0, None))]);
        while let Some(Reverse((_, _, index, length, last))) = pending.pop() {
            let Some(trial) = trials.get_mut(index).map(std::mem::take) else {
                continue;
            };
            if last.is_some()
                && matches!(
                    self.trial_step(language, &mut trial.clone(), language.eof_symbol, steps),
                    Step::Accepted
                )
            {
                let mut symbols = Vec::with_capacity(length);
                let mut next = last;
                while let Some((before, symbol)) =
                    next.and_then(|index: usize| added.get(index).copied())
                {
                    symbols.push(symbol);
                    next = before;
                }
                symbols.reverse();
                return Some(symbols);
            }
            let Some(state) = trial.state(&self.stack) else {
                continue;
            };
            for symbol in self.get_expected_symbols(language, state) {
                if *steps == 0 {
                    return None;
                }
                let mut next = trial.clone();
                if symbol != language.eof_symbol
                    && matches!(
                        self.trial_step(language, &mut next, symbol, steps),
                        Step::Shifted
                    )
                {
                    let open = next.kept * per_open_entry;
                    let cost = length + 1 + open;
                    added.push((last, symbol));
                    pending.push(Reverse((
                        cost,
                        open,
                        trials.len(),
                        length + 1,
                        Some(added.len() - 1),
                    )));
                    trials.push(next);
                }
            }
        }
        None
    }

    /// The largest part of the stack, no more than `all` entries, from which
    /// the input at `position` reads on, with the cost of keeping only that.
    /// Losing everything before the error costs extra.
    fn cheapest_discard(
        &mut self,
        language: &TSLanguage,
        all: usize,
        position: usize,
        point: Point,
        limit: usize,
        steps: &mut usize,
    ) -> Option<(usize, usize)> {
        let depth = self.stack.len();
        let lowest = depth.saturating_sub(MAX_DISCARDED_ENTRIES).max(1);
        for keep in (lowest..=all).rev() {
            let lost = depth - keep;
            let cost = lost
                + if keep == 1 && lost > 0 {
                    RESTART_COST
                } else {
                    0
                };
            if cost >= limit {
                break;
            }
            let trial = Trial {
                kept: keep,
                added: Vec::new(),
            };
            if self.progress(language, trial, position, point, steps) == PROOF {
                return Some((cost, keep));
            }
        }
        None
    }

    /// How many tokens the trial reads from `position`, up to [`PROOF`].
    /// Reaching a finished parse counts as proof.
    fn progress(
        &mut self,
        language: &TSLanguage,
        trial: Trial,
        position: usize,
        point: Point,
        steps: &mut usize,
    ) -> usize {
        let read = self.advance(language, trial, (position, point), PROOF, steps);
        if read.finished { PROOF } else { read.tokens }
    }

    /// Read up to `limit` tokens. The result is where the next token starts.
    fn advance(
        &mut self,
        language: &TSLanguage,
        trial: Trial,
        from: (usize, Point),
        limit: usize,
        steps: &mut usize,
    ) -> Advance {
        // A scanner reads each trial from the state it has now.
        let scanned = self.external_state().cloned();
        let adjacency = self.adjacency();
        let read = self.read_on(language, trial, from, limit, steps);
        self.set_adjacency(adjacency);
        if let Some(state) = self.external_state() {
            *state = scanned.unwrap_or_default();
        }
        read
    }

    /// Whether whitespace that the grammar skips came right before the token
    /// the lexer reads next.
    fn adjacency(&self) -> Adjacency {
        self.lexer
            .as_ref()
            .map_or_else(Adjacency::default, |lexer| lexer.adjacency)
    }

    pub(super) fn set_adjacency(&mut self, adjacency: Adjacency) {
        if let Some(lexer) = &mut self.lexer {
            lexer.adjacency = adjacency;
        }
    }

    /// What the external scanner has kept of the text before.
    fn external_state(&mut self) -> Option<&mut Vec<u8>> {
        self.lexer.as_mut()?.external.as_mut()?.committed.as_mut()
    }

    fn read_on(
        &mut self,
        language: &TSLanguage,
        mut trial: Trial,
        (position, point): (usize, Point),
        limit: usize,
        steps: &mut usize,
    ) -> Advance {
        let mut read = Advance {
            tokens: 0,
            position,
            point,
            finished: false,
            adjacency: Adjacency::default(),
        };
        while read.tokens < limit {
            let Some(state) = trial.state(&self.stack) else {
                break;
            };
            if *steps == 0 {
                break;
            }
            *steps -= 1;
            let at_end = read.position >= self.source_len();
            // A scanner can still close open parts at the end.
            let (symbol, length) = if at_end && language.external_scanner.scan.is_none() {
                (language.eof_symbol, 0)
            } else {
                let found = self.try_lex(language, state, read.position, steps);
                if let Ok(Some(token)) = &found {
                    // Only this trial sees the new state.
                    self.commit_external_state(token);
                }
                match found {
                    Ok(Some(token)) if token.is_extra => {
                        let end = read.position + token.length;
                        self.skip_extra(language, token.symbol, read.position..end);
                        read.point = self.point_after(read.point, read.position, end);
                        read.position = end;
                        continue;
                    }
                    Ok(Some(token)) => (token.symbol, token.length),
                    Ok(None) if at_end => (language.eof_symbol, 0),
                    Ok(None) | Err(BrokenLexer) => break,
                }
            };
            match self.trial_step(language, &mut trial, symbol, steps) {
                Step::Accepted => {
                    read.finished = true;
                    break;
                }
                Step::Refused => break,
                Step::Shifted => {
                    // A token without text, such as an automatic semicolon,
                    // fits anywhere and proves nothing about the input.
                    read.tokens += usize::from(length > 0);
                    let end = read.position + length;
                    read.point = self.point_after(read.point, read.position, end);
                    read.position = end;
                }
            }
        }
        read.adjacency = self.adjacency();
        read
    }

    /// Reduce as the table asks and then shift `symbol`.
    fn trial_step(
        &self,
        language: &TSLanguage,
        trial: &mut Trial,
        symbol: TSSymbol,
        steps: &mut usize,
    ) -> Step {
        if crate::parse_stop::requested() {
            *steps = 0;
        }
        while *steps > 0 {
            *steps -= 1;
            let Some(state) = trial.state(&self.stack) else {
                return Step::Refused;
            };
            match self.get_action(language, state, symbol) {
                Action::Shift(next) => {
                    trial.added.push(next);
                    return Step::Shifted;
                }
                Action::Accept => return Step::Accepted,
                Action::Error => return Step::Refused,
                Action::Reduce(rule) => {
                    let goto = self
                        .rule_shape(language, rule)
                        .and_then(|(lhs, count)| {
                            trial.pop(count)?;
                            trial.state(&self.stack).map(|state| (state, lhs))
                        })
                        .and_then(|(state, lhs)| self.get_goto(language, state, lhs));
                    let Some(next) = goto else {
                        return Step::Refused;
                    };
                    trial.added.push(next);
                }
            }
        }
        Step::Refused
    }

    fn point_after(&self, point: Point, start: usize, end: usize) -> Point {
        self.lexer
            .as_ref()
            .and_then(|lexer| lexer.input.get(start..end))
            .map_or(point, |text| advance_point(point, text))
    }

    /// Shift a symbol the source lacks. Return false if the table refuses.
    pub(super) fn insert_missing(
        &mut self,
        language: &TSLanguage,
        symbol: TSSymbol,
        source: &[u8],
        (position, point): (usize, Point),
        // Whether nodes are recorded for a later parse.
        record: bool,
        observe: &mut impl FnMut(
            adze_ir::RuleId,
            adze_ir::ProductionId,
            TSSymbol,
            std::ops::Range<usize>,
            &[Subtree],
            bool,
        ),
    ) -> bool {
        while let Some(state) = self.stack.last().map(|entry| entry.state) {
            match self.get_action(language, state, symbol) {
                Action::Shift(state) => {
                    let mut entry = StackEntry::base(state, position, point);
                    entry.subtree = Some(Subtree {
                        is_missing: true,
                        ..error_node(symbol, position..position, point..point)
                    });
                    entry.settled = usize::MAX;
                    entry.dirty = true;
                    self.stack.push(entry);
                    return true;
                }
                Action::Reduce(rule)
                    if self.reduce(
                        language,
                        rule,
                        source,
                        0,
                        record.then_some(usize::MAX),
                        observe,
                    ) => {}
                _ => return false,
            }
        }
        false
    }

    /// Give up the stack entries from `keep` and the source text `skipped`.
    /// One error node holds both, with the parts that were understood as its
    /// children. Whitespace that follows it is returned after it.
    pub(super) fn discard(
        &mut self,
        language: &TSLanguage,
        keep: usize,
        skipped: std::ops::Range<usize>,
        points: std::ops::Range<Point>,
    ) -> Vec<Subtree> {
        let mut children = Vec::new();
        for entry in self.stack.drain(keep.min(self.stack.len())..) {
            children.extend(entry.subtree);
            children.extend(entry.pending);
        }
        let mut after = Vec::new();
        if skipped.is_empty() {
            let last = children.iter().rposition(|child| !child.is_extra);
            after = children.split_off(last.map_or(0, |last| last + 1));
        } else {
            let leaf = error_node(language.eof_symbol, skipped, points);
            if children.is_empty() {
                return vec![leaf];
            }
            children.push(leaf);
        }
        if let (Some(first), Some(last)) = (children.first(), children.last()) {
            let node = error_node(
                language.eof_symbol,
                first.start_byte..last.end_byte,
                first.start_point..last.end_point,
            );
            after.insert(
                0,
                Subtree {
                    is_missing: false,
                    children,
                    ..node
                },
            );
        }
        after
    }
}

/// Where the token or run of unreadable text at `start` ends, for text that no
/// live parse can use. This reads tokens only and parses nothing.
#[cfg(feature = "glr")]
pub(crate) fn unusable_token_end(
    language: &'static TSLanguage,
    source: &str,
    start: usize,
) -> usize {
    let bytes = source.as_bytes();
    // A token that must directly follow another one cannot come after a space.
    let before = source.get(..start).unwrap_or_default();
    let mut adjacency = Adjacency::new(language);
    adjacency.restart(start, before.ends_with(char::is_whitespace));
    let mut parser = Parser::new();
    parser.lexer = Some(Lexer {
        input: append_sentinel(bytes),
        context: crate::lex::native_callback::LexContext::RawBytes,
        position: 0,
        adjacency,
        external: None,
    });
    let token = Token::invalid(language.eof_symbol, bytes.get(start..).unwrap_or_default());
    let token = parser.whole_unusable_token(language, &mut Recovery::default(), start, token);
    source.ceil_char_boundary(start.saturating_add(token.length))
}

/// An error leaf covering `bytes`.
pub(super) fn error_node(
    symbol: TSSymbol,
    bytes: std::ops::Range<usize>,
    points: std::ops::Range<Point>,
) -> Subtree {
    Subtree {
        symbol,
        children: Vec::new(),
        start_byte: bytes.start,
        end_byte: bytes.end,
        start_point: points.start,
        end_point: points.end,
        is_extra: false,
        is_error: true,
        is_missing: bytes.is_empty(),
        display_alias: None,
        field_id: None,
        promoted_from: None,
        reuse: None,
    }
}

/// One state for every distinct lexer mode.
fn distinct_lex_modes(language: &TSLanguage) -> Vec<TSStateId> {
    if language.lex_modes.is_null() {
        // Every state then reads in the one default mode.
        return vec![0];
    }
    let mut seen = std::collections::HashSet::new();
    (0..language.state_count.min(u32::from(u16::MAX)) as u16)
        .filter(|&state| {
            // SAFETY: `lex_modes` holds one entry for each of `state_count` states.
            let mode = unsafe { *language.lex_modes.add(usize::from(state)) };
            seen.insert((mode.lex_state, mode.external_lex_state))
        })
        .collect()
}
