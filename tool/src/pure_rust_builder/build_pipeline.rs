use super::c_scanner::{CScanner, ScannerBuild};
#[cfg(debug_assertions)]
use super::open_builder_debug_file;
use super::vector_fields::{PreparedFields, VectorOrigins};
use super::{BuildOptions, BuildResult, compute_build_stats, desugar_pattern_wrappers};
use adze_glr_core::{
    Action, ActionCell, FirstFollowSets, GLRError, ImportedAutomaton, LexicalInterference,
    ParseTable, StepPrecedences, build_contested_automaton, build_imported_automaton,
    build_lr1_automaton,
};
use adze_ir::{Grammar, StateId, Symbol, SymbolId, Token, TokenPattern};
use adze_tablegen::lexer_gen::{LEXICAL_PRECEDENCE_STEP, begins_apart, share_a_match};
use adze_tablegen::{AbiLanguageBuilder, NodeTypesGenerator, ScannerSource, TypedCstGenerator};
use anyhow::{Context, Result, ensure};
use proc_macro2::TokenStream;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Coordinates the pure-Rust parser build while delegating each stage to an
/// SRP-oriented helper method.
pub(super) struct BuildPipeline {
    grammar: Grammar,
    options: BuildOptions,
    grammar_name: String,
    vectors: VectorOrigins,
    /// Precedence of each step, when the grammar declares it.
    steps: Option<StepPrecedences>,
    /// The `grammar.json` text of an imported grammar.
    origin: Option<crate::grammar_js::Origin>,
    /// Tokens that Tree-sitter and Adze would tell apart in different ways.
    interrupted: Vec<(SymbolId, SymbolId)>,
    openings: Vec<(SymbolId, SymbolId)>,
    nullable: Vec<SymbolId>,
    c_scanner: Option<CScanner>,
    /// Type alias marked `#[adze::external_scanner]`.
    rust_scanner: Option<String>,
    // Only debug builds write traces.
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    trace_file: bool,
}

// The table owns its own copy of all retained source expressions. An imported
// grammar also has the states that Tree-sitter would not tell apart, and may
// be one whose parser has to take Tree-sitter's own steps.
pub(super) struct BuildTable(pub(super) ParseTable, Option<ImportedStates>, bool);

/// What the parser of an imported grammar needs beside its table: the states
/// that Tree-sitter would not tell apart, and the reserved words by lexer mode.
type ImportedStates = (Vec<u16>, BTreeMap<u16, BTreeSet<SymbolId>>);

/// How the automaton of an imported grammar is built.
type ImportedBuilder = fn(
    &Grammar,
    &FirstFollowSets,
    &StepPrecedences,
    &LexicalInterference,
) -> Result<ImportedAutomaton, GLRError>;

impl Drop for BuildTable {
    fn drop(&mut self) {
        std::mem::take(&mut self.0.grammar).drop_iterative();
    }
}

/// A module that has passed the full compiler, including ABI checks and
/// formatting. Only explicit artifact requests retain a parse table.
pub(super) struct GeneratedParser {
    /// Advice for the author. It does not affect the generated files.
    pub(super) grouping_warning: Option<String>,
    pub(super) conflict_warning: Option<String>,
    pub(super) shadowed_warning: Option<String>,
    result: BuildResult,
    directory: PathBuf,
    source: Vec<u8>,
    artifacts: Option<(BuildPipeline, BuildTable)>,
    c_scanner: Option<CScanner>,
}

impl GeneratedParser {
    pub(super) fn into_node_types_json(self) -> String {
        self.result.node_types_json
    }

    pub(super) fn write(self) -> Result<BuildResult> {
        fs::create_dir_all(&self.directory).with_context(|| {
            format!("Failed to create grammar directory at {:?}", self.directory)
        })?;
        if let Some((pipeline, table)) = self.artifacts {
            pipeline.write_debug_artifacts(
                &self.directory,
                &table.0,
                &self.result.node_types_json,
            )?;
        }
        fs::write(&self.result.parser_path, self.source).with_context(|| {
            format!(
                "Failed to create parser file at {:?}",
                self.result.parser_path
            )
        })?;
        if let Some(scanner) = &self.c_scanner {
            scanner.compile(&self.directory)?;
        }
        Ok(self.result)
    }
}

/// The name of a token for a message. A pattern without a rule of its own is
/// named by its text, which begins with a group that the author did not write.
fn token_name(token: &Token) -> &str {
    let name = token.name.strip_prefix('_').unwrap_or(&token.name);
    match name.strip_prefix("/(?-U)") {
        Some(pattern) => pattern.strip_suffix('/').unwrap_or(pattern),
        None => &token.name,
    }
}

/// The parser of an imported grammar with conflicts needs the GLR engine to
/// agree with Tree-sitter.
fn missing_glr_warning(result: &BuildResult, uses_glr: bool) -> Option<String> {
    (result.build_stats.conflict_cells > 0 && !uses_glr).then(|| {
        format!(
            "grammar '{}' has conflicts, so its parser needs the `glr` feature to follow several readings at once. Without it, the parser can reject valid text. Add \"glr\" to the features of the adze dependency.",
            result.grammar_name
        )
    })
}

impl Drop for BuildPipeline {
    fn drop(&mut self) {
        std::mem::take(&mut self.grammar).drop_iterative();
    }
}

impl BuildPipeline {
    pub(super) fn new(grammar: Grammar, options: BuildOptions) -> Result<Self> {
        let mut pipeline = Self {
            grammar_name: grammar.name.clone(),
            grammar,
            options,
            vectors: VectorOrigins::default(),
            steps: None,
            origin: None,
            interrupted: Vec::new(),
            openings: Vec::new(),
            nullable: Vec::new(),
            c_scanner: None,
            rust_scanner: None,
            trace_file: true,
        };
        // Imported IR can exceed both the name domain and the native
        // scanner width. Preserve the builder's typed registry failure
        // first. Check the current names even if a caller cached a registry
        // before editing the grammar, but never renumber imported IDs.
        let registry = pipeline.grammar.try_build_registry()?;
        pipeline.grammar.symbol_registry.get_or_insert(registry);
        adze_tablegen::lexer_gen::prepare_native_lexer(&mut pipeline.grammar)?;
        Ok(pipeline)
    }

    pub(super) fn from_flat(
        flat: crate::grammar_js::FlatGrammar,
        options: BuildOptions,
    ) -> Result<Self> {
        let mut pipeline = Self::new(flat.grammar, options)?;
        pipeline.steps = Some(flat.steps);
        pipeline.origin = Some(flat.origin);
        pipeline.interrupted = flat.interrupted;
        pipeline.openings = flat.openings;
        pipeline.nullable = flat.nullable;
        Ok(pipeline)
    }

    pub(super) fn from_json(value: &serde_json::Value, options: BuildOptions) -> Result<Self> {
        let (grammar, vectors) = super::grammar_from_value(value)?;
        let mut pipeline = Self::new(grammar, options)?;
        pipeline.vectors = vectors;
        pipeline.rust_scanner = value
            .get(crate::expansion::RUST_SCANNER_KEY)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        Ok(pipeline)
    }

    /// Use the grammar's C scanner if one of the directories has it.
    pub(super) fn with_c_scanner(
        mut self,
        directories: &[PathBuf],
        build: ScannerBuild,
    ) -> Result<Self> {
        if !self.grammar.externals.is_empty() && self.rust_scanner.is_none() {
            self.c_scanner = CScanner::find(directories, &self.grammar_name, build)?;
        }
        Ok(self)
    }

    /// Skip the trace file that `ADZE_DEBUG_FILE` asks for.
    pub(super) fn without_trace_file(mut self) -> Self {
        self.trace_file = false;
        self
    }

