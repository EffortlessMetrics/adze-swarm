//! Run conflicted grammars on the core driver. Generated lexers stream
//! per stack. Synthetic languages without a lexer supply fixed tokens.

#![cfg(all(feature = "glr", feature = "pure-rust"))]

use crate::decoder::decode_rule_fields;
use crate::glr_parser::{
    AlternativeSummary, AmbiguitySummary, SelectionReason, compare_subtrees, selection_entries,
};
use crate::glr_streaming_internal_lexer::{
    CandidateError, Extras, StreamingInternalLexError, Trivia, driver_candidate, driver_extra,
};
use crate::glr_streaming_lex_contract::{
    fixed_mode_bridge_uses_only_state_zero_lex_mode,
    grammar_requires_stack_aware_streaming_lex_contract,
};
use crate::lex::native_callback::{Adjacency, is_separator};
use crate::pure_parser::TSLanguage;
use crate::subtree::{ChildEdge, EdgeAlias, FIELD_NONE, Subtree, SubtreeNode};
use adze_glr_core::driver::BranchExternalScanner;
use adze_glr_core::parse_forest::ERROR_SYMBOL;
use adze_glr_core::tables::{PackedCells, Tables};
use adze_glr_core::{
    Action, Driver, Forest, LexMode, ParseTable, build_lex_modes_from_usable_lookahead,
    driver::{GlrError, GlrUnexpectedToken, LexRefusal, PROBE},
};
use adze_ir::{Grammar, SymbolId};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

mod extras;
mod fixed_tokens;
mod forest_symbols;
mod packed;
mod tree_sitter_order;
pub(crate) use extras::ExtraReader;
use extras::SkippedExtras;
pub(crate) use forest_symbols::forest_rule_id;
#[cfg(test)]
pub(crate) use forest_symbols::match_rule_id;
use forest_symbols::root_uses_table_symbols;
use packed::{Built, RootTrees, closer_reason};
use tree_sitter_order::{Readings, Scans};

use crate::glr_streaming_external_scanner::{
    GeneratedExternalStreamingScanner, StreamingExternalScanError,
    make_generated_external_streaming_scanner,
};

/// Which engine executed the most recent true-GLR parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrueGlrParseRoute {
    /// Whole-input token bridge for synthetic languages without a lexer.
    FixedPretokenizationBridge,
    /// Stack-aware `Driver::parse_streaming` path.
    StreamingDriver,
}

const ROUTE_UNSET: u8 = 0;
const ROUTE_FIXED_BRIDGE: u8 = 1;
const ROUTE_STREAMING: u8 = 2;

static LAST_TRUE_GLR_ROUTE: AtomicU8 = AtomicU8::new(ROUTE_UNSET);

/// Returns the route used by the latest true-GLR parse in this process.
pub fn last_true_glr_parse_route() -> Option<TrueGlrParseRoute> {
    match LAST_TRUE_GLR_ROUTE.load(Ordering::SeqCst) {
        ROUTE_FIXED_BRIDGE => Some(TrueGlrParseRoute::FixedPretokenizationBridge),
        ROUTE_STREAMING => Some(TrueGlrParseRoute::StreamingDriver),
        _ => None,
    }
}

fn record_route(route: TrueGlrParseRoute) {
    let encoded = match route {
        TrueGlrParseRoute::FixedPretokenizationBridge => ROUTE_FIXED_BRIDGE,
        TrueGlrParseRoute::StreamingDriver => ROUTE_STREAMING,
    };
    LAST_TRUE_GLR_ROUTE.store(encoded, Ordering::SeqCst);
}

/// Selected parse tree and optional ambiguity summary from the driver.
pub struct StreamingGlrParseResult {
    /// Deterministically selected root subtree.
    pub root: Arc<Subtree>,
    /// Retained ambiguity metadata when multiple complete roots exist.
    pub ambiguities: Option<AmbiguitySummary>,
}

/// Whether the caller reads the ambiguity summary. Listing the trees for it
/// can take most of a short parse, and typed parsing has no use for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ambiguities {
    Summarize,
    /// Summarize, and name the tree with this [`TreeMark`] as the selected one.
    Around(TreeMark),
    Skip,
}

/// A hash of a tree's selection key, to find the tree again in another parse
/// of the same text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TreeMark(u64);

impl TreeMark {
    fn of(entries: impl Iterator<Item = impl std::hash::Hash>) -> Self {
        use std::hash::Hasher;
        let mut hasher = std::hash::DefaultHasher::new();
        entries.for_each(|entry| entry.hash(&mut hasher));
        Self(hasher.finish())
    }
}

/// Return whether generated dispatch can use the streaming driver.
/// Reconstructing scanner masks alone cannot recover the producer's
/// internal lexer mode numbers.
pub fn should_route_conflict_table_through_streaming_driver(
    language: &'static TSLanguage,
    parse_table: &ParseTable,
) -> bool {
    crate::__private::engine_dispatch_for_table(language, parse_table)
        == crate::__private::EngineDispatch::StreamingGlr
}

/// Prepare a conflicted parse table for stack-aware streaming execution.
pub fn prepare_streaming_parse_table(
    language: &'static TSLanguage,
    mut parse_table: ParseTable,
) -> ParseTable {
    crate::__private::align_true_glr_parse_table_to_language_symbols(language, &mut parse_table);
    populate_streaming_parse_table_lex_modes(language, &mut parse_table);
    skip_whole_extras(&mut parse_table, &ExtraReader::new(language));
    parse_table
}

/// Prepare a table for every parse that takes this `dispatch`. Its cells can be
/// in `cells` instead.
pub(crate) fn prepare_dispatched_table(
    language: &'static TSLanguage,
    mut parse_table: ParseTable,
    dispatch: crate::__private::EngineDispatch,
    cells: Option<&mut PackedCells>,
) -> ParseTable {
    if dispatch == crate::__private::EngineDispatch::StreamingGlr {
        if let Some(cells) = cells {
            // Their columns are the symbols of the aligned table.
            let extras = ExtraReader::new(language);
            let initial = parse_table.initial_state;
            for column in 0..parse_table.terminal_boundary() {
                if u16::try_from(column).is_ok_and(|symbol| extras.opens(symbol)) {
                    cells.set(initial, column, &[Action::Shift(initial)]);
                }
            }
        }
        return prepare_streaming_parse_table(language, parse_table);
    }
    crate::__private::align_true_glr_parse_table_to_language_symbols(language, &mut parse_table);
    parse_table
}

/// Generated lexer mode IDs name arms in the emitted lexer. Rebuilding them
/// from decoded actions can renumber those arms, even if the same external
/// scanner masks survive. Reconstruct only without a matching ABI mode table.
fn populate_streaming_parse_table_lex_modes(
    language: &'static TSLanguage,
    parse_table: &mut ParseTable,
) {
    if language_lex_modes_match_state_count(language, parse_table.state_count) {
        parse_table.lex_modes = lex_modes_from_generated_language(language);
        return;
    }

    let has_external_scanner = parse_table
        .external_scanner_states
        .iter()
        .any(|states| states.iter().any(|active| *active));

    if !has_external_scanner
        && !grammar_requires_stack_aware_streaming_lex_contract(&parse_table.grammar)
        && fixed_mode_bridge_uses_only_state_zero_lex_mode(language)
    {
        let base_mode = generated_language_base_lex_mode(language);
        let state_count = parse_table.state_count;
        parse_table.lex_modes = vec![base_mode; state_count];
        return;
    }

    parse_table.lex_modes = build_lex_modes_from_usable_lookahead(
        &parse_table.action_table,
        &parse_table.external_scanner_states,
    );
}

