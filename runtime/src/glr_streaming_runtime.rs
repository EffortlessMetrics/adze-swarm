//! Run conflicted grammars on the core driver. Generated lexers stream
//! per stack. Synthetic languages without a lexer supply fixed tokens.

#![cfg(all(feature = "glr", feature = "pure-rust"))]

use crate::decoder::decode_rule_fields;
use crate::glr_parser::{
    AlternativeSummary, AmbiguitySummary, SelectionReason, canonicalize_alternatives,
    subtree_selection_key,
};
use crate::glr_streaming_internal_lexer::{
    CandidateError, StreamingInternalLexError, driver_candidate,
};
use crate::glr_streaming_lex_contract::{
    fixed_mode_bridge_uses_only_state_zero_lex_mode,
    grammar_requires_stack_aware_streaming_lex_contract,
};
use crate::lex::native_callback::Adjacency;
use crate::pure_parser::TSLanguage;
use crate::subtree::{ChildEdge, EdgeAlias, FIELD_NONE, Subtree, SubtreeNode};
use adze_glr_core::parse_forest::ERROR_SYMBOL;
use adze_glr_core::{
    Driver, Forest, LexMode, ParseTable, build_lex_modes_from_usable_lookahead,
    driver::{GlrError, GlrUnexpectedToken},
};
use adze_ir::{Grammar, SymbolId};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

mod extras;
mod fixed_tokens;
mod forest_symbols;
use extras::SkippedExtras;
pub(crate) use forest_symbols::forest_rule_id;
#[cfg(test)]
pub(crate) use forest_symbols::match_rule_id;
use forest_symbols::root_uses_table_symbols;

#[cfg(feature = "external_scanners")]
use crate::glr_streaming_external_scanner::{
    GeneratedExternalStreamingScanner, make_generated_external_streaming_scanner,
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
    parse_table: ParseTable,
    grammar: &Grammar,
) -> Result<StreamingGlrParseResult, GlrError> {
    parse_streaming_inner(
        input,
        language,
        parse_table,
        grammar,
        &mut FailureContext::default(),
    )
}

#[derive(Default)]
struct FailureContext {
    checkpoint: usize,
    stack_limit: Option<(usize, usize)>,
}

/// Keep the found token separate from its rendering. The public error's
/// reason may contain arbitrary user token text, including punctuation
/// that is also used to introduce the expected-token list.
#[derive(Debug)]
pub(crate) struct StreamingFailure {
    pub(crate) error: crate::errors::ParseError,
    pub(crate) found: Option<String>,
}

/// Project the selected driver result once for both generated entry points.
/// Public driver callers still receive GlrError. Capture progress and
/// capacity before dropping the driver.
pub(crate) fn parse_dispatched_glr(
    input: &str,
    language: &'static TSLanguage,
    parse_table: &ParseTable,
    grammar: &Grammar,
    dispatch: crate::__private::EngineDispatch,
) -> Result<StreamingGlrParseResult, StreamingFailure> {
    use crate::__private::EngineDispatch;
    let mut failure = FailureContext::default();
    match dispatch {
        EngineDispatch::StreamingGlr => {
            parse_streaming_inner(input, language, parse_table.clone(), grammar, &mut failure)
        }
        EngineDispatch::LegacyGlrWithoutLexFn if language.lex_fn.is_none() => {
            fixed_tokens::parse(input, language, parse_table.clone(), grammar, &mut failure)
        }
        _ => {
            return Err(StreamingFailure {
                error: crate::errors::ParseError {
                    reason: crate::errors::ParseErrorReason::UnsupportedConflictedTable,
                    start: 0,
                    end: 0,
                    expected: vec![],
                },
                found: None,
            });
        }
    }
    .map_err(|error| project_failure(input, error, language, parse_table, failure))
}

