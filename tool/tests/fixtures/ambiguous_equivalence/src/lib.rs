//! Adze and upstream Tree-sitter on input with several parses (#870, #878).
//!
//! Both parsers are generated from `grammars.rs` and read the same input. A
//! third, naive implementation lists every derivation from the rules. No tree
//! passes from one of them to another. A second Adze parser comes from the
//! same grammar written for Tree-sitter.
#![cfg(test)]

mod grammars;

use adze::document::{AdzeDocument, AdzeNode, ParseOutcome};
use adze::glr_parser::SelectionReason;
use adze::ts_compat::{Language, Parser, Tree};
use grammars::{IMPORTED, SPECS, Spec};
use std::sync::Arc;
use tree_sitter::StreamingIterator;
use tree_sitter_language::LanguageFn;

type Native = fn(&str) -> Result<AdzeDocument, Vec<adze::errors::ParseError>>;
type Upstream = unsafe extern "C" fn() -> *const ();

struct Parsers {
    native: Native,
    upstream: Upstream,
    compat: fn() -> Language,
}

include!(concat!(env!("OUT_DIR"), "/parsers.rs"));

/// Every grammar and input, with both trees.
fn each_input(mut check: impl FnMut(&Case<'_>)) {
    assert_eq!(SPECS.len(), PARSERS.len());
    for (spec, parsers) in SPECS.iter().zip(PARSERS) {
        // SAFETY: build.rs compiles each generated parser against the
        // matching runtime header and language function signature.
        let language: tree_sitter::Language =
            unsafe { LanguageFn::from_raw(parsers.upstream) }.into();
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&language).unwrap();
        for source in spec.inputs {
            check(&Case {
                spec,
                source,
                document: (parsers.native)(source).unwrap(),
                upstream: parser.parse(source, None).unwrap(),
                upstream_language: &language,
                compat: parsers.compat,
            });
        }
    }
}

struct Case<'a> {
    spec: &'static Spec,
    source: &'static str,
    document: AdzeDocument,
    upstream: tree_sitter::Tree,
    upstream_language: &'a tree_sitter::Language,
    compat: fn() -> Language,
}

impl Case<'_> {
    fn native_tree(&self) -> String {
        let mut out = String::new();
        write_native(self.document.tree().root(), &mut out);
        out
    }

    fn upstream_tree(&self) -> String {
        let mut out = String::new();
        write_upstream(self.upstream.root_node(), None, self.source, &mut out);
        out
    }
}

// One text form for all three. A token is its own text. A node is its kind
// and children, `left:sum(n)`. Offsets follow from the text, so they are
// checked separately.
fn write_native(node: AdzeNode<'_>, out: &mut String) {
    open(node.field_name(), out);
    if !node.is_named() {
        out.push_str(node.utf8_text().unwrap());
        return;
    }
    out.push_str(node.kind_name().unwrap());
    out.push('(');
    for index in 0..node.child_count() {
        write_native(node.child(index).unwrap(), out);
    }
    out.push(')');
}

fn write_upstream(
    node: tree_sitter::Node<'_>,
    field: Option<&str>,
    source: &str,
    out: &mut String,
) {
    open(field, out);
    if !node.is_named() {
        out.push_str(node.utf8_text(source.as_bytes()).unwrap());
        return;
    }
    out.push_str(node.kind());
    out.push('(');
    for index in 0..node.child_count() {
        let field = node.field_name_for_child(u32::try_from(index).unwrap());
        write_upstream(node.child(index).unwrap(), field, source, out);
    }
    out.push(')');
}

fn open(field: Option<&str>, out: &mut String) {
    if !out.is_empty() && !out.ends_with('(') {
        out.push(' ');
    }
    if let Some(field) = field {
        out.push_str(field);
        out.push(':');
    }
}

/// List every derivation of `text` from `symbol` with its total score,
/// straight from the rules.
fn derivations(spec: &Spec, symbol: &str, text: &str) -> Vec<(String, i32)> {
    let Some(productions) = spec.productions(symbol) else {
        return if symbol == text {
            vec![(text.to_owned(), 0)]
        } else {
            Vec::new()
        };
    };
    productions
        .iter()
        .flat_map(|production| {
            let own = i32::from(production.score.unwrap_or(0));
            let found = sequences(spec, production.rhs, text).into_iter();
            found.map(move |(children, score)| (format!("{symbol}({children})"), own + score))
        })
        .collect()
}

