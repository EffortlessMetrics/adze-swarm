//! Decoded parse tables, shared by every parse of the same language.
//!
//! A generated language is immutable and lives as long as the program, so its
//! decoded table never changes either. Decoding used to run on every call and
//! cost far more than parsing a small file.

use super::EngineDispatch;
use crate::document::{EngineSymbols, LanguageMetadata, SharedLanguageMetadata};
use crate::generated_identity::{NativeIdentityError, NativeLanguageIdentityV1};
use crate::generated_schema::{GeneratedLanguageDescriptorV2, GeneratedSchemaError};
use crate::pure_parser::TSLanguage;
use adze_glr_core::ParseTable;
use adze_glr_core::conflict_inspection::cell_has_conflict;
use adze_glr_core::tables::PackedCells;
#[cfg(feature = "glr")]
use adze_glr_core::tables::{Notes, Tables};
use std::collections::{HashMap, HashSet};
use std::sync::{OnceLock, PoisonError, RwLock};

/// One language's decoded table and the engine chosen from it.
pub(super) struct DecodedLanguage {
    /// Describes the language in public symbol IDs. It has no action and GOTO
    /// cells: these are by far the largest part, and no engine reads them here.
    pub(super) table: ParseTable,
    /// The table that the GLR driver runs. Empty when `dispatch` is
    /// deterministic, because that engine reads the generated tables directly.
    #[cfg(feature = "glr")]
    execution: ParseTable,
    /// The cells of `execution`, unless it has its own.
    #[cfg(feature = "glr")]
    cells: Option<PackedCells>,
    /// What the engine keeps about `execution`.
    #[cfg(feature = "glr")]
    notes: Notes,
    pub(super) dispatch: EngineDispatch,
    /// What documents record about the language.
    pub(super) metadata: SharedLanguageMetadata,
    /// The symbols of `adze-engine`, if that runs this parser.
    pub(super) engine: Option<EngineSymbols>,
    #[cfg(feature = "glr")]
    readings: Option<Readings>,
}

/// How the GLR driver finds the other readings of a text whose tree the engine
/// made. Few programs ask, so its tables are decoded then.
#[cfg(feature = "glr")]
struct Readings {
    language: &'static TSLanguage,
    identity: Option<NativeLanguageIdentityV1>,
    decoded: OnceLock<Box<DecodedLanguage>>,
}

/// Identifies one language and the facts supplied with it. All of them are
/// immutable statics, so an address stands for its contents.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    language: usize,
    identity: Option<IdentityKey>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct IdentityKey {
    language: usize,
    version: u32,
    public_symbols: (usize, usize),
    analysis_start: u16,
    document_start: u16,
}

type Slot = OnceLock<DecodedLanguage>;

static DECODED: OnceLock<RwLock<HashMap<Key, &'static Slot>>> = OnceLock::new();
static VALID_DESCRIPTORS: OnceLock<RwLock<HashSet<usize>>> = OnceLock::new();

impl DecodedLanguage {
    fn for_start(
        language: &'static TSLanguage,
        identity: Option<&NativeLanguageIdentityV1>,
    ) -> Self {
        let Some(engine) = language.engine() else {
            return Self::for_tables(language, identity);
        };
        let mut table = match identity {
            // Nobody reads the states of this table, and they are nearly all
            // of it.
            Some(identity) => {
                let stateless = TSLanguage {
                    state_count: 0,
                    large_state_count: 0,
                    ..*language
                };
                identity.decode_validated(Box::leak(Box::new(stateless)))
            }
            None => crate::decoder::decode_parse_table(language),
        };
        table.action_table = Vec::new();
        table.goto_table = Vec::new();
        table.external_scanner_states = Vec::new();
        let kinds = LanguageMetadata::node_kinds(&table.grammar, &table, |id| {
            super::public_table_symbol_id(language, &table, id)
        });
        Self {
            engine: Some(EngineSymbols::new(engine, &kinds, &table.field_names)),
            table,
            #[cfg(feature = "glr")]
            execution: ParseTable::default(),
            #[cfg(feature = "glr")]
            cells: None,
            #[cfg(feature = "glr")]
            notes: Notes::default(),
            dispatch: EngineDispatch::TreeEngine,
            metadata: SharedLanguageMetadata::default(),
            #[cfg(feature = "glr")]
            readings: Some(Readings {
                language,
                identity: identity.copied(),
                decoded: OnceLock::new(),
            }),
        }
    }

    /// For the engines that run Adze's own tables.
    fn for_tables(
        language: &'static TSLanguage,
        identity: Option<&NativeLanguageIdentityV1>,
    ) -> Self {
        let Some(identity) = identity else {
            return Self::new(language, crate::decoder::decode_parse_table(language));
        };
        match identity.decode_packed(language) {
            Some((table, cells)) => Self::from_packed(language, table, cells),
            None => Self::new(language, identity.decode_validated(language)),
        }
    }

