use anyhow::{Context, Result, bail, ensure};
use indexmap::IndexMap;
use regex::Regex;
use std::cell::Cell;

use super::GrammarJsParserV3;

use super::super::parser_v2::{
    IDENTIFIER, MAX_HELPERS, MAX_LIST_ITEMS, arguments, next_entry, next_statement,
};

struct InlineHelper<'a> {
    parameter: &'a str,
    body: &'a str,
}

struct Expansion<'a> {
    parser: &'a GrammarJsParserV3,
    helpers: IndexMap<&'a str, InlineHelper<'a>>,
    remaining: usize,
}

/// Read declarations before expanding calls, so declaration order cannot
/// change which helper wins. The surrounding grammar scanner blanked comments.
pub(super) fn parse(block: &str, parser: &GrammarJsParserV3) -> Result<String> {
    let mut rest = block
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .context("Expected a complete grammar rule block")?;
    let declaration = Regex::new(&format!(
        r"^const\s+({IDENTIFIER})\s*=\s*(?:\(\s*({IDENTIFIER})\s*\)|({IDENTIFIER}))(\s*)=>\s*"
    ))?;
    let mut expansion = Expansion {
        parser,
        helpers: IndexMap::new(),
        remaining: 1 << 20,
    };
    while !rest.trim().is_empty() {
        let (statement, tail) = next_statement(rest)?;
        rest = tail;
        if let Some(value) = statement.strip_prefix("return")
            && value.starts_with(char::is_whitespace)
        {
            ensure!(
                rest.trim().is_empty(),
                "Unexpected statement after grammar return"
            );
            let value = value.trim_start_matches(|ch: char| {
                ch.is_whitespace() && !matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}')
            });
            ensure!(
                !value.starts_with(['\n', '\r', '\u{2028}', '\u{2029}']),
                "Expected a grammar expression on the return line"
            );
            return Ok(expansion.expand(value.trim(), None, 0)?.text);
        }
        if statement.starts_with("const table = [") {
            bail!("table-driven JavaScript rule requires an explicit grammar declaration")
        }
        let parts = declaration
            .captures(statement)
            .context("Expected a unary const arrow helper or a return statement")?;
        let name = parts.get(1).context("Missing helper name")?.as_str();
        ensure!(
            !parts.get(4).is_some_and(|space| space
                .as_str()
                .contains(['\n', '\r', '\u{2028}', '\u{2029}'])),
            "Unexpected line break before => in inline helper {name}"
        );
        let parameter = parts
            .get(2)
            .or_else(|| parts.get(3))
            .context("Missing helper parameter")?
            .as_str();
        let body = statement
            .get(parts.get(0).context("Missing helper declaration")?.end()..)
            .context("Invalid helper expression boundary")?;
        ensure!(
            !body.is_empty() && !body.starts_with('{'),
            "Expected a rule expression for {name}"
        );
        ensure!(
            name != "$" && parameter != "$",
            "Cannot shadow the grammar reference $"
        );
        ensure!(
            expansion
                .helpers
                .insert(name, InlineHelper { parameter, body })
                .is_none(),
            "Duplicate inline helper {name}"
        );
    }
    bail!("Function block must contain a return statement")
}

// Track depths on the resulting expression as well as on each source path.
// Nesting two independently shallow calls can produce a much deeper rule.
#[derive(Clone, Default)]
struct Expression {
    text: String,
    // Built-in list lowering duplicates an item without duplicating its
    // text. Account for those copies again when a local helper reuses it.
    copies: usize,
    depth: usize,
    lists: usize,
}

impl Expression {
    fn size(&self) -> usize {
        // Every contribution was already charged against the block budget.
        self.text.len() + self.copies
    }
}

struct Binding<'a> {
    name: &'a str,
    value: Expression,
    used: Cell<bool>,
}

