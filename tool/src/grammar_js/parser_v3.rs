#![allow(clippy::manual_strip)]

use anyhow::{Context, Result, bail};
use indexmap::IndexMap;
use regex::Regex;

use super::helpers::HelperFunctions;
use super::parser_v2::{MAX_HELPERS, MAX_LIST_ITEMS};
use super::{GrammarJs, Rule};
use crate::grammar_js::infer_imported_compiler_identity;

#[cfg(not(debug_assertions))]
macro_rules! eprintln {
    ($($arg:tt)*) => {};
}

#[cfg(debug_assertions)]
macro_rules! eprintln {
    ($($arg:tt)*) => {
        if std::env::var("RUST_LOG")
            .ok()
            .unwrap_or_default()
            .contains("debug")
        {
            std::eprintln!($($arg)*);
        }
    };
}

mod function_block;
mod lexing;

/// A more robust parser for grammar.js files
pub struct GrammarJsParserV3 {
    content: String,
    precedence_map: IndexMap<String, i32>,
    precedence_constants: IndexMap<String, i32>,
}

impl GrammarJsParserV3 {
    /// Store the full `grammar.js` source for a later call to [`Self::parse`].
    pub fn new(content: String) -> Self {
        Self {
            content,
            precedence_map: IndexMap::new(),
            precedence_constants: IndexMap::new(),
        }
    }

    /// Read precedence constants and the exported `grammar(...)` declaration.
    ///
    /// This parser recognizes a subset of the grammar DSL without executing
    /// JavaScript. A block may declare unary const arrow helpers with
    /// expression bodies, then return one rule. Local calls shadow built-ins.
    /// Terminate declarations with semicolons. Rules allow 64 levels of
    /// nested arguments and 12 nested separated-list items. A call with
    /// no arguments is a leaf. A block may expand up to
    /// 1 MiB of syntax, including argument and built-in list copies.
    /// A discarded argument must be a rule, an alias boolean, an integer,
    /// or a property of the top-level `const PREC` object. Declare this
    /// object with identifier keys and integer values. Quoted precedence
    /// labels in the grammar are independent of these constants.
    pub fn parse(&mut self) -> Result<GrammarJs> {
        let source = super::parser_v2::grammar_source(&self.content)?;
        self.precedence_constants = Self::parse_prec_constants(&source)?;
        let body = source.body.into_owned();
        self.parse_grammar_content(&body)
    }
    fn parse_grammar_content(&mut self, content: &str) -> Result<GrammarJs> {
        let mut grammar = GrammarJs {
            name: String::new(),
            word: None,
            rules: IndexMap::new(),
            extras: vec![],
            conflicts: vec![],
            externals: vec![],
            inline: vec![],
            supertypes: vec![],
            precedences: vec![],
            start_symbol: None,
            document_start_symbol: None,
            wrapper_token_relations: IndexMap::new(),
            inferred_wrapper_rules: Default::default(),
        };

        // Extract name
        grammar.name = super::parser_v2::grammar_name(content)?;

        // Extract word token
        grammar.word = super::parser_v2::word_token(content)?;

        // Extract extras
        grammar.extras = self.extract_extras(content)?;

        // Extract externals
        grammar.externals = super::parser_v2::externals(content)?;

        // Extract conflicts
        grammar.conflicts = self.extract_conflicts(content)?;

        // Extract inline rules
        grammar.inline = self.extract_inline(content)?;

        // Extract supertypes
        grammar.supertypes = self.extract_supertypes(content)?;

        // Extract precedences and build precedence map
        grammar.precedences = self.extract_precedences(content)?;
        self.build_precedence_map(&grammar.precedences);

        // Extract rules
        grammar.rules = super::parser_v2::rules(content, |body| self.parse_rule(body))?;

        infer_imported_compiler_identity(&mut grammar);

        Ok(grammar)
    }