    pub(super) fn run(self) -> Result<BuildResult> {
        self.generate()?.write()
    }

    /// Build an imported grammar and tell Cargo what its parser still needs.
    pub(super) fn run_import(self) -> Result<BuildResult> {
        let scanner = self.missing_scanner_warning();
        let result = self.run()?;
        if super::c_scanner::in_build_script() {
            // Without this feature there is nothing that reads the manifest.
            #[cfg(feature = "pure_rust_parsers")]
            let uses_glr = crate::build_parsers::uses_glr();
            #[cfg(not(feature = "pure_rust_parsers"))]
            let uses_glr = true;
            let conflicts = missing_glr_warning(&result, uses_glr);
            for warning in [scanner, conflicts].into_iter().flatten() {
                println!("cargo:warning={warning}");
            }
        }
        Ok(result)
    }

    /// Without a scanner the generated parser never finds these tokens, so it
    /// reports errors in valid text and the build gives no hint why.
    fn missing_scanner_warning(&self) -> Option<String> {
        if self.c_scanner.is_some() {
            return None;
        }
        // The lexer reads a token that the grammar also defines, and a token
        // that no rule asks for only tells the scanner something.
        let grammar = &self.grammar;
        let asked = |id| {
            let mut parts = grammar.all_rules().flat_map(|rule| &rule.rhs);
            grammar.extras.contains(&id) || parts.any(|part| *part == Symbol::External(id))
        };
        let missing: Vec<_> = grammar
            .externals
            .iter()
            .filter(|token| !grammar.tokens.contains_key(&token.symbol_id))
            .filter(|token| asked(token.symbol_id))
            .map(|token| format!("`{}`", token.name.escape_debug()))
            .collect();
        let (names, more) = match missing.as_slice() {
            [] => return None,
            [first, second, third, _, ..] => (
                &[first, second, third].map(String::as_str).join(", "),
                " and others",
            ),
            all => (&all.join(", "), ""),
        };
        Some(format!(
            "grammar '{0}' reads {1}{more} with an external scanner, but no scanner for '{0}' was found in the grammar's directory or its `src`. The parser will reject text that needs these tokens. Copy `src/scanner.c` from the grammar's repository to `src/scanner.c` beside the grammar file. Ignore this if the program registers a Rust scanner.",
            self.grammar_name, names,
        ))
    }

    pub(super) fn generate(mut self) -> Result<GeneratedParser> {
        let mut first_follow = self.prepare_grammar()?;
        let mut parse_table = self.build_parse_table(&self.grammar, &first_follow)?;
        // An imported grammar has one token for equal patterns already.
        if self.steps.is_none() {
            let mut grammar = std::mem::take(&mut self.grammar);
            let changed = super::shared_patterns::unite(
                &mut grammar,
                &parse_table.0,
                |grammar, first_follow| self.build_parse_table(grammar, first_follow),
            );
            self.grammar = grammar;
            if changed? {
                first_follow = FirstFollowSets::compute(&self.grammar)
                    .with_context(|| "Failed to compute FIRST/FOLLOW sets")?;
                parse_table = self.build_parse_table(&self.grammar, &first_follow)?;
            }
        }
        #[cfg(debug_assertions)]
        let mut debug_file = self
            .trace_file
            .then(|| open_builder_debug_file(&self.options.out_dir))
            .flatten();
        #[cfg(debug_assertions)]
        if debug_file.is_some() {
            debug_file_writeln!(debug_file, "Grammar: {}", self.grammar_name);
            self.write_grammar_debug(&mut debug_file);
        }

        let table = parse_table;
        let parse_table = &table.0;
        if self.options.emit_artifacts {
            self.check_artifact_depth()?;
        }
        // An unmapped terminal is a real generation error in every profile.
        let unmapped: Vec<_> = self
            .grammar
            .tokens
            .keys()
            .filter(|token_id| !parse_table.symbol_to_index.contains_key(token_id))
            .collect();
        #[cfg(debug_assertions)]
        {
            if debug_file.is_some() {
                self.write_parse_table_debug(parse_table, &unmapped, &mut debug_file);
            }
            self.write_state_zero_debug(parse_table);
        }
        if !unmapped.is_empty() {
            eprintln!(
                "ERROR: {} terminals not mapped in parse table",
                unmapped.len()
            );
        }

        let fields = self.vectors.prepare(&self.grammar, &first_follow)?;
        let node_types_json = Self::generate_node_types_json(&fields.source)?;
        let engine = self.engine_module();
        let language_code =
            self.generate_language_code(&table, &first_follow, fields, engine.is_some())?;
        let directory =
            Path::new(&self.options.out_dir).join(format!("grammar_{}", self.grammar_name));
        let parser_path = directory.join(super::parser_file_name(&self.grammar_name));
        let mut source = Vec::new();
        self.write_parser_header(&mut source)?;
        let mut parser_code = language_code.to_string();
        // The tokens of a large grammar take much memory. Give them away.
        self.write_formatted_language_code(&mut source, language_code)?;
        if let Some(engine) = &engine {
            source.extend_from_slice(engine.as_bytes());
            parser_code.push_str(engine);
        }
        let clashes = super::conflicts::find(&self.grammar, parse_table);
        let (grouping_warning, covered) =
            super::grouping::undecided(&self.grammar, parse_table, &first_follow).unzip();
        let conflict_warning =
            super::conflicts::warning(&self.grammar, &clashes, &covered.unwrap_or_default());
        let mut shadowed = super::shadowed::find(&self.grammar, parse_table)?;
        // An imported grammar has one token for equal patterns.
        if self.steps.is_none() {
            let hidden = super::empty_parts::find(&self.grammar, |grammar, sets| {
                self.build_parse_table(grammar, sets)
            })?;
            super::shadowed::add_hidden(&self.grammar, &mut shadowed, hidden);
        }
        let shadowed_warning = super::shadowed::warning(&self.grammar, &shadowed);
        let result = BuildResult {
            grammar_name: self.grammar_name.clone(),
            parser_path: parser_path.to_string_lossy().to_string(),
            parser_code,
            node_types_json,
            build_stats: compute_build_stats(
                parse_table,
                super::conflicts::describe(&self.grammar, &clashes),
                shadowed,
            ),
        };
        Ok(GeneratedParser {
            grouping_warning,
            conflict_warning,
            shadowed_warning,
            result,
            directory,
            source,
            c_scanner: self.c_scanner.take(),
            artifacts: self.options.emit_artifacts.then_some((self, table)),
        })
    }

    /// The language for `adze-engine`, as the text of a module. The parser of a
    /// grammar that Tree-sitter would not accept runs on Adze's own tables, and
    /// so does one whose scanner is not in C.
    fn engine_module(&self) -> Option<String> {
        let origin = self.origin.as_ref()?;
        if !self.grammar.externals.is_empty() && self.c_scanner.is_none() {
            return None;
        }
        match super::engine_module::write(origin) {
            Ok(module) => Some(module),
            Err(error) => {
                super::engine_module::warn(&self.grammar_name, &error);
                None
            }
        }
    }

    fn prepare_grammar(&mut self) -> Result<FirstFollowSets> {
        // Desugar pattern wrappers into unit productions before computing sets
        // so the LR items expose terminal lookaheads.
        super::declared_inline::validate_source(&self.grammar)?;
        desugar_pattern_wrappers(&mut self.grammar)?;
        super::declared_inline::lower(&mut self.grammar, &self.vectors)?;
        // A wrapper can add a rule to an existing bucket, changing the
        // dense RuleId order. Rebuild before the automaton snapshots it.
        self.grammar.refresh_production_ids()?;

        ensure_symbols_fit_automaton(&self.grammar)?;
        adze_ir::field_origin::validate(&self.grammar)
            .with_context(|| "Invalid retained optional field origin")?;
        FirstFollowSets::compute(&self.grammar)
            .with_context(|| "Failed to compute FIRST/FOLLOW sets")
    }