impl Expansion<'_> {
    fn charge(&mut self, bytes: usize) -> Result<()> {
        self.remaining = self
            .remaining
            .checked_sub(bytes)
            .context("Inline helper expansion exceeds 1 MiB of syntax")?;
        Ok(())
    }

    fn expand(
        &mut self,
        source: &str,
        binding: Option<&Binding<'_>>,
        level: usize,
    ) -> Result<Expression> {
        ensure!(
            level <= MAX_HELPERS,
            "Inline helper expansion exceeds {MAX_HELPERS} nested calls"
        );
        ensure!(
            !source.is_empty() && !source.starts_with('{'),
            "Expected a grammar expression"
        );
        if let Some(local) = binding
            && source == local.name
        {
            self.charge(local.value.size())?;
            local.used.set(true);
            return Ok(local.value.clone());
        }
        // Only whole argument expressions can refer to the parameter.
        // Never substitute inside a literal, $.property, call name or pattern.
        let Some((prefix, _)) = source
            .split_once('(')
            .filter(|_| !source.starts_with(['\'', '"', '/', '`']))
        else {
            let receiver = source
                .split_once('.')
                .map_or(source, |(head, _)| head.trim_end());
            ensure!(
                binding.is_none_or(|param| param.name != receiver)
                    && !self.helpers.contains_key(receiver),
                "Cannot read shadowed grammar value {source}"
            );
            self.charge(source.len())?;
            return Ok(Expression {
                text: source.to_owned(),
                ..Expression::default()
            });
        };
        let name = prefix.trim_end();
        let receiver = name
            .split_once('.')
            .map_or(name, |(base, _)| base.trim_end());
        ensure!(
            binding.is_none_or(|param| param.name != receiver)
                && (receiver == name || !self.helpers.contains_key(receiver)),
            "Cannot call shadowed grammar function {name}"
        );
        let mut rest = arguments(source, prefix)?;
        if let Some(helper) = self.helpers.get(name) {
            let (parameter, body) = (helper.parameter, helper.body);
            let (argument, tail) = next_entry(rest)?;
            ensure!(
                !argument.is_empty() && tail.trim().is_empty(),
                "Inline helper {name} expects one argument"
            );
            let local = Binding {
                name: parameter,
                value: self.expand(argument, binding, level + 1)?,
                used: Cell::new(false),
            };
            let result = self.expand(body, Some(&local), level + 1)?;
            if !local.used.get() {
                // A used argument is parsed in its destination context
                // (for example a field label). A discarded argument may
                // also be an alias flag or a static precedence. Other
                // expressions must still parse as a complete rule.
                let value = local.value.text.as_str();
                let scalar = matches!(value, "true" | "false")
                    || value.parse::<i32>().is_ok()
                    || (value.starts_with("PREC.")
                        && self.parser.parse_precedence_value(value).is_ok());
                if !scalar {
                    self.parser.parse_rule(value).with_context(|| {
                        format!("Invalid unused argument to inline helper {name}: {argument:.96}")
                    })?;
                }
            }
            return Ok(result);
        }

        self.charge(name.len() + 2)?;
        let mut result = Expression {
            text: format!("{name}("),
            // Both direct importers count descents into arguments.
            // A zero-argument call such as blank() has no child.
            depth: 0,
            lists: 0,
            copies: 0,
        };
        let mut first = true;
        while !rest.trim().is_empty() {
            let (argument, tail) = next_entry(rest)?;
            rest = tail;
            if !first {
                self.charge(2)?;
                result.text.push_str(", ");
            }
            let child = self.expand(argument, binding, level + 1)?;
            let duplicate = first && super::duplicates_first_argument(name);
            result.copies += child.copies;
            if duplicate {
                self.charge(child.size())?;
                result.copies += child.size();
            }
            result.lists = result.lists.max(child.lists + usize::from(duplicate));
            result.depth = result.depth.max(child.depth + 1);
            ensure!(
                result.depth <= MAX_HELPERS,
                "Expanded rule exceeds {MAX_HELPERS} nested calls"
            );
            ensure!(
                result.lists <= MAX_LIST_ITEMS,
                "Expanded rule exceeds {MAX_LIST_ITEMS} nested separated-list items"
            );
            result.text.push_str(&child.text);
            first = false;
        }
        result.text.push(')');
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    fn parse(block: &str) -> anyhow::Result<String> {
        super::parse(block, &super::GrammarJsParserV3::new(String::new()))
    }

    #[test]
    fn extracts_return_expression_until_top_level_semicolon() {
        let block = r#"{
            return seq($.left, choice(';', /a;b/), $.right);
        }"#;
        assert_eq!(
            parse(block).unwrap(),
            "seq($.left, choice(';', /a;b/), $.right)"
        );
    }

    #[test]
    fn expands_simple_inline_helper_call() {
        let block = r#"{
            const commaSep = (rule) => seq(rule, repeat(seq(',', rule)));
            return commaSep($.item);
        }"#;
        assert_eq!(
            parse(block).unwrap(),
            "seq($.item, repeat(seq(',', $.item)))"
        );
    }

    #[test]
    fn rejects_table_definitions_explicitly() {
        let block = r#"{
            const table = [[$.a, $.b]];
            return choice(...table.map(([left, right]) => seq(left, right)));
        }"#;
        assert!(
            parse(block)
                .unwrap_err()
                .to_string()
                .contains("table-driven")
        );
    }

    fn nested(call: &str, count: usize) -> String {
        format!(
            "{{ return {}'i'{}; }}",
            format!("{call}(").repeat(count),
            ")".repeat(count)
        )
    }

    #[test]
    fn bounds_expansion_along_each_path() {
        use super::{MAX_HELPERS, MAX_LIST_ITEMS};
        for (name, limit, reason) in [
            ("optional", MAX_HELPERS, "nested calls"),
            ("commaSep", MAX_LIST_ITEMS, "separated-list items"),
        ] {
            parse(&nested(name, limit)).unwrap();
            let error = parse(&nested(name, limit + 1)).unwrap_err();
            assert!(error.to_string().contains(reason), "{error}");
        }
        let twice = format!(
            "{{ const wrap = x => {}x{}; return wrap(wrap('x')); }}",
            "optional(".repeat(33),
            ")".repeat(33)
        );
        assert!(
            parse(&twice)
                .unwrap_err()
                .to_string()
                .contains("Expanded rule")
        );
    }

    #[test]
    fn charges_built_in_list_copies_through_local_bindings() {
        for (count, call) in [(12, "id"), (11, "pair")] {
            let block = format!(
                "{{ const id = x => x; const pair = x => seq(x, x); return {call}({}'{}'{}); }}",
                "commaSep1(".repeat(count),
                "a".repeat(300),
                ")".repeat(count)
            );
            assert!(
                parse(&block).is_err_and(|error| error.to_string().contains("1 MiB")),
                "accepted duplicated item bytes in {call}"
            );
        }
    }

    #[test]
    fn bounds_duplicated_syntax_before_constructing_the_rule() {
        let block = format!(
            "{{ const pair = x => seq(x, x); return {}'a'{}; }}",
            "pair(".repeat(20),
            ")".repeat(20)
        );
        assert!(parse(&block).unwrap_err().to_string().contains("1 MiB"));
    }
}