fn generated_language_base_lex_mode(language: &TSLanguage) -> LexMode {
    if language.lex_modes.is_null() {
        return LexMode {
            lex_state: 0,
            external_lex_state: 0,
        };
    }

    // SAFETY: generated languages expose one lex mode per parser state and the
    // fixed-bridge contract guarantees every state shares the same mode.
    let mode = unsafe { *language.lex_modes };
    LexMode {
        lex_state: mode.lex_state,
        external_lex_state: mode.external_lex_state,
    }
}

pub(crate) fn language_lex_modes_match_state_count(
    language: &TSLanguage,
    state_count: usize,
) -> bool {
    !language.lex_modes.is_null()
        && language.state_count > 0
        && language.state_count as usize == state_count
}

fn lex_modes_from_generated_language(language: &TSLanguage) -> Vec<LexMode> {
    (0..language.state_count)
        .map(|state| {
            // SAFETY: `state < state_count` and generated languages expose one
            // lex mode per parser state.
            let mode = unsafe { *language.lex_modes.add(state as usize) };
            LexMode {
                lex_state: mode.lex_state,
                external_lex_state: mode.external_lex_state,
            }
        })
        .collect()
}

/// Parse conflicted input through `Driver::parse_streaming` when a generated lexer exists.
pub fn parse_with_streaming_driver(
    input: &str,
    language: &'static TSLanguage,
    mut parse_table: ParseTable,
    grammar: &Grammar,
) -> Result<StreamingGlrParseResult, GlrError> {
    parse_table.grammar = grammar.clone();
    parse_streaming_inner(
        input,
        language,
        (&prepare_streaming_parse_table(language, parse_table)).into(),
        Ambiguities::Summarize,
        &mut FailureContext::default(),
        Mistakes::Stop,
    )
    .map(|(result, _)| result)
}

/// What to do at an unexpected token.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mistakes {
    /// Repair and report it.
    Repair,
    /// Fail, for callers whose result has no place for a report.
    Stop,
}

#[derive(Default)]
struct FailureContext {
    checkpoint: usize,
    stack_limit: Option<(usize, usize)>,
    /// Mistakes that were repaired before the parse failed.
    mistakes: Vec<GlrUnexpectedToken>,
    /// The mistake was repaired, which has already found where the unusable
    /// text ends.
    repaired: bool,
}

/// Keep the found token separate from its rendering. The public error's
/// reason may contain arbitrary user token text, including punctuation
/// that is also used to introduce the expected-token list.
#[derive(Debug)]
pub(crate) struct StreamingFailure {
    pub(crate) error: crate::errors::ParseError,
    pub(crate) found: Option<String>,
}

/// A finished parse and the mistakes that were repaired on the way.
pub(crate) struct DispatchedParse {
    pub(crate) result: StreamingGlrParseResult,
    /// Empty for valid input, and for the routes that describe repairs only
    /// in their tree: fixed tokens and external scanners.
    pub(crate) repaired: Vec<StreamingFailure>,
}

/// Project the selected driver result once for both generated entry points.
/// Public driver callers still receive GlrError. Capture progress and
/// capacity before dropping the driver. `parse_table` is the prepared table that
/// [`prepare_dispatched_table`] made for the same dispatch.
pub(crate) fn parse_dispatched_glr(
    input: &str,
    language: &'static TSLanguage,
    parse_table: Tables<'_>,
    dispatch: crate::__private::EngineDispatch,
    ambiguities: Ambiguities,
) -> Result<DispatchedParse, Vec<StreamingFailure>> {
    use crate::__private::EngineDispatch;
    let mut failure = FailureContext::default();
    let describe = |mistakes: Vec<GlrUnexpectedToken>| {
        let describe = |mistake| {
            let error = GlrError::UnexpectedToken(Box::new(mistake));
            let context = FailureContext {
                repaired: true,
                ..FailureContext::default()
            };
            project_failure(input, error, language, parse_table, context)
        };
        mistakes.into_iter().map(describe).collect::<Vec<_>>()
    };
    if dispatch == EngineDispatch::StreamingGlr
        && ambiguities == Ambiguities::Skip
        && follows_tree_sitter(language)
        && let Ok(result) = parse_followed(input, language, parse_table, &mut failure)
    {
        note_streaming_parse();
        return Ok(DispatchedParse {
            result,
            repaired: Vec::new(),
        });
    }
    failure = FailureContext::default();
    match dispatch {
        EngineDispatch::StreamingGlr => parse_streaming_inner(
            input,
            language,
            parse_table,
            ambiguities,
            &mut failure,
            Mistakes::Repair,
        ),
        EngineDispatch::LegacyGlrWithoutLexFn if language.lex_fn.is_none() => {
            fixed_tokens::parse(input, language, parse_table, ambiguities, &mut failure)
                .map(|result| (result, Vec::new()))
        }
        _ => {
            return Err(vec![StreamingFailure {
                error: crate::errors::ParseError {
                    reason: crate::errors::ParseErrorReason::UnsupportedConflictedTable,
                    start: 0,
                    end: 0,
                    expected: vec![],
                },
                found: None,
            }]);
        }
    }
    .map(|(result, mistakes)| DispatchedParse {
        result,
        repaired: describe(mistakes),
    })
    .map_err(|error| {
        let mut failures = describe(std::mem::take(&mut failure.mistakes));
        failures.push(project_failure(
            input,
            error,
            language,
            parse_table,
            failure,
        ));
        failures
    })
}

/// Whether a parse takes Tree-sitter's own steps if the caller has no use for
/// the other readings. It takes a fraction of the time that following all of
/// them does.
///
/// Not if the caller has lowered the ambiguity limit. The driver parses the
/// text then, as it does for any other grammar. It also does so if the text has
/// a mistake, or if Tree-sitter's steps cannot be repeated.
fn follows_tree_sitter(language: &TSLanguage) -> bool {
    language.is_imported()
        && !language.is_followed()
        && language.lex_fn.is_some()
        && crate::ambiguity_budget::ambiguity_limit() == usize::MAX
}

/// The rows of a document for text without mistakes, if the parse can take
/// Tree-sitter's own steps. [`Ambiguities::Around`] the [`followed_tree_mark`]
/// finds the other readings.
pub(crate) fn parse_followed_rows<'n>(
    input: &str,
    language: &'static TSLanguage,
    parse_table: Tables<'_>,
    field_names: &[Option<&'n str>],
) -> Option<crate::document::SourceNodes<'n>> {
    if !follows_tree_sitter(language) {
        return None;
    }
    let extras = ExtraReader::new(language).without_scans();
    let rows = tree_sitter_order::live::follow(input, language, parse_table, &extras, |tree| {
        let extras = extras.take_skipped();
        tree.rows(language, &extras, input.len(), field_names)
    });
    let rows = rows.ok()?;
    note_streaming_parse();
    Some(rows)
}

/// The mark of the tree that Tree-sitter's own steps find.
pub(crate) fn followed_tree_mark(
    input: &str,
    language: &'static TSLanguage,
    parse_table: Tables<'_>,
) -> Option<TreeMark> {
    let mut failure = FailureContext::default();
    let (forest, extras) = follow_to_forest(input, language, parse_table, &mut failure).ok()?;
    let tree = selected_tree(&forest, &extras, language, parse_table).ok()?;
    Some(TreeMark::of(selection_entries(&tree.root)))
}