    // A quoted precedence label and an actual PREC property are separate
    // namespaces. Do not mine comments or accept a numeric expression prefix.
    fn parse_prec_constants(
        source: &super::parser_v2::GrammarSource<'_>,
    ) -> Result<IndexMap<String, i32>> {
        use super::parser_v2::{IDENTIFIER, next_entry, next_statement};
        let mut constants = IndexMap::new();
        let prefix = Regex::new(r"^const\s+PREC\s*=\s*")?;
        let identifier = Regex::new(&format!(r"^{IDENTIFIER}$"))?;
        let mut declared = false;
        for candidate in source.constants() {
            let Some(declaration) = prefix.find(candidate) else {
                continue;
            };
            if declared {
                bail!("Duplicate const PREC declaration");
            }
            declared = true;
            let rest = candidate
                .get(declaration.end()..)
                .context("Invalid PREC declaration")?;
            let (object, _) = next_statement(rest)?;
            let mut members = object
                .strip_prefix('{')
                .and_then(|s| s.strip_suffix('}'))
                .context("Expected a static object for const PREC")?;
            while !members.trim().is_empty() {
                let (member, tail) = next_entry(members)?;
                members = tail;
                let (name, literal) = member
                    .split_once(':')
                    .context("Expected a PREC property and integer")?;
                let name = name.trim();
                if !identifier.is_match(name) {
                    bail!("Invalid PREC property {name:.96}");
                }
                let level = literal
                    .trim()
                    .parse::<i32>()
                    .with_context(|| format!("Expected an integer for PREC.{name}"))?;
                if constants.insert(name.to_owned(), level).is_some() {
                    bail!("Duplicate PREC.{name}");
                }
            }
        }
        Ok(constants)
    }

    fn extract_extras(&self, content: &str) -> Result<Vec<Rule>> {
        // Find extras: $ => [
        if let Some(extras_start) = content.find("extras:") {
            let after_extras = &content[extras_start + 7..]; // Skip "extras:"
            let trimmed = after_extras.trim_start();

            // Skip $ =>
            if let Some(arrow_pos) = trimmed.find("=>") {
                let after_arrow = trimmed[arrow_pos + 2..].trim_start();

                if after_arrow.starts_with('[') {
                    // Extract the array content by matching brackets
                    let array_content = self.extract_balanced_delim(&after_arrow[1..], '[', ']')?;
                    return self.parse_rule_array(&array_content);
                }
            }
        }

        Ok(vec![])
    }

    fn extract_balanced_delim(&self, content: &str, open: char, close: char) -> Result<String> {
        eprintln!(
            "Debug: extract_balanced_delim called with open='{}' close='{}', content length={}",
            open,
            close,
            content.chars().count()
        );

        lexing::extract_balanced_delim(content, open, close)
    }

    fn parse_rule(&self, text: &str) -> Result<Rule> {
        let root = RuleParser {
            grammar: self,
            depth: 0,
            lists: 0,
        };
        if text.trim_start().starts_with('{') {
            return root.parse_rule(&function_block::parse(text.trim(), self)?);
        }
        root.parse_rule(text)
    }
}

/// Each descent has its own counters. A sibling never inherits the
/// previous argument's nesting or duplicated-list budget.
#[derive(Clone, Copy)]
struct RuleParser<'a> {
    grammar: &'a GrammarJsParserV3,
    depth: usize,
    lists: usize,
}

fn duplicates_first_argument(name: &str) -> bool {
    matches!(name, "commaSep" | "commaSep1" | "sep" | "sep1")
}