    /// Refuse an imported grammar if a state offers two tokens of which Adze's
    /// lexer would choose another than Tree-sitter's.
    fn check_choices(&self, table: &ParseTable, grammar: &Grammar) -> Result<()> {
        let name = |id| grammar.tokens.get(id).map_or("", token_name);
        let column = |id: &SymbolId| table.symbol_to_index.get(id).copied();
        // Every state allows an extra, unless it can read `instead`.
        let together = |left: &SymbolId, right: Option<&SymbolId>, instead: Option<&SymbolId>| {
            let offers = |row: &[ActionCell], id: &SymbolId| {
                column(id)
                    .and_then(|column| row.get(column))
                    .is_some_and(|cell| !cell.is_empty())
            };
            table.action_table.iter().any(|row| {
                offers(row, left)
                    && right.is_none_or(|right| offers(row, right))
                    && !instead.is_some_and(|instead| offers(row, instead))
            })
        };
        for (other, whole) in &self.interrupted {
            ensure!(
                !together(other, Some(whole), None),
                "a part of token '{}' ranks above '{}', which can end inside it. Adze's lexer has one rank for each token",
                name(whole),
                name(other)
            );
        }
        let priority = |id: &SymbolId| grammar.lexical_metadata_for(*id).lexical_priority;
        for (copy, opening) in &self.openings {
            // The copy comes last, but Tree-sitter ranks it like the opening.
            let between = grammar
                .tokens
                .keys()
                .filter(|id| *id > opening && *id < copy);
            for other in between.filter(|id| priority(id) == priority(copy)) {
                ensure!(
                    !share_a_match(grammar, *copy, *other) || !together(other, None, Some(opening)),
                    "an extra begins with token {:?}, and a rule expects {:?} where both match the same text",
                    name(opening),
                    name(other)
                );
            }
        }
        Ok(())
    }

    /// Tree-sitter's lexer takes an empty token at once, unless its own text or
    /// a token of a higher level follows. Adze looks for the text behind it at
    /// the same time, so leave only what Tree-sitter would read in that place.
    ///
    /// Space in front of a token leads back to every token, the empty one too.
    /// So Tree-sitter does read a token that begins like space, such as a line
    /// break, instead of the empty one.
    ///
    /// It asks the scanner first, but only for tokens that fit in front of the
    /// empty one. Those behind it lose their mark for the scanner here, and the
    /// parser asks for them once the lexer has found no text.
    fn drop_unread_tokens(&self, table: &mut ParseTable, grammar: &Grammar) -> Result<()> {
        let level = |id: &SymbolId| {
            let priority = grammar.lexical_metadata_for(*id).lexical_priority;
            // A literal ranks just above its level, also above a negative one.
            priority.div_euclid(LEXICAL_PRECEDENCE_STEP)
        };
        let begins_like_space = |id: SymbolId| {
            grammar.extras.iter().any(|extra| {
                let space = grammar.tokens.get(extra).is_some_and(|token| {
                    matches!(token.pattern, TokenPattern::String(_)) || token.name.starts_with('_')
                });
                space && !begins_apart(grammar, id, *extra)
            })
        };
        for empty in &self.nullable {
            let Some(empty_column) = table.symbol_to_index.get(empty).copied() else {
                continue;
            };
            // Tokens that Tree-sitter reads only behind the empty token, and
            // those that it reads instead.
            let (mut apart, mut instead) = (BTreeSet::new(), BTreeSet::new());
            let mut scanned = BTreeSet::new();
            for (column, other) in table.index_to_symbol.iter().enumerate() {
                if grammar.externals.iter().any(|e| e.symbol_id == *other) {
                    scanned.insert(column);
                }
                if !grammar.tokens.contains_key(other) {
                    continue;
                }
                if other == empty || grammar.extras.contains(other) || level(other) > level(empty) {
                    continue;
                }
                if begins_apart(grammar, *other, *empty) {
                    let list = if begins_like_space(*other) {
                        &mut instead
                    } else {
                        &mut apart
                    };
                    list.insert(column);
                }
            }
            let mut unshifted = Vec::new();
            let mut unskipped = Vec::new();
            let mut late = Vec::new();
            for (state, row) in table.action_table.iter().enumerate() {
                for target in row.get(empty_column).into_iter().flat_map(shifts) {
                    let behind = table.action_table.get(usize::from(target.0));
                    let behind = |column: usize| behind.and_then(|row| row.get(column));
                    let first = unshifted.len();
                    for (column, cell) in row.iter().enumerate().filter(|(_, c)| !c.is_empty()) {
                        if apart.contains(&column)
                            && !shifts(cell).is_empty()
                            && behind(column).is_none_or(|next| shifts(next).is_empty())
                        {
                            unshifted.push((state, column));
                        } else if instead.contains(&column)
                            && !shifts(cell).is_empty()
                            && let Some(next) = behind(column)
                        {
                            let mut kept = cell.clone();
                            kept.retain(|action| !skips(table, action, next));
                            unskipped.push((state, column, kept));
                        }
                    }
                    let is_late = |column: &usize| {
                        let extra = (table.index_to_symbol.get(*column))
                            .is_some_and(|symbol| grammar.extras.contains(symbol));
                        // One that only fits here has no use behind the token.
                        let own = |cell: &ActionCell| {
                            !shifts(cell).is_empty()
                                && behind(*column).is_none_or(|next| shifts(next).is_empty())
                        };
                        !extra
                            && (row.get(*column)).is_some_and(|cell| !cell.is_empty() && !own(cell))
                    };
                    let known = late.len();
                    late.extend(
                        (scanned.iter().copied())
                            .filter(is_late)
                            .map(|column| (state, column)),
                    );
                    // Without the shift, the scanner could not return the token
                    // either, and Tree-sitter asks the scanner first.
                    let both = unshifted.iter().skip(first).find_map(|(_, column)| {
                        let id = table.index_to_symbol.get(*column)?;
                        scanned.contains(column).then(|| grammar.tokens.get(id))?
                    });
                    ensure!(
                        both.is_none(),
                        "token {:?} can match nothing where the scanner can find token {:?}. Adze would also look for the text of that token there",
                        grammar.tokens.get(empty).map_or("", token_name),
                        both.map_or("", token_name)
                    );
                    ensure!(
                        unshifted.len() == first || late.len() == known,
                        "token {:?} can match nothing where the scanner and the lexer can both find a token behind it. Adze would read some of them too early",
                        grammar.tokens.get(empty).map_or("", token_name)
                    );
                }
            }
            for (state, column) in unshifted {
                let row = table.action_table.get_mut(state);
                if let Some(cell) = row.and_then(|row| row.get_mut(column)) {
                    without_shifts(cell);
                }
            }
            for (state, column, kept) in unskipped {
                let row = table.action_table.get_mut(state);
                if let Some(cell) = row.and_then(|row| row.get_mut(column)) {
                    *cell = kept;
                }
            }
            for (state, column) in late {
                ask_later(table, grammar, state, column);
            }
        }
        Ok(())
    }

    fn build_parse_table(
        &self,
        grammar: &Grammar,
        first_follow: &FirstFollowSets,
    ) -> Result<BuildTable> {
        let built = self.build_table_with(build_imported_automaton, grammar, first_follow)?;
        if built.2 {
            let mut again =
                self.build_table_with(build_contested_automaton, grammar, first_follow)?;
            again.2 = true;
            return Ok(again);
        }
        Ok(built)
    }