fn parse_streaming_inner(
    input: &str,
    language: &'static TSLanguage,
    parse_table: ParseTable,
    grammar: &Grammar,
    failure: &mut FailureContext,
) -> Result<StreamingGlrParseResult, GlrError> {
    if language.lex_fn.is_none() {
        return Err(GlrError::Lex(
            "generated language is missing lex_fn for streaming driver".to_string(),
        ));
    }

    record_route(TrueGlrParseRoute::StreamingDriver);
    let mut parse_table = parse_table;
    parse_table.grammar = grammar.clone();
    let parse_table = prepare_streaming_parse_table(language, parse_table);
    let mut driver = Driver::new(&parse_table);
    let mut lex_failure_pos = None;
    let mut invalid_candidate = None;
    let mut extras = SkippedExtras::default();
    let adjacency = Adjacency::new(language);
    let internal_lexer = |source: &str, pos, mode| {
        // An ordinary no-match in one mode can be superseded by another
        // candidate. Invalid ABI output cannot establish trustworthy
        // syntax, even if a different mode or scanner could proceed.
        if invalid_candidate.is_some() {
            return None;
        }
        match driver_candidate(language, source, pos, mode, adjacency, |symbol, span| {
            extras.record(language, symbol, span)
        }) {
            Ok(token) => {
                lex_failure_pos = None;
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

    #[cfg(all(feature = "runtime-e2e", feature = "pure-rust"))]
    crate::__private::engine_observation::record(
        crate::__private::engine_observation::Event::StreamingInput,
    );
    let result = parse_with_optional_external_scanner(&mut driver, input, language, internal_lexer);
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

    let mut parsed = materialize_roots(
        &forest,
        forest.view().roots(),
        language,
        &parse_table,
        &parse_table.grammar,
        &extras,
    )?;
    parsed.root = extras.around(parsed.root, input.len());
    Ok(parsed)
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
        parse_table,
        grammar,
        &SkippedExtras::default(),
    )
}

// Callers supplying fixed tokens know the required physical end. Filter
// those candidates before projecting, ranking or enumerating ambiguities.
fn materialize_roots(
    forest: &adze_glr_core::Forest,
    roots: &[u32],
    language: &'static TSLanguage,
    parse_table: &ParseTable,
    grammar: &Grammar,
    extras: &SkippedExtras,
) -> Result<StreamingGlrParseResult, GlrError> {
    let view = forest.view();
    if roots.is_empty() {
        return Err(GlrError::Parse(
            "streaming forest produced no complete parse roots".to_string(),
        ));
    }

    let mut alternatives = Vec::with_capacity(roots.len());
    let mut subtrees = Vec::with_capacity(roots.len());
    for (index, &root_id) in roots.iter().enumerate() {
        let (subtree, recovery) =
            forest_view_to_subtree(forest, root_id, language, parse_table, grammar, extras)?;
        let span = view.span(root_id);
        alternatives.push(AlternativeSummary {
            index,
            root_symbol: subtree.node.symbol_id,
            span: span.start as usize..span.end as usize,
            dynamic_precedence: subtree.dynamic_prec,
            in_error: recovery.in_error,
            cost: recovery.cost,
            node_count: recovery.node_count,
        });
        subtrees.push(subtree);
    }

    let (selected_index, ambiguities) = if roots.len() > 1 {
        let mut span_start = usize::MAX;
        let mut span_end = 0usize;
        for alt in &alternatives {
            span_start = span_start.min(alt.span.start);
            span_end = span_end.max(alt.span.end);
        }
        let structural_keys: Vec<_> = subtrees
            .iter()
            .map(|tree| subtree_selection_key(tree))
            .collect();
        // Prefer a complete root, then the cleanest parse and highest
        // signed score. A display alias breaks only a structural tie.
        let candidates = alternatives.iter().zip(&subtrees).zip(&structural_keys);
        let ((best, _), best_key) = candidates
            .clone()
            .min_by_key(|((alt, tree), key)| {
                (
                    tree.node.is_error,
                    alt.in_error,
                    alt.cost,
                    std::cmp::Reverse(alt.dynamic_precedence),
                    *key,
                )
            })
            .ok_or_else(|| GlrError::Parse("missing forest alternatives".into()))?;
        let selected_index = best.index;
        let mut selection_reason = SelectionReason::ErrorCost;
        for ((other, tree), key) in candidates {
            if tree.node.is_error || (other.in_error, other.cost) != (best.in_error, best.cost) {
                continue;
            }
            if other.dynamic_precedence != best.dynamic_precedence {
                selection_reason = SelectionReason::DynamicPrecedence;
            } else if key != best_key {
                selection_reason = SelectionReason::StableStructuralTieBreak;
                break;
            }
        }
        let (alternatives, selected) =
            canonicalize_alternatives(alternatives, structural_keys, Some(selected_index));
        // Distinct roots can still describe the same parse; that is not an
        // ambiguity worth reporting.
        let summary = (alternatives.len() > 1).then_some(AmbiguitySummary {
            span: span_start..span_end,
            alternatives,
            selected,
            selection_reason,
        });
        (selected_index, summary)
    } else {
        (0, None)
    };

    let root = subtrees.into_iter().nth(selected_index).ok_or_else(|| {
        GlrError::Parse(format!(
            "streaming forest selected index {selected_index} is out of range for {} roots",
            roots.len()
        ))
    })?;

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
#[cfg(feature = "external_scanners")]
fn scan_candidate_isolated(
    scanner: &mut GeneratedExternalStreamingScanner<'_>,
    input: &str,
    pos: usize,
    valid: &[bool],
    mode: LexMode,
) -> Option<adze_glr_core::ts_lexer::NextToken> {
    let baseline = match scanner.snapshot() {
        Ok(saved) => saved,
        Err(_) => return scanner.scan_at(input, pos, valid, mode).ok().flatten(),
    };
    let token = scanner.scan_at(input, pos, valid, mode).ok().flatten();
    if scanner.restore(&baseline).is_err() {
        return None;
    }
    token
}

fn parse_with_optional_external_scanner<L>(
    driver: &mut Driver<'_>,
    input: &str,
    #[cfg_attr(
        not(feature = "external_scanners"),
        expect(
            unused_variables,
            reason = "policy:pr4-external-gate: language only needed when external_scanners is enabled"
        )
    )]
    language: &'static TSLanguage,
    internal_lexer: L,
) -> Result<adze_glr_core::Forest, GlrError>
where
    L: FnMut(&str, usize, LexMode) -> Option<adze_glr_core::ts_lexer::NextToken>,
{
    #[cfg(feature = "external_scanners")]
    {
        if language.external_scanner.scan.is_some() {
            let mut external_scanner = make_generated_external_streaming_scanner(language);
            // Clean-state capture (#931): snapshot once at creation so a failed
            // parse can reset before surfacing the error. `None`
            // (unserializable state) skips the reset; the per-candidate
            // fallback already preserves legacy behavior.
            let clean_snapshot = external_scanner.snapshot().ok();
            let outcome = if clean_snapshot.is_some() {
                // Per-branch threading (#931): driver clones snapshot on fork
                // and commits post-scan state only to shifting branches.
                driver.parse_streaming_with_branch_scanner(
                    input,
                    internal_lexer,
                    Some(&mut external_scanner),
                )
            } else {
                let external_lexer =
                    |scan_input: &str,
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
            return outcome;
        }
    }

    driver.parse_streaming(
        input,
        internal_lexer,
        None::<fn(&str, usize, &[bool], LexMode) -> Option<adze_glr_core::ts_lexer::NextToken>>,
    )
}

#[derive(Default)]
struct ForestStats {
    in_error: bool,
    cost: usize,
    node_count: usize,
}

fn forest_view_to_subtree(
    forest: &Forest,
    node_id: u32,
    language: &'static TSLanguage,
    parse_table: &ParseTable,
    grammar: &Grammar,
    extras: &SkippedExtras,
) -> Result<(Arc<Subtree>, ForestStats), GlrError> {
    #[derive(Clone, Copy)]
    struct PendingNode {
        id: u32,
        expanded: bool,
    }

    let view = forest.view();
    let root = SymbolId(view.kind(node_id) as u16);
    let skipped = |id| view.kind(id) == u32::from(ERROR_SYMBOL.0) || view.error_meta(id).is_error;
    let recorded = forest.symbol_column(root).is_some();
    let table_symbols = !recorded
        && root_uses_table_symbols(
            language,
            parse_table,
            root,
            view.best_children(node_id)
                .iter()
                .filter(|&&id| !skipped(id))
                .count(),
        );
    let mut pending = vec![PendingNode {
        id: node_id,
        expanded: false,
    }];
    let mut built: Vec<Arc<Subtree>> = Vec::new();
    let mut stats = ForestStats::default();

    while let Some(node) = pending.pop() {
        if !node.expanded {
            pending.push(PendingNode {
                id: node.id,
                expanded: true,
            });
            for &child_id in view.best_children(node.id).iter().rev() {
                pending.push(PendingNode {
                    id: child_id,
                    expanded: false,
                });
            }
            continue;
        }

        let span = view.span(node.id);
        let symbol = SymbolId(view.kind(node.id) as u16);
        let symbol = if !language.public_symbol_map.is_null()
            && let Some(column) = forest.symbol_column(symbol)
        {
            SymbolId(u16::try_from(column).map_err(|_| {
                GlrError::Parse(format!(
                    "forest symbol {} column {column} exceeds u16",
                    symbol.0
                ))
            })?)
        } else if table_symbols {
            parse_table
                .symbol_to_index
                .get(&symbol)
                .and_then(|&column| u16::try_from(column).ok())
                .map(SymbolId)
                .unwrap_or(symbol)
        } else {
            symbol
        };
        let error_meta = view.error_meta(node.id);
        let child_ids = view.best_children(node.id);
        let split_at = built.len().saturating_sub(child_ids.len());
        let child_subtrees = built.split_off(split_at);

        let rule_id = if recorded {
            let reduction = forest.reduction_rule(node.id);
            if let Some(rule) = reduction {
                let arity = child_ids.iter().filter(|&&id| !skipped(id)).count();
                let lhs = if language.public_symbol_map.is_null() {
                    symbol
                } else {
                    parse_table
                        .index_to_symbol
                        .get(usize::from(symbol.0))
                        .copied()
                        .unwrap_or(symbol)
                };
                if !parse_table
                    .rules
                    .get(usize::from(rule.0))
                    .is_some_and(|syntax| syntax.lhs == lhs && usize::from(syntax.rhs_len) == arity)
                {
                    return Err(GlrError::Parse(format!(
                        "forest node {} reduction {} disagrees with the supplied syntax table",
                        node.id, rule.0
                    )));
                }
            }
            reduction.map(|id| usize::from(id.0))
        } else {
            // Only a constructed forest can lack the driver's rule witness.
            forest_rule_id(
                language,
                parse_table,
                grammar,
                symbol,
                child_subtrees
                    .iter()
                    .zip(child_ids)
                    .filter(|&(_, &id)| !skipped(id))
                    .map(|(child, _)| child.node.symbol_id)
                    .collect::<Vec<_>>()
                    .into_iter(),
            )?
        };
        let dynamic_prec = rule_id
            .and_then(|id| parse_table.dynamic_prec_by_rule.get(id))
            .copied()
            .unwrap_or(0) as i32;

        let children = if child_subtrees.is_empty() {
            Vec::new()
        } else if let Some(rule_id) = rule_id {
            let fields = fields_for_production(language, parse_table, rule_id);
            let row = parse_table.alias_sequences.get(rule_id);
            let mut slot = 0usize;
            child_subtrees
                .into_iter()
                .zip(child_ids)
                .map(|(subtree, &id)| {
                    if skipped(id) {
                        return ChildEdge {
                            subtree,
                            field_id: FIELD_NONE,
                            alias: EdgeAlias::Resolved(None),
                        };
                    }
                    let child_index = slot;
                    slot += 1;
                    let alias = if subtree.node.is_error {
                        None
                    } else {
                        row.and_then(|row| row.get(child_index))
                            .copied()
                            .flatten()
                            .map(|id| {
                                crate::__private::public_table_symbol_id(language, parse_table, id)
                            })
                    };
                    let field_id = fields
                        .iter()
                        .find(|(_, position)| *position == child_index)
                        .map(|(field_id, _)| *field_id)
                        .unwrap_or(FIELD_NONE);
                    ChildEdge {
                        subtree,
                        field_id,
                        alias: EdgeAlias::Resolved(alias),
                    }
                })
                .collect()
        } else {
            child_subtrees
                .into_iter()
                .map(ChildEdge::new_without_field)
                .collect()
        };

        let own = children.len();
        let children = extras.between(children);
        stats.node_count += children.len() - own;

        let is_error = skipped(node.id) || error_meta.missing;
        stats.node_count += 1;
        stats.in_error |= is_error;
        stats.cost = stats.cost.saturating_add(error_meta.cost as usize);
        let byte_range = if error_meta.missing {
            let pos = span.start as usize;
            pos..pos
        } else {
            span.start as usize..span.end as usize
        };
        // Legacy constructors propagate a nonnegative maximum. A driver
        // reduction contributes its signed precedence exactly once.
        let score = children.iter().fold(dynamic_prec, |total, edge| {
            total.saturating_add(edge.subtree.dynamic_prec)
        });
        let subtree = Arc::new(Subtree {
            node: SubtreeNode {
                symbol_id: symbol,
                is_error,
                byte_range,
            },
            children,
            dynamic_prec: score,
            alternatives: Default::default(),
        });
        built.push(subtree);
    }

    built
        .pop()
        .map(|tree| (tree, stats))
        .ok_or_else(|| GlrError::Parse("missing selected forest root".into()))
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
    parse_table: &ParseTable,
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
        let mut table = parse_table.clone();
        crate::__private::align_true_glr_parse_table_to_language_symbols(language, &mut table);
        expected = crate::__private::initial_state_expected_names(language, &table);
    }
    let (reason, found) = if eof {
        (ParseErrorReason::UnexpectedEof, "end of input".to_owned())
    } else {
        let found = if let Some(id) = unexpected.found {
            glr_symbol_name(language, id)
        } else if let Some(ch) = input.get(start..).and_then(|rest| rest.chars().next()) {
            // An unlexable scalar has no terminal ID. The driver provides
            // the exact stall byte, including any skipped grammar extras.
            end = start + ch.len_utf8();
            ch.to_string()
        } else {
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
        .collect();
    names.sort();
    names.dedup();
    names
}

fn glr_symbol_name(language: &'static TSLanguage, symbol: SymbolId) -> String {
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
                &table,
                FailureContext {
                    checkpoint: 1,
                    stack_limit: None,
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
            "a",
            GlrError::UnexpectedToken(Box::new(GlrUnexpectedToken {
                byte_start: 0,
                byte_end: 1,
                found: Some(SymbolId(1)),
                found_is_eof: false,
                expected: vec![SymbolId(0)],
            })),
            lang,
            &table,
            FailureContext::default(),
        );
        assert!(matches!(
            failure.error.reason,
            ParseErrorReason::UnexpectedToken(_)
        ));
        assert_eq!(failure.found.as_deref(), Some("foo; expected bar"));
        assert_eq!(failure.error.expected, ["end"]);
        assert_eq!(failure.error.byte_span(), 0..1);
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
    #[cfg(feature = "external_scanners")]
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