impl RuleParser<'_> {
    fn parse_rule(mut self, rule_def: &str) -> Result<Rule> {
        if self.depth > MAX_HELPERS {
            bail!("grammar.js supports at most {MAX_HELPERS} nested rule helpers")
        }
        self.depth += 1;
        // The declaration arrow was consumed at the object boundary. A
        // second arrow in a quoted leaf or regex is part of that leaf.
        let trimmed = rule_def.trim();
        // Handle different rule patterns
        if trimmed.starts_with("prec.left(") {
            self.parse_prec_left(trimmed)
        } else if trimmed.starts_with("prec.right(") {
            self.parse_prec_right(trimmed)
        } else if trimmed.starts_with("prec.dynamic(") {
            self.parse_prec_dynamic(trimmed)
        } else if trimmed.starts_with("prec(") {
            self.parse_prec(trimmed)
        } else if trimmed.starts_with("seq(") {
            self.parse_seq(trimmed)
        } else if trimmed.starts_with("choice(") {
            self.parse_choice(trimmed)
        } else if trimmed.starts_with("repeat(") {
            self.parse_repeat(trimmed)
        } else if trimmed.starts_with("repeat1(") {
            self.parse_repeat1(trimmed)
        } else if trimmed.starts_with("optional(") {
            self.parse_optional(trimmed)
        } else if trimmed.starts_with("field(") {
            self.parse_field(trimmed)
        } else if trimmed.starts_with("alias(") {
            self.parse_alias(trimmed)
        } else if trimmed.starts_with("token.immediate(") {
            let value = self.extract_function_args(trimmed, "token.immediate")?;
            Ok(Rule::ImmediateToken {
                content: Box::new(self.parse_rule(&value)?),
            })
        } else if trimmed.starts_with("token(") {
            self.parse_token(trimmed)
        } else if trimmed.starts_with(['$', '\'', '"', '/']) {
            super::parser_v2::leaf(trimmed)
        } else if trimmed == "blank()" {
            Ok(Rule::Blank)
        } else if let Some((name, _)) = trimmed.split_once('(')
            && HelperFunctions::is_helper_function(name.trim())
        {
            self.parse_helper_call(trimmed)
        } else {
            bail!("Unsupported grammar rule: {trimmed}")
        }
    }

    fn parse_helper_call(&self, call: &str) -> Result<Rule> {
        // Extract function name and arguments
        if let Some(paren_pos) = call.find('(') {
            let func_name = call[..paren_pos].trim();
            let args_with_paren = &call[paren_pos..];
            let args_content = self.extract_function_args(args_with_paren, "")?;

            let mut args = Vec::new();
            for arg in lexing::split_args(&args_content, -1)? {
                let mut nested = *self;
                if args.is_empty() && duplicates_first_argument(func_name) {
                    if nested.lists >= MAX_LIST_ITEMS {
                        bail!(
                            "grammar.js supports at most {MAX_LIST_ITEMS} nested separated-list items"
                        )
                    }
                    nested.lists += 1;
                }
                args.push(nested.parse_rule(&arg)?);
            }

            // Evaluate the helper function
            HelperFunctions::evaluate_helper(func_name, args)
        } else {
            bail!("Invalid helper function call: {}", call)
        }
    }
}

impl GrammarJsParserV3 {
    fn parse_rule_array(&self, content: &str) -> Result<Vec<Rule>> {
        let mut rules = vec![];

        // Use split_args for proper comma handling
        let args = lexing::split_args(content, -1)?;
        for arg in args {
            let trimmed = arg.trim();
            if !trimmed.is_empty() {
                rules.push(self.parse_rule(trimmed)?);
            }
        }

        Ok(rules)
    }

    fn build_precedence_map(&mut self, precedences: &[Vec<(String, i32)>]) {
        // Build a map from precedence names to values
        // If precedences are given as [['name1', 'name2'], ['name3', 'name4']]
        // They get values like name1=2, name2=2, name3=1, name4=1
        let mut value = precedences.len() as i32;
        for group in precedences {
            for (name, explicit_value) in group {
                if *explicit_value != 0 {
                    self.precedence_map.insert(name.clone(), *explicit_value);
                } else {
                    self.precedence_map.insert(name.clone(), value);
                }
            }
            value -= 1;
        }
    }

    fn parse_precedence_value(&self, level_str: &str) -> Result<i32> {
        if let Ok(val) = level_str.parse::<i32>() {
            Ok(val)
        } else {
            if let Some(name) = level_str.strip_prefix("PREC.") {
                return self
                    .precedence_constants
                    .get(name)
                    .copied()
                    .with_context(|| format!("Unknown precedence constant: {level_str:.96}"));
            }
            let name = super::parser_v2::quoted_value(level_str).with_context(|| {
                format!("Expected a quoted precedence label, got {level_str:.96}")
            })?;
            self.precedence_map
                .get(&name)
                .copied()
                .with_context(|| format!("Unknown precedence name: {}", name))
        }
    }
}