fn sequences(spec: &Spec, rhs: &[(&str, Option<&str>)], text: &str) -> Vec<(String, i32)> {
    let Some(((symbol, field), rest)) = rhs.split_first() else {
        return Vec::new();
    };
    let label = field.map(|name| format!("{name}:")).unwrap_or_default();
    if rest.is_empty() {
        return derivations(spec, symbol, text)
            .into_iter()
            .map(|(child, score)| (format!("{label}{child}"), score))
            .collect();
    }
    // Every symbol covers at least one byte.
    let mut found = Vec::new();
    for end in 1..=text.len().saturating_sub(rest.len()) {
        let heads = derivations(spec, symbol, &text[..end]);
        if heads.is_empty() {
            continue;
        }
        for (tail, tail_score) in sequences(spec, rest, &text[end..]) {
            for (head, score) in &heads {
                found.push((format!("{label}{head} {tail}"), score + tail_score));
            }
        }
    }
    found
}

#[test]
fn both_parsers_choose_a_derivation_and_adze_reports_all() {
    each_input(|case| {
        let (name, source) = (case.spec.name, case.source);
        let mut all = derivations(case.spec, "source_file", source);
        // The best total wins before any tie is broken.
        let best = all.iter().map(|(_, score)| *score).max().unwrap();
        let best: Vec<_> = all
            .iter()
            .filter(|(_, score)| *score == best)
            .cloned()
            .collect();
        let ranked =
            |rules: &(_, &[grammars::Production])| rules.1.iter().any(|p| p.level.is_some());
        if case.spec.rules.iter().any(ranked) {
            // Levels remove all but one, and both parsers find that one.
            let chosen = case.native_tree();
            all.retain(|(tree, _)| *tree == chosen);
            assert_eq!(all.len(), 1, "{name} {source}: {chosen}");
            assert_eq!(chosen, case.upstream_tree(), "{name} {source}");
        }
        assert_eq!(case.document.outcome(), ParseOutcome::Complete);
        assert!(!case.upstream.root_node().has_error(), "{name} {source}");
        for tree in [case.native_tree(), case.upstream_tree()] {
            let chosen = best.iter().any(|(best, _)| *best == tree);
            assert!(chosen, "{name} {source}: {tree} is not among {best:?}");
        }

        // One summary covers the whole input and lists every derivation.
        let ambiguities = case.document.ambiguities();
        if all.len() == 1 {
            assert!(ambiguities.is_empty(), "{name} {source}: {ambiguities:?}");
            return;
        }
        let [ambiguity] = ambiguities else {
            panic!("{name} {source}: {ambiguities:?}");
        };
        assert_eq!(ambiguity.alternatives.len(), all.len(), "{name} {source}");
        let reason = if best.len() == 1 {
            SelectionReason::DynamicPrecedence
        } else {
            SelectionReason::StableStructuralTieBreak
        };
        assert_eq!(ambiguity.selection_reason, reason, "{name} {source}");
        assert!(ambiguity.selected.is_some(), "{name} {source}");
    });
}