/// Fail if the caller wants the parse to stop. Another engine or a repair must
/// not begin then. `parse_stop::watched` replaces the error.
fn check_stop() -> Result<(), GlrError> {
    if crate::parse_stop::requested() {
        return Err(GlrError::Parse("the parse was stopped".to_owned()));
    }
    Ok(())
}

fn note_streaming_parse() {
    record_route(TrueGlrParseRoute::StreamingDriver);
    #[cfg(all(feature = "runtime-e2e", feature = "pure-rust"))]
    crate::__private::engine_observation::record(
        crate::__private::engine_observation::Event::StreamingInput,
    );
}

fn parse_streaming_inner(
    input: &str,
    language: &'static TSLanguage,
    parse_table: Tables<'_>,
    ambiguities: Ambiguities,
    failure: &mut FailureContext,
    mistakes: Mistakes,
) -> Result<(StreamingGlrParseResult, Vec<GlrUnexpectedToken>), GlrError> {
    if language.lex_fn.is_none() {
        return Err(GlrError::Lex(
            "generated language is missing lex_fn for streaming driver".to_string(),
        ));
    }
    // Tree-sitter's steps may have ended because of a stop.
    check_stop()?;

    note_streaming_parse();
    let mut driver = Driver::with_tables(parse_table);
    driver.stop_when(Some(crate::parse_stop::requested));
    driver.lower_shared_link_limit(crate::ambiguity_budget::ambiguity_limit());
    if language.is_imported() {
        driver.read_tokens_per_stack();
        let extras = parse_table.extras.iter().copied();
        driver.join_across(extras.filter(|extra| !is_separator(language, extra.0)));
        driver.start_at(language.text_start(input.as_bytes()));
    }
    let scans = language.external_scanner.scan.is_some();
    // This parse decides whether the input is valid. Only then does the other
    // one describe the mistakes, so repairs never change valid input.
    let parsed = parse_unrepaired(
        &mut driver,
        input,
        language,
        parse_table,
        ambiguities,
        failure,
    );
    check_stop()?;
    if mistakes == Mistakes::Stop {
        return parsed.map(|result| (result, Vec::new()));
    }
    let refused = match &parsed {
        Ok(result) if !has_repairs(&result.root) => None,
        Ok(_) => Some(input.len()),
        Err(GlrError::UnexpectedToken(error)) => Some(error.byte_start),
        Err(_) => None,
    };
    if refused.is_some() && !scans {
        let mut context = FailureContext::default();
        let repaired = parse_repairing(
            &mut driver,
            input,
            language,
            parse_table,
            ambiguities,
            &mut context,
            &ExtraReader::new(language),
            None,
        );
        let describes_mistakes = match &repaired {
            Ok((_, errors)) => !errors.is_empty(),
            // Any other failure says less than the mistake that is known.
            Err(error) => matches!(error, GlrError::UnexpectedToken(_)),
        };
        if describes_mistakes {
            *failure = context;
            return repaired;
        }
    } else if let Some(refused) = refused {
        let extras = ExtraReader::new(language);
        let mut scanner = make_generated_external_streaming_scanner(language).with_extras(&extras);
        let mut context = FailureContext::default();
        if scanner.snapshot().is_ok() {
            let repaired = parse_repairing(
                &mut driver,
                input,
                language,
                parse_table,
                ambiguities,
                &mut context,
                &extras,
                Some(&mut scanner),
            );
            let first = match &repaired {
                Ok((_, errors)) => errors.first(),
                Err(GlrError::UnexpectedToken(error)) => {
                    Some(context.mistakes.first().unwrap_or(error))
                }
                Err(_) => None,
            };
            if scanner.state_failure().is_none()
                && first.is_some_and(|first| first.byte_start <= refused)
            {
                *failure = context;
                return repaired;
            }
        }
    }
    parsed.map(|result| (result, Vec::new()))
}

/// Whether the driver added or left out anything in this tree.
fn has_repairs(root: &Subtree) -> bool {
    let mut pending = vec![root];
    while let Some(tree) = pending.pop() {
        if tree.node.is_error {
            return true;
        }
        pending.extend(tree.children.iter().map(|edge| &*edge.subtree));
    }
    false
}

/// Parse and report every mistake. A scanner sees each extra and shares
/// `extras`.
#[allow(clippy::too_many_arguments)]
fn parse_repairing(
    driver: &mut Driver<'_>,
    input: &str,
    language: &'static TSLanguage,
    parse_table: Tables<'_>,
    ambiguities: Ambiguities,
    failure: &mut FailureContext,
    extras: &ExtraReader,
    scanner: Option<&mut dyn BranchExternalScanner>,
) -> Result<(StreamingGlrParseResult, Vec<GlrUnexpectedToken>), GlrError> {
    let policy = if scanner.is_some() {
        Extras::Return
    } else {
        Extras::Skip
    };
    let adjacency = Adjacency::new(language);
    let lexer = |source: &str, pos, mode, follows: bool| {
        // Trials read back and forth, so look at the text instead of keeping
        // track of the extras: a token may itself end with white space.
        let mut before = adjacency;
        let text = source.get(..pos).unwrap_or_default();
        before.restart(pos, !follows && text.ends_with(char::is_whitespace));
        let trivia = Trivia::new(before, policy);
        driver_candidate(language, source, pos, mode, trivia, |symbol, span| {
            // Recovery also reads short samples that are not in the input.
            if std::ptr::eq(source, input) && mode.external_lex_state != PROBE {
                extras.lexed(source, symbol, span)
            } else {
                Some(span.end)
            }
        })
        .map_err(|error| match error {
            CandidateError::Lex(StreamingInternalLexError::NoProgress { pos }) => {
                LexRefusal::NoToken {
                    at: pos,
                    read_to: match crate::lex::lookahead::settled(pos, source.len()) {
                        usize::MAX => pos + 1,
                        read_to => read_to,
                    },
                }
            }
            error => LexRefusal::Broken {
                at: error.checkpoint(pos),
                message: error.to_string(),
            },
        })
    };
    let parsed = driver.parse_with_recovery(input, lexer, scanner);
    failure.checkpoint = driver.input_checkpoint();
    let parsed = parsed.map_err(|stopped| {
        failure.stack_limit = driver.active_stack_limit_failure();
        failure.mistakes = stopped.mistakes;
        stopped.error
    })?;
    let extras = extras.take_skipped();
    let mut result = materialize_roots_with_extras(
        &parsed.forest,
        parsed.forest.view().roots(),
        language,
        parse_table,
        &parse_table.grammar,
        &extras,
        ambiguities,
    )?;
    result.root = extras.around(language, result.root, input.len());
    Ok((result, parsed.errors))
}