impl RuleParser<'_> {
    // Parse precedence functions
    fn parse_prec(&self, rule_def: &str) -> Result<Rule> {
        // prec(level, rule) OR prec(rule) - level can be numeric or a string name
        let content = self.extract_function_args(rule_def, "prec")?;
        let parts = lexing::split_args(&content, -1)?;

        let (value, rule_idx) = if parts.len() == 1 {
            // No explicit precedence, use default 0
            (0, 0)
        } else if parts.len() == 2 {
            let level_str = parts[0].trim();
            let value = self.grammar.parse_precedence_value(level_str)?;
            (value, 1)
        } else {
            bail!("prec() expects 1 or 2 arguments, got {}", parts.len());
        };

        let content = Box::new(self.parse_rule(&parts[rule_idx])?);

        Ok(Rule::Prec { value, content })
    }

    fn parse_prec_left(&self, rule_def: &str) -> Result<Rule> {
        // prec.left(level, rule) OR prec.left(rule) - level can be numeric or a string name
        let content = self.extract_function_args(rule_def, "prec.left")?;
        let parts = lexing::split_args(&content, -1)?;

        let (value, rule_idx) = if parts.len() == 1 {
            // No explicit precedence, use default 0
            (0, 0)
        } else if parts.len() == 2 {
            let level_str = parts[0].trim();
            let value = self.grammar.parse_precedence_value(level_str)?;
            (value, 1)
        } else {
            bail!("prec.left() expects 1 or 2 arguments, got {}", parts.len());
        };

        let content = Box::new(self.parse_rule(&parts[rule_idx])?);

        Ok(Rule::PrecLeft { value, content })
    }

    fn parse_prec_right(&self, rule_def: &str) -> Result<Rule> {
        // prec.right(level, rule) OR prec.right(rule) - level can be numeric or a string name
        let content = self.extract_function_args(rule_def, "prec.right")?;
        let parts = lexing::split_args(&content, -1)?;

        let (value, rule_idx) = if parts.len() == 1 {
            // No explicit precedence, use default 0
            (0, 0)
        } else if parts.len() == 2 {
            let level_str = parts[0].trim();
            let value = self.grammar.parse_precedence_value(level_str)?;
            (value, 1)
        } else {
            bail!("prec.right() expects 1 or 2 arguments, got {}", parts.len());
        };

        let content = Box::new(self.parse_rule(&parts[rule_idx])?);

        Ok(Rule::PrecRight { value, content })
    }

    fn parse_prec_dynamic(&self, rule_def: &str) -> Result<Rule> {
        // prec.dynamic(level, rule) - level can be numeric or a string name
        let content = self.extract_function_args(rule_def, "prec.dynamic")?;
        let parts = lexing::split_args(&content, -1)?;

        if parts.len() != 2 {
            bail!(
                "prec.dynamic() expects exactly 2 arguments, got {}",
                parts.len()
            );
        }

        let level_str = parts[0].trim();
        let value = self.grammar.parse_precedence_value(level_str)?;

        let content = Box::new(self.parse_rule(&parts[1])?);

        Ok(Rule::PrecDynamic { value, content })
    }

    fn parse_seq(&self, rule_def: &str) -> Result<Rule> {
        let content = self.extract_function_args(rule_def, "seq")?;
        Ok(Rule::Seq {
            members: self.parse_rule_list(&content)?,
        })
    }

    fn parse_choice(&self, rule_def: &str) -> Result<Rule> {
        let content = self.extract_function_args(rule_def, "choice")?;
        Ok(Rule::Choice {
            members: self.parse_rule_list(&content)?,
        })
    }
    fn parse_repeat(&self, rule_def: &str) -> Result<Rule> {
        let content = self.extract_function_args(rule_def, "repeat")?;
        let content = Box::new(self.parse_rule(&content)?);
        Ok(Rule::Repeat { content })
    }

    fn parse_repeat1(&self, rule_def: &str) -> Result<Rule> {
        let content = self.extract_function_args(rule_def, "repeat1")?;
        let content = Box::new(self.parse_rule(&content)?);
        Ok(Rule::Repeat1 { content })
    }

    fn parse_optional(&self, rule_def: &str) -> Result<Rule> {
        let content = self.extract_function_args(rule_def, "optional")?;
        let value = Box::new(self.parse_rule(&content)?);
        Ok(Rule::Optional { value })
    }

    fn parse_field(&self, rule_def: &str) -> Result<Rule> {
        // field('name', rule)
        let content = self.extract_function_args(rule_def, "field")?;
        let parts = lexing::split_args(&content, 2)?;

        let name = self.extract_string_literal(&parts[0])?;
        let content = Box::new(self.parse_rule(&parts[1])?);

        Ok(Rule::Field { name, content })
    }

    fn parse_alias(&self, rule_def: &str) -> Result<Rule> {
        // alias(rule, 'name') or alias(rule, $.symbol) or alias(rule, 'name', named)
        let content = self.extract_function_args(rule_def, "alias")?;
        let parts = lexing::split_args(&content, -1)?; // Variable number of args

        if !(2..=3).contains(&parts.len()) {
            bail!("alias() expects two arguments and an optional boolean")
        }
        let content = Box::new(self.parse_rule(&parts[0])?);
        let (value, symbolic) =
            match super::parser_v2::leaf(parts[1].trim()).context("Invalid alias target")? {
                Rule::Symbol { name } => (name, true),
                Rule::String { value } => (value, false),
                _ => bail!("Expected an alias symbol or a quoted name"),
            };
        let named = match parts.get(2).map(|arg| arg.trim()) {
            Some("true") => true,
            Some("false") => false,
            Some(_) => bail!("Expected a boolean alias flag"),
            None => symbolic,
        };

        Ok(Rule::Alias {
            content,
            value,
            named,
        })
    }

    fn parse_token(&self, rule_def: &str) -> Result<Rule> {
        let content = self.extract_function_args(rule_def, "token")?;
        let content = Box::new(self.parse_rule(&content)?);
        Ok(Rule::Token { content })
    }

    // Helper methods
    fn extract_function_args(&self, rule_def: &str, func_name: &str) -> Result<String> {
        super::parser_v2::arguments(rule_def, func_name).map(str::to_owned)
    }
    fn parse_rule_list(&self, content: &str) -> Result<Vec<Rule>> {
        let args = lexing::split_args(content, -1)?;
        let mut rules = Vec::new();

        for arg in args {
            rules.push(self.parse_rule(&arg)?);
        }

        Ok(rules)
    }

    fn extract_string_literal(&self, text: &str) -> Result<String> {
        let Rule::String { value } = super::parser_v2::leaf(text.trim())? else {
            bail!("Expected a quoted string, got: {text}");
        };
        Ok(value)
    }
}