/// Authors of a published grammar test it with Tree-sitter, so a parser made
/// from one breaks ties the same way (#876).
#[test]
fn imported_grammars_choose_the_tree_that_upstream_does() {
    let specs = || SPECS.iter().chain(IMPORTED);
    assert_eq!(specs().count(), IMPORTED_PARSERS.len());
    let mut ties = 0;
    for (spec, (native, upstream)) in specs().zip(IMPORTED_PARSERS) {
        // SAFETY: as in `each_input`.
        let language: tree_sitter::Language = unsafe { LanguageFn::from_raw(*upstream) }.into();
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&language).unwrap();
        for source in spec.inputs {
            let label = format!("{} {source}", spec.name);
            let document = native(source).unwrap();
            assert_eq!(document.outcome(), ParseOutcome::Complete, "{label}");
            let (mut found, mut expected) = (String::new(), String::new());
            write_native(document.tree().root(), &mut found);
            let tree = parser.parse(source, None).unwrap();
            assert!(!tree.root_node().has_error(), "{label}");
            write_upstream(tree.root_node(), None, source, &mut expected);
            assert_eq!(found, expected, "{label}");

            // Levels leave one tree. Otherwise a tie names what decided it.
            let levels = |rules: &(_, &[grammars::Production])| {
                rules.1.iter().any(|production| production.level.is_some())
            };
            if spec.rules.iter().any(levels) {
                continue;
            }
            let all = derivations(spec, "source_file", &source.replace('#', ""));
            let best = all.iter().map(|(_, score)| *score).max().unwrap();
            let tied = all.iter().filter(|(_, score)| *score == best).count();
            let reason = document.ambiguities().first();
            let reason = reason.map(|ambiguity| ambiguity.selection_reason);
            let expected = match (all.len(), tied) {
                (1, _) => None,
                (_, 1) => Some(SelectionReason::DynamicPrecedence),
                _ => Some(SelectionReason::TreeSitterOrder),
            };
            assert_eq!(reason, expected, "{label}");
            ties += usize::from(tied > 1);
        }
    }
    assert!(ties > 25, "{ties}");
}

/// Recovery inserts tokens without text. Following Tree-sitter's order over
/// them would never end, so Adze's own order decides.
#[test]
fn a_tie_after_recovery_does_not_hang() {
    let (done, result) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(recovered::parse_document("0999 ab").map(|it| it.outcome()));
    });
    let found = result.recv_timeout(std::time::Duration::from_secs(60));
    let found = found.expect("the parse takes too long");
    assert_eq!(found.ok(), Some(ParseOutcome::Failed));
}

/// Leaving out the `?` gives input that no parser can finish. The document
/// for the mistake itself is worth more than that failure.
#[test]
fn a_failed_repair_keeps_the_first_mistake() {
    assert!(cyclic::parse_document("a").is_err());
    let document = cyclic::parse_document("?a").unwrap();
    assert_eq!(document.outcome(), ParseOutcome::Failed);
    let [mistake] = document.diagnostics() else {
        panic!("{:?}", document.diagnostics());
    };
    assert_eq!(mistake.byte_span(), 0..1);
}

#[test]
fn compatibility_trees_repeat_the_selected_tree() {
    each_input(|case| {
        let language = Arc::new((case.compat)());
        let projected = Tree::from_document(language.clone(), &case.document);
        let mut parser = Parser::new();
        parser.set_language(language).unwrap();
        let direct = parser.parse(case.source, None).unwrap();
        for tree in [&projected, &direct] {
            let mut pending = vec![(case.document.tree().root(), tree.root_node())];
            while let Some((native, compat)) = pending.pop() {
                assert_eq!(native.kind_name(), Some(compat.kind()));
                assert_eq!(native.byte_range(), compat.byte_range());
                assert_eq!(native.field_name(), compat.field_name());
                assert_eq!(native.child_count(), compat.child_count());
                for index in 0..native.child_count() {
                    pending.push((native.child(index).unwrap(), compat.child(index).unwrap()));
                }
            }
        }
    });
}

/// Ties that the two parsers break differently: Adze's grouping, then
/// upstream's. `docs/reference/tree-sitter-compatibility.md` explains both.
const DIFFERENT_TIES: &[(&str, &str, &str, &str)] = &[
    ("sum", "n+n+n", "(n+(n+n))", "((n+n)+n)"),
    ("sum", "n+n+n+n", "(n+(n+(n+n)))", "(((n+n)+n)+n)"),
    ("sum", "n+n+n+n+n", "(n+(n+(n+(n+n))))", "((((n+n)+n)+n)+n)"),
    ("mixed", "n+n*n", "(n+(n*n))", "((n+n)*n)"),
    ("mixed", "n*n+n", "(n*(n+n))", "((n*n)+n)"),
    ("mixed", "n*n+n*n", "(n*(n+(n*n)))", "(((n*n)+n)*n)"),
    ("minus", "-n-n-n", "(-(n-(n-n)))", "(-((n-n)-n))"),
    ("join", "aaa", "(a(aa))", "((aa)a)"),
    ("join", "aaaa", "(a(a(aa)))", "(((aa)a)a)"),
];

