//! Tree-sitter grammar.js importer for the supported declaration syntax.
//!
//! Delimiter scanning uses UTF-8 byte offsets throughout. The importer
//! recognizes grammar helpers and literals without evaluating JavaScript.

#![allow(clippy::manual_strip)]

use super::{ExternalToken, GrammarJs, Rule};
use anyhow::{Context, Result, bail};
use indexmap::IndexMap;
use regex::Regex;

/// Said about source that declares no grammar in a form that this reader knows.
pub(super) const NO_GRAMMAR: &str = "Could not find module.exports = grammar(...) pattern";

mod preamble;
use preamble::Position;

/// Import a grammar.js declaration containing `name` and a `rules` object.
///
/// The importer handles common arrow rules, grammar helpers, regex literals
/// and comments. A rule can nest 64 helpers. Because separated-list helpers
/// duplicate their item when expanded, at most 12 of those may be nested
/// through list items. Sibling rules and members do not consume these limits.
///
/// Unsupported declarations and regex flags return an error.
/// Before the declaration the scanner skips ordinary constants, helper
/// declarations and control headers. It uses lexical context to distinguish
/// division from regex literals. Arbitrary JavaScript expressions, automatic
/// semicolon insertion and evaluation of user functions are out of scope.
pub fn parse_grammar_js_v2(content: &str) -> Result<GrammarJs> {
    let parser = ImprovedGrammarJsParser::new(content)?;
    parser.parse()
}

pub(super) struct GrammarSource<'a> {
    exported: bool,
    pub(super) body: std::borrow::Cow<'a, str>,
    preamble: std::borrow::Cow<'a, str>,
    constants: Vec<usize>,
}

impl GrammarSource<'_> {
    /// Candidate declarations at top level, outside comments, literals
    /// and helper bodies. Offsets remain valid after blanking comments.
    pub(super) fn constants(&self) -> impl Iterator<Item = &str> {
        self.constants
            .iter()
            .filter_map(|&i| self.preamble.get(i..))
    }
}

/// The file builder may try either importer. Share lexical boundaries and
/// scanner ordinals so a retry cannot change the meaning of a declaration.
pub(super) fn grammar_source(content: &str) -> Result<GrammarSource<'_>> {
    grammar_declaration(content, false)
}

pub(super) fn legacy_inline_grammar(content: &str) -> Result<Option<GrammarJs>> {
    if !content.contains("inline") {
        return Ok(None);
    }
    // Strip comments at token boundaries before matching the legacy
    // header. A comment around the dot or assignment must not turn an
    // export into an unrelated fragment. Keep original byte positions.
    let mut comments = Vec::new();
    ImprovedGrammarJsParser::scan_until(content, true, |_, _| false, |span| comments.push(span))?;
    let clean = blank_comments(content, comments)?;
    let source = grammar_declaration(&clean, true)?;
    let (sole, mut selected) = legacy_inline_object(&source.body)?;
    let argument = source.body.trim();
    let exported = ungroup(argument.strip_suffix(',').unwrap_or(argument));
    if source.exported && selected.is_some_and(|candidate| candidate != exported) {
        bail!("computed inline grammar, pass a single object literal directly to grammar(...)");
    }
    // Select the direct argument or its exact binding first. Properties
    // of unrelated preamble objects belong to those objects. The legacy
    // regex reader must never mine their names, rules or role lists.
    if selected.is_none() && source.preamble.contains("inline") {
        if sole == Some(exported) {
            selected = sole;
        } else if let Some(value) = legacy_binding(&source, exported)? {
            let (sole, declared) = legacy_inline_object(value)?;
            if sole == Some(value) {
                selected = sole;
            } else if declared.is_some() || legacy_inline_object(&source.preamble)?.1.is_some() {
                bail!("expected one direct inline grammar object for const {exported}");
            }
        } else if legacy_inline_object(&source.preamble)?.1.is_some() {
            bail!("indirect inline grammar requires the name of a single const object");
        }
    }
    let Some(body) = selected else {
        return Ok(None);
    };
    ImprovedGrammarJsParser::new(body)?
        .parse_grammar_object(body)
        .map(Some)
}

// A legacy constant reference is static only when the exported
// identifier exactly names one top-level direct initializer.
fn legacy_binding<'a>(source: &'a GrammarSource<'_>, exported: &str) -> Result<Option<&'a str>> {
    let binding = Regex::new(&format!(r"^const\s+({IDENTIFIER})\s*=\s*"))?;
    let mut result = None;
    for start in source.constants() {
        let Some(captures) = binding.captures(start) else {
            continue;
        };
        if captures.get(1).is_none_or(|m| m.as_str() != exported) {
            continue;
        }
        let value = start
            .get(captures.get(0).context("missing inline binding")?.end()..)
            .context("invalid inline binding boundary")?;
        let (initializer, _) = next_statement(value)?;
        if result.replace(ungroup(initializer)).is_some() {
            bail!("expected one direct inline grammar object for const {exported}");
        }
    }
    Ok(result)
}

// Grouping may surround a whole identifier or literal, never a call.
// The surrounding delimiter scan has already verified balance. Compare
// the entire remainder with the selected binding or object below.
fn ungroup(mut text: &str) -> &str {
    text = text.trim();
    while let Some(inner) = text.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        text = inner.trim();
    }
    text
}

fn legacy_inline_object(body: &str) -> Result<(Option<&str>, Option<&str>)> {
    // The corpus reader accepts grammar objects inside different wrappers,
    // including parentheses and named calls. Locate complete objects rather
    // than treating an occurrence in a literal, comment or nested rule as
    // an outer declaration. The scanner skips quotes and regex classes.
    let mut ranges = Vec::new();
    let mut braces = Vec::new();
    ImprovedGrammarJsParser::scan_tokens(
        body,
        true,
        |_, _| false,
        |_| {},
        |byte, ch| match ch {
            '{' => braces.push(byte),
            '}' => {
                if let Some(start) = braces.pop()
                    && braces.is_empty()
                {
                    ranges.push(start..=byte);
                }
            }
            _ => {}
        },
    )?;
    let mut objects = 0usize;
    let mut sole = None;
    let mut object = None;
    for range in ranges {
        let candidate = body.get(range).context("invalid legacy object boundary")?;
        if !candidate.contains("name") && !candidate.contains("rules") {
            continue;
        }
        let named = property(candidate, "name")?.is_some();
        let rules = property(candidate, "rules")?.is_some();
        if named && rules {
            objects += 1;
            sole = Some(candidate);
        }
        if (named || rules) && property(candidate, "inline")?.is_some() {
            let declarations = inline_rules(candidate)?;
            if !named || !rules {
                bail!("inline requires a grammar name and rules object");
            }
            if !declarations.is_empty() {
                object = Some(candidate);
            }
        }
    }
    if object.is_some() && objects != 1 {
        bail!("ambiguous legacy inline declaration, use a single module.exports = grammar(...)");
    }
    Ok((sole.filter(|_| objects == 1), object))
}

