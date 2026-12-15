//! Views of a single generated arithmetic document. The playground never
//! evaluates submitted code or compiles grammar source from a request.
use crate::{ParseError, ParseResult, ParseTiming};
use adze::document::{AdzeDocument, DocumentPoint, ParseOutcome};
use adze::errors::ParseErrorReason;
use adze::ts_compat::{Language, Tree};
use anyhow::{Result, bail, ensure};
use downstream_demo::grammar::{self, Expr};
use serde::{Deserialize, Serialize};
use std::time::Instant;

pub(crate) const NAME: &str = "downstream_arithmetic";

/// One bounded editor example, independent of any runtime work limits.
pub const MAX_INPUT_BYTES: usize = 4096;
pub const MAX_OPERATORS: usize = 64;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Inspection {
    pub grammar: String,
    /// The syntax outcome can be complete even when a value fails conversion.
    pub outcome: String,
    pub typed: Option<String>,
    pub nodes: Vec<SyntaxNode>,
}

/// Preorder over the selected document. Offsets use half-open UTF-8 byte spans.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyntaxNode {
    pub kind: Option<String>,
    pub field: Option<String>,
    pub depth: usize,
    pub start: usize,
    pub end: usize,
    pub named: bool,
    pub extra: bool,
    pub error: bool,
    pub missing: bool,
}

fn nodes(document: &AdzeDocument) -> Vec<SyntaxNode> {
    let mut pending = vec![(document.tree().root(), 0)];
    let mut nodes = Vec::with_capacity(document.tree().node_count());
    while let Some((node, depth)) = pending.pop() {
        nodes.push(SyntaxNode {
            kind: node.kind_name().map(str::to_owned),
            field: node.field_name().map(str::to_owned),
            depth,
            start: node.start_byte(),
            end: node.end_byte(),
            named: node.is_named(),
            extra: node.is_extra(),
            error: node.is_error(),
            missing: node.is_missing(),
        });
        pending.extend(
            (0..node.child_count())
                .rev()
                .filter_map(|i| node.child(i).map(|child| (child, depth + 1))),
        );
    }
    nodes
}

pub(crate) fn check_input(input: &str) -> Result<()> {
    ensure!(
        input.len() <= MAX_INPUT_BYTES,
        "Use at most {MAX_INPUT_BYTES} UTF-8 bytes per playground expression."
    );
    ensure!(
        input.matches(['+', '*']).count() <= MAX_OPERATORS,
        "Use at most {MAX_OPERATORS} operators per playground expression."
    );
    Ok(())
}

pub(crate) fn parse(input: &str) -> Result<ParseResult> {
    check_input(input)?;
    let started = Instant::now();
    let document = grammar::parse_document(input).map_err(|errors| {
        let message = errors
            .first()
            .map(|error| error.display_with_source(input).to_string())
            .unwrap_or_else(|| "No document returned".to_owned());
        anyhow::anyhow!("Could not produce a syntax document. {message}")
    })?;
    let mut errors: Vec<_> = document
        .diagnostics()
        .iter()
        .map(|d| ParseError {
            message: d.message.clone(),
            line: d.point_range.start.row as usize + 1,
            column: d.point_range.start.column as usize + 1,
            offset: d.start_byte,
            length: d.end_byte.saturating_sub(d.start_byte),
        })
        .collect();
    let typed = if document.outcome() == ParseOutcome::Complete {
        match document.ast::<Expr>() {
            Ok(expr) => Some(format!("{expr:?}")),
            Err(conversion) => {
                ensure!(
                    !conversion.is_empty(),
                    "Typed extraction failed without a diagnostic."
                );
                for error in conversion {
                    // A backend or resource failure cannot satisfy a test expecting bad syntax.
                    if !matches!(error.reason, ParseErrorReason::ConversionFailed(_)) {
                        bail!(
                            "Typed extraction unavailable. {}",
                            error.display_with_source(input)
                        )
                    }
                    // Syntax and extraction diagnostics use the same LF-based
                    // byte columns, including for a lone carriage return.
                    let start = DocumentPoint::from_byte_offset(input, error.start);
                    errors.push(ParseError {
                        message: error.reason.to_string(),
                        line: start.row as usize + 1,
                        column: start.column as usize + 1,
                        offset: error.start,
                        length: error.end.saturating_sub(error.start),
                    });
                }
                None
            }
        }
    } else {
        None
    };
    let language = Language::from_ts_language(document.language().name(), grammar::language());
    let tree = Tree::from_document(language.into(), &document)
        .root_node()
        .to_sexp();
    let inspection = Inspection {
        grammar: document.language().name().into(),
        outcome: document.outcome().as_str().into(),
        typed,
        nodes: nodes(&document),
    };
    Ok(ParseResult {
        success: inspection.typed.is_some() && errors.is_empty(),
        unavailable: false,
        tree: Some(tree),
        errors,
        inspection: Some(inspection),
        visualization: None,
        timing: ParseTiming {
            total_ms: Some(started.elapsed().as_secs_f64() * 1000.0),
            ..Default::default()
        },
    })
}