/// The tokens of a tree, with parentheses around each node that has several.
fn grouping(tree: &str) -> String {
    let (mut out, mut word) = (String::new(), String::new());
    for symbol in tree.chars() {
        match symbol {
            'a'..='z' | '_' => word.push(symbol),
            // A field name or a kind.
            ':' => word.clear(),
            '(' => {
                word.clear();
                out.push('(');
            }
            _ => {
                out.push_str(&std::mem::take(&mut word));
                if symbol != ' ' {
                    out.push(symbol);
                }
            }
        }
    }
    let out = out.replace("(n)", "n").replace("(a)", "a");
    // The start rule only wraps another node.
    let inner = out.strip_prefix('(').and_then(|out| out.strip_suffix(')'));
    inner.unwrap_or(&out).to_owned()
}

#[test]
fn ties_differ_only_where_recorded() {
    let mut found = Vec::new();
    each_input(|case| {
        let (native, upstream) = (case.native_tree(), case.upstream_tree());
        if native != upstream {
            let (native, upstream) = (grouping(&native), grouping(&upstream));
            found.push((case.spec.name, case.source, native, upstream));
        }
    });
    let expected: Vec<_> = DIFFERENT_TIES
        .iter()
        .map(|&(name, source, native, upstream)| {
            (name, source, native.to_owned(), upstream.to_owned())
        })
        .collect();
    assert_eq!(found, expected);
}

type Captures = Vec<Vec<(String, usize, usize)>>;

fn native_matches(document: &AdzeDocument, pattern: &str) -> Result<Captures, String> {
    let query = adze::query::compile_query_for_document(pattern, document)
        .map_err(|error| error.to_string())?;
    let matches = query.matches_document(document).unwrap();
    let mut found: Captures = matches
        .iter()
        .map(|found| {
            let captures = found.captures.iter().map(|capture| {
                let range = document.tree().node(capture.node_id).unwrap().byte_range();
                let name = query.capture_names()[capture.index as usize].to_string();
                (name, range.start, range.end)
            });
            captures.collect()
        })
        .collect();
    normalize(&mut found);
    Ok(found)
}

fn upstream_matches(case: &Case<'_>, pattern: &str) -> Result<Captures, String> {
    let query = tree_sitter::Query::new(case.upstream_language, pattern)
        .map_err(|error| error.to_string())?;
    let mut cursor = tree_sitter::QueryCursor::new();
    let mut matches = cursor.matches(&query, case.upstream.root_node(), case.source.as_bytes());
    let mut found = Captures::new();
    while let Some(next) = matches.next() {
        let captures = next.captures.iter().map(|capture| {
            let name = query.capture_names()[capture.index as usize].to_owned();
            (name, capture.node.start_byte(), capture.node.end_byte())
        });
        found.push(captures.collect());
    }
    normalize(&mut found);
    Ok(found)
}

/// Captures of one name keep source order. The order of names and matches is
/// not part of the comparison.
fn normalize(found: &mut Captures) {
    for captures in &mut *found {
        captures.sort_by(|a, b| a.0.cmp(&b.0));
    }
    found.sort();
}