fn grammar_declaration(content: &str, fragment: bool) -> Result<GrammarSource<'_>> {
    let declaration = Regex::new(if fragment {
        r"^module\s*\.\s*exports\s*=\s*grammar\s*\(\s*"
    } else {
        r"^module\.exports\s*=\s*grammar\s*\(\s*"
    })?;
    let mut start = None;
    let mut constants = Vec::new();
    let mut comments = Vec::new();
    let declaration_at = ImprovedGrammarJsParser::scan_until(
        content,
        true,
        |byte, ch| {
            if ch == 'c'
                && content
                    .get(byte..)
                    .is_some_and(|tail| tail.starts_with("const"))
            {
                constants.push(byte);
            }
            if ch == 'm'
                && let Some((prefix, tail)) = content.split_at_checked(byte)
                && !prefix.ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '$'))
                && let Some(exports) = declaration.find(tail)
            {
                start = Some(byte + exports.end());
                return true;
            }
            false
        },
        |span| comments.push(span),
    )?;
    if start.is_none() && fragment {
        return Ok(GrammarSource {
            exported: false,
            body: blank_comments(content, comments)?,
            preamble: std::borrow::Cow::Borrowed(""),
            constants: vec![],
        });
    }
    let start = start.context(NO_GRAMMAR)?;
    let preamble = blank_comments(
        content
            .get(..declaration_at)
            .context("Invalid preamble boundary")?,
        comments,
    )?;
    let body = content.get(start..).context("Invalid grammar start")?;
    // Blank only actual comments. Preserve byte offsets, quoted comment
    // markers, delimiters inside regex classes and multibyte characters.
    let mut comments = Vec::new();
    let end = ImprovedGrammarJsParser::scan_boundary(body, ')', |span| comments.push(span))?;
    let body = body.get(..end).context("Invalid grammar end")?;
    Ok(GrammarSource {
        exported: true,
        body: blank_comments(body, comments)?,
        preamble,
        constants,
    })
}

fn blank_comments(
    body: &str,
    comments: Vec<std::ops::Range<usize>>,
) -> Result<std::borrow::Cow<'_, str>> {
    if comments.is_empty() {
        return Ok(std::borrow::Cow::Borrowed(body));
    }
    let mut grammar = String::with_capacity(body.len());
    let mut start = 0;
    for span in comments {
        grammar.push_str(
            body.get(start..span.start)
                .context("Invalid comment boundary")?,
        );
        // A line terminator inside a block comment also ends a return
        // statement. Preserve it while blanking all other source bytes.
        for ch in body
            .get(span.clone())
            .context("Invalid comment span")?
            .chars()
        {
            if matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                grammar.push(ch);
            } else {
                grammar.extend(std::iter::repeat_n(' ', ch.len_utf8()));
            }
        }
        start = span.end;
    }
    grammar.push_str(body.get(start..).context("Invalid comment end")?);
    Ok(std::borrow::Cow::Owned(grammar))
}

pub(super) fn next_entry(input: &str) -> Result<(&str, &str)> {
    let end = ImprovedGrammarJsParser::boundary(input, ',')?;
    let (entry, rest) = input
        .split_at_checked(end)
        .context("Invalid entry boundary")?;
    Ok((entry.trim(), rest.strip_prefix(',').unwrap_or(rest)))
}

/// A function block uses the same lexical boundaries as rule arguments.
/// The final return expression may omit its semicolon.
pub(super) fn next_statement(input: &str) -> Result<(&str, &str)> {
    let end = ImprovedGrammarJsParser::scan_until(input, false, |_, ch| ch == ';', |_| {})?;
    let (statement, rest) = input
        .split_at_checked(end)
        .context("Invalid statement boundary")?;
    Ok((statement.trim(), rest.strip_prefix(';').unwrap_or(rest)))
}

/// Look only at properties of the outer grammar object. Text inside a rule,
/// regex, nested object or ordinary string is never a declaration.
pub(super) fn property<'a>(body: &'a str, name: &str) -> Result<Option<&'a str>> {
    let body = body.trim().trim_end_matches(',').trim_end();
    let mut members = body
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .context("Expected a grammar object")?;
    let mut found = None;
    while !members.trim_start().is_empty() {
        let (entry, rest) = next_entry(members)?;
        members = rest;
        let Some((key, value)) = entry.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let key = key
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| key.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
            .unwrap_or(key);
        if key == name && found.replace(value.trim()).is_some() {
            bail!("duplicate grammar property '{name}'")
        }
    }
    Ok(found)
}

// Keep declarations, lexical references and external scanner ordinals in
// the same identifier domain, including '$' and combining marks.
pub(super) const IDENTIFIER: &str = r"[_\p{XID_Start}$][\p{XID_Continue}$\u{200C}\u{200D}]*";

fn reference_matcher() -> Result<&'static Regex> {
    static SYMBOL: std::sync::LazyLock<Result<Regex, regex::Error>> =
        std::sync::LazyLock::new(|| Regex::new(&format!(r"^\$\.({IDENTIFIER})$")));
    SYMBOL.as_ref().context("Compiling symbol matcher")
}

pub(super) fn grammar_name(body: &str) -> Result<String> {
    let name = property(body, "name")?.context("Could not find grammar name")?;
    let name = ImprovedGrammarJsParser::quoted_value(name).context("Invalid grammar name")?;
    if name.is_empty() {
        bail!("Expected a nonempty grammar name")
    }
    Ok(name)
}

fn declaration_rows<'a>(body: &'a str, role: &str) -> Result<&'a str> {
    let Some(value) = property(body, role)? else {
        return Ok("");
    };
    value
        .strip_prefix('$')
        .map(str::trim_start)
        .and_then(|s| s.strip_prefix("=>"))
        .map(str::trim_start)
        .and_then(|s| s.strip_prefix('['))
        .and_then(|s| s.strip_suffix(']'))
        .with_context(|| format!("{role} must be a $ => [...] declaration"))
}

fn row_items<'a>(mut rows: &'a str, role: &str) -> Result<Vec<&'a str>> {
    let mut items = Vec::new();
    while !rows.trim_start().is_empty() {
        let index = items.len();
        let (entry, tail) = next_entry(rows).with_context(|| format!("invalid {role}[{index}]"))?;
        if entry.is_empty() {
            bail!("missing {role}[{index}]")
        }
        items.push(entry);
        rows = tail;
    }
    Ok(items)
}

fn references(rows: &str, role: &str) -> Result<Vec<String>> {
    let reference = reference_matcher()?;
    row_items(rows, role)?
        .into_iter()
        .enumerate()
        .map(|(i, entry)| {
            let name = reference
                .captures(entry)
                .and_then(|c| c.get(1))
                .with_context(|| format!("{role}[{i}] must name a rule ($.rule)"))?;
            Ok(name.as_str().to_owned())
        })
        .collect()
}

/// The file builder may retry with V2. Both readers must consume the
/// entire outer declaration or report the same unrepresentable member.
pub(super) fn inline_rules(body: &str) -> Result<Vec<String>> {
    references(declaration_rows(body, "inline")?, "inline")
}