/// Parse with the driver's own limited repairs, which it does not report.
fn parse_unrepaired(
    driver: &mut Driver<'_>,
    input: &str,
    language: &'static TSLanguage,
    parse_table: Tables<'_>,
    ambiguities: Ambiguities,
    failure: &mut FailureContext,
) -> Result<StreamingGlrParseResult, GlrError> {
    if language.is_followed() {
        return parse_followed(input, language, parse_table, failure);
    }
    let extras = ExtraReader::new(language);
    let mut lex_failure_pos = None;
    let mut invalid_candidate = None;
    let external_scanner = language
        .external_scanner
        .scan
        .map(|_| make_generated_external_streaming_scanner(language).with_extras(&extras));
    // A scanner may recognize a token right after a comment, so the driver
    // has to see each extra. Only its branch scanner takes them as tokens.
    let policy = match &external_scanner {
        Some(scanner) if scanner.snapshot().is_ok() => Extras::Return,
        _ => Extras::Skip,
    };
    let follows = external_scanner
        .as_ref()
        .map(|scanner| scanner.follows_token());
    // Every lex mode reads the same position before the driver moves on, so
    // an extra found there counts for later positions only. It does not count
    // where another mode's token ends: the driver took those bytes as syntax.
    let mut adjacency = Adjacency::new(language);
    let mut later = adjacency;
    let mut position = 0;
    let mut token_ends = Vec::new();
    let mut readings = Readings::default();
    let internal_lexer = |source: &str, pos, mode: LexMode| {
        // An ordinary no-match in one mode can be superseded by another
        // candidate. Invalid ABI output cannot establish trustworthy
        // syntax, even if a different mode or scanner could proceed.
        if invalid_candidate.is_some() {
            return None;
        }
        if pos != position {
            position = pos;
            if token_ends.contains(&pos) {
                later.restart(pos, false);
            }
            token_ends.clear();
            adjacency = later;
        }
        // An extra that another stack skipped does not come before the token.
        let mut before = adjacency;
        if follows.as_ref().is_some_and(|follows| follows.get()) {
            before.restart(pos, false);
        }
        let trivia = Trivia::new(before, policy);
        if mode.external_lex_state == PROBE {
            let skipped = |_, span: std::ops::Range<usize>| Some(span.end);
            return driver_candidate(language, source, pos, mode, trivia, skipped).ok();
        }
        match driver_candidate(language, source, pos, mode, trivia, |symbol, span| {
            let start = span.start;
            let end = extras.lexed(source, symbol, span)?;
            later = adjacency;
            later.skip(
                source.as_bytes(),
                start..end,
                is_separator(language, symbol),
            );
            Some(end)
        }) {
            Ok(token) => {
                lex_failure_pos = None;
                if driver_extra(language, &token).is_none() {
                    token_ends.push(token.end as usize);
                }
                if language.is_imported() {
                    readings.note(token, mode);
                }
                Some(token)
            }
            Err(CandidateError::Lex(StreamingInternalLexError::NoProgress { pos })) => {
                lex_failure_pos = Some(pos);
                None
            }
            Err(error) => {
                invalid_candidate = Some((error.checkpoint(pos), error));
                None
            }
        }
    };

    let result =
        parse_with_optional_external_scanner(driver, input, external_scanner, internal_lexer);
    if let Some((checkpoint, error)) = invalid_candidate {
        failure.checkpoint = checkpoint;
        return Err(GlrError::Lex(error.to_string()));
    }
    failure.checkpoint = driver.input_checkpoint();
    let forest = match result {
        Ok(forest) => forest,
        Err(error) => {
            failure.stack_limit = driver.active_stack_limit_failure();
            // Cannot-lex failures from the driver now arrive structured
            // with the ACTION-row expected set for the surviving stack
            // tops; only the byte needs correcting to the lexer's exact
            // stall position (the driver position precedes skipped extras).
            if let GlrError::UnexpectedToken(unexpected) = &error
                && unexpected.found.is_none()
                && let Some(stall) = lex_failure_pos
            {
                return Err(GlrError::UnexpectedToken(Box::new(GlrUnexpectedToken {
                    byte_start: stall,
                    byte_end: stall,
                    found: None,
                    found_is_eof: stall >= input.len(),
                    expected: unexpected.expected.clone(),
                })));
            }
            return Err(error);
        }
    };

    let mut extras = extras.take_skipped();
    extras.readings = readings;
    extras.text_end = input.len();
    let mut parsed = materialize_roots_with_extras(
        &forest,
        forest.view().roots(),
        language,
        parse_table,
        &parse_table.grammar,
        &extras,
        ambiguities,
    )?;
    parsed.root = extras.around(language, parsed.root, input.len());
    Ok(parsed)
}

/// Parse with Tree-sitter's own steps, which find one tree.
fn parse_followed(
    input: &str,
    language: &'static TSLanguage,
    parse_table: Tables<'_>,
    failure: &mut FailureContext,
) -> Result<StreamingGlrParseResult, GlrError> {
    let (forest, extras) = follow_to_forest(input, language, parse_table, failure)?;
    let mut parsed = selected_tree(&forest, &extras, language, parse_table)?;
    parsed.root = extras.around(language, parsed.root, input.len());
    Ok(parsed)
}

fn follow_to_forest(
    input: &str,
    language: &'static TSLanguage,
    parse_table: Tables<'_>,
    failure: &mut FailureContext,
) -> Result<(Forest, SkippedExtras), GlrError> {
    let extras = ExtraReader::new(language).without_scans();
    let forest = tree_sitter_order::live::follow(input, language, parse_table, &extras, |tree| {
        Driver::with_tables(parse_table).forest_of(tree.forest()?)
    })
    .map_err(|(at, error)| {
        failure.checkpoint = at;
        error
    })?;
    let mut extras = extras.take_skipped();
    extras.text_end = input.len();
    Ok((forest, extras))
}

/// The one tree of a forest from [`follow_to_forest`], without the extras
/// around it.
fn selected_tree(
    forest: &Forest,
    extras: &SkippedExtras,
    language: &'static TSLanguage,
    parse_table: Tables<'_>,
) -> Result<StreamingGlrParseResult, GlrError> {
    materialize_roots_with_extras(
        forest,
        forest.view().roots(),
        language,
        parse_table,
        &parse_table.grammar,
        extras,
        Ambiguities::Skip,
    )
}

/// The driver gets an extra with parts as one token, which every state skips.
/// Only the parser of such extras uses the shift in the initial state.
fn skip_whole_extras(table: &mut ParseTable, extras: &ExtraReader) {
    let initial = table.initial_state;
    let Some(row) = table.action_table.get_mut(usize::from(initial.0)) else {
        return;
    };
    for (symbol, &column) in &table.symbol_to_index {
        if extras.opens(symbol.0)
            && let Some(cell) = row.get_mut(column)
        {
            *cell = vec![Action::Shift(initial)];
        }
    }
}

/// Select a complete alternative from an already-produced streaming
/// [`adze_glr_core::Forest`].
///
/// This is the #930 adapter seam: production routing produces a forest, then this
/// function materializes deterministic selected-tree + ambiguity facts without
/// depending on lexer/driver token commitment.
/// Supply the language and syntax table from the same build as the driver.
/// The table can be in decoded public IDs or aligned execution columns.
/// When a manually constructed forest lacks a reduction identity, competing
/// projections are rejected before attaching fields or display aliases.
pub fn materialize_streaming_forest(
    forest: &adze_glr_core::Forest,
    language: &'static TSLanguage,
    parse_table: &ParseTable,
    grammar: &Grammar,
) -> Result<StreamingGlrParseResult, GlrError> {
    materialize_roots(
        forest,
        forest.view().roots(),
        language,
        parse_table.into(),
        grammar,
        Ambiguities::Summarize,
    )
}

/// Most tree nodes that one ambiguity summary visits. A packed forest can
/// hold exponentially many trees, so a summary lists a bounded selection.
const MAX_SUMMARY_NODES: usize = 1 << 20;

// Callers supplying fixed tokens know the required physical end. Filter
// those candidates before projecting, ranking or enumerating ambiguities.
fn materialize_roots(
    forest: &adze_glr_core::Forest,
    roots: &[u32],
    language: &'static TSLanguage,
    parse_table: Tables<'_>,
    grammar: &Grammar,
    ambiguities: Ambiguities,
) -> Result<StreamingGlrParseResult, GlrError> {
    let extras = SkippedExtras::default();
    materialize_roots_with_extras(
        forest,
        roots,
        language,
        parse_table,
        grammar,
        &extras,
        ambiguities,
    )
}

