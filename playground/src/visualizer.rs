//! Outline renderers for the bundled grammar's selected-tree S-expressions.
//! The web inspector uses document records directly for source selection.
use anyhow::{Result, ensure};
use std::fmt::Write;

struct Row<'a> {
    label: &'a str,
    depth: usize,
    parent: Option<usize>,
}

// The arithmetic projection contains one label per group, without string
// literals or field predicates. Reject other shapes rather than guessing.
fn rows(mut tree: &str) -> Result<Vec<Row<'_>>> {
    let mut rows = vec![];
    let mut parents = vec![];
    while !tree.trim_start().is_empty() {
        tree = tree.trim_start();
        if let Some(rest) = tree.strip_prefix(')') {
            ensure!(parents.pop().is_some(), "Unexpected closing parenthesis");
            tree = rest;
            continue;
        }
        ensure!(
            rows.is_empty() || !parents.is_empty(),
            "Expected a single tree"
        );
        let Some(rest) = tree.strip_prefix('(') else {
            anyhow::bail!("Expected a parenthesized node");
        };
        let end = rest
            .find(|ch: char| ch.is_whitespace() || ch == '(' || ch == ')')
            .ok_or_else(|| anyhow::anyhow!("Unclosed node"))?;
        ensure!(
            end > 0 && parents.len() < 512,
            "Missing label or tree too deep"
        );
        rows.push(Row {
            label: &rest[..end],
            depth: parents.len(),
            parent: parents.last().copied(),
        });
        parents.push(rows.len() - 1);
        tree = &rest[end..];
    }
    ensure!(
        !rows.is_empty() && parents.is_empty(),
        "Expected a complete tree"
    );
    Ok(rows)
}

/// Generate an SVG outline whose labels reflect the actual parse.
pub fn generate_tree_svg(tree: &str) -> Result<String> {
    let rows = rows(tree)?;
    let width = rows
        .iter()
        .map(|r| 32 + r.depth * 16 + r.label.len() * 10)
        .max()
        .unwrap_or(160);
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{}" font-family="monospace" font-size="14">"#,
        rows.len() * 24 + 8
    );
    for (i, row) in rows.iter().enumerate() {
        let label = row
            .label
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        write!(
            svg,
            r#"<text x="{}" y="{}">{label}</text>"#,
            12 + row.depth * 16,
            20 + i * 24
        )?;
    }
    svg.push_str("</svg>");
    Ok(svg)
}

/// Generate DOT for Graphviz, preserving the parent of each occurrence.
pub fn generate_dot(tree: &str) -> Result<String> {
    let mut dot = String::from("digraph ParseTree {\n");
    for (index, row) in rows(tree)?.into_iter().enumerate() {
        writeln!(
            dot,
            "  n{index} [label={}];",
            serde_json::to_string(row.label)?
        )?;
        if let Some(parent) = row.parent {
            writeln!(dot, "  n{parent} -> n{index};")?;
        }
    }
    dot.push_str("}\n");
    Ok(dot)
}

/// Generate an indented text outline.
pub fn generate_ascii_tree(tree: &str) -> Result<String> {
    let mut output = String::new();
    for row in rows(tree)? {
        writeln!(output, "{}{}", "  ".repeat(row.depth), row.label)?;
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outlines_preserve_siblings_and_refuse_malformed_input() {
        let tree = "(root (a (b)) (a))";
        assert_eq!(
            generate_ascii_tree(tree).unwrap(),
            "root\n  a\n    b\n  a\n"
        );
        let dot = generate_dot(tree).unwrap();
        assert!(dot.contains("n0 -> n3;") && dot.contains("n1 -> n2;"));
        assert!(
            generate_tree_svg("(<name>)")
                .unwrap()
                .contains("&lt;name&gt;")
        );
        for invalid in ["", "()", ")", "(a", "(a) (b)", "(a b)"] {
            assert!(generate_tree_svg(invalid).is_err());
        }
    }
}