#[test]
fn queries_return_every_match_that_upstream_does() {
    let patterns = [
        // Each child that fits gives a match.
        "(row (p) @x)",
        "(row (q) @x) @row",
        "(row (p) @x (p) @y)",
        "(row (p) @x (q) @y)",
        "(row (p) @x (p) @x)",
        "(row (p) (q) @y)",
        "(row (p) @x \",\")",
        "(row left: (p) @x (p) @y)",
        "(row (q (p) @inner) @outer)",
        "(row (q (p) @inner) (q (p) @inner))",
        // Anchors.
        "(row . (p) @x)",
        "(row (p) @x .)",
        "(row (p) @x . (p) @y)",
        "(row (p) @x . (q) @y)",
        "(row . (p) @x . (q) @y .)",
        // The longest match hides its shorter forms.
        "(row (p)? @x (q) @y)",
        "(row (p) @x (q)? @y)",
        "(row (p)? @x . (q) @y)",
        "(row (q (p)? @inner) @outer)",
        "(row (p)? @head (p)+ @x (q) @y)",
        // A run holds neighbours only, and the first run that fits wins.
        "(row (p)+ @x)",
        "(row (p)+ @x (q) @y)",
        "(row (p)+ @x (p) @y)",
        "(row (p)* @x (q) @y)",
        "(row (q)? (p)+ @x)",
        "(row (p)? (p)+ @x)",
        "(row (p) (p)+ @x)",
        // A required child without a capture keeps its first place.
        "(row (q) (p)+ @x)",
        "(row (p)+ @x (p) @x)",
        "(row (q) @y (p)* @x)",
        // A predicate checks every match, not only the first.
        "((row (p) @x (q) @y) (#eq? @y \"b\"))",
        "((row (q) @y) (#eq? @y \"b\"))",
        "((row (q))) @row",
        "((row (p) @x . (q) @y) (#match? @y \"^.a+.$\"))",
        // Ambiguous input on which both parsers choose the same tree.
        "(expr (expr) @x)",
        "(expr left: (expr) @x right: (expr) @y)",
        "(stmt (stmt) @x)",
        "(stmt then: (stmt) @x)",
    ];
    let mut matched = std::collections::BTreeSet::new();
    each_input(|case| {
        if case.native_tree() != case.upstream_tree() {
            return;
        }
        for pattern in patterns {
            let (native, upstream) = match (
                native_matches(&case.document, pattern),
                upstream_matches(case, pattern),
            ) {
                (Ok(native), Ok(upstream)) => (native, upstream),
                // A kind of another grammar is unknown to both.
                (Err(_), Err(_)) => continue,
                (native, upstream) => panic!(
                    "{} {pattern}: only one parser refuses it: {native:?} {upstream:?}",
                    case.spec.name
                ),
            };
            assert_eq!(
                native, upstream,
                "{} {} {pattern}",
                case.spec.name, case.source
            );
            if !native.is_empty() {
                matched.insert(pattern);
            }
        }
    });
    let unused: Vec<_> = patterns.iter().filter(|p| !matched.contains(*p)).collect();
    assert!(unused.is_empty(), "never matched: {unused:?}");
}

/// Patterns that upstream answers differently. Adze returns what the pattern
/// says. `docs/reference/query-compatibility.md` lists them.
#[test]
fn query_differences_are_the_recorded_ones() {
    let expected: [(&str, &str, &[usize], &[usize]); 5] = [
        // Without the optional child, the leading anchor holds the next one.
        // Upstream drops the anchor with the child.
        ("aaa", "(row . (q)? (p) @y)", &[0], &[0, 1, 2]),
        // An uncaptured first sibling. Upstream tries only the first `p`.
        ("a,a,b", "(row (p) . (q) @y)", &[4], &[]),
        // A run before an anchor. Upstream tries only the first run.
        ("a,a,b", "(row (p)+ . (q) @y)", &[4], &[]),
        // The second `q` has no `p`, so its match only repeats `@row`.
        // Upstream drops that one if it comes before the longer matches.
        ("a[aa]ab", "(row (q (p)? @inner)) @row", &[2, 3], &[2, 3, 0]),
        ("b[aa]", "(row (q (p)? @inner)) @row", &[2, 3], &[2, 3]),
    ];
    let mut checked = 0;
    each_input(|case| {
        for (source, pattern, native, upstream) in expected {
            if case.spec.name != "row" || case.source != source {
                continue;
            }
            let starts = |found: Captures| {
                let starts = found.into_iter().map(|captures| captures[0].1);
                starts.collect::<Vec<_>>()
            };
            let found = native_matches(&case.document, pattern).unwrap();
            assert_eq!(starts(found), native, "Adze: {pattern}");
            let found = upstream_matches(case, pattern).unwrap();
            assert_eq!(starts(found), upstream, "upstream: {pattern}");
            checked += 1;
        }
    });
    assert_eq!(checked, expected.len());
}