/// Also place the visible extras that the lexer skipped back into the trees.
fn materialize_roots_with_extras(
    forest: &adze_glr_core::Forest,
    roots: &[u32],
    language: &'static TSLanguage,
    parse_table: Tables<'_>,
    grammar: &Grammar,
    extras: &SkippedExtras,
    ambiguities: Ambiguities,
) -> Result<StreamingGlrParseResult, GlrError> {
    let view = forest.view();
    if roots.is_empty() {
        return Err(GlrError::Parse(
            "streaming forest produced no complete parse roots".to_string(),
        ));
    }

    let mut forests = roots
        .iter()
        .map(|&root| {
            let trees = RootTrees::new(
                forest,
                root,
                language,
                parse_table,
                grammar,
                extras,
                ambiguities,
            )?;
            let best = trees.best()?.clone();
            Ok((root, best, trees))
        })
        .collect::<Result<Vec<_>, GlrError>>()?;
    // The first of several equal roots wins. List it first so a bounded
    // summary always holds the selected tree.
    forests.sort_by(|(_, left, _), (_, right, _)| left.contest(right).0);
    let mut reason = None;
    let mut trees = 0usize;
    let mut selected: Option<&Built> = None;
    for (_, best, below) in &forests {
        trees = trees.saturating_add(below.count()?);
        let against = match selected {
            Some(selected) => selected.contest(best).1,
            None => below.reason()?,
        };
        reason = closer_reason(reason, against);
        selected.get_or_insert(best);
    }
    let best = selected
        .cloned()
        .ok_or_else(|| GlrError::Parse("missing forest alternatives".into()))?;
    let root = best.tree.clone();

    let ambiguities = if trees > 1 && ambiguities != Ambiguities::Skip {
        // Count only different parses toward the limit, and bound the total
        // size of the trees visited to find them. Losing trees can be much
        // larger than the selected one. Always visit two.
        let mut visits = 0usize;
        let mut nodes = 0usize;
        // Different parses in canonical order, each with the order in which it
        // was found. They share most of their subtrees, so comparing two of
        // them is much faster than writing out what distinguishes them.
        let mut known: Vec<(usize, Arc<Subtree>, AlternativeSummary)> = Vec::new();
        'roots: for (root_id, _, trees) in &mut forests {
            let span = view.span(*root_id);
            for index in 0..trees.count()? {
                if known.len() == Driver::MAX_ACTIVE_STACKS {
                    break 'roots;
                }
                let Built { tree, stats } = trees.tree(index)?;
                visits += 1;
                nodes = nodes.saturating_add(stats.node_count);
                if visits > 2 && nodes > MAX_SUMMARY_NODES {
                    break 'roots;
                }
                let alternative = AlternativeSummary {
                    index: 0,
                    root_symbol: tree.node.symbol_id,
                    span: span.start as usize..span.end as usize,
                    dynamic_precedence: tree.dynamic_prec,
                    in_error: stats.in_error,
                    cost: stats.cost,
                    node_count: stats.node_count,
                };
                let rank = |of: &AlternativeSummary| {
                    let span = (of.span.start, of.span.end);
                    (of.dynamic_precedence, of.cost, of.in_error, span)
                };
                let place = known.binary_search_by(|(_, other, summary)| {
                    compare_subtrees(other, &tree, false)
                        .then_with(|| rank(summary).cmp(&rank(&alternative)))
                });
                if let Err(place) = place {
                    known.insert(place, (known.len(), tree, alternative));
                }
            }
        }
        let first = match ambiguities {
            Ambiguities::Around(mark) => {
                let own = |(_, tree, _): &&(_, Arc<Subtree>, _)| {
                    TreeMark::of(selection_entries(tree)) == mark
                };
                known.iter().filter(own).map(|known| known.0).min()
            }
            _ => Some(0),
        };
        if first != Some(0) {
            // Tree-sitter dropped the tree that is best here on the way.
            reason = Some(SelectionReason::TreeSitterOrder);
        }
        let selected = known.iter().position(|known| Some(known.0) == first);
        let alternatives = known.into_iter().enumerate();
        let alternatives: Vec<_> = alternatives
            .map(|(index, (_, _, alternative))| AlternativeSummary {
                index,
                ..alternative
            })
            .collect();
        let spans = || roots.iter().map(|&root| view.span(root));
        let start = spans().map(|span| span.start).min().unwrap_or(0) as usize;
        let end = spans().map(|span| span.end).max().unwrap_or(0) as usize;
        // Distinct derivations can still describe the same parse; that is
        // not an ambiguity worth reporting.
        (alternatives.len() > 1).then_some(AmbiguitySummary {
            span: start..end,
            alternatives,
            selected,
            selection_reason: reason.unwrap_or(SelectionReason::ErrorCost),
        })
    } else {
        None
    };

    if root.node.is_error {
        return Err(GlrError::Parse(
            "streaming forest selected an error-only root without a complete parse".to_string(),
        ));
    }

    Ok(StreamingGlrParseResult { root, ambiguities })
}

/// Materialize an [`crate::document::AdzeDocument`] from a streaming forest (#930).
///
/// Callable independently of production parser routing: callers supply an already
/// produced forest plus language metadata.
pub fn materialize_streaming_forest_document(
    source: &str,
    forest: &adze_glr_core::Forest,
    language: &'static TSLanguage,
    grammar_name: &str,
    grammar: &Grammar,
    parse_table: &ParseTable,
) -> Result<crate::document::AdzeDocument, GlrError> {
    let parsed = materialize_streaming_forest(forest, language, parse_table, grammar)?;
    Ok(crate::__private::adze_document_from_streaming_parse(
        source,
        parsed,
        language,
        grammar_name,
        grammar,
        parse_table,
    ))
}

/// Evaluate one speculative external-scanner candidate with branch isolation (#931).
///
/// The streaming driver invokes its external-scanner closure once per distinct
/// lex mode at each position, so sibling GLR branches would otherwise observe
/// each other's mutations through the one shared wrapper instance. Snapshot
/// before the call and restore after, so every speculative evaluation starts
/// from the same pre-evaluation state. Fail closed: when the pre-evaluation
/// state cannot be rolled back, surface no token rather than an un-isolated one.
///
/// Scanners without serializable state (`snapshot` unsupported) keep the legacy
/// direct-call behavior bit-for-bit: isolation is impossible there, and the
/// Experimental boundary (#931 Option A) still applies.
fn scan_candidate_isolated(
    scanner: &mut GeneratedExternalStreamingScanner<'_>,
    input: &str,
    pos: usize,
    valid: &[bool],
    mode: LexMode,
) -> Option<adze_glr_core::ts_lexer::NextToken> {
    let baseline = match scanner.snapshot() {
        Ok(saved) => saved,
        Err(_) => return scanner.scan_next(input, pos, valid, mode).ok().flatten(),
    };
    let token = scanner.scan_next(input, pos, valid, mode).ok().flatten();
    if scanner.restore(&baseline).is_err() {
        return None;
    }
    token
}