    fn build_table_with(
        &self,
        build_imported: ImportedBuilder,
        grammar: &Grammar,
        first_follow: &FirstFollowSets,
    ) -> Result<BuildTable> {
        let table = match &self.steps {
            Some(steps) => {
                let interference = adze_tablegen::lexer_gen::lexical_interference(grammar);
                let mut steps = steps.clone();
                steps.harmless =
                    adze_tablegen::lexer_gen::invalid_continuations(grammar, &interference);
                if let Some(word) = grammar.word_token {
                    let keywords = adze_tablegen::lexer_gen::keywords(grammar, word);
                    steps.keywords = keywords.into_iter().map(|id| (id, word)).collect();
                    steps.rivals =
                        adze_tablegen::lexer_gen::keyword_rivals(grammar, &self.nullable);
                }
                build_imported(grammar, first_follow, &steps, &interference)
                    .map(|built| (built.table, Some((built.primary_states, built.reserved))))
            }
            None => build_lr1_automaton(grammar, first_follow).map(|table| (table, None)),
        };
        match table {
            Ok((table, imported)) => {
                // The ABI reserves column zero for EOF. A manually authored
                // grammar may already use public ID zero. In that case keep
                // the automaton's distinct EOF ID and its original column.
                let table = if table.symbol_to_index.contains_key(&SymbolId(0)) {
                    table
                } else {
                    table.normalize_eof_to_zero()
                };
                // The automaton orders shifts first for deterministic readers.
                // Keep every action so GLR can still explore reductions.
                let table = table.with_detected_goto_indexing();
                // An imported grammar merged its states with the automaton.
                let mut normalized = if self.steps.is_some() {
                    table
                } else {
                    adze_tablegen::compress::state_merge::merge_states_to_fit(grammar, table)
                };

                // Ensure invariants
                debug_assert_eq!(
                    normalized.symbol_to_index.get(&normalized.eof_symbol),
                    Some(&0)
                );

                self.drop_unread_tokens(&mut normalized, grammar)?;
                self.check_choices(&normalized, grammar)?;
                let contested = self.steps.is_some() && contested_scanner(&normalized, grammar);
                if let (Some(steps), Some((states, _))) = (&self.steps, &imported) {
                    adze_tablegen::abi_builder::drop_skipped_scores(
                        &mut normalized,
                        grammar,
                        Some(&steps.repetitions),
                        states,
                    );
                }
                Ok(BuildTable(normalized, imported, contested))
            }
            Err(e) => {
                eprintln!(
                    "ERROR building LR(1) automaton for {}: {}",
                    self.grammar_name, e
                );
                eprintln!(
                    "Grammar stats: {} tokens, {} rules, {} externals",
                    grammar.tokens.len(),
                    grammar.rules.len(),
                    grammar.externals.len()
                );
                if matches!(
                    &e,
                    adze_glr_core::GLRError::ComplexSymbolsNotNormalized { .. }
                ) {
                    return Err(e).with_context(|| format!(
                        "Failed to build LR(1) automaton for '{}'. Normalize composite rules with Grammar::try_normalize and put epsilon in its own alternative",
                        self.grammar_name
                    ));
                }
                Err(anyhow::anyhow!("Failed to build LR(1) automaton: {}", e))
            }
        }
    }