    fn new(language: &'static TSLanguage, mut table: ParseTable) -> Self {
        let has_conflicts = super::parse_table_has_conflicts(&table);
        let dispatch = super::choose_table_engine(language, table.state_count, has_conflicts);
        let cells = (
            std::mem::take(&mut table.action_table),
            std::mem::take(&mut table.goto_table),
            std::mem::take(&mut table.external_scanner_states),
        );
        #[cfg(not(feature = "glr"))]
        drop(cells);
        #[cfg(feature = "glr")]
        let execution = if dispatch == EngineDispatch::DeterministicLr {
            ParseTable::default()
        } else {
            let mut execution = table.clone();
            (
                execution.action_table,
                execution.goto_table,
                execution.external_scanner_states,
            ) = cells;
            crate::glr_streaming_runtime::prepare_dispatched_table(
                language, execution, dispatch, None,
            )
        };
        Self {
            table,
            #[cfg(feature = "glr")]
            execution,
            #[cfg(feature = "glr")]
            cells: None,
            #[cfg(feature = "glr")]
            notes: Notes::default(),
            dispatch,
            metadata: SharedLanguageMetadata::default(),
            engine: None,
            #[cfg(feature = "glr")]
            readings: None,
        }
    }

    /// As [`Self::new`], for a table with its cells apart.
    #[cfg_attr(not(feature = "glr"), allow(unused_mut))]
    fn from_packed(
        language: &'static TSLanguage,
        mut table: ParseTable,
        mut cells: PackedCells,
    ) -> Self {
        let has_conflicts = cells.lists().any(cell_has_conflict);
        let dispatch = super::choose_table_engine(language, table.state_count, has_conflicts);
        let scanner_states = std::mem::take(&mut table.external_scanner_states);
        #[cfg(not(feature = "glr"))]
        drop((scanner_states, cells));
        #[cfg(feature = "glr")]
        let (execution, cells) = if dispatch == EngineDispatch::DeterministicLr {
            (ParseTable::default(), None)
        } else {
            let mut execution = table.clone();
            execution.external_scanner_states = scanner_states;
            let execution = crate::glr_streaming_runtime::prepare_dispatched_table(
                language,
                execution,
                dispatch,
                Some(&mut cells),
            );
            cells.finish();
            (execution, Some(cells))
        };
        Self {
            table,
            #[cfg(feature = "glr")]
            execution,
            #[cfg(feature = "glr")]
            cells,
            #[cfg(feature = "glr")]
            notes: Notes::default(),
            dispatch,
            metadata: SharedLanguageMetadata::default(),
            engine: None,
            #[cfg(feature = "glr")]
            readings: None,
        }
    }

    /// The tables that find every reading of a text.
    #[cfg(feature = "glr")]
    pub(super) fn for_readings(&self) -> &Self {
        match &self.readings {
            None => self,
            Some(Readings {
                language,
                identity,
                decoded,
            }) => decoded.get_or_init(|| Box::new(Self::for_tables(language, identity.as_ref()))),
        }
    }

    /// The table that the GLR driver runs.
    #[cfg(feature = "glr")]
    pub(super) fn execution(&self) -> Tables<'_> {
        let tables = match &self.cells {
            Some(cells) => Tables::packed(&self.execution, cells),
            None => (&self.execution).into(),
        };
        tables.with_notes(&self.notes)
    }
}

/// The table for a language without a checked identity. Its start is inferred.
pub(super) fn for_language(language: &'static TSLanguage) -> &'static DecodedLanguage {
    let key = Key {
        language: std::ptr::from_ref(language).addr(),
        identity: None,
    };
    slot(key).get_or_init(|| DecodedLanguage::for_start(language, None))
}

/// The table for a language with a checked identity.
///
/// The first call with this identity validates it. An invalid one is never
/// stored, so it is refused every time.
pub(super) fn for_identity(
    language: &'static TSLanguage,
    identity: &NativeLanguageIdentityV1,
) -> Result<&'static DecodedLanguage, NativeIdentityError> {
    let key = Key {
        language: std::ptr::from_ref(language).addr(),
        identity: Some(IdentityKey {
            language: std::ptr::from_ref(identity.language).addr(),
            version: identity.version,
            public_symbols: (
                identity.public_symbols.as_ptr().addr(),
                identity.public_symbols.len(),
            ),
            analysis_start: identity.analysis_start,
            document_start: identity.document_start,
        }),
    };
    if let Some(decoded) = known(key).and_then(OnceLock::get) {
        return Ok(decoded);
    }
    identity.validate_for(language)?;
    Ok(slot(key).get_or_init(|| DecodedLanguage::for_start(language, Some(identity))))
}

/// Validate a generated descriptor unless it was accepted before.
pub(super) fn validate_descriptor(
    descriptor: &'static GeneratedLanguageDescriptorV2,
) -> Result<(), GeneratedSchemaError> {
    let address = std::ptr::from_ref(descriptor).addr();
    let valid = VALID_DESCRIPTORS.get_or_init(Default::default);
    if valid
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(&address)
    {
        return Ok(());
    }
    descriptor.validate()?;
    valid
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(address);
    Ok(())
}

