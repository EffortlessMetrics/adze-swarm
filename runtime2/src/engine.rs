//! Engine adapter for GLR-core integration
//!
//! This module provides the interface between the runtime2 parser API and the
//! GLR parsing engine. It handles tokenization, parse table validation, and
//! forest construction.

use crate::{deadline::Deadline, error::ParseError, language::Language};

#[cfg(feature = "glr")]
use adze_glr_core::{Driver, Forest as CoreForest};
#[cfg(feature = "glr")]
use std::cell::Cell;

/// Parse forest representation containing all valid parse trees.
///
/// A GLR parser produces a parse forest rather than a single tree because it
/// maintains all valid interpretations of ambiguous input. The forest structure
/// allows multiple parse paths to be represented efficiently through shared
/// subtrees.
///
/// # Variants
///
/// - `Glr`: Contains a GLR-core forest with full ambiguity support (requires `glr-core` feature)
/// - `Stub`: Placeholder when GLR features are disabled
///
/// # Example
///
/// ```ignore
/// use runtime2::engine::{parse_full, Forest};
///
/// let forest = parse_full(&language, b"1 + 2", Deadline::default())?;
/// match forest {
///     Forest::Glr(core_forest) => {
///         // Multiple parse trees may exist in the forest
///         println!("Parsed with GLR engine");
///     }
///     Forest::Stub => {
///         // GLR features not enabled
///     }
/// }
/// ```
pub enum Forest {
    #[cfg(feature = "glr")]
    Glr(CoreForest),
    #[cfg(not(feature = "glr"))]
    Stub,
}

/// Parses input from scratch using the GLR parsing engine.
///
/// This function performs a complete parse of the input bytes, constructing a
/// parse forest that represents all valid interpretations according to the
/// grammar's parse tables.
///
/// # When to Use
///
/// Nothing is reused from an earlier parse.
///
/// # Arguments
///
/// * `language` - Language definition containing parse tables and tokenizer
/// * `input` - Raw input bytes to parse (typically UTF-8 encoded source code)
/// * `deadline` - Checked before each token
///
/// # Returns
///
/// Returns a `Forest` containing all valid parse trees, or a `ParseError` if:
/// - The language is missing a parse table
/// - The language is missing a tokenizer
/// - The GLR core feature is not enabled
/// - The input contains syntax errors that cannot be recovered
/// - The deadline expired
///
/// # Example
///
/// ```ignore
/// use runtime2::{Language, engine::parse_full};
///
/// let language = Language::builder()
///     .parse_table(&PARSE_TABLE)
///     .tokenizer(|input| Box::new(tokenize(input)))
///     .symbol_names(vec!["number".to_string(), "plus".to_string()])
///     .symbol_metadata(vec![/* metadata */])
///     .build()?;
///
/// let forest = parse_full(&language, b"1 + 2 + 3", Deadline::default())?;
/// // Forest now contains all valid parse trees
/// ```
///
/// # Performance
///
/// Full parsing processes the entire input and constructs complete parse forests.
/// For large files with small edits, this can be expensive. The GLR engine
/// maintains all ambiguous interpretations, which may consume more memory than
/// deterministic parsers for highly ambiguous grammars.
pub fn parse_full(
    language: &Language,
    input: &[u8],
    deadline: Deadline,
) -> Result<Forest, ParseError> {
    #[cfg(feature = "glr")]
    {
        let parse_table = language.parse_table.ok_or_else(|| {
            ParseError::with_msg("Language missing parse table - GLR integration pending")
        })?;
        // The driver asserts this in debug builds.
        if !parse_table
            .symbol_to_index
            .contains_key(&parse_table.eof_symbol)
        {
            return Err(ParseError::with_msg(
                "Parse table has no column for the end of input",
            ));
        }
        let mut drv = Driver::new(parse_table);

        let tok_fn = language.tokenize.as_ref().ok_or_else(|| {
            ParseError::with_msg(
                "Language has no tokenizer; generated grammar must set `Language::tokenize`",
            )
        })?;
        // The driver cannot be interrupted, but it pulls one token at a time.
        // End the stream at the deadline and discard what the driver returns.
        let timed_out = Cell::new(false);
        let mut tokens = tok_fn(input);
        let toks = std::iter::from_fn(|| {
            let token = tokens.next();
            timed_out.set(deadline.expired());
            token
                .filter(|_| !timed_out.get())
                .map(|t| (t.kind, t.start, t.end))
        });

        let result = drv.parse_tokens(toks);
        if timed_out.get() {
            return Err(ParseError::timeout());
        }
        Ok(Forest::Glr(result?))
    }

    #[cfg(not(feature = "glr"))]
    {
        let _ = (language, input, deadline);
        Err(ParseError::with_msg("GLR core feature not enabled"))
    }
}