fn parse_with_optional_external_scanner<L>(
    driver: &mut Driver<'_>,
    input: &str,
    external_scanner: Option<GeneratedExternalStreamingScanner<'_>>,
    internal_lexer: L,
) -> Result<adze_glr_core::Forest, GlrError>
where
    L: FnMut(&str, usize, LexMode) -> Option<adze_glr_core::ts_lexer::NextToken>,
{
    if let Some(mut external_scanner) = external_scanner {
        // Clean-state capture (#931): snapshot once at creation so a failed
        // parse can reset before surfacing the error. `None` (no hooks to
        // save the state) skips the reset; the per-candidate fallback
        // already preserves legacy behavior.
        let clean_snapshot = match external_scanner.snapshot() {
            Ok(state) => Some(state),
            // The hooks exist, so sharing one state would hide the problem.
            Err(error @ StreamingExternalScanError::SnapshotTooLarge { .. }) => {
                return Err(GlrError::Lex(error.to_string()));
            }
            Err(_) => None,
        };
        let outcome = if clean_snapshot.is_some() {
            // Per-branch threading (#931): driver clones snapshot on fork
            // and commits post-scan state only to shifting branches.
            driver.parse_streaming_with_branch_scanner(
                input,
                internal_lexer,
                Some(&mut external_scanner),
            )
        } else {
            let external_lexer = |scan_input: &str,
                                  pos: usize,
                                  valid: &[bool],
                                  mode: LexMode|
             -> Option<adze_glr_core::ts_lexer::NextToken> {
                scan_candidate_isolated(&mut external_scanner, scan_input, pos, valid, mode)
            };
            driver.parse_streaming(input, internal_lexer, Some(external_lexer))
        };
        if outcome.is_err()
            && let Some(clean) = clean_snapshot.as_deref()
        {
            // A failed parse must not leak speculative scanner mutations:
            // roll back to clean state even though this wrapper drops here,
            // enforcing the contract at the seam for any future reuse.
            let _ = external_scanner.restore(clean);
        }
        // A refused token otherwise looks like a syntax error.
        if let Some(error) = external_scanner.state_failure() {
            return Err(GlrError::Lex(error.to_string()));
        }
        return outcome;
    }

    driver.parse_streaming(
        input,
        internal_lexer,
        None::<fn(&str, usize, &[bool], LexMode) -> Option<adze_glr_core::ts_lexer::NextToken>>,
    )
}

fn fields_for_production(
    language: &'static TSLanguage,
    parse_table: &ParseTable,
    rule_id: usize,
) -> Vec<(u16, usize)> {
    let mut fields = decode_rule_fields(language, rule_id)
        .into_iter()
        .map(|(field_id, position)| (field_id.0, position))
        .collect::<Vec<_>>();
    // An explicit ABI row is authoritative even when it is empty.
    if fields.is_empty()
        && (language.rules.is_null() || language.field_map_slices.is_null())
        && let Ok(id) = u16::try_from(rule_id)
    {
        let rule = adze_ir::RuleId(id);
        for ((mapped_rule, child_index), field_id) in &parse_table.field_map {
            if *mapped_rule == rule {
                fields.push((*field_id, *child_index as usize));
            }
        }
    }
    fields
}

fn project_failure(
    input: &str,
    error: GlrError,
    language: &'static TSLanguage,
    parse_table: Tables<'_>,
    failure: FailureContext,
) -> StreamingFailure {
    use crate::errors::{ParseError, ParseErrorReason};
    let bounded = |byte: usize| input.floor_char_boundary(byte.min(input.len()));
    if let Some((byte, limit)) = failure.stack_limit {
        return StreamingFailure {
            error: ParseError::glr_stack_limit(bounded(byte), limit),
            found: None,
        };
    }
    // No trustworthy input token exists for a bad table, reduction
    // invariant or materialization error. Never infer one from its text.
    let runtime_failure = |message| {
        let byte = bounded(failure.checkpoint);
        StreamingFailure {
            error: ParseError {
                reason: ParseErrorReason::GlrRuntimeFailure(message),
                start: byte,
                end: byte,
                expected: Vec::new(),
            },
            found: None,
        }
    };
    let GlrError::UnexpectedToken(unexpected) = error else {
        return runtime_failure(error.to_string());
    };
    let start = unexpected.byte_start;
    let mut end = unexpected.byte_end;
    let eof = unexpected.found_is_eof;
    if input.get(start..end).is_none()
        || (eof && start != input.len())
        || unexpected
            .found
            .is_some_and(|id| (id.0 == language.eof_symbol) != eof)
    {
        return runtime_failure(format!(
            "invalid unexpected-token facts at bytes {start}..{end}"
        ));
    }
    let mut expected = glr_expected_token_names(language, &unexpected.expected);
    if expected.is_empty() && start == 0 {
        // Native initial-state metadata is available only at the first
        // byte. Do not ask a second engine to reproduce this error.
        expected = crate::__private::initial_state_expected_names(language, parse_table);
    }
    let (reason, found) = if eof {
        (ParseErrorReason::UnexpectedEof, "end of input".to_owned())
    } else {
        if unexpected.found.is_none() && !(failure.repaired && end > start) {
            // An unlexable scalar has no terminal ID. The driver provides
            // the exact stall byte, including any skipped grammar extras.
            // Take the whole token or run of unreadable text from there.
            end = crate::pure_parser::unusable_token_end(language, input, start);
        }
        // Quote the source. A token name such as `identifier` does not say
        // which one the reader wrote.
        let Some(found) = input
            .get(start..end)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
        else {
            return runtime_failure("missing token at a non-EOF checkpoint".into());
        };
        let message =
            crate::diagnostic_format::unexpected_token_message(found.clone(), expected.clone());
        (ParseErrorReason::UnexpectedToken(message), found)
    };
    StreamingFailure {
        error: ParseError {
            reason,
            start,
            end,
            expected,
        },
        found: Some(found),
    }
}
/// Sorted, deduplicated diagnostic names for structured GLR expected
/// terminals, mirroring the LR expected-name contract.
fn glr_expected_token_names(language: &'static TSLanguage, expected: &[SymbolId]) -> Vec<String> {
    let mut names: Vec<String> = expected
        .iter()
        .map(|symbol| glr_symbol_name(language, *symbol))
        // A NUL token has no name to show.
        .filter(|name| !name.is_empty())
        .collect();
    names.sort();
    names.dedup();
    names
}