fn known(key: Key) -> Option<&'static Slot> {
    DECODED
        .get_or_init(Default::default)
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
        .copied()
}

/// The place for one language's table. Callers fill it after this returns, so
/// that decoding a large language delays only the callers that need it.
fn slot(key: Key) -> &'static Slot {
    known(key).unwrap_or_else(|| {
        DECODED
            .get_or_init(Default::default)
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(key)
            // Kept for the life of the program, like the language itself.
            .or_insert_with(|| Box::leak(Box::default()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::__private::{parse_document, parse_document_with_identity};
    use crate::document::AdzeDocument;
    use crate::errors::ParseErrorReason;
    use crate::pure_parser::work_budget_tests::{eof_unwind_language, unary_cycle_language};

    fn copy_of(language: &TSLanguage) -> &'static TSLanguage {
        Box::leak(Box::new(*language))
    }

    #[test]
    fn test_each_language_is_decoded_once_across_threads() {
        let languages = [
            copy_of(eof_unwind_language()),
            copy_of(unary_cycle_language()),
        ];
        let start = std::sync::Barrier::new(8);
        let seen = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        languages.map(|language| std::ptr::from_ref(for_language(language)).addr())
                    })
                })
                .collect();
            workers
                .into_iter()
                .map(|worker| worker.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert_ne!(seen[0][0], seen[0][1]);
        assert!(seen.iter().all(|tables| *tables == seen[0]));
    }

    #[test]
    fn test_kept_table_matches_a_fresh_one_without_its_cells() {
        let language = copy_of(eof_unwind_language());
        let fresh = crate::decoder::decode_parse_table(language);
        assert!(!fresh.action_table.is_empty());
        let kept = for_language(language);
        assert_eq!(kept.dispatch, EngineDispatch::DeterministicLr);
        assert!(kept.table.action_table.is_empty());
        assert!(kept.table.goto_table.is_empty());
        assert_eq!(kept.table.start_symbol, fresh.start_symbol);
        assert_eq!(kept.table.symbol_to_index, fresh.symbol_to_index);
        assert_eq!(kept.table.field_names, fresh.field_names);
    }

    #[cfg(feature = "glr")]
    #[test]
    fn test_conflicted_language_keeps_one_prepared_table() {
        use adze_glr_core::Action;

        let mut language = *eof_unwind_language();
        let mode = crate::pure_parser::TSLexState {
            lex_state: 0,
            external_lex_state: 0,
        };
        let modes = vec![mode; language.state_count as usize];
        language.lex_modes = modes.leak().as_ptr();
        let language = copy_of(&language);
        assert!(for_language(language).execution.action_table.is_empty());
        let mut fresh = crate::decoder::decode_parse_table(language);
        let cell = fresh
            .action_table
            .iter_mut()
            .flatten()
            .find(|cell| matches!(cell[..], [Action::Shift(_)]))
            .unwrap();
        cell.push(Action::Reduce(adze_ir::RuleId(0)));

        let kept = DecodedLanguage::new(language, fresh.clone());
        assert_eq!(kept.dispatch, EngineDispatch::StreamingGlr);
        assert!(kept.table.action_table.is_empty());
        assert!(kept.table.goto_table.is_empty());
        let prepared = crate::glr_streaming_runtime::prepare_streaming_parse_table(language, fresh);
        assert_eq!(format!("{:?}", kept.execution), format!("{prepared:?}"));
    }

    #[test]
    fn test_documents_share_metadata_only_for_the_same_name() {
        let language = copy_of(eof_unwind_language());
        let parse = |name| parse_document("aa", || language, name).unwrap();
        let metadata = |document: &AdzeDocument| std::ptr::from_ref(document.language()).addr();
        let (first, second, other) = (parse("first"), parse("first"), parse("other"));
        assert_eq!(metadata(&first), metadata(&second));
        assert_ne!(metadata(&first), metadata(&other));
        assert_eq!(other.language().name(), "other");
        assert_eq!(first.language().symbols(), other.language().symbols());
    }

    #[test]
    fn test_an_invalid_identity_is_refused_every_time() {
        let language = eof_unwind_language();
        let identity = NativeLanguageIdentityV1 {
            language,
            version: 2,
            public_symbols: &[],
            analysis_start: 2,
            document_start: 2,
        };
        // An inferred table for the same language must not stand in for it.
        for_language(language);
        for _ in 0..2 {
            let errors = parse_document_with_identity("a", language, Some(&identity), "refused")
                .unwrap_err();
            assert!(matches!(
                errors[0].reason,
                ParseErrorReason::InvalidLanguageIdentity(NativeIdentityError::UnsupportedVersion(
                    2
                ))
            ));
        }
    }
}