/// A nested string can look like a role declaration. Resolve every role
/// that could reserve an inline rule from the same outer object. Keep
/// the older importers unchanged when no substitution was requested.
pub(super) fn inline_roles(
    body: &str,
    grammar: &mut GrammarJs,
    parse_extras: impl FnOnce(&str) -> Result<Vec<Rule>>,
) -> Result<()> {
    grammar.supertypes = references(declaration_rows(body, "supertypes")?, "supertypes")?;
    grammar.extras = parse_extras(declaration_rows(body, "extras")?)?;
    for role in ["conflicts", "precedences"] {
        for group in row_items(declaration_rows(body, role)?, role)? {
            let rows = group
                .strip_prefix('[')
                .and_then(|g| g.strip_suffix(']'))
                .with_context(|| format!("expected an array inside {role}"))?;
            if role == "conflicts" {
                grammar.conflicts.push(references(rows, role)?);
            } else {
                for entry in row_items(rows, role)? {
                    // The named-precedence reader understands literal names
                    // and levels. A $.rule is a different, positional role.
                    if entry.starts_with(['\'', '"']) {
                        quoted_value(entry)?;
                    } else if entry.parse::<i32>().is_err() {
                        bail!(
                            "cannot combine inline declarations with precedence reference {entry}"
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

pub(super) fn word_token(body: &str) -> Result<Option<String>> {
    let Some(word) = property(body, "word")? else {
        return Ok(None);
    };
    let reference = word
        .strip_prefix('$')
        .map(str::trim_start)
        .and_then(|s| s.strip_prefix("=>"))
        .map(str::trim_start)
        .context("word must be a $ => $.rule declaration")?;
    let name = reference_matcher()?
        .captures(reference)
        .and_then(|captures| captures.get(1))
        .context("word must reference exactly one named rule ($ => $.rule)")?;
    Ok(Some(name.as_str().to_owned()))
}

pub(super) fn rules(
    content: &str,
    parse: impl Fn(&str) -> Result<Rule>,
) -> Result<IndexMap<String, Rule>> {
    let mut rules = IndexMap::new();
    let Some(object) = property(content, "rules")? else {
        return Ok(rules);
    };
    let inner = object
        .strip_prefix('{')
        .context("Expected a rules object")?;
    let mut members = ImprovedGrammarJsParser::extract_balanced_braces(inner)?;
    if members.len() + 1 != inner.len() {
        bail!("Unexpected text after the rules object");
    }
    let declaration = Regex::new(&format!(r"^({IDENTIFIER})\s*:\s*\$\s*=>\s*"))?;
    while !members.trim_start().is_empty() {
        let (entry, rest) = next_entry(members)?;
        members = rest;
        let captures = declaration
            .captures(entry)
            .context("Expected a named rule declaration")?;
        let name = captures.get(1).context("Missing rule name")?.as_str();
        let start = captures.get(0).context("Missing rule declaration")?.end();
        let body = entry.get(start..).context("Invalid rule boundary")?;
        let rule = parse(body).with_context(|| format!("Failed to parse rule '{name}'"))?;
        if rules.insert(name.to_owned(), rule).is_some() {
            bail!("duplicate grammar rule '{name}'")
        }
    }
    Ok(rules)
}

pub(super) fn externals(body: &str) -> Result<Vec<ExternalToken>> {
    let Some(value) = property(body, "externals")? else {
        return Ok(Vec::new());
    };
    let mut rows = value
        .strip_prefix('$')
        .map(str::trim_start)
        .and_then(|s| s.strip_prefix("=>"))
        .map(str::trim_start)
        .and_then(|s| s.strip_prefix('['))
        .and_then(|s| s.strip_suffix(']'))
        .context("externals must be a $ => [...] declaration")?;
    let reference = reference_matcher()?;
    // The file builder has also supported quoted and token('name') rows.
    // Only complete literals are declarations. Never turn arbitrary JS
    // expressions or missing elements into external names.
    let literal = Regex::new(r#"^(?:'([^'\\\r\n]+)'|"([^"\\\r\n]+)")$"#)?;
    let mut result = Vec::new();
    while !rows.trim_start().is_empty() {
        let index = result.len();
        let (entry, tail) =
            next_entry(rows).with_context(|| format!("invalid externals[{index}]"))?;
        rows = tail;
        let name = reference
            .captures(entry)
            .and_then(|c| c.get(1))
            .or_else(|| {
                let quoted = entry
                    .strip_prefix("token(")
                    .and_then(|s| s.strip_suffix(')'))
                    .map(str::trim)
                    .unwrap_or(entry);
                literal
                    .captures(quoted)
                    .and_then(|c| c.get(1).or_else(|| c.get(2)))
            })
            .map(|m| m.as_str())
            .with_context(|| {
                format!("externals[{index}] must be a named $.symbol or quoted token")
            })?;
        result.push(ExternalToken {
            name: name.to_owned(),
            symbol: name.to_owned(),
        });
    }
    Ok(result)
}

pub(super) const MAX_HELPERS: usize = 64;
pub(super) const MAX_LIST_ITEMS: usize = 12;

/// Share complete argument and leaf boundaries with the named-precedence
/// importer. No caller should be able to retry past an invalid suffix.
pub(super) fn arguments<'a>(text: &'a str, name: &str) -> Result<&'a str> {
    ImprovedGrammarJsParser::new(text)?.extract_function_args(text, name)
}

pub(super) fn leaf(text: &str) -> Result<Rule> {
    ImprovedGrammarJsParser::new(text)?.parse_rule(text)
}

pub(super) fn quoted_value(text: &str) -> Result<String> {
    ImprovedGrammarJsParser::quoted_value(text)
}

#[derive(Clone, Copy)]
struct ImprovedGrammarJsParser<'a> {
    content: &'a str,
    symbol: &'static Regex,
    helpers: usize,
    list_items: usize,
}

impl<'a> ImprovedGrammarJsParser<'a> {
    fn new(content: &'a str) -> Result<Self> {
        Ok(Self {
            content,
            symbol: reference_matcher()?,
            helpers: 0,
            list_items: 0,
        })
    }

    fn symbol_name(&self, reference: &str) -> Result<String> {
        self.symbol
            .captures(reference)
            .and_then(|captures| captures.get(1))
            .map(|name| name.as_str().to_owned())
            .with_context(|| format!("Invalid symbol reference: {reference}"))
    }

    fn parse(&self) -> Result<GrammarJs> {
        self.parse_grammar_object(&grammar_source(self.content)?.body)
    }
    fn parse_grammar_object(&self, content: &str) -> Result<GrammarJs> {
        let mut grammar = GrammarJs::new("".to_string());

        // Extract name
        grammar.name = grammar_name(content)?;

        // Extract word
        grammar.word = word_token(content)?;

        // Extract inline rules
        grammar.inline = inline_rules(content)?;

        if grammar.inline.is_empty() {
            grammar.conflicts = self.extract_conflicts(content);
            grammar.extras = self.extract_extras(content)?;
            grammar.precedences = self.extract_precedences(content);
            grammar.supertypes = self.extract_supertypes(content);
        } else {
            inline_roles(content, &mut grammar, |rows| self.parse_rule_array(rows))?;
            grammar.precedences =
                self.parse_precedences_array(declaration_rows(content, "precedences")?);
        }
        grammar.externals = externals(content)?;

        // Extract rules
        grammar.rules = rules(content, |body| self.parse_rule(body))?;
        super::infer_imported_compiler_identity(&mut grammar);

        Ok(grammar)
    }

    fn extract_conflicts(&self, content: &str) -> Vec<Vec<String>> {
        // Find conflicts: $ => [...]
        if let Some(conflicts_start) = content.find("conflicts:") {
            let after_conflicts = &content[conflicts_start + 10..]; // Skip "conflicts:"
            let trimmed = after_conflicts.trim_start();

            // Skip $ =>
            if let Some(arrow_pos) = trimmed.find("=>") {
                let after_arrow = trimmed[arrow_pos + 2..].trim_start();

                if after_arrow.starts_with('[') {
                    // Extract the array content by matching brackets
                    if let Ok(array_content) = self.extract_balanced_brackets(&after_arrow[1..]) {
                        return self.parse_conflicts_array(&array_content);
                    }
                }
            }
        }

        Vec::new()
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
                    let array_content = self.extract_balanced_brackets(&after_arrow[1..])?;
                    return self.parse_rule_array(&array_content);
                }
            }
        }

        Ok(vec![])
    }

    fn extract_precedences(&self, content: &str) -> Vec<Vec<(String, i32)>> {
        // Match precedences: $ => [[...], [...]]
        if let Ok(prec_regex) =
            Regex::new(r#"precedences:\s*\$\s*=>\s*\[([^\]]+(?:\][^\]]*\[)*[^\]]*)\]"#)
        {
            if let Some(caps) = prec_regex.captures(content) {
                self.parse_precedences_array(&caps[1])
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        }
    }

    fn extract_supertypes(&self, content: &str) -> Vec<String> {
        // Match supertypes: $ => [...]
        if let Ok(super_regex) = Regex::new(r#"supertypes:\s*\$\s*=>\s*\[([^\]]+)\]"#) {
            if let Some(caps) = super_regex.captures(content) {
                self.parse_symbol_array(&caps[1])
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        }
    }

    fn parse_rule(&self, rule_def: &str) -> Result<Rule> {
        let trimmed = rule_def.trim();

        if self.helpers > MAX_HELPERS {
            bail!("grammar.js supports at most {MAX_HELPERS} nested rule helpers")
        }
        // Pass a copy to descendants. A sibling starts with the same budget
        // even when the previous child failed or used the last allowed level.
        let child = Self {
            helpers: self.helpers + 1,
            ..*self
        };
        if trimmed.starts_with("seq(") {
            child.parse_seq_rule(trimmed)
        } else if trimmed.starts_with("choice(") {
            child.parse_choice_rule(trimmed)
        } else if trimmed.starts_with("optional(") {
            child.parse_optional_rule(trimmed)
        } else if trimmed.starts_with("repeat(") {
            child.parse_repeat_rule(trimmed)
        } else if trimmed.starts_with("repeat1(") {
            child.parse_repeat1_rule(trimmed)
        } else if trimmed.starts_with("prec(") {
            child.parse_prec_rule(trimmed)
        } else if trimmed.starts_with("prec.left(") {
            child.parse_prec_left_rule(trimmed)
        } else if trimmed.starts_with("prec.right(") {
            child.parse_prec_right_rule(trimmed)
        } else if trimmed.starts_with("prec.dynamic(") {
            child.parse_prec_dynamic_rule(trimmed)
        } else if trimmed.starts_with("field(") {
            child.parse_field_rule(trimmed)
        } else if trimmed.starts_with("alias(") {
            child.parse_alias_rule(trimmed)
        } else if trimmed.starts_with("token(") {
            child.parse_token_rule(trimmed)
        } else if trimmed.starts_with("token.immediate(") {
            child.parse_immediate_token_rule(trimmed)
        } else if trimmed.starts_with("/") {
            // Regular expression pattern - handle both single-line and multi-line regexes
            if let Some(end_pos) = self.find_regex_end(trimmed) {
                if end_pos + 1 != trimmed.len() {
                    bail!("Unsupported flags or extra text after regex literal")
                }
                let pattern = trimmed
                    .get(1..end_pos)
                    .context("Invalid pattern boundary")?
                    .to_owned();
                Ok(Rule::Pattern { value: pattern })
            } else {
                bail!("Unterminated regex pattern: {}", trimmed)
            }
        } else if trimmed.starts_with("'") || trimmed.starts_with("\"") {
            Ok(Rule::String {
                value: Self::quoted_value(trimmed)?,
            })
        } else if trimmed.starts_with("$.") {
            Ok(Rule::Symbol {
                name: self.symbol_name(trimmed)?,
            })
        } else if trimmed.starts_with("commaSep(") {
            // Handle commaSep helper function
            child.parse_comma_sep(trimmed, false)
        } else if trimmed.starts_with("commaSep1(") {
            // Handle commaSep1 helper function
            child.parse_comma_sep(trimmed, true)
        } else if trimmed.starts_with("sepBy(") {
            // Handle sepBy helper function (separated by)
            child.parse_sep_by(trimmed, false)
        } else if trimmed.starts_with("sepBy1(") {
            // Handle sepBy1 helper function (separated by, at least one)
            child.parse_sep_by(trimmed, true)
        } else if trimmed == "blank()" {
            // Handle blank rule
            Ok(Rule::Blank)
        } else if self.is_function_call(trimmed) {
            // Handle custom helper functions by trying to expand them
            child.parse_custom_helper(trimmed)
        } else {
            bail!(
                "Unknown rule pattern: {}. Expected one of: seq(), choice(), optional(), repeat(), repeat1(), prec(), prec.left(), prec.right(), prec.dynamic(), field(), alias(), token(), token.immediate(), /regex/, 'string', $.symbol",
                trimmed
            )
        }
    }

    fn quoted_value(text: &str) -> Result<String> {
        let mut chars = text.char_indices().peekable();
        let (_, quote) = chars.next().context("Expected quoted string")?;
        if !matches!(quote, '\'' | '"') {
            bail!("Expected quoted string")
        }
        let end = Self::literal_end(&mut chars, quote).context("Unterminated string literal")?;
        if chars.next().is_some() {
            bail!("Unexpected text after string literal")
        }
        let mut body = text.get(1..end).context("Invalid string boundary")?.chars();
        let mut value = String::new();
        while let Some(c) = body.next() {
            if c == '\\' {
                let escaped = body.next().context("Unterminated string escape")?;
                // Decode escaped delimiters and preserve other escape spelling.
                if !matches!(escaped, '"' | '\'' | '\\') {
                    value.push('\\');
                }
                value.push(escaped);
            } else {
                value.push(c);
            }
        }
        Ok(value)
    }

    fn parse_seq_rule(&self, rule_def: &str) -> Result<Rule> {
        let content = self.extract_function_args(rule_def, "seq")?;
        let members = self.parse_rule_list(content)?;
        Ok(Rule::Seq { members })
    }

    fn parse_choice_rule(&self, rule_def: &str) -> Result<Rule> {
        let content = self.extract_function_args(rule_def, "choice")?;
        let members = self.parse_rule_list(content)?;
        Ok(Rule::Choice { members })
    }

    fn unary_argument(&self, rule_def: &str, name: &str) -> Result<Rule> {
        let content = self.extract_function_args(rule_def, name)?;
        let (item, rest) = self.extract_rule_definition(content)?;
        if item.is_empty() || !rest.trim().is_empty() {
            bail!("{name}() requires exactly one argument")
        }
        self.parse_rule(item)
    }

    fn parse_optional_rule(&self, rule_def: &str) -> Result<Rule> {
        let value = self.unary_argument(rule_def, "optional")?;
        Ok(Rule::Optional {
            value: Box::new(value),
        })
    }

    fn parse_repeat_rule(&self, rule_def: &str) -> Result<Rule> {
        let content_rule = self.unary_argument(rule_def, "repeat")?;
        Ok(Rule::Repeat {
            content: Box::new(content_rule),
        })
    }

    fn parse_repeat1_rule(&self, rule_def: &str) -> Result<Rule> {
        let content_rule = self.unary_argument(rule_def, "repeat1")?;
        Ok(Rule::Repeat1 {
            content: Box::new(content_rule),
        })
    }

    fn parse_prec_rule(&self, rule_def: &str) -> Result<Rule> {
        let content = self.extract_function_args(rule_def, "prec")?;
        let (first, second) = Self::argument_pair(content, "prec")?;
        let value: i32 = first.parse().context("Failed to parse precedence value")?;
        let content_rule = self.parse_rule(second)?;

        Ok(Rule::Prec {
            value,
            content: Box::new(content_rule),
        })
    }

    fn parse_prec_left_rule(&self, rule_def: &str) -> Result<Rule> {
        let content = self.extract_function_args(rule_def, "prec.left")?;
        let (first, second) = Self::argument_pair(content, "prec.left")?;
        let value: i32 = first.parse().context("Failed to parse precedence value")?;
        let content_rule = self.parse_rule(second)?;

        Ok(Rule::PrecLeft {
            value,
            content: Box::new(content_rule),
        })
    }

    fn parse_prec_right_rule(&self, rule_def: &str) -> Result<Rule> {
        let content = self.extract_function_args(rule_def, "prec.right")?;
        let (first, second) = Self::argument_pair(content, "prec.right")?;
        let value: i32 = first.parse().context("Failed to parse precedence value")?;
        let content_rule = self.parse_rule(second)?;

        Ok(Rule::PrecRight {
            value,
            content: Box::new(content_rule),
        })
    }

    fn parse_prec_dynamic_rule(&self, rule_def: &str) -> Result<Rule> {
        let content = self.extract_function_args(rule_def, "prec.dynamic")?;
        let (first, second) = Self::argument_pair(content, "prec.dynamic")?;
        let value: i32 = first.parse().context("Failed to parse precedence value")?;
        let content_rule = self.parse_rule(second)?;

        Ok(Rule::PrecDynamic {
            value,
            content: Box::new(content_rule),
        })
    }

    fn parse_field_rule(&self, rule_def: &str) -> Result<Rule> {
        let content = self.extract_function_args(rule_def, "field")?;
        let (first, second) = Self::argument_pair(content, "field")?;
        let name = Self::quoted_value(first)?;
        let content_rule = self.parse_rule(second)?;

        Ok(Rule::Field {
            name,
            content: Box::new(content_rule),
        })
    }

    fn parse_alias_rule(&self, rule_def: &str) -> Result<Rule> {
        let content = self.extract_function_args(rule_def, "alias")?;
        let (first, second) = Self::argument_pair(content, "alias")?;
        let content_rule = self.parse_rule(first)?;
        let (value, named) = if second.starts_with("$.") {
            (self.symbol_name(second)?, true)
        } else {
            (Self::quoted_value(second)?, false)
        };

        Ok(Rule::Alias {
            content: Box::new(content_rule),
            value,
            named,
        })
    }

    fn parse_token_rule(&self, rule_def: &str) -> Result<Rule> {
        let content_rule = self.unary_argument(rule_def, "token")?;
        Ok(Rule::Token {
            content: Box::new(content_rule),
        })
    }

    fn parse_immediate_token_rule(&self, rule_def: &str) -> Result<Rule> {
        let content_rule = self.unary_argument(rule_def, "token.immediate")?;
        Ok(Rule::ImmediateToken {
            content: Box::new(content_rule),
        })
    }

    fn extract_function_args<'b>(&self, rule_def: &'b str, func_name: &str) -> Result<&'b str> {
        let arguments = rule_def
            .strip_prefix(func_name)
            .and_then(|rest| rest.strip_prefix('('))
            .with_context(|| format!("Expected {func_name} function"))?;
        let end = self
            .find_matching_paren(arguments)
            .with_context(|| format!("Unmatched parentheses in {func_name}"))?;
        if !arguments
            .get(end + 1..)
            .is_some_and(|tail| tail.trim().is_empty())
        {
            bail!("Unexpected text after {func_name}()")
        }
        arguments.get(..end).context("Invalid argument boundary")
    }

    fn argument_pair<'b>(content: &'b str, name: &str) -> Result<(&'b str, &'b str)> {
        let split = |input: &'b str| -> Result<(&'b str, &'b str)> {
            let end = Self::boundary(input, ',')?;
            let (value, tail) = input
                .split_at_checked(end)
                .context("Invalid argument boundary")?;
            Ok((value.trim(), tail.strip_prefix(',').unwrap_or(tail)))
        };
        let (first, rest) = split(content)?;
        let (second, tail) = split(rest)?;
        if first.is_empty() || second.is_empty() || !tail.trim().is_empty() {
            bail!("{name}() requires two arguments")
        }
        Ok((first, second))
    }

    fn parse_rule_list(&self, mut content: &str) -> Result<Vec<Rule>> {
        let mut rules = Vec::new();
        while !content.trim_start().is_empty() {
            let (rule, tail) = self.extract_rule_definition(content)?;
            if rule.is_empty() {
                bail!("Expected a rule before ','")
            }
            rules.push(self.parse_rule(rule)?);
            content = tail;
        }
        Ok(rules)
    }

    fn parse_symbol_array(&self, content: &str) -> Vec<String> {
        content
            .split(',')
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(|s| {
                if s.starts_with("$.") {
                    s[2..].to_string()
                } else {
                    s.to_string()
                }
            })
            .collect()
    }

    fn parse_conflicts_array(&self, content: &str) -> Vec<Vec<String>> {
        // Parse nested arrays like [[$.a, $.b], [$.c, $.d]]
        let mut conflicts = Vec::new();
        let mut current_conflict = Vec::new();
        let mut current_item = String::new();
        let mut depth = 0;
        let mut in_string = false;

        for ch in content.chars() {
            match ch {
                '[' if !in_string => {
                    depth += 1;
                    if depth == 1 {
                        // Start of a new conflict group
                        current_conflict.clear();
                    }
                }
                ']' if !in_string => {
                    depth -= 1;
                    if depth == 0 {
                        // End of a conflict group
                        if !current_item.trim().is_empty() {
                            let item = current_item.trim();
                            let name = if item.starts_with("$.") {
                                item[2..].to_string()
                            } else {
                                item.to_string()
                            };
                            current_conflict.push(name);
                        }
                        if !current_conflict.is_empty() {
                            conflicts.push(current_conflict.clone());
                        }
                        current_item.clear();
                    }
                }
                ',' if !in_string && depth == 1 => {
                    // Item separator within a conflict group
                    if !current_item.trim().is_empty() {
                        let item = current_item.trim();
                        let name = if item.starts_with("$.") {
                            item[2..].to_string()
                        } else {
                            item.to_string()
                        };
                        current_conflict.push(name);
                    }
                    current_item.clear();
                }
                '\'' | '"' => in_string = !in_string,
                _ => {
                    if depth > 0 {
                        current_item.push(ch);
                    }
                }
            }
        }

        conflicts
    }

    fn parse_rule_array(&self, content: &str) -> Result<Vec<Rule>> {
        self.parse_rule_list(content)
    }

    fn parse_precedences_array(&self, content: &str) -> Vec<Vec<(String, i32)>> {
        // Parse precedences array like [[prec(1, $.rule1), prec(2, $.rule2)], ...]
        let mut precedences = Vec::new();
        let mut current_group = Vec::new();
        let mut current_item = String::new();
        let mut depth = 0;
        let mut in_string = false;
        let mut escape_next = false;

        for ch in content.chars() {
            if escape_next {
                current_item.push(ch);
                escape_next = false;
                continue;
            }

            match ch {
                '\\' => {
                    current_item.push(ch);
                    escape_next = true;
                }
                '\'' | '"' => {
                    current_item.push(ch);
                    in_string = !in_string;
                }
                '[' if !in_string => {
                    depth += 1;
                    if depth == 1 {
                        current_group.clear();
                    }
                }
                ']' if !in_string => {
                    depth -= 1;
                    if depth == 0 {
                        // End of a precedence group
                        let trimmed = current_item.trim();
                        if !trimmed.is_empty()
                            && let Some(prec) = self.parse_precedence_item(trimmed)
                        {
                            current_group.push(prec);
                        }
                        if !current_group.is_empty() {
                            precedences.push(current_group.clone());
                        }
                        current_item.clear();
                    }
                }
                ',' if !in_string && depth == 1 => {
                    // Item separator within a precedence group
                    let trimmed = current_item.trim();
                    if !trimmed.is_empty()
                        && let Some(prec) = self.parse_precedence_item(trimmed)
                    {
                        current_group.push(prec);
                    }
                    current_item.clear();
                }
                '(' | ')' if !in_string => {
                    current_item.push(ch);
                }
                _ => {
                    if depth > 0 {
                        current_item.push(ch);
                    }
                }
            }
        }

        precedences
    }

    fn parse_precedence_item(&self, item: &str) -> Option<(String, i32)> {
        let trimmed = item.trim();

        // Handle prec(value, $.rule) pattern
        if trimmed.starts_with("prec(")
            && let Ok(content) = self.extract_function_args(trimmed, "prec")
        {
            let parts: Vec<&str> = content.splitn(2, ',').collect();
            if parts.len() == 2
                && let Ok(value) = parts[0].trim().parse::<i32>()
            {
                let rule = parts[1].trim();
                let name = if rule.starts_with("$.") {
                    rule[2..].to_string()
                } else {
                    rule.to_string()
                };
                return Some((name, value));
            }
        }

        // Handle simple $.rule pattern (default precedence 0)
        if trimmed.starts_with("$.") {
            return Some((trimmed[2..].to_string(), 0));
        }

        None
    }

    /// Return the byte offset of the closing quote or regex slash. The
    /// opening delimiter has already been consumed from the original input.
    fn literal_end(
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        delimiter: char,
    ) -> Option<usize> {
        let mut in_class = false;
        while let Some((byte, ch)) = chars.next() {
            match ch {
                '\\' => {
                    chars.next()?;
                }
                '[' if delimiter == '/' => in_class = true,
                ']' if delimiter == '/' => in_class = false,
                _ if ch == delimiter && !in_class => return Some(byte),
                _ => {}
            }
        }
        None
    }

    /// Scan grammar DSL punctuation without interpreting JavaScript. A comma
    /// ends only the outermost rule. Escaped delimiters, regex classes and
    /// comments cannot terminate the surrounding expression. Keep every
    /// offset relative to the original UTF-8 string, even for mixed scripts.
    fn boundary(content: &str, stop: char) -> Result<usize> {
        Self::scan_boundary(content, stop, |_| {})
    }

    fn scan_boundary(
        content: &str,
        stop: char,
        comment: impl FnMut(std::ops::Range<usize>),
    ) -> Result<usize> {
        let end = Self::scan_until(content, false, |_, ch| ch == stop, comment)?;
        if end == content.len() && stop != ',' {
            bail!("Expected closing {stop} in grammar.js")
        }
        Ok(end)
    }

    fn scan_until(
        content: &str,
        preamble: bool,
        found: impl FnMut(usize, char) -> bool,
        comment: impl FnMut(std::ops::Range<usize>),
    ) -> Result<usize> {
        Self::scan_tokens(content, preamble, found, comment, |_, _| {})
    }

    fn scan_tokens(
        content: &str,
        preamble: bool,
        mut found: impl FnMut(usize, char) -> bool,
        mut comment: impl FnMut(std::ops::Range<usize>),
        mut observe: impl FnMut(usize, char),
    ) -> Result<usize> {
        let mut expected = Vec::new();
        let mut position = Position::Statement;
        let mut chars = content.char_indices().peekable();
        while let Some((byte, ch)) = chars.next() {
            observe(byte, ch);
            if expected.is_empty() && position != Position::Property && found(byte, ch) {
                return Ok(byte);
            }
            match ch {
                '/' if matches!(chars.peek(), Some((_, '/'))) => {
                    let end = chars
                        .find(|(_, c)| matches!(c, '\r' | '\n' | '\u{2028}' | '\u{2029}'))
                        .map_or(content.len(), |(offset, _)| offset);
                    comment(byte..end);
                    continue;
                }
                '/' if matches!(chars.peek(), Some((_, '*'))) => {
                    chars.next();
                    loop {
                        let (_, c) = chars.next().context("Unterminated grammar comment")?;
                        if c == '*'
                            && let Some((offset, _)) = chars.next_if(|(_, c)| *c == '/')
                        {
                            comment(byte..offset + 1);
                            break;
                        }
                    }
                    continue;
                }
                // A constant before module.exports may divide by another
                // value. Its slash must not consume the later declaration.
                '/' if preamble && position.accepts_division() => {
                    position = Position::Operand;
                    continue;
                }
                '\'' | '"' | '/' | '`' => {
                    Self::literal_end(&mut chars, ch)
                        .with_context(|| format!("Unterminated {ch} literal at byte {byte}"))?;
                    position = Position::Value;
                    continue;
                }
                // Scan the whole identifier, including Unicode continuations.
                // A slash after "return" starts an expression, while one
                // after "obj.return" or "returnValue" can be division.
                _ if preamble
                    && (ch.is_alphabetic() || matches!(ch, '_' | '$') || !ch.is_ascii()) =>
                {
                    static WORD: std::sync::LazyLock<Result<Regex, regex::Error>> =
                        std::sync::LazyLock::new(|| Regex::new(&format!("^{IDENTIFIER}")));
                    if let Some(word) = WORD
                        .as_ref()
                        .context("Compiling preamble identifier")?
                        .find(content.get(byte..).context("Invalid identifier boundary")?)
                    {
                        while chars.next_if(|(i, _)| *i < byte + word.end()).is_some() {}
                        position =
                            position.word(word.as_str(), expected.last_mut().map(|(_, role)| role));
                    }
                }
                '(' => expected.push((')', position.open(ch))),
                '[' => expected.push((']', position.open(ch))),
                '{' => expected.push(('}', position.open(ch))),
                ')' | ']' | '}' => {
                    let (close, role) = expected
                        .pop()
                        .with_context(|| format!("Unexpected {ch} at byte {byte}"))?;
                    if close != ch {
                        bail!("Expected {close}, found {ch} at byte {byte}")
                    }
                    position = Position::close(role);
                }
                _ if preamble && !ch.is_whitespace() => {
                    position = position.punctuation(
                        ch,
                        &mut chars,
                        expected.last_mut().map(|(_, role)| role),
                    );
                }
                _ => {}
            }
        }
        if let Some((close, _)) = expected.last() {
            bail!("Expected closing {close} in grammar.js")
        }
        Ok(content.len())
    }

    fn extract_balanced_braces(content: &str) -> Result<&str> {
        let end = Self::boundary(content, '}')?;
        content.get(..end).context("Invalid rule boundary")
    }
    fn extract_balanced_brackets(&self, content: &str) -> Result<String> {
        let end = Self::boundary(content, ']')?;
        Ok(content
            .get(..end)
            .context("Invalid array boundary")?
            .to_owned())
    }

    // separated() stores two copies of the item. Count only paths through
    // the duplicated child, so separate lists don't compound each other.
    fn list_item_parser(&self) -> Result<Self> {
        if self.list_items >= MAX_LIST_ITEMS {
            bail!("grammar.js supports at most {MAX_LIST_ITEMS} nested separated-list items")
        }
        Ok(Self {
            list_items: self.list_items + 1,
            ..*self
        })
    }

    /// Parse commaSep/commaSep1 helper functions
    fn parse_comma_sep(&self, rule_def: &str, require_one: bool) -> Result<Rule> {
        let func_name = if require_one { "commaSep1" } else { "commaSep" };
        Ok(Self::separated(
            Rule::String {
                value: ",".to_owned(),
            },
            self.list_item_parser()?
                .unary_argument(rule_def, func_name)?,
            require_one,
        ))
    }

    fn separated(separator: Rule, item: Rule, require_one: bool) -> Rule {
        let list = Rule::Seq {
            members: vec![
                item.clone(),
                Rule::Repeat {
                    content: Box::new(Rule::Seq {
                        members: vec![separator, item],
                    }),
                },
            ],
        };
        if require_one {
            list
        } else {
            Rule::Optional {
                value: Box::new(list),
            }
        }
    }

    fn find_matching_paren(&self, content: &str) -> Result<usize> {
        Self::boundary(content, ')')
    }

    fn find_regex_end(&self, content: &str) -> Option<usize> {
        let mut chars = content.char_indices().peekable();
        chars.next_if(|(_, ch)| *ch == '/')?;
        Self::literal_end(&mut chars, '/')
    }

    fn extract_rule_definition<'b>(&self, content: &'b str) -> Result<(&'b str, &'b str)> {
        next_entry(content)
    }
    /// Parse sepBy/sepBy1 helper functions
    fn parse_sep_by(&self, rule_def: &str, require_one: bool) -> Result<Rule> {
        let func_name = if require_one { "sepBy1" } else { "sepBy" };

        let args = self.extract_function_args(rule_def, func_name)?;
        let (separator, item) = Self::argument_pair(args, func_name)?;
        Ok(Self::separated(
            self.parse_rule(separator)?,
            self.list_item_parser()?.parse_rule(item)?,
            require_one,
        ))
    }

    /// Check if a string looks like a function call
    fn is_function_call(&self, s: &str) -> bool {
        if let Some(paren_pos) = s.find('(') {
            let func_name = s[..paren_pos].trim();
            // Check if it's a known function
            !matches!(
                func_name,
                "seq"
                    | "choice"
                    | "optional"
                    | "repeat"
                    | "repeat1"
                    | "prec"
                    | "prec.left"
                    | "prec.right"
                    | "prec.dynamic"
                    | "field"
                    | "alias"
                    | "token"
                    | "token.immediate"
                    | "commaSep"
                    | "commaSep1"
                    | "sepBy"
                    | "sepBy1"
                    | "blank"
            ) && s.ends_with(')')
        } else {
            false
        }
    }

    /// Try to parse a custom helper function
    fn parse_custom_helper(&self, rule_def: &str) -> Result<Rule> {
        // For now, we'll just return an error for unknown functions
        // In the future, this could be extended to handle custom helpers
        let paren_pos = rule_def.find('(').unwrap_or(rule_def.len());
        let func_name = rule_def[..paren_pos].trim();
        bail!(
            "Unknown helper function: {}. Consider defining it or using standard Tree-sitter functions.",
            func_name
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_basic_parsing() {
        let grammar_js = r#"
module.exports = grammar({
  name: 'simple',
  
  rules: {
    source: $ => $.expression,
    expression: $ => /\d+/
  }
});
        "#;

        let result = parse_grammar_js_v2(grammar_js);
        assert!(result.is_ok());
        let grammar = result.unwrap();
        assert_eq!(grammar.name, "simple");
        assert_eq!(grammar.rules.len(), 2);
    }

    #[test]
    fn test_parse_simple_grammar() {
        let grammar_js = r#"
module.exports = grammar({
  name: 'test',
  
  rules: {
    source_file: $ => repeat($.statement),
    
    statement: $ => choice(
      $.expression_statement,
      $.return_statement
    ),
    
    expression_statement: $ => seq(
      $.expression,
      ';'
    ),
    
    return_statement: $ => seq(
      'return',
      optional($.expression),
      ';'
    ),
    
    expression: $ => choice(
      $.identifier,
      $.number
    ),
    
    identifier: $ => /[a-zA-Z_]\w*/,
    
    number: $ => /\d+/
  }
});
        "#;

        let grammar = parse_grammar_js_v2(grammar_js).unwrap();
        assert_eq!(grammar.name, "test");
        assert_eq!(grammar.rules.len(), 7);
    }

    #[test]
    fn unicode_nested_rules_preserve_all_values_and_following_rule() {
        let grammar = parse_grammar_js_v2(
            r#"module.exports = grammar({
            name: 'κόσμος',
            extras: $ => ['界', /é+/],
            rules: {
                source: $ => seq('🦀', choice('é', $.word)),
                word: $ => /文+\/λ/,
                after: $ => '终',
            }
        });"#,
        )
        .unwrap();
        assert_eq!(grammar.name, "κόσμος");
        assert!(
            matches!(grammar.extras.as_slice(), [Rule::String { value: text }, Rule::Pattern { value: pattern }] if text == "界" && pattern == "é+")
        );
        assert_eq!(grammar.rules.len(), 3);
        let Some(Rule::Seq { members }) = grammar.rules.get("source") else {
            panic!("source must be a sequence");
        };
        let [Rule::String { value }, Rule::Choice { members }] = members.as_slice() else {
            panic!("expected a literal and a choice");
        };
        assert_eq!(value, "🦀");
        assert!(
            matches!(members.as_slice(), [Rule::String { value }, Rule::Symbol { name }] if value == "é" && name == "word")
        );
        assert!(
            matches!(grammar.rules.get("word"), Some(Rule::Pattern { value }) if value == r"文+\/λ")
        );
        assert!(
            matches!(grammar.rules.get("after"), Some(Rule::String { value }) if value == "终")
        );
    }

    #[test]
    fn unicode_delimiter_offsets_are_source_bytes() {
        let parser = ImprovedGrammarJsParser::new("").unwrap();
        for prefix in ["a", "é", "界", "🦀", "e\u{301}λ"] {
            let quoted = format!("'{prefix}'");
            let rule = format!("  {quoted}, next: $ => 'ok'");
            assert_eq!(
                parser
                    .find_matching_paren(&format!("{quoted})suffix"))
                    .unwrap(),
                quoted.len()
            );
            assert_eq!(
                ImprovedGrammarJsParser::extract_balanced_braces(&format!("{quoted}}}tail"))
                    .unwrap(),
                quoted
            );
            assert_eq!(
                parser
                    .extract_balanced_brackets(&format!("{quoted}]tail"))
                    .unwrap(),
                quoted
            );
            assert_eq!(
                parser
                    .extract_function_args(&format!("seq({quoted})"), "seq")
                    .unwrap(),
                quoted
            );
            assert_eq!(
                parser.find_regex_end(&format!("/{prefix}/")),
                Some(1 + prefix.len())
            );
            assert_eq!(
                parser.extract_rule_definition(&rule).unwrap(),
                (quoted.as_str(), " next: $ => 'ok'")
            );
        }
    }

    #[test]
    fn unicode_regex_delimiters_do_not_split_arguments() {
        let grammar = parse_grammar_js_v2(
            r#"module.exports = grammar({
            name: 'strings',
            rules: {
                source: $ => choice(
                    /"[^"]*"/, /'[^']*'/, /[é,]+/, '🦀)'
                ),
                after: $ => /λ,界/,
                end: $ => '!'
            }
        });"#,
        )
        .unwrap();
        let Some(Rule::Choice { members }) = grammar.rules.get("source") else {
            panic!("source must be a choice");
        };
        assert!(matches!(members.as_slice(), [
            Rule::Pattern { value: double }, Rule::Pattern { value: single },
            Rule::Pattern { value: class }, Rule::String { value: literal }
        ] if double == r#""[^"]*""# && single == "'[^']*'" && class == "[é,]+" && literal == "🦀)"));
        assert!(
            matches!(grammar.rules.get("after"), Some(Rule::Pattern { value }) if value == "λ,界")
        );
        assert!(matches!(grammar.rules.get("end"), Some(Rule::String { value }) if value == "!"));
    }

    #[test]
    fn unicode_incomplete_input_returns_an_error() {
        for partial in [
            "module.exports = grammar({name: '🦀', rules: {word: $ => seq('λ',",
            "module.exports = grammar({name: 'ñ', rules: {word: $ => /λ}});",
        ] {
            assert!(parse_grammar_js_v2(partial).is_err(), "{partial}");
        }
    }
    #[test]
    fn unicode_rules_keep_comments_outside_literals_and_preserve_alias_arguments() {
        let grammar = parse_grammar_js_v2(
            r#"module.exports = grammar({
              // rules: { ignored: $ => '🦀' }
              name: "real",
              rules: {
                /* 雪 } ) /[ / */ source: $ => alias(
                    seq('界,', /* unbalanced ) ] */ $.word), $.visible,
                ),
                // A slash inside a regex class belongs to its pattern.
                word: $ => /[/,λ]+/,
                literal: $ => 'λ\'x//y',
                next: $ => "/*literal*/"
              }
            });"#,
        )
        .unwrap();
        assert_eq!(grammar.rules.len(), 4);
        let Some(Rule::Alias {
            content,
            value,
            named: true,
        }) = grammar.rules.get("source")
        else {
            panic!("expected a named alias");
        };
        assert_eq!(value, "visible");
        let Rule::Seq { members } = content.as_ref() else {
            panic!("expected a sequence");
        };
        assert!(
            matches!(members.as_slice(), [Rule::String { value }, Rule::Symbol { name }] if value == "界," && name == "word")
        );
        assert!(
            matches!(grammar.rules.get("word"), Some(Rule::Pattern {value}) if value == "[/,λ]+")
        );
        assert!(
            matches!(grammar.rules.get("literal"), Some(Rule::String {value}) if value == "λ'x//y")
        );
        assert!(
            matches!(grammar.rules.get("next"), Some(Rule::String {value}) if value == "/*literal*/")
        );
    }

    #[test]
    fn unicode_helper_arguments_respect_pattern_delimiters() {
        let grammar = parse_grammar_js_v2(
            r#"module.exports = grammar({name:'list', rules:{
                source: $ => sepBy1(/λ,界/, field('a,b', $.item)),
                item: $ => 'ok'
            }});"#,
        )
        .unwrap();
        let Some(Rule::Seq { members }) = grammar.rules.get("source") else {
            panic!("expected a nonempty list");
        };
        let [Rule::Field { name, .. }, Rule::Repeat { content }] = members.as_slice() else {
            panic!("expected an item and a repeat");
        };
        assert_eq!(name, "a,b");
        let Rule::Seq { members } = content.as_ref() else {
            panic!("expected the repeated sequence");
        };
        assert!(
            matches!(members.as_slice(), [Rule::Pattern {value}, Rule::Field {name,..}] if value == "λ,界" && name == "a,b")
        );
    }

    #[test]
    fn unicode_invalid_tail_does_not_return_a_partial_grammar() {
        for tail in [
            "other: $ => seq('x']",
            "not_a_rule",
            "a: $ => alias('λ', $.item, $.extra)",
            "x: $ => '界' + 'λ'",
        ] {
            let source =
                format!("module.exports = grammar({{name:'g',rules:{{ok: $ => '🦀', {tail}}}}});");
            assert!(parse_grammar_js_v2(&source).is_err(), "{tail}");
        }
    }

    fn import_rule(definition: &str) -> Result<GrammarJs> {
        parse_grammar_js_v2(&format!(
            "module.exports = grammar({{name:'g', rules:{{root: $ => {definition}}}}});"
        ))
    }

    #[test]
    fn unicode_symbol_reference_matches_the_declared_spelling() {
        let name = "cafe\u{301}";
        let grammar = parse_grammar_js_v2(&format!(
            "module.exports = grammar({{name:'g',rules:{{root: $ => $.{name}, {name}: $ => 'é'}}}});"
        )).unwrap();
        assert!(
            matches!(grammar.rules.get("root"), Some(Rule::Symbol { name: actual }) if actual == name)
        );
        assert!(grammar.rules.contains_key(name));
    }

    #[test]
    fn unicode_named_alias_requires_a_whole_symbol() {
        for invalid in ["$.", "$.name + 'suffix'", "$.item.next", "$.bad-name"] {
            assert!(
                import_rule(&format!("alias('x', {invalid})")).is_err(),
                "{invalid}"
            );
            assert!(import_rule(invalid).is_err(), "{invalid}");
        }
        let grammar = import_rule("alias('x', $.cafe\u{301},)").unwrap();
        assert!(
            matches!(grammar.rules.get("root"), Some(Rule::Alias {value, named: true, ..}) if value == "cafe\u{301}")
        );
    }

    #[test]
    fn unicode_unary_helpers_accept_one_trailing_comma() {
        for helper in [
            "optional",
            "repeat",
            "repeat1",
            "token",
            "token.immediate",
            "commaSep",
            "commaSep1",
        ] {
            let expected = import_rule(&format!("{helper}(seq('界,', /é,/))")).unwrap();
            let grammar = import_rule(&format!("{helper}(seq('界,', /é,/), /* end */ )")).unwrap();
            assert_eq!(
                serde_json::to_value(grammar.rules).unwrap(),
                serde_json::to_value(expected.rules).unwrap(),
                "{helper}"
            );
            for bad in ["", ",", "'x',, ", "'x', $.y", "/z/, $.y"] {
                assert!(
                    import_rule(&format!("{helper}({bad})")).is_err(),
                    "{helper}({bad})"
                );
            }
        }
    }

    #[test]
    fn unicode_lists_refuse_missing_members_but_keep_trailing_commas() {
        for invalid in [
            "choice('x',, 'y')",
            "seq( , 'y')",
            "choice('é',,)",
            "seq(,)",
        ] {
            assert!(import_rule(invalid).is_err(), "{invalid}");
        }
        let grammar = parse_grammar_js_v2("module.exports = grammar({name:'g', extras: $ => [  ], rules:{root: $ => choice('界,', 'é',  ),}});").unwrap();
        assert!(grammar.extras.is_empty());
        assert!(
            matches!(grammar.rules.get("root"), Some(Rule::Choice { members }) if members.len() == 2)
        );
    }

    #[test]
    fn unicode_line_terminators_end_comments_before_the_next_rule() {
        for end in ["\u{2028}", "\u{2029}", "\n", "\r", "\r\n"] {
            let grammar = parse_grammar_js_v2(&format!(
                "module.exports = grammar({{name:'g', rules:{{a: $ => 'x', // 界{end} b: $ => 'é'\n}}}});"
            )).unwrap();
            assert_eq!(
                grammar.rules.keys().map(String::as_str).collect::<Vec<_>>(),
                ["a", "b"],
                "{end:?}"
            );
        }
    }

    #[test]
    fn helper_depth_is_checked_before_recursive_conversion() {
        std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                for (prefix, suffix) in
                    [("optional(", ")"), ("seq('x',", ")"), ("prec.left(1,", ")")]
                {
                    let nested =
                        |depth| format!("{}'界'{}", prefix.repeat(depth), suffix.repeat(depth));
                    let grammar = import_rule(&nested(64)).unwrap();
                    assert!(grammar.rules.contains_key("root"));
                    drop(grammar);
                    for depth in [65, 2048] {
                        let error = import_rule(&nested(depth)).expect_err("excessive nesting");
                        assert!(format!("{error:#}").contains("64 nested"), "{error:#}");
                    }
                }
                assert!(import_rule(&format!("choice({})", "'雪',".repeat(2048))).is_ok());
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn separated_lists_bound_the_cost_of_copying_the_item() {
        let nested = |depth| format!("{}'界'{}", "commaSep1(".repeat(depth), ")".repeat(depth));
        assert!(import_rule(&nested(12)).is_ok());
        let error = import_rule(&nested(13)).expect_err("duplicated items grow exponentially");
        assert!(format!("{error:#}").contains("12 nested"), "{error:#}");
        let nested = |depth| format!("{}'界'{}", "sepBy(',',".repeat(depth), ")".repeat(depth));
        assert!(import_rule(&nested(12)).is_ok());
        assert!(import_rule(&nested(13)).is_err());
    }

    #[test]
    fn unicode_regex_requires_the_complete_supported_literal() {
        for bad in ["/é/ + 'x'", "/É/i", "/é/extra", "seq(/é/ $.next)"] {
            assert!(import_rule(bad).is_err(), "{bad}");
        }
        assert!(import_rule(r"seq(/[\u{1F600},]/, /é/ ,)").is_ok());
    }
}