    fn generate_language_code(
        &self,
        table: &BuildTable,
        first_follow: &FirstFollowSets,
        fields: PreparedFields<'_>,
        has_engine: bool,
    ) -> Result<TokenStream> {
        let parse_table = &table.0;
        let language_code = self.generate_abi_language_code(table, first_follow, has_engine)?;
        // Project the canonical authority while the complete prepared grammar
        // is available. Native production metadata cannot reconstruct these facts.
        let mut schema_facts = Vec::new();
        for (owner, fields) in
            adze_tablegen::field_schema::field_semantics_for_grammar(&fields.source)
        {
            let owner = owner.0;
            for (name, fact) in fields {
                let required = fact.required;
                let multiple = fact.multiple;
                let targets: Vec<_> = fact
                    .targets
                    .iter()
                    .filter_map(|target| match target {
                        adze_ir::Symbol::Terminal(id)
                        | adze_ir::Symbol::NonTerminal(id)
                        | adze_ir::Symbol::External(id) => Some(id.0),
                        _ => None,
                    })
                    .collect();
                schema_facts.push(quote::quote! {
                    ::adze::generated_schema::GeneratedFieldFact {
                        owner: #owner, name: #name, required: #required,
                        multiple: #multiple, targets: &[#(#targets),*],
                    }
                });
            }
        }
        let leaf_id = |target: &Symbol| -> Option<u16> {
            match target {
                Symbol::Terminal(id) | Symbol::NonTerminal(id) | Symbol::External(id) => Some(id.0),
                _ => None,
            }
        };
        let mut child_facts = Vec::new();
        for (owner, fact) in
            adze_tablegen::field_schema::child_semantics_for_grammar(&fields.source)
        {
            let owner = owner.0;
            let required = fact.required;
            let multiple = fact.multiple;
            let targets: Vec<_> = fact.targets.iter().filter_map(leaf_id).collect();
            child_facts.push(quote::quote! {
                ::adze::generated_schema::GeneratedChildFact {
                    owner: #owner, required: #required, multiple: #multiple,
                    targets: &[#(#targets),*],
                }
            });
        }
        let mut subtype_facts = Vec::new();
        for (supertype, targets) in
            adze_tablegen::field_schema::subtype_semantics_for_grammar(&fields.source)
        {
            let supertype = supertype.0;
            let targets: Vec<_> = targets.iter().filter_map(leaf_id).collect();
            subtype_facts.push(quote::quote! {
                ::adze::generated_schema::GeneratedSubtypeFact {
                    supertype: #supertype, targets: &[#(#targets),*],
                }
            });
        }
        let mut schema_fields: Vec<_> = self.grammar.fields.values().collect();
        schema_fields.sort();
        let schema_revision = adze_tablegen::field_schema::FIELD_SCHEMA_REVISION;
        // A literal can acquire the exact display name and metadata of
        // a hidden pattern when another declaration interns that literal.
        // Keep the discriminator in the same column space as ParsedNode.
        // This private list is read only by ambiguous native bindings.
        let mut pattern_columns = parse_table
            .symbol_to_index
            .iter()
            .filter_map(|(symbol, &column)| {
                let token = self.grammar.tokens.get(symbol)?;
                matches!(&token.pattern, adze_ir::TokenPattern::Regex(_)).then_some(column)
            })
            .collect::<Vec<_>>();
        pattern_columns.sort_unstable();
        let descriptor_code = quote::quote! {
            const __ADZE_PATTERN_COLUMNS: &[::core::primitive::usize] = &[#(#pattern_columns),*];

            /// Native language paired with its canonical generated field schema.
            pub static LANGUAGE_DESCRIPTOR: ::adze::generated_schema::GeneratedLanguageDescriptor =
                ::adze::generated_schema::GeneratedLanguageDescriptor {
                    language: &LANGUAGE,
                    field_schema: ::adze::generated_schema::GeneratedFieldSchemaV1 {
                        format_version: 1,
                        schema_revision: #schema_revision,
                        language: &LANGUAGE,
                        public_symbols: PUBLIC_SYMBOL_MAP,
                        field_names: &[#(#schema_fields),*],
                        facts: &[#(#schema_facts),*],
                        children: &[#(#child_facts),*],
                        subtypes: &[#(#subtype_facts),*],
                    },
                };
        };
        let projection_owners = fields.programs.into_iter().map(|owner| {
                let id = owner.owner.0;
                let alternatives = owner.alternatives.into_iter().enumerate().map(|(ordinal, alternative)| {
                    let rhs: Vec<_> = alternative.rhs.iter().map(|id| id.0).collect();
                    let fields = alternative.fields.into_iter().map(|field| {
                        let name = field.name;
                        let position = field.position;
                        let vector = fields.vectors.get(&(owner.owner, ordinal, position));
                        let target = vector.map_or(field.target, |v| v.item).0;
                        let optional = match field.optional {
                            Some(optional) => {
                                let helper = optional.helper.0;
                                let present = optional.present_alternative;
                                let empty = optional.empty_alternative;
                                quote::quote!(::core::option::Option::Some(::adze::generated_schema::GeneratedOptionalCarrier {
                                    helper: #helper, present_alternative: #present, empty_alternative: #empty,
                                }))
                            }
                            None => quote::quote!(::core::option::Option::None),
                        };
                        let repeat = match vector.map(|v| &v.repeat).or(field.repeat.as_ref()) {
                            Some(repeat) => {
                                let helper = repeat.helper.0;
                                let recursive = repeat.recursive_alternative;
                                let empty = repeat.empty_alternative;
                                // The prepared slot names the producer-declared
                                // entry helper; left-recursion elimination can
                                // split it from the loop the ordinals index. A
                                // missing slot degrades to entry == helper,
                                // which validation then refuses.
                                let entry = vector.map_or_else(
                                    || rhs.get(position).copied().unwrap_or(helper),
                                    |v| v.entry.0,
                                );
                                quote::quote!(::core::option::Option::Some(::adze::generated_schema::GeneratedRepeatCarrier {
                                    entry: #entry, helper: #helper, recursive_alternative: #recursive, empty_alternative: #empty,
                                }))
                            }
                            None => quote::quote!(::core::option::Option::None),
                        };
                        let transparent = match vector.map(|v| &v.transition).or(field.transparent.as_ref()) {
                            Some(transparent) => {
                                let helper = transparent.helper.0;
                                let inner = transparent.position;
                                quote::quote!(::core::option::Option::Some(::adze::generated_schema::GeneratedTransparentCarrier {
                                    helper: #helper, position: #inner,
                                }))
                            }
                            None => quote::quote!(::core::option::Option::None),
                        };
                        quote::quote!(::adze::generated_schema::GeneratedFieldOccurrence {
                            name: #name, position: #position, target: #target,
                            optional: #optional, repeat: #repeat, transparent: #transparent,
                        })
                    });
                    quote::quote!(::adze::generated_schema::GeneratedOwnerAlternative {
                        rhs: &[#(#rhs),*], fields: &[#(#fields),*],
                    })
                });
                quote::quote!(::adze::generated_schema::GeneratedOwnerProjection {
                    owner: #id, alternatives: &[#(#alternatives),*],
                })
            });
        let projection_revision = if fields.vectors.is_empty() {
            adze_tablegen::field_projection::FIELD_PROJECTION_REVISION
        } else {
            adze_tablegen::field_projection::VECTOR_PROJECTION_REVISION
        };
        let projection_code = quote::quote! {
            /// Canonical optional-origin projection, versioned separately from field facts.
            pub static LANGUAGE_DESCRIPTOR_V2: ::adze::generated_schema::GeneratedLanguageDescriptorV2 =
                ::adze::generated_schema::GeneratedLanguageDescriptorV2 {
                    language: &LANGUAGE,
                    field_schema: LANGUAGE_DESCRIPTOR.field_schema,
                    field_projection: ::core::option::Option::Some(::adze::generated_schema::GeneratedFieldProjectionV1 {
                        format_version: 1, projection_revision: #projection_revision, language: &LANGUAGE,
                        schema_revision: #schema_revision, owners: &[#(#projection_owners),*],
                    }),
                };
        };
        let analysis_start = parse_table.start_symbol.0;
        let document_start = self
            .grammar
            .document_start_symbol
            .unwrap_or(parse_table.start_symbol)
            .0;
        anyhow::ensure!(
            self.grammar.rules.contains_key(&SymbolId(document_start)),
            "document start must name a prepared nonterminal"
        );
        let parse_document_code = quote::quote! {
            /// Authoritative native identity, paired with this generated language.
            pub static START_IDENTITY: ::adze::generated_identity::NativeLanguageIdentityV1 = ::adze::generated_identity::NativeLanguageIdentityV1 {
                language: &LANGUAGE, version: 1, public_symbols: PUBLIC_SYMBOL_MAP,
                analysis_start: #analysis_start, document_start: #document_start,
            };
            /// Parse source into the native Adze document alpha.
            pub fn parse_document(
                input: &str,
            ) -> ::core::result::Result<::adze::document::AdzeDocument, ::std::vec::Vec<::adze::errors::ParseError>> {
                ::adze::__private::parse_document_with_descriptor_v2_and_identity(input, &LANGUAGE_DESCRIPTOR_V2, ::core::option::Option::Some(&START_IDENTITY), GRAMMAR_NAME)
                    .map(|document| ::adze::__private::with_document_parser(document, parse_document))
            }
        };
        let typed_cst_code = TypedCstGenerator::new(&fields.source).generate();

        Ok(quote::quote! {
            #language_code
            #descriptor_code
            #projection_code
            #parse_document_code
            #typed_cst_code
        })
    }

    fn generate_abi_language_code(
        &self,
        table: &BuildTable,
        first_follow: &FirstFollowSets,
        has_engine: bool,
    ) -> Result<TokenStream> {
        let parse_table = &table.0;
        let scanner = match (&self.rust_scanner, &self.c_scanner) {
            (Some(name), _) => ScannerSource::Rust(name.clone()),
            (None, Some(_)) => ScannerSource::C,
            (None, None) => ScannerSource::Registered,
        };
        let builder = AbiLanguageBuilder::new(&self.grammar, parse_table)
            .with_scanner(scanner)
            .with_followed_steps(table.2);
        let builder = match &table.1 {
            Some((states, reserved)) => {
                (builder.with_primary_states(states)).with_reserved(reserved)
            }
            None => builder,
        };
        let builder = match &self.steps {
            Some(steps) => builder.with_repetitions(&steps.repetitions),
            None => builder,
        };
        let builder = if has_engine {
            builder.with_engine(super::engine_module::pointer())
        } else {
            builder
        };
        // The intermediate form indexes its entries with u16. The generated
        // module does not, so a larger grammar is packed from the automaton.
        let limit = usize::from(u16::MAX);
        let entries: usize = parse_table
            .action_table
            .iter()
            .flatten()
            .map(|cell| cell.len())
            .sum();
        // Each run of equal targets in a GOTO row takes at most two words.
        let goto_words: usize = parse_table
            .goto_table
            .iter()
            .flat_map(|row| row.chunk_by(|a, b| a == b))
            .map(|run| run.len().min(2))
            .sum();
        if self.options.compress_tables && (entries > limit || goto_words > limit) {
            Ok(builder.with_packed_states().try_generate_for_module()?)
        } else if self.options.compress_tables {
            use adze_tablegen::compress::TableCompressor;

            let compressor = TableCompressor::new();
            let token_indices =
                adze_tablegen::helpers::collect_token_indices(&self.grammar, parse_table);
            let start_can_be_empty = self
                .grammar
                .start_symbol()
                .map(|sym| first_follow.is_nullable(sym))
                .unwrap_or(false);
            let compressed_tables = compressor
                .compress(parse_table, &token_indices, start_can_be_empty)
                .map_err(|e| anyhow::anyhow!("Failed to compress tables: {}", e))?;

            Ok(builder
                .with_compressed_tables(&compressed_tables)
                .try_generate_for_module()?)
        } else {
            Ok(builder.try_generate_for_module()?)
        }
    }

    fn generate_node_types_json(source: &Grammar) -> Result<String> {
        NodeTypesGenerator::new(source)
            .generate()
            .map_err(|e| anyhow::anyhow!("Failed to generate NODE_TYPES: {}", e))
    }

    // Rules are flat after LR admission. A retained origin, however, can
    // still contain an entire source tree. The default serde_json reader
    // refuses its 128th nested object or array. Check that boundary before
    // invoking the recursive writer or opening any output files.
    fn check_artifact_depth(&self) -> Result<()> {
        let mut pending = Vec::new();
        let optional = self.grammar.optional_origins.values().map(|o| &o.present);
        let repeated = self.grammar.repeat_field_origins.iter().map(|o| o.item());
        for root in optional.chain(repeated) {
            // Grammar, origin collection, origin record.
            pending.push((root, 3usize));
            while let Some((symbol, depth)) = pending.pop() {
                let depth = match symbol {
                    Symbol::Sequence(_) | Symbol::Choice(_) => depth + 2,
                    Symbol::Epsilon => depth,
                    _ => depth + 1,
                };
                if depth >= 128 {
                    return Err(crate::ToolError::Other(format!(
                        "Grammar '{}' exceeds the default JSON reader limit of 127 nested objects and arrays in grammar.ir.json. Simplify the retained field expression or set emit_artifacts to false",
                        self.grammar_name
                    )).into());
                }
                match symbol {
                    Symbol::Optional(child) | Symbol::Repeat(child) | Symbol::RepeatOne(child) => {
                        pending.push((child, depth));
                    }
                    Symbol::Sequence(items) | Symbol::Choice(items) => {
                        pending.extend(items.iter().map(|item| (item, depth)));
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn write_debug_artifacts(
        &self,
        grammar_dir: &Path,
        parse_table: &ParseTable,
        node_types_json: &str,
    ) -> Result<()> {
        // C artifacts and authored scanner files may already live here.
        // Refresh the Rust-owned files without deleting their neighbours.
        let grammar_ir_path = grammar_dir.join("grammar.ir.json");
        let grammar_ir = serde_json::to_string_pretty(&self.grammar)?;
        fs::write(&grammar_ir_path, grammar_ir)?;

        let node_types_path = grammar_dir.join("NODE_TYPES.json");
        let mut node_types_file = fs::File::create(&node_types_path)?;
        node_types_file.write_all(node_types_json.as_bytes())?;

        self.write_serialized_parse_table(grammar_dir, parse_table)
    }

    #[cfg(feature = "serialization")]
    fn write_serialized_parse_table(
        &self,
        grammar_dir: &Path,
        parse_table: &ParseTable,
    ) -> Result<()> {
        use adze_tablegen::ParsetableWriter;

        // Extract version from Cargo.toml if available, otherwise use "0.1.0".
        let grammar_version =
            std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.1.0".to_string());
        let writer = ParsetableWriter::new(
            &self.grammar,
            parse_table,
            &self.grammar_name,
            &grammar_version,
        );

        let parsetable_path = grammar_dir.join(format!("{}.parsetable", self.grammar_name));
        writer.write_file(&parsetable_path).with_context(|| {
            format!("Failed to write .parsetable file to {:?}", parsetable_path)
        })?;

        #[cfg(debug_assertions)]
        debug_trace!("Generated .parsetable file: {}", parsetable_path.display());

        Ok(())
    }

    #[cfg(not(feature = "serialization"))]
    fn write_serialized_parse_table(
        &self,
        _grammar_dir: &Path,
        _parse_table: &ParseTable,
    ) -> Result<()> {
        Ok(())
    }

    fn write_parser_header(&self, parser_file: &mut impl Write) -> Result<()> {
        write!(parser_file, "{}", super::parser_header(&self.grammar_name))?;
        writeln!(parser_file)?;
        writeln!(
            parser_file,
            "/// Grammar name for external scanner registration"
        )?;
        writeln!(
            parser_file,
            "pub const GRAMMAR_NAME: &str = {:?};",
            self.grammar_name
        )?;
        writeln!(parser_file)?;

        Ok(())
    }

    fn write_formatted_language_code(
        &self,
        parser_file: &mut impl Write,
        language_code: TokenStream,
    ) -> Result<()> {
        let formatted = super::format::format_module(language_code).with_context(|| {
            format!(
                "failed to parse generated Rust for grammar '{}'",
                self.grammar_name
            )
        })?;

        // Always end with a trailing newline (avoids include! edge cases).
        if formatted.ends_with('\n') {
            write!(parser_file, "{}", formatted)?;
        } else {
            writeln!(parser_file, "{}", formatted)?;
        }

        Ok(())
    }
}

#[cfg(debug_assertions)]
impl BuildPipeline {
    fn write_grammar_debug(&self, debug_file: &mut Option<fs::File>) {
        debug_file_writeln!(
            debug_file,
            "Debug: Grammar has {} tokens, {} rules",
            self.grammar.tokens.len(),
            self.grammar.rules.len()
        );
        debug_file_writeln!(
            debug_file,
            "Debug: Token names: {:?}",
            self.grammar
                .tokens
                .values()
                .map(|t| &t.name)
                .collect::<Vec<_>>()
        );
        debug_file_writeln!(
            debug_file,
            "Debug: Rule names: {:?}",
            self.grammar.rule_names.values().collect::<Vec<_>>()
        );

        debug_file_writeln!(
            debug_file,
            "Debug: Symbol name to ID mapping in grammar.rule_names:"
        );
        for (symbol_id, name) in &self.grammar.rule_names {
            debug_file_writeln!(debug_file, "  '{}' -> SymbolId({})", name, symbol_id.0);
        }

        self.write_desugaring_debug(debug_file);
    }

    fn write_desugaring_debug(&self, debug_file: &mut Option<fs::File>) {
        debug_file_writeln!(debug_file, "Debug: All rules in grammar:");
        let mut wrappers_with_rules = 0;
        let mut wrappers_without_rules = Vec::new();

        for (symbol_id, rules) in &self.grammar.rules {
            debug_file_writeln!(
                debug_file,
                "  Symbol {:?} has {} rules:",
                symbol_id,
                rules.len()
            );
            for rule in rules {
                // Derived Debug recurses through raw composite symbols.
                // Validation below must get the chance to diagnose them.
                if rule.rhs.iter().all(|s| {
                    matches!(
                        s,
                        Symbol::Terminal(_)
                            | Symbol::NonTerminal(_)
                            | Symbol::External(_)
                            | Symbol::Epsilon
                    )
                }) {
                    debug_file_writeln!(debug_file, "    {:?} -> {:?}", rule.lhs, rule.rhs);
                } else {
                    debug_file_writeln!(debug_file, "    {:?} -> <unnormalized rule>", rule.lhs);
                }
            }

            if let Some(name) = self.grammar.rule_names.get(symbol_id) {
                if rules.len() == 1 && rules[0].rhs.len() == 1 {
                    if let Symbol::Terminal(_) = &rules[0].rhs[0] {
                        wrappers_with_rules += 1;
                        debug_file_writeln!(
                            debug_file,
                            "    -> This appears to be a desugared wrapper"
                        );
                    }
                } else if rules.is_empty() {
                    wrappers_without_rules.push((symbol_id, name.clone()));
                }
            }
        }

        if !wrappers_without_rules.is_empty() {
            debug_file_writeln!(
                debug_file,
                "WARNING: {} non-terminals have no rules:",
                wrappers_without_rules.len()
            );
            for (id, name) in &wrappers_without_rules {
                debug_file_writeln!(debug_file, "  - Symbol {:?}: {}", id, name);
            }
        }

        debug_file_writeln!(
            debug_file,
            "Debug: Found {} desugared wrappers",
            wrappers_with_rules
        );
    }

    fn write_parse_table_debug(
        &self,
        parse_table: &ParseTable,
        unmapped: &[&SymbolId],
        debug_file: &mut Option<fs::File>,
    ) {
        debug_file_writeln!(
            debug_file,
            "Debug: Parse table has {} states, {} symbols",
            parse_table.state_count,
            parse_table.symbol_count
        );
        debug_file_writeln!(
            debug_file,
            "Debug: token_count={}, external_token_count={}",
            parse_table.token_count,
            parse_table.external_token_count
        );
        debug_file_writeln!(
            debug_file,
            "Debug: Action table has {} entries",
            parse_table.action_table.len()
        );
        debug_file_writeln!(
            debug_file,
            "Debug: Goto table has {} entries",
            parse_table.goto_table.len()
        );

        self.write_terminal_mapping_debug(unmapped, debug_file);
        self.write_action_table_debug(parse_table, debug_file);
    }

    fn write_terminal_mapping_debug(
        &self,
        unmapped_terminals: &[&SymbolId],
        debug_file: &mut Option<fs::File>,
    ) {
        if !unmapped_terminals.is_empty() {
            debug_file_writeln!(
                debug_file,
                "ERROR: {} terminals not in symbol_to_index:",
                unmapped_terminals.len()
            );
            for tid in unmapped_terminals {
                let name = self
                    .grammar
                    .tokens
                    .get(*tid)
                    .map(|t| t.name.as_str())
                    .unwrap_or("<unknown>");
                debug_file_writeln!(debug_file, "  - Token {:?}: {}", tid, name);
            }
        }
    }

    fn write_action_table_debug(
        &self,
        parse_table: &ParseTable,
        debug_file: &mut Option<fs::File>,
    ) {
        debug_file_writeln!(debug_file, "Debug: Action table contents:");
        for (state_idx, state_actions) in parse_table.action_table.iter().enumerate() {
            debug_file_writeln!(debug_file, "  State {}: {:?}", state_idx, state_actions);
        }

        for (state_idx, actions) in parse_table.action_table.iter().enumerate() {
            let non_error_actions: Vec<_> = actions
                .iter()
                .enumerate()
                .filter(|(_, a)| !a.is_empty())
                .collect();
            if !non_error_actions.is_empty() {
                debug_file_writeln!(
                    debug_file,
                    "Debug: State {} has {} non-error actions",
                    state_idx,
                    non_error_actions.len()
                );
            }
        }
    }

    fn write_state_zero_debug(&self, parse_table: &ParseTable) {
        let Some(state0_actions) = parse_table.action_table.first() else {
            return;
        };

        debug_trace!(
            "State 0 debug: {} action cells, {} tokens",
            state0_actions.len(),
            self.grammar.tokens.len()
        );

        let mut token_actions = 0;
        for (symbol_idx, action_cell) in state0_actions.iter().enumerate() {
            if !action_cell.is_empty() {
                for (sym_id, idx) in &parse_table.symbol_to_index {
                    if *idx == symbol_idx && self.grammar.tokens.contains_key(sym_id) {
                        token_actions += 1;
                        break;
                    }
                }
            }
        }

        if token_actions > 0 {
            debug_trace!(
                "State 0 has {} token actions - parser can accept input ✓",
                token_actions
            );
        } else {
            debug_trace!("WARNING: State 0 has no token actions - parser cannot accept input!");
        }
    }
}

/// The automaton appends an EOF symbol and an augmented start symbol.
pub(super) const MAX_AUTOMATON_SYMBOL: u16 = u16::MAX - 2;

/// Refuse a grammar whose IDs leave no room for the automaton's own symbols
/// before any set or table is computed.
fn ensure_symbols_fit_automaton(grammar: &Grammar) -> Result<()> {
    let highest = grammar
        .tokens
        .keys()
        .chain(grammar.rules.keys())
        .chain(grammar.rule_names.keys())
        .chain(grammar.externals.iter().map(|external| &external.symbol_id))
        .map(|symbol| symbol.0)
        .max()
        .unwrap_or(0);
    if highest > MAX_AUTOMATON_SYMBOL {
        return Err(adze_ir::GrammarError::SymbolSpaceExhausted).with_context(|| {
            format!(
                "grammar '{}' uses SymbolId {highest}, maximum {MAX_AUTOMATON_SYMBOL} \
                 for parser generation (EOF and the augmented start need two more)",
                grammar.name
            )
        });
    }
    Ok(())
}

/// Take the mark for the scanner from the token of `column` in `state`.
fn ask_later(table: &mut ParseTable, grammar: &Grammar, state: usize, column: usize) {
    let symbol = table.index_to_symbol.get(column).copied();
    let Some(row) = table.external_scanner_states.get_mut(state) else {
        return;
    };
    for (slot, external) in row.iter_mut().zip(&grammar.externals) {
        *slot &= Some(external.symbol_id) != symbol;
    }
    let row = row.clone();
    // Up to 16 slots a mode is a mask, and with more it is the number of a set.
    let mode = if row.len() <= u16::BITS as usize {
        let slots = row.iter().enumerate().filter(|(_, asked)| **asked);
        slots.fold(0, |mask, (slot, _)| mask | (1u16 << slot))
    } else if row.contains(&true) {
        let modes = || table.lex_modes.iter().map(|mode| mode.external_lex_state);
        let mut known = table
            .external_scanner_states
            .iter()
            .zip(modes())
            .enumerate();
        let same = known.find(|(other, (set, _))| *other != state && **set == row);
        same.map_or_else(
            || modes().max().unwrap_or(0).saturating_add(1),
            |(_, (_, mode))| mode,
        )
    } else {
        0
    };
    if let Some(known) = table.lex_modes.get_mut(state) {
        known.external_lex_state = mode;
    }
}

/// The states that an action goes on to.
fn shifts(cell: &ActionCell) -> Vec<StateId> {
    let mut pending: Vec<&Action> = cell.iter().collect();
    let mut targets = Vec::new();
    while let Some(action) = pending.pop() {
        match action {
            Action::Shift(target) => targets.push(*target),
            Action::Fork(branches) => pending.extend(branches),
            _ => {}
        }
    }
    targets
}

/// Whether `short` ends a rule that leaves out the token in front of `behind`.
fn skips(table: &ParseTable, short: &Action, behind: &ActionCell) -> bool {
    let rule = |action: &Action| match action {
        Action::Reduce(id) => table.rules.get(usize::from(id.0)),
        _ => None,
    };
    rule(short).is_some_and(|short| {
        behind.iter().filter_map(rule).any(|whole| {
            whole.lhs == short.lhs && Some(whole.rhs_len) == short.rhs_len.checked_add(1)
        })
    })
}

fn without_shifts(cell: &mut ActionCell) {
    for action in cell.iter_mut() {
        if let Action::Fork(branches) = action {
            branches.retain(|branch| !matches!(branch, Action::Shift(_)));
        }
    }
    cell.retain(|action| match action {
        Action::Shift(_) => false,
        Action::Fork(branches) => !branches.is_empty(),
        _ => true,
    });
}

/// Whether an imported grammar leaves most of its decisions open, scanner
/// tokens included, as the inline grammar of Markdown does. Its readings ask
/// the scanner for different tokens at one place and get different answers.
/// Which reading wins then depends on when Tree-sitter drops each of them, so
/// the parser has to take the same steps.
fn contested_scanner(table: &ParseTable, grammar: &Grammar) -> bool {
    fn leaves(cell: &ActionCell) -> (usize, usize) {
        cell.iter()
            .fold((0, 0), |(all, shifts), action| match action {
                Action::Fork(branches) => {
                    let (more, more_shifts) = leaves(branches);
                    (all + more, shifts + more_shifts)
                }
                Action::Shift(_) => (all + 1, shifts + 1),
                _ => (all + 1, shifts),
            })
    }
    let cells = table.action_table.iter().flatten();
    let conflicts = cells.filter(|cell| leaves(cell).0 > 1).count();
    if conflicts <= table.state_count {
        return false;
    }
    let externals = grammar.externals.iter();
    let columns: BTreeSet<_> = externals
        .filter_map(|external| table.symbol_to_index.get(&external.symbol_id))
        .collect();
    let open = |row: &Vec<ActionCell>| {
        let cells = columns.iter().filter_map(|&&column| row.get(column));
        let open = cells
            .map(leaves)
            .filter(|&(all, shifts)| shifts > 0 && all > shifts);
        open.count()
    };
    let states = |least| {
        table
            .action_table
            .iter()
            .filter(move |row| open(row) >= least)
    };
    // The other published grammars that agree with Tree-sitter stay below this.
    if conflicts > 2 * table.state_count && states(1).next().is_some() {
        return true;
    }
    // One state of 85 in Markdown's inline grammar. Among the other published
    // grammars, Kotlin comes closest with one of 350.
    states(2).count().saturating_mul(200) > table.state_count
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_ir::{ExternalToken, RuleId, StateId};

    /// Eight hundred states with two scanner tokens. The parser can go on with
    /// both in several ways in some of them, and has several ways to go on with
    /// `others` more tokens in each.
    fn contested(states: usize, others: usize) -> bool {
        const STATES: usize = 800;
        let mut grammar = Grammar::new("scanned".to_owned());
        let mut table = ParseTable {
            state_count: STATES,
            ..ParseTable::default()
        };
        for column in 0..2 {
            let symbol_id = SymbolId(column as u16 + 1);
            table.symbol_to_index.insert(symbol_id, column);
            grammar.externals.push(ExternalToken {
                name: format!("scanned_{column}"),
                symbol_id,
            });
        }
        let open = || vec![Action::Shift(StateId(1)), Action::Reduce(RuleId(0))];
        table.action_table = (0..STATES)
            .map(|state| {
                let scanned = if state < states { open() } else { Vec::new() };
                let mut row = vec![scanned; 2];
                row.extend(std::iter::repeat_with(open).take(others));
                row
            })
            .collect();
        contested_scanner(&table, &grammar)
    }

    #[test]
    fn many_open_scanner_tokens_among_many_conflicts_need_tree_sitter_steps() {
        // As often as in Markdown's inline grammar.
        assert!(contested(10, 1));
        // As often as in Kotlin's.
        assert!(!contested(2, 1));
        // Few conflicts apart from those.
        assert!(!contested(10, 0));
        // One state is enough where most decisions are open.
        assert!(contested(1, 2));
        assert!(!contested(0, 3));
    }

    /// Import a `grammar.json` with `rules` and `externals`.
    fn imported(externals: serde_json::Value, rules: serde_json::Value) -> BuildPipeline {
        let document = serde_json::json!({
            "name": "demo", "rules": rules, "extras": [], "externals": externals,
        });
        let flat = crate::grammar_js::import_grammar_json(document).unwrap();
        BuildPipeline::from_flat(flat, BuildOptions::default()).unwrap()
    }

    #[test]
    fn an_import_without_its_scanner_names_the_tokens() {
        let symbol = |name| serde_json::json!({ "type": "SYMBOL", "name": name });
        let names = ["_indent", "_dedent", "text", "stop"];
        let members = names.map(symbol);
        let rules = serde_json::json!({ "document": { "type": "SEQ", "members": members } });
        let mut pipeline = imported(serde_json::json!(members), rules);
        let warning = pipeline.missing_scanner_warning().unwrap();
        for part in [
            "grammar 'demo'",
            "`_indent`, `_dedent`, `text` and others",
            "src/scanner.c",
        ] {
            assert!(warning.contains(part), "{warning}");
        }

        let directory = tempfile::tempdir().unwrap();
        let directories = [directory.path().to_owned()];
        std::fs::write(
            directory.path().join("scanner.c"),
            "void tree_sitter_demo_external_scanner_scan(void) {}",
        )
        .unwrap();
        pipeline = pipeline
            .with_c_scanner(&directories, ScannerBuild::Scanner)
            .unwrap();
        assert_eq!(pipeline.missing_scanner_warning(), None);
    }

    #[test]
    fn a_missing_scanner_matters_only_for_tokens_that_need_it() {
        let symbol = |name| serde_json::json!({ "type": "SYMBOL", "name": name });
        let brace = serde_json::json!({ "type": "STRING", "value": "}" });
        let sentinel = symbol("error_sentinel");
        let externals = serde_json::json!([brace, sentinel, symbol("text")]);
        let warning = |parts: serde_json::Value| {
            let rules = serde_json::json!({ "document": { "type": "SEQ", "members": parts } });
            imported(externals.clone(), rules).missing_scanner_warning()
        };
        assert_eq!(warning(serde_json::json!([brace])), None);
        let needed = warning(serde_json::json!([symbol("text"), brace])).unwrap();
        assert!(needed.contains("reads `text` with"), "{needed}");
    }

    #[test]
    fn a_scanner_token_between_other_tokens_needs_the_scanner() {
        let document = serde_json::json!({
            "name": "demo",
            "rules": { "document": { "type": "STRING", "value": "x" } },
            "extras": [{ "type": "SYMBOL", "name": "comment" }],
            "externals": [{ "type": "SYMBOL", "name": "comment" }],
        });
        let flat = crate::grammar_js::import_grammar_json(document).unwrap();
        let pipeline = BuildPipeline::from_flat(flat, BuildOptions::default()).unwrap();
        let warning = pipeline.missing_scanner_warning().unwrap();
        assert!(warning.contains("reads `comment` with"), "{warning}");
    }

    #[test]
    fn an_import_with_conflicts_asks_for_glr() {
        let symbol = |name| serde_json::json!({ "type": "SYMBOL", "name": name });
        let text = |value| serde_json::json!({ "type": "STRING", "value": value });
        let sum = |between: serde_json::Value| {
            serde_json::json!({ "sum": { "type": "CHOICE", "members": [
                text("n"),
                { "type": "SEQ", "members": [symbol("sum"), between, text("n")] },
            ] } })
        };
        let build = |rules| {
            let directory = tempfile::tempdir().unwrap();
            let mut pipeline = imported(serde_json::json!([]), rules);
            pipeline.options.out_dir = directory.path().to_string_lossy().into_owned();
            pipeline.run().unwrap()
        };
        assert_eq!(missing_glr_warning(&build(sum(text("+"))), false), None);

        let open = serde_json::json!({ "sum": { "type": "CHOICE", "members": [
            text("n"),
            { "type": "SEQ", "members": [symbol("sum"), text("+"), symbol("sum")] },
        ] } });
        let result = build(open);
        assert!(
            missing_glr_warning(&result, false)
                .is_some_and(|text| text.contains("grammar 'demo' has conflicts"))
        );
        assert_eq!(missing_glr_warning(&result, true), None);
    }

    #[test]
    fn a_pattern_is_named_without_its_prefix() {
        let token = |name: &str| Token {
            name: name.to_owned(),
            pattern: TokenPattern::Regex("x".to_owned()),
            fragile: false,
        };
        assert_eq!(token_name(&token("_/(?-U)(a|b)/")), "(a|b)");
        assert_eq!(token_name(&token("_newline")), "_newline");
    }
}