fn glr_symbol_name(language: &'static TSLanguage, symbol: SymbolId) -> String {
    if symbol.0 == language.eof_symbol {
        return crate::__private::END_OF_INPUT.to_owned();
    }
    if (symbol.0 as usize) >= language.symbol_count as usize || language.symbol_names.is_null() {
        return format!("symbol {}", symbol.0);
    }

    // SAFETY: the symbol index is bounds-checked against `symbol_count`,
    // and generated language metadata points to static name arrays.
    let symbol_ptr = unsafe { *language.symbol_names.add(symbol.0 as usize) };
    if symbol_ptr.is_null() {
        return format!("symbol {}", symbol.0);
    }

    let raw_name = unsafe {
        std::ffi::CStr::from_ptr(symbol_ptr as *const std::os::raw::c_char)
            .to_string_lossy()
            .to_string()
    };
    crate::diagnostic_format::diagnostic_symbol_name(raw_name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_glr_core::ParseRule;
    use adze_ir::{ProductionId, Rule, Symbol};

    #[test]
    fn failure_projection_validates_utf8_bounds_and_never_parses_driver_text() {
        use crate::errors::ParseErrorReason;
        let lang = crate::pure_parser::work_budget_tests::eof_unwind_language();
        let table = crate::decoder::decode_parse_table(lang);
        let project = |error| {
            project_failure(
                "a🦀",
                error,
                lang,
                (&table).into(),
                FailureContext {
                    checkpoint: 1,
                    stack_limit: None,
                    ..FailureContext::default()
                },
            )
        };
        let unexpected = |start, end, eof| {
            GlrError::UnexpectedToken(Box::new(GlrUnexpectedToken {
                byte_start: start,
                byte_end: end,
                found_is_eof: eof,
                found: None,
                expected: vec![SymbolId(1)],
            }))
        };

        let stall = project(unexpected(1, 1, false));
        assert_eq!(stall.found.as_deref(), Some("🦀"));
        assert_eq!(stall.error.byte_span(), 1..5);
        assert_eq!(stall.error.expected, ["a"]);
        // A repair has already named the text, so nothing reads it again.
        let repaired = FailureContext {
            repaired: true,
            ..FailureContext::default()
        };
        let repaired = project_failure(
            "a🦀",
            unexpected(0, 5, false),
            lang,
            (&table).into(),
            repaired,
        );
        assert_eq!(repaired.found.as_deref(), Some("a🦀"));
        let eof = project(unexpected(5, 5, true));
        assert_eq!(eof.error.byte_span(), 5..5);
        assert!(matches!(eof.error.reason, ParseErrorReason::UnexpectedEof));

        for failure in [
            unexpected(2, 2, false),
            unexpected(1, 4, false),
            unexpected(5, 1, false),
            unexpected(5, 6, false),
            unexpected(usize::MAX, usize::MAX, true),
            unexpected(1, 1, true),
            unexpected(5, 5, false),
            GlrError::Parse("cannot lex at byte 4".into()),
            GlrError::Lex("driver refused token at byte 999".into()),
            GlrError::Other("forest unavailable".into()),
        ] {
            let projected = project(failure);
            assert!(matches!(
                projected.error.reason,
                ParseErrorReason::GlrRuntimeFailure(_)
            ));
            assert_eq!(projected.error.byte_span(), 1..1);
            assert_eq!(projected.found, None);
            assert!(projected.error.expected.is_empty());
        }
    }

    #[test]
    fn token_text_is_not_the_failure_transport() {
        use crate::errors::ParseErrorReason;
        let mut raw = *crate::pure_parser::work_budget_tests::eof_unwind_language();
        let names = [
            c"end".as_ptr().cast::<u8>(),
            c"foo; expected bar".as_ptr().cast(),
            c"sequence".as_ptr().cast(),
        ];
        assert_eq!(raw.symbol_count as usize, names.len());
        raw.symbol_names = Box::leak(Box::new(names)).as_ptr();
        let lang = Box::leak(Box::new(raw));
        let table = crate::decoder::decode_parse_table(lang);
        let failure = project_failure(
            "baz; expected qux",
            GlrError::UnexpectedToken(Box::new(GlrUnexpectedToken {
                byte_start: 0,
                byte_end: 17,
                found: Some(SymbolId(1)),
                found_is_eof: false,
                expected: vec![SymbolId(0)],
            })),
            lang,
            (&table).into(),
            FailureContext::default(),
        );
        assert!(matches!(
            failure.error.reason,
            ParseErrorReason::UnexpectedToken(_)
        ));
        assert_eq!(failure.found.as_deref(), Some("baz; expected qux"));
        assert_eq!(failure.error.expected, ["end of input"]);
        assert_eq!(failure.error.byte_span(), 0..17);
    }

    /// Grammar where two `A` alternatives share one production slot (#1060):
    /// RuleId(0): S -> A (prod 5); RuleId(1): A -> a (prod 0);
    /// RuleId(2): A -> b (prod 0). Parse-table rules are dense in RuleId order.
    fn shared_production_fixture() -> (ParseTable, Grammar) {
        let s = SymbolId(10);
        let a = SymbolId(11);
        let t_a = SymbolId(1);
        let t_b = SymbolId(2);
        let mut grammar = Grammar::new("shared_prod".to_string());
        grammar.add_rule(Rule {
            lhs: s,
            rhs: vec![Symbol::NonTerminal(a)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(5),
        });
        grammar.add_rule(Rule {
            lhs: a,
            rhs: vec![Symbol::Terminal(t_a)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });
        grammar.add_rule(Rule {
            lhs: a,
            rhs: vec![Symbol::Terminal(t_b)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });
        let parse_table = ParseTable {
            rules: vec![
                ParseRule { lhs: s, rhs_len: 1 },
                ParseRule { lhs: a, rhs_len: 1 },
                ParseRule { lhs: a, rhs_len: 1 },
            ],
            ..Default::default()
        };
        (parse_table, grammar)
    }

    #[test]
    fn test_detached_rule_cannot_wrap_to_metadata_slot_zero() {
        let (mut table, grammar) = shared_production_fixture();
        let other = ParseRule {
            lhs: SymbolId(77),
            rhs_len: 1,
        };
        table.rules = vec![other; usize::from(u16::MAX) + 1];
        let target = SymbolId(11);
        table.rules.push(ParseRule {
            lhs: target,
            rhs_len: 1,
        });
        assert_eq!(
            match_rule_id(&table, &grammar, target, [SymbolId(1)].into_iter()),
            None
        );
    }

    #[test]
    fn test_detached_rules_do_not_pick_the_first_shape_or_first_duplicate() {
        let (mut table, mut grammar) = shared_production_fixture();
        let a = SymbolId(11);
        assert_eq!(
            match_rule_id(&table, &grammar, a, [SymbolId(88)].into_iter()),
            None
        );
        let twin = grammar.rules[&a][0].clone();
        grammar.add_rule(twin);
        table.rules.push(ParseRule { lhs: a, rhs_len: 1 });
        assert_eq!(
            match_rule_id(&table, &grammar, a, [SymbolId(1)].into_iter()),
            None
        );
        table.rules.extend([
            ParseRule { lhs: a, rhs_len: 0 },
            ParseRule { lhs: a, rhs_len: 0 },
        ]);
        assert_eq!(match_rule_id(&table, &grammar, a, [].into_iter()), None);
    }

    #[test]
    fn test_shared_production_rules_resolve_by_rule_identity() {
        let (table, grammar) = shared_production_fixture();
        // `A -> a` is RuleId(1) even though its production slot is 0.
        assert_eq!(
            match_rule_id(&table, &grammar, SymbolId(11), [SymbolId(1)].into_iter()),
            Some(1)
        );
        // `A -> b` is RuleId(2); first-match production lookup mis-resolves to 1.
        assert_eq!(
            match_rule_id(&table, &grammar, SymbolId(11), [SymbolId(2)].into_iter()),
            Some(2)
        );
        assert_eq!(
            match_rule_id(&table, &grammar, SymbolId(10), [SymbolId(11)].into_iter()),
            Some(0)
        );
    }

    /// Branch-isolation proof for the streaming scanner seam (#931). A
    /// counter-mutating stub scanner makes cross-branch leakage observable.
    mod branch_isolation_tests {
        use super::super::scan_candidate_isolated;
        use crate::glr_streaming_external_scanner::GeneratedExternalStreamingScanner;
        use crate::lex::TsLexer;
        use crate::pure_parser::{ExternalScanner, TSLanguage, TSParseAction, TSRule};
        use adze_glr_core::LexMode;
        use core::ptr;

        fn mode() -> LexMode {
            LexMode {
                lex_state: 0,
                external_lex_state: 0b001,
            }
        }

        unsafe extern "C" fn stub_scan_fn(
            _scanner: *mut core::ffi::c_void,
            lexer: *mut core::ffi::c_void,
            valid_symbols: *const bool,
        ) -> bool {
            if lexer.is_null() || valid_symbols.is_null() {
                return false;
            }
            let lexer = lexer as *mut TsLexer;
            if unsafe { *valid_symbols.add(1) } {
                let first = unsafe { ((*lexer).lookahead)(lexer) };
                if first == b'x' as u32 {
                    unsafe {
                        ((*lexer).advance)(lexer, false);
                        (*lexer).result_symbol = 1;
                        ((*lexer).mark_end)(lexer);
                    }
                    return true;
                }
            }
            false
        }

        unsafe extern "C" fn stateful_create() -> *mut core::ffi::c_void {
            Box::into_raw(Box::new(0u32)) as *mut core::ffi::c_void
        }

        unsafe extern "C" fn stateful_destroy(scanner: *mut core::ffi::c_void) {
            if !scanner.is_null() {
                unsafe {
                    let _ = Box::from_raw(scanner as *mut u32);
                }
            }
        }

        unsafe extern "C" fn stateful_scan_fn(
            scanner: *mut core::ffi::c_void,
            lexer: *mut core::ffi::c_void,
            valid_symbols: *const bool,
        ) -> bool {
            if scanner.is_null() {
                return false;
            }
            unsafe {
                let counter = &mut *(scanner as *mut u32);
                *counter = counter.wrapping_add(1);
            }
            unsafe { stub_scan_fn(scanner, lexer, valid_symbols) }
        }

        unsafe extern "C" fn stateful_serialize(
            scanner: *mut core::ffi::c_void,
            buffer: *mut u8,
        ) -> u32 {
            if scanner.is_null() || buffer.is_null() {
                return 0;
            }
            unsafe {
                let bytes = (*(scanner as *const u32)).to_le_bytes();
                ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, bytes.len());
                bytes.len() as u32
            }
        }

        unsafe extern "C" fn stateful_deserialize(
            scanner: *mut core::ffi::c_void,
            buffer: *const u8,
            length: u32,
        ) {
            if scanner.is_null() || buffer.is_null() || length < 4 {
                return;
            }
            unsafe {
                let mut bytes = [0u8; 4];
                ptr::copy_nonoverlapping(buffer, bytes.as_mut_ptr(), 4);
                *(scanner as *mut u32) = u32::from_le_bytes(bytes);
            }
        }

        fn stub_language(
            scan: Option<
                unsafe extern "C" fn(
                    *mut core::ffi::c_void,
                    *mut core::ffi::c_void,
                    *const bool,
                ) -> bool,
            >,
        ) -> TSLanguage {
            static SYMBOL_MAP: [u16; 2] = [0, 42];
            TSLanguage {
                version: 15,
                symbol_count: 8,
                alias_count: 0,
                token_count: 4,
                external_token_count: 1,
                state_count: 1,
                large_state_count: 0,
                production_id_count: 0,
                field_count: 0,
                max_alias_sequence_length: 0,
                production_id_map: ptr::null(),
                parse_table: ptr::null(),
                small_parse_table: ptr::null(),
                small_parse_table_map: ptr::null(),
                parse_actions: ptr::null::<TSParseAction>(),
                symbol_names: ptr::null(),
                field_names: ptr::null(),
                field_map_slices: ptr::null(),
                field_map_entries: ptr::null(),
                symbol_metadata: ptr::null(),
                public_symbol_map: ptr::null(),
                alias_map: ptr::null(),
                alias_sequences: ptr::null(),
                lex_modes: ptr::null(),
                lex_fn: None,
                keyword_lex_fn: None,
                keyword_capture_token: 0,
                external_scanner: ExternalScanner {
                    states: ptr::null(),
                    symbol_map: SYMBOL_MAP.as_ptr(),
                    create: None,
                    destroy: None,
                    scan,
                    serialize: None,
                    deserialize: None,
                },
                primary_state_ids: ptr::null(),
                production_lhs_index: ptr::null(),
                production_count: 0,
                eof_symbol: 0,
                rules: ptr::null::<TSRule>(),
                rule_count: 0,
            }
        }

        fn stateful_language() -> TSLanguage {
            let mut language = stub_language(Some(stateful_scan_fn));
            language.external_scanner.create = Some(stateful_create);
            language.external_scanner.destroy = Some(stateful_destroy);
            language.external_scanner.serialize = Some(stateful_serialize);
            language.external_scanner.deserialize = Some(stateful_deserialize);
            language
        }

        fn counter_of(scanner: &GeneratedExternalStreamingScanner) -> u32 {
            let bytes = scanner.snapshot().expect("counter read needs hooks");
            u32::from_le_bytes(
                bytes[..4]
                    .try_into()
                    .expect("fixture serializes exactly one u32"),
            )
        }

        #[test]
        fn test_sibling_speculative_evals_do_not_observe_mutations() {
            // Two speculative evaluations of the same position (sibling GLR
            // branches): the second must not see the first one's mutation.
            let language = stateful_language();
            let mut scanner = GeneratedExternalStreamingScanner::new(&language);
            let clean = scanner.snapshot().expect("fixture must snapshot");
            for _ in 0..2 {
                let token = scan_candidate_isolated(&mut scanner, "x", 0, &[true], mode())
                    .expect("isolated candidate must lex");
                assert_eq!((token.kind, token.start, token.end), (42, 0, 1));
                assert_eq!(
                    counter_of(&scanner),
                    0,
                    "sibling branch must not observe speculative mutation"
                );
            }
            assert_eq!(scanner.snapshot().unwrap(), clean);
        }

        #[test]
        fn test_failure_path_resets_to_clean_state() {
            // Mirrors the parse-error reset in `parse_with_optional_external_scanner`:
            // clean snapshot, speculative mutation, failure, restore(clean).
            let language = stateful_language();
            let mut scanner = GeneratedExternalStreamingScanner::new(&language);
            let clean = scanner.snapshot().expect("fixture must snapshot");
            scanner
                .scan_at("x", 0, &[true], mode())
                .expect("branch scan must succeed")
                .expect("token expected");
            assert_eq!(counter_of(&scanner), 1);
            scanner.restore(&clean).expect("failure reset must succeed");
            assert_eq!(
                counter_of(&scanner),
                0,
                "failed parse must restart from clean scanner state"
            );
        }

        #[test]
        fn test_hookless_stateless_scanner_isolation_is_noop() {
            // No hooks, no instance: empty-state convention, legacy tokens
            // unchanged through the isolation wrapper.
            let language = stub_language(Some(stub_scan_fn));
            let mut scanner = GeneratedExternalStreamingScanner::new(&language);
            for _ in 0..2 {
                let token = scan_candidate_isolated(&mut scanner, "x", 0, &[true], mode())
                    .expect("stateless candidate must lex");
                assert_eq!((token.kind, token.start, token.end), (42, 0, 1));
            }
            assert_eq!(scanner.snapshot(), Ok(Vec::new()));
        }

        #[test]
        fn test_unserializable_scanner_keeps_legacy_direct_call() {
            // Allocated state without serialize/deserialize hooks: snapshot is
            // unsupported, so the helper preserves legacy direct-call behavior
            // (documented #931 boundary: no isolation possible, Experimental).
            let mut language = stateful_language();
            language.external_scanner.serialize = None;
            language.external_scanner.deserialize = None;
            let mut scanner = GeneratedExternalStreamingScanner::new(&language);
            let token = scan_candidate_isolated(&mut scanner, "x", 0, &[true], mode())
                .expect("legacy fallback must still lex");
            assert_eq!((token.kind, token.start, token.end), (42, 0, 1));
            assert!(
                scanner.snapshot().is_err(),
                "unserializable state cannot be isolated; legacy path performs no rollback"
            );
        }
    }
}