impl GrammarJsParserV3 {
    fn split_args(&self, content: &str, expected: i32) -> Result<Vec<String>> {
        lexing::split_args(content, expected)
    }

    fn extract_conflicts(&self, content: &str) -> Result<Vec<Vec<String>>> {
        // Look for conflicts: $ => [[...], [...]]
        let conflicts_regex = Regex::new(r#"conflicts:\s*\$\s*=>\s*\["#)?;

        if let Some(mat) = conflicts_regex.find(content) {
            let start = mat.end();
            let end = self.find_matching_bracket(&content[start..], '[', ']')?;
            let conflicts_content = &content[start..start + end];

            // Parse nested arrays
            let mut conflicts = Vec::new();
            let mut i = 0;
            // Bracket matching and slicing both use byte offsets. ASCII '['
            // cannot occur inside a multibyte UTF-8 character.
            let bytes = conflicts_content.as_bytes();

            while i < bytes.len() {
                if bytes[i] == b'[' {
                    // Find the matching bracket
                    let sub_end =
                        self.find_matching_bracket(&conflicts_content[i + 1..], '[', ']')?;
                    let conflict_set = &conflicts_content[i + 1..i + 1 + sub_end];

                    // Parse the conflict set
                    let args = self.split_args(conflict_set, -1)?;
                    let mut set = Vec::new();

                    for arg in args {
                        let trimmed = arg.trim();
                        if trimmed.starts_with("$.") {
                            set.push(trimmed[2..].to_string());
                        }
                    }

                    if !set.is_empty() {
                        conflicts.push(set);
                    }

                    i += sub_end + 2; // Skip past the closing bracket
                } else {
                    i += 1;
                }
            }

            Ok(conflicts)
        } else {
            Ok(Vec::new())
        }
    }

    fn extract_inline(&self, content: &str) -> Result<Vec<String>> {
        // Look for inline: $ => [...]
        let inline_regex = Regex::new(r#"inline:\s*\$\s*=>\s*\["#)?;

        if let Some(mat) = inline_regex.find(content) {
            let start = mat.end();
            let end = self.find_matching_bracket(&content[start..], '[', ']')?;
            let inline_content = &content[start..start + end];

            // Parse the array
            let args = self.split_args(inline_content, -1)?;
            let mut inline = Vec::new();

            for arg in args {
                let trimmed = arg.trim();
                if trimmed.starts_with("$.") {
                    inline.push(trimmed[2..].to_string());
                }
            }

            Ok(inline)
        } else {
            Ok(Vec::new())
        }
    }

    fn extract_supertypes(&self, content: &str) -> Result<Vec<String>> {
        // Look for supertypes: $ => [...]
        let supertypes_regex = Regex::new(r#"supertypes:\s*\$\s*=>\s*\["#)?;

        if let Some(mat) = supertypes_regex.find(content) {
            let start = mat.end();
            let end = self.find_matching_bracket(&content[start..], '[', ']')?;
            let supertypes_content = &content[start..start + end];

            // Parse the array
            let args = self.split_args(supertypes_content, -1)?;
            let mut supertypes = Vec::new();

            for arg in args {
                let trimmed = arg.trim();
                if trimmed.starts_with("$.") {
                    supertypes.push(trimmed[2..].to_string());
                }
            }

            Ok(supertypes)
        } else {
            Ok(Vec::new())
        }
    }

    fn extract_precedences(&self, content: &str) -> Result<Vec<Vec<(String, i32)>>> {
        // Look for precedences: $ => [[...], [...]]
        let precedences_regex = Regex::new(r#"precedences:\s*\$\s*=>\s*\["#)?;

        if let Some(mat) = precedences_regex.find(content) {
            let start = mat.end();
            let end = self.find_matching_bracket(&content[start..], '[', ']')?;
            let precedences_content = &content[start..start + end];

            // Parse the nested array structure
            let mut result = Vec::new();

            // Split by top-level commas and parse each group.
            // Iterate over char boundaries: `precedences_content.len()`
            // is a byte length, so a byte counter cannot index chars.
            let mut depth = 0;
            let mut current_group_start = 0;

            for (i, ch) in precedences_content.char_indices() {
                match ch {
                    '[' => {
                        if depth == 0 {
                            current_group_start = i;
                        }
                        depth += 1;
                    }
                    ']' => {
                        depth -= 1;
                        if depth == 0 {
                            // Found end of a group
                            let group_content = precedences_content
                                .get(current_group_start + 1..i)
                                .with_context(|| {
                                    format!(
                                        "Precedence group range [{}..{i}] is not a valid string slice",
                                        current_group_start + 1
                                    )
                                })?;
                            let group = self.parse_precedence_group(group_content)?;
                            if !group.is_empty() {
                                result.push(group);
                            }
                        }
                    }
                    _ => {}
                }
            }

            Ok(result)
        } else {
            Ok(Vec::new())
        }
    }

    fn parse_precedence_group(&self, content: &str) -> Result<Vec<(String, i32)>> {
        // Parse a precedence group like ['call', 'member'] or ['high', 10]
        let mut items = Vec::new();
        let mut rest = content;
        while !rest.trim_start().is_empty() {
            let (trimmed, tail) = super::parser_v2::next_entry(rest)?;
            rest = tail;
            if trimmed.is_empty() {
                continue;
            }

            // Check if it's a string (precedence name) or number
            if trimmed.starts_with('\'') || trimmed.starts_with('"') {
                items.push((super::parser_v2::quoted_value(trimmed)?, 0));
            } else if let Ok(value) = trimmed.parse::<i32>() {
                // If we have a numeric value, pair it with the previous name
                if let Some((_, v)) = items.last_mut() {
                    *v = value;
                }
            }
        }

        Ok(items)
    }

    fn find_matching_bracket(&self, content: &str, open: char, close: char) -> Result<usize> {
        let mut depth = 1;
        let mut in_string = false;
        let mut in_regex = false;
        let mut escape_next = false;

        // Callers slice the original UTF-8 string at the returned byte offset.
        for (i, ch) in content.char_indices() {
            if escape_next {
                escape_next = false;
                continue;
            }

            if ch == '\\' {
                escape_next = true;
                continue;
            }

            if !in_regex && (ch == '"' || ch == '\'') {
                in_string = !in_string;
            }

            if !in_string && ch == '/' {
                in_regex = !in_regex;
            }

            if !in_string && !in_regex {
                if ch == open {
                    depth += 1;
                } else if ch == close {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(i);
                    }
                }
            }
        }

        bail!("Unbalanced {} and {}", open, close)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_basic_parsing() {
        let content = r#"
module.exports = grammar({
  name: 'test',
  
  rules: {
    program: $ => $.expression,
    expression: $ => 'hello'
  }
})
"#;

        let mut parser = GrammarJsParserV3::new(content.to_string());
        let result = parser.parse();
        assert!(result.is_ok());

        let grammar = result.unwrap();
        assert_eq!(grammar.name, "test");
        assert_eq!(grammar.rules.len(), 2);
    }

    #[test]
    fn test_precedences_non_ascii_no_panic() {
        // Regression: the grouping loop counted bytes (`i += 1` against
        // `precedences_content.len()`) but indexed chars
        // (`chars().nth(i).unwrap()`), so any multi-byte character made
        // `nth` return `None` and `unwrap()` panic.
        let content = r#"
module.exports = grammar({
  name: 'test',

  precedences: $ => [['élite', 'member']],

  rules: {
    program: $ => $.expression,
    expression: $ => 'hello'
  }
})
"#;

        let mut parser = GrammarJsParserV3::new(content.to_string());
        let result = parser.parse();
        assert!(
            result.is_ok(),
            "non-ASCII precedences input must not panic, got: {result:?}"
        );
        let grammar = result.expect("Unicode precedence names parse");
        assert_eq!(
            grammar.precedences,
            vec![vec![("élite".to_string(), 0), ("member".to_string(), 0),]],
            "successful parsing must retain the declared precedence names"
        );
    }

    #[test]
    fn test_rules_object_non_ascii_no_panic() {
        // Regression: the backward comma scan decremented a byte index but
        // compared `chars().nth(pos)`, so `rule_end` could land inside a
        // multi-byte character and `content[rule_start..rule_end]` panicked.
        let content = r#"
module.exports = grammar({
  name: 'test',

  rules: {
    first: $ => '€',
    second: $ => 'hello'
  }
})
"#;

        let mut parser = GrammarJsParserV3::new(content.to_string());
        let result = parser.parse();
        assert!(
            result.is_ok(),
            "non-ASCII rule body must not panic, got: {result:?}"
        );

        let grammar = result.unwrap();
        assert_eq!(grammar.rules.len(), 2);
        assert!(matches!(grammar.rules.get("first"), Some(Rule::String { value }) if value == "€"));
        assert!(
            matches!(grammar.rules.get("second"), Some(Rule::String { value }) if value == "hello")
        );
    }
    #[test]
    fn test_rule_preview_keeps_a_multibyte_character_at_the_byte_limit() {
        // The opening quote plus 48 ASCII bytes put byte 50 inside the emoji.
        let literal = format!("{}🦀tail", "a".repeat(48));
        let content = format!(
            "module.exports = grammar({{ name: 'preview', rules: {{ word: $ => '{literal}' }} }})"
        );
        let grammar = GrammarJsParserV3::new(content)
            .parse()
            .expect("a trace preview must not affect grammar import");
        assert!(
            matches!(grammar.rules.get("word"), Some(Rule::String { value }) if value == &literal)
        );
    }

    #[test]
    fn test_parse_nested_unicode_rule_values_are_preserved() {
        let content = r#"module.exports = grammar({ name: 'unicode', rules: { program: $ => seq('€', choice('é', 'x')), tail: $ => 'done' } })"#;
        let grammar = GrammarJsParserV3::new(content.to_string())
            .parse()
            .expect("compact nested Unicode grammar parses");
        assert_eq!(grammar.rules.len(), 2);
        assert_eq!(
            serde_json::to_value(&grammar.rules["program"]).unwrap(),
            serde_json::json!({
                "type": "SEQ", "members": [
                    {"type": "STRING", "value": "€"},
                    {"type": "CHOICE", "members": [
                        {"type": "STRING", "value": "é"},
                        {"type": "STRING", "value": "x"}
                    ]}
                ]
            })
        );
        assert!(
            matches!(grammar.rules.get("tail"), Some(Rule::String { value }) if value == "done")
        );
    }

    #[test]
    fn test_parse_unicode_conflicts_preserve_following_group() {
        let content = r#"module.exports = grammar({ name: 'unicode_conflicts', conflicts: $ => [[$.été,$.b],[$.b,$.c]], rules: { été: $ => 'a', b: $ => 'b', c: $ => 'c' } })"#;
        let grammar = GrammarJsParserV3::new(content.to_string())
            .parse()
            .expect("Unicode conflict names parse");
        assert_eq!(
            grammar.conflicts,
            vec![
                vec!["été".to_string(), "b".to_string()],
                vec!["b".to_string(), "c".to_string()],
            ],
            "a multibyte name must not advance past the following group"
        );
        assert_eq!(grammar.rules.len(), 3);
    }
}
