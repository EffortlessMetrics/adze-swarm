//! Query one selected GLR tree for each of three small JSON fixtures.
//! Run with `cargo run -p adze --features query --example query_demo`.
//!
//! This example uses the legacy GLR subtree API on a small, unaliased
//! grammar. For document-backed matching, see the parser cookbook.

use std::{error::Error, ops::Range};

use adze::{
    glr_lexer::GLRLexer,
    glr_parser::GLRParser,
    glr_query::{QueryCursor, QueryParser, Subtree},
    subtree::Subtree as ParsedTree,
};
use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
use adze_ir::{Grammar, builder::GrammarBuilder};

const OBJECT: &str = r#"{"name": "John", "age": 30}"#;
const ARRAY: &str = r#"[1, 2, 3, "hello", true]"#;
const NESTED: &str = r#"{"users": [{"id": 1}, {"id": 2}]}"#;

// The fixtures only need unescaped strings, unsigned integers, true,
// nonempty objects and nonempty arrays.
fn grammar() -> Result<Grammar, Box<dyn Error>> {
    Ok(GrammarBuilder::new("query_demo")
        .token("lbrace", "{")
        .token("rbrace", "}")
        .token("lbracket", "[")
        .token("rbracket", "]")
        .token("colon", ":")
        .token("comma", ",")
        .token("string", r#"/"[^"\\\r\n]*"/"#)
        .token("number", "/[0-9]+/")
        .token("true", "true")
        .rule("source_file", vec!["value"])
        .rule("value", vec!["string"])
        .rule("value", vec!["number"])
        .rule("value", vec!["true"])
        .rule("value", vec!["object"])
        .rule("value", vec!["array"])
        .rule("object", vec!["lbrace", "pairs", "rbrace"])
        .rule("pairs", vec!["pair"])
        .rule("pairs", vec!["pairs", "comma", "pair"])
        .rule("pair", vec!["string", "colon", "value"])
        .rule("array", vec!["lbracket", "elements", "rbracket"])
        .rule("elements", vec!["value"])
        .rule("elements", vec!["elements", "comma", "value"])
        .start("source_file")
        .try_build()?)
}

// Preserve the selected parser node's symbol, byte range and child order
// in the smaller tree shape used by glr_query.
fn query_tree(node: &ParsedTree) -> Subtree {
    Subtree {
        symbol: node.node.symbol_id,
        start_byte: node.node.byte_range.start,
        end_byte: node.node.byte_range.end,
        children: node
            .children
            .iter()
            .map(|edge| query_tree(&edge.subtree))
            .collect(),
    }
}

fn parse(grammar: &Grammar, input: &str) -> Result<Subtree, Box<dyn Error>> {
    let table = build_lr1_automaton(grammar, &FirstFollowSets::compute(grammar)?)?;
    let mut parser = GLRParser::new(table, grammar.clone());
    let mut lexer = GLRLexer::new(grammar, input.to_owned())?;
    for token in lexer.tokenize_all() {
        parser.process_token(token.symbol_id, &token.text, token.byte_offset);
    }
    if let Some((start, end)) = lexer.invalid_span() {
        return Err(format!("Unexpected input at bytes {start}..{end}").into());
    }
    parser.process_eof(input.len());
    let root = parser.finish()?;
    if root.node.symbol_id != parser.start_symbol_id()
        || root.node.is_error
        || root.node.byte_range != (0..input.len())
    {
        return Err("Expected a complete tree".into());
    }
    Ok(query_tree(&root))
}

#[derive(Debug, PartialEq, Eq)]
struct Summary {
    strings: usize,
    numbers: usize,
    arrays: usize,
    pairs: Vec<(Range<usize>, Range<usize>)>,
}

fn query(grammar: &Grammar, input: &str) -> Result<Summary, Box<dyn Error>> {
    let tree = parse(grammar, input)?;
    let cursor = QueryCursor::new();
    let leaves = QueryParser::new(grammar, "(string) (number)").parse()?;
    let mut counts = [0, 0];
    for found in cursor.matches(&leaves, &tree) {
        counts[found.pattern_index] += 1;
    }
    let arrays = QueryParser::new(grammar, "(array)").parse()?;
    let pattern =
        QueryParser::new(grammar, "(pair (string) @key (colon) (value) @value)").parse()?;
    let mut pairs = Vec::new();
    for found in cursor.matches(&pattern, &tree) {
        let [key, value] = found.captures.as_slice() else {
            return Err("Expected two captures per pair".into());
        };
        if key.index != pattern.capture_names["key"]
            || value.index != pattern.capture_names["value"]
        {
            return Err("Unexpected capture order".into());
        }
        pairs.push((
            key.subtree.start_byte..key.subtree.end_byte,
            value.subtree.start_byte..value.subtree.end_byte,
        ));
    }
    Ok(Summary {
        strings: counts[0],
        numbers: counts[1],
        arrays: cursor.matches(&arrays, &tree).count(),
        pairs,
    })
}

fn main() -> Result<(), Box<dyn Error>> {
    let grammar = grammar()?;
    for input in [OBJECT, ARRAY, NESTED] {
        let result = query(&grammar, input)?;
        println!("{input}");
        println!(
            "  strings = {}, numbers = {}, arrays = {}",
            result.strings, result.numbers, result.arrays
        );
        for (key, value) in result.pairs {
            println!("  {} = {}", &input[key], &input[value]);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_each_parsed_input() -> Result<(), Box<dyn Error>> {
        let grammar = grammar()?;
        assert_eq!(
            query(&grammar, OBJECT)?,
            Summary {
                strings: 3,
                numbers: 1,
                arrays: 0,
                pairs: vec![(1..7, 9..15), (17..22, 24..26)],
            }
        );
        assert_eq!(
            query(&grammar, ARRAY)?,
            Summary {
                strings: 1,
                numbers: 3,
                arrays: 1,
                pairs: vec![],
            }
        );
        assert_eq!(
            query(&grammar, NESTED)?,
            Summary {
                strings: 3,
                numbers: 2,
                arrays: 1,
                pairs: vec![(1..8, 10..32), (12..16, 18..19), (23..27, 29..30)],
            }
        );
        Ok(())
    }

    #[test]
    fn preserves_utf8_byte_offsets() -> Result<(), Box<dyn Error>> {
        let input = r#"{"λ": "é"}"#;
        let result = query(&grammar()?, input)?;
        assert_eq!(result.pairs, [(1..5, 7..11)]);
        Ok(())
    }

    #[test]
    fn distinguishes_wildcards_from_unknown_names() -> Result<(), Box<dyn Error>> {
        let grammar = grammar()?;
        let tree = parse(&grammar, OBJECT)?;
        let wildcard = QueryParser::new(&grammar, "(pair (string) (colon) (_) @item)").parse()?;
        let cursor = QueryCursor::new();
        let values: Vec<_> = cursor
            .matches(&wildcard, &tree)
            .flat_map(|found| found.captures)
            .map(|capture| &OBJECT[capture.subtree.start_byte..capture.subtree.end_byte])
            .collect();
        assert_eq!(values, [r#""John""#, "30"]);
        assert!(matches!(
            QueryParser::new(&grammar, "(missing)").parse(),
            Err(adze::glr_query::QueryError::UnknownNodeType(name)) if name == "missing"
        ));
        Ok(())
    }

    #[test]
    fn rejects_incomplete_and_trailing_input() -> Result<(), Box<dyn Error>> {
        let grammar = grammar()?;
        assert!(query(&grammar, r#"{"key": "#).is_err());
        let error = query(&grammar, r#"{"id": 1}@"#).unwrap_err();
        assert_eq!(error.to_string(), "Unexpected input at bytes 9..10");
        Ok(())
    }
}
