//! Reads the text of a query into steps.

use super::tables::{field_for_name, subtypes, symbol_for_name};
use super::*;

const MAX_NEGATED_FIELDS: usize = 8;

/// `Stream`: the text, one character at a time.
struct Stream<'a> {
    text: &'a [u8],
    input: usize,
    next: i32,
    next_size: usize,
}

/// `ts_decode_utf8`: a character, or -1, and how many bytes it takes.
fn decode(text: &[u8]) -> (i32, usize) {
    let Some(&lead) = text.first() else {
        return (0, 0);
    };
    if lead < 0x80 {
        return (lead.into(), 1);
    }
    // For the lead byte, the number of bytes behind it, its own bits, and the
    // range of the second byte.
    let (count, bits, second) = match lead {
        0xc2..=0xdf => (1, lead & 0x1f, 0x80..=0xbf),
        0xe0 => (2, 0, 0xa0..=0xbf),
        0xed => (2, 0xd, 0x80..=0x9f),
        0xe1..=0xef => (2, lead & 0xf, 0x80..=0xbf),
        0xf0 => (3, 0, 0x90..=0xbf),
        0xf1..=0xf3 => (3, lead & 7, 0x80..=0xbf),
        0xf4 => (3, 4, 0x80..=0x8f),
        _ => return (-1, 1),
    };
    let mut character = i32::from(bits);
    for index in 1..=count {
        match text.get(index) {
            Some(&byte)
                if index == 1 && second.contains(&byte) || index > 1 && byte & 0xc0 == 0x80 =>
            {
                character = character << 6 | i32::from(byte & 0x3f);
            }
            _ => return (-1, index),
        }
    }
    (character, count + 1)
}

#[cfg(any(unix, windows))]
mod class {
    use std::ffi::c_int;

    /// `wint_t`.
    #[cfg(windows)]
    type Wide = u16;
    /// `wint_t`.
    #[cfg(not(windows))]
    type Wide = u32;

    unsafe extern "C" {
        safe fn iswalnum(character: Wide) -> c_int;
        safe fn iswspace(character: Wide) -> c_int;
    }

    pub(super) fn is_alphanumeric(character: i32) -> bool {
        iswalnum(character as Wide) != 0
    }

    pub(super) fn is_space(character: i32) -> bool {
        iswspace(character as Wide) != 0
    }
}

#[cfg(not(any(unix, windows)))]
mod class {
    pub(super) fn is_alphanumeric(_: i32) -> bool {
        false
    }

    pub(super) fn is_space(_: i32) -> bool {
        false
    }
}

/// `iswalnum`. What it says about other characters than ASCII depends on the
/// locale of the program.
fn is_alphanumeric(character: i32) -> bool {
    match u8::try_from(character) {
        Ok(byte) if byte.is_ascii() => byte.is_ascii_alphanumeric(),
        _ => class::is_alphanumeric(character),
    }
}

/// `iswspace`.
fn is_space(character: i32) -> bool {
    match u8::try_from(character) {
        Ok(byte) if byte.is_ascii() => matches!(byte, b' ' | b'\t'..=b'\r'),
        _ => class::is_space(character),
    }
}

impl<'a> Stream<'a> {
    fn new(text: &'a [u8]) -> Self {
        let mut stream = Self {
            text,
            input: 0,
            next: 0,
            next_size: 0,
        };
        stream.advance();
        stream
    }

    fn is_at(&self, character: u8) -> bool {
        self.next == i32::from(character)
    }

    /// `stream_advance`.
    fn advance(&mut self) -> bool {
        self.input += self.next_size;
        let rest = self.text.get(self.input..).unwrap_or_default();
        (self.next, self.next_size) = decode(rest);
        !rest.is_empty()
    }

    /// `stream_reset`.
    fn reset(&mut self, input: usize) {
        self.input = input;
        self.next_size = 0;
        self.advance();
    }

    /// `stream_skip_whitespace`.
    fn skip_whitespace(&mut self) {
        loop {
            if is_space(self.next) {
                self.advance();
            } else if self.is_at(b';') {
                self.advance();
                while self.next != 0 && !self.is_at(b'\n') {
                    if !self.advance() {
                        break;
                    }
                }
            } else {
                break;
            }
        }
    }

    /// `stream_is_ident_start`.
    fn is_ident_start(&self) -> bool {
        is_alphanumeric(self.next) || self.is_at(b'_') || self.is_at(b'-')
    }

    /// `stream_scan_identifier`.
    fn scan_identifier(&mut self) -> &'a [u8] {
        let start = self.input;
        loop {
            self.advance();
            if !self.is_ident_start() && !self.is_at(b'.') {
                return self.part(start, self.input);
            }
        }
    }

    /// The text between two places.
    fn part(&self, start: usize, end: usize) -> &'a [u8] {
        self.text.get(start..end).unwrap_or_default()
    }
}

/// `TSQuantifier` as two numbers: the least and the most, where 2 means more
/// than one.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Quantifier(u8, u8);

const ZERO: Quantifier = Quantifier(0, 0);
const ZERO_OR_ONE: Quantifier = Quantifier(0, 1);
const ZERO_OR_MORE: Quantifier = Quantifier(0, 2);
const ONE: Quantifier = Quantifier(1, 1);
const ONE_OR_MORE: Quantifier = Quantifier(1, 2);

impl Quantifier {
    /// The value of `TSQuantifier`.
    const fn to_code(self) -> u8 {
        match self {
            Self(0, 0) => 0,
            Self(0, 1) => 1,
            Self(0, _) => 2,
            Self(_, 1) => 3,
            Self(..) => 4,
        }
    }

    const fn from_code(code: u8) -> Self {
        match code {
            0 => ZERO,
            1 => ZERO_OR_ONE,
            2 => ZERO_OR_MORE,
            3 => ONE,
            _ => ONE_OR_MORE,
        }
    }

    /// `quantifier_mul`.
    fn mul(self, other: Self) -> Self {
        Self(self.0 * other.0, (self.1 * other.1).min(2))
    }

    /// `quantifier_join`.
    fn join(self, other: Self) -> Self {
        Self(self.0.min(other.0), self.1.max(other.1))
    }

    /// `quantifier_add`.
    fn add(self, other: Self) -> Self {
        Self(self.0.max(other.0), (self.1 + other.1).min(2))
    }
}

/// `CaptureQuantifiers`: the code of a quantifier for each capture.
type Quantifiers = Vec<u8>;

fn update(target: &mut u8, change: impl FnOnce(Quantifier) -> Quantifier) {
    *target = change(Quantifier::from_code(*target)).to_code();
}

/// `capture_quantifiers_add_for_id`.
fn add_for_id(all: &mut Quantifiers, id: u16, quantifier: Quantifier) {
    let index = usize::from(id);
    if all.len() <= index {
        all.resize(index + 1, 0);
    }
    if let Some(own) = all.get_mut(index) {
        update(own, |own| own.add(quantifier));
    }
}

/// `capture_quantifiers_add_all`.
fn add_all(all: &mut Quantifiers, others: &Quantifiers) {
    if all.len() < others.len() {
        all.resize(others.len(), 0);
    }
    for (own, other) in all.iter_mut().zip(others) {
        update(own, |own| own.add(Quantifier::from_code(*other)));
    }
}

/// `capture_quantifiers_join_all`.
fn join_all(all: &mut Quantifiers, others: &Quantifiers) {
    if all.len() < others.len() {
        all.resize(others.len(), 0);
    }
    for (index, own) in all.iter_mut().enumerate() {
        let other = others.get(index).copied().unwrap_or(0);
        update(own, |own| own.join(Quantifier::from_code(other)));
    }
}

/// Why a pattern ends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// `PARENT_DONE`: the closing bracket of the parent comes next.
    ParentDone,
    Error(TSQueryError),
}

impl Stop {
    /// An error in any case.
    fn error(self) -> Self {
        match self {
            Self::ParentDone => SYNTAX,
            Self::Error(_) => self,
        }
    }
}

const SYNTAX: Stop = Stop::Error(QUERY_ERROR_SYNTAX);
const NODE_TYPE: Stop = Stop::Error(QUERY_ERROR_NODE_TYPE);
const FIELD: Stop = Stop::Error(QUERY_ERROR_FIELD);
const STRUCTURE: Stop = Stop::Error(QUERY_ERROR_STRUCTURE);

/// How deep patterns can be nested. Each level takes some of the stack.
const MAX_NESTING: u32 = 1000;

struct Parser<'a> {
    query: TSQuery,
    stream: Stream<'a>,
    /// How many patterns are open.
    nesting: u32,
    /// The value of the last string literal.
    string: Vec<u8>,
}

/// The body of `ts_query_new`.
pub(super) fn parse(language: Lang, text: &[u8]) -> Result<TSQuery, (TSQueryError, u32)> {
    let mut parser = Parser {
        query: TSQuery::empty(language),
        stream: Stream::new(text),
        nesting: 0,
        string: Vec::new(),
    };
    parser.stream.skip_whitespace();
    while parser.stream.input < text.len() {
        if let Err(stop) = parser.top_level_pattern() {
            let kind = match stop {
                Stop::ParentDone => QUERY_ERROR_SYNTAX,
                Stop::Error(kind) => kind,
            };
            return Err((kind, parser.stream.input as u32));
        }
    }
    let mut query = parser.query;
    (query.analyze_patterns()).map_err(|offset| (QUERY_ERROR_STRUCTURE, offset))?;
    query.finish();
    Ok(query)
}

impl Parser<'_> {
    fn symbol(&self, name: &[u8], is_named: bool) -> Result<TSSymbol, Stop> {
        match symbol_for_name(self.query.language, name, is_named) {
            0 => Err(NODE_TYPE),
            symbol => Ok(symbol),
        }
    }

    /// One pattern with all that depends on its steps.
    fn top_level_pattern(&mut self) -> Result<(), Stop> {
        let pattern_index = self.query.patterns.len();
        let first_step = self.query.steps.len();
        let first_predicate_step = self.query.predicate_steps.len();
        let start_byte = self.stream.input as u32;
        let mut quantifiers = Quantifiers::new();
        self.nesting = 0;
        self.pattern(0, false, false, &mut quantifiers)?;
        let query = &mut self.query;
        query.steps.push(Step::new(0, PATTERN_DONE, false));
        let end = query.steps.len();
        query.patterns.push(Pattern {
            steps: Slice {
                offset: first_step as u32,
                length: (end - first_step) as u32,
            },
            predicate_steps: Slice {
                offset: first_predicate_step as u32,
                length: (query.predicate_steps.len() - first_predicate_step) as u32,
            },
            start_byte,
            end_byte: self.stream.input as u32,
            is_non_local: false,
        });
        query.capture_quantifiers.push(quantifiers);
        query.add_entries(first_step, pattern_index as u16);
        query.unlink_repeated_branches(first_step, end - 1);
        Ok(())
    }

    /// `ts_query__parse_string_literal`.
    fn string_literal(&mut self) -> Result<(), Stop> {
        let stream = &mut self.stream;
        let start = stream.input;
        if !stream.is_at(b'"') {
            return Err(SYNTAX);
        }
        stream.advance();
        let mut copied = stream.input;
        let mut is_escaped = false;
        self.string.clear();
        loop {
            if is_escaped {
                is_escaped = false;
                let end = stream.input + stream.next_size;
                match stream.next as u32 {
                    0x6e => self.string.push(b'\n'),
                    0x72 => self.string.push(b'\r'),
                    0x74 => self.string.push(b'\t'),
                    0x30 => self.string.push(0),
                    _ => (self.string).extend_from_slice(stream.part(stream.input, end)),
                }
                copied = end;
            } else if stream.is_at(b'\\') {
                (self.string).extend_from_slice(stream.part(copied, stream.input));
                copied = stream.input + 1;
                is_escaped = true;
            } else if stream.is_at(b'"') {
                (self.string).extend_from_slice(stream.part(copied, stream.input));
                stream.advance();
                return Ok(());
            } else if stream.is_at(b'\n') {
                stream.reset(start);
                return Err(SYNTAX);
            }
            if !stream.advance() {
                stream.reset(start);
                return Err(SYNTAX);
            }
        }
    }

    /// `ts_query__parse_predicate`.
    fn predicate(&mut self) -> Result<(), Stop> {
        if !self.stream.is_ident_start() {
            return Err(SYNTAX);
        }
        let start = self.stream.input;
        self.stream.scan_identifier();
        if !self.stream.is_at(b'?') && !self.stream.is_at(b'!') {
            return Err(SYNTAX);
        }
        self.stream.advance();
        let name = self.stream.part(start, self.stream.input);
        self.push_predicate_string(name);
        self.stream.skip_whitespace();
        loop {
            if self.stream.is_at(b')') {
                self.stream.advance();
                self.stream.skip_whitespace();
                self.push_predicate_step(PREDICATE_STEP_DONE, 0);
                return Ok(());
            } else if self.stream.is_at(b'@') {
                self.stream.advance();
                if !self.stream.is_ident_start() {
                    return Err(SYNTAX);
                }
                let start = self.stream.input;
                let name = self.stream.scan_identifier();
                let Some(id) = self.query.captures.id(name) else {
                    self.stream.reset(start);
                    return Err(Stop::Error(QUERY_ERROR_CAPTURE));
                };
                self.push_predicate_step(PREDICATE_STEP_CAPTURE, id);
            } else if self.stream.is_at(b'"') {
                self.string_literal()?;
                let string = std::mem::take(&mut self.string);
                self.push_predicate_string(&string);
                self.string = string;
            } else if self.stream.is_ident_start() {
                let name = self.stream.scan_identifier();
                self.push_predicate_string(name);
            } else {
                return Err(SYNTAX);
            }
            self.stream.skip_whitespace();
        }
    }

    fn push_predicate_step(&mut self, kind: TSQueryPredicateStepType, value_id: u16) {
        (self.query.predicate_steps).push(TSQueryPredicateStep {
            kind,
            value_id: value_id.into(),
        });
    }

    fn push_predicate_string(&mut self, string: &[u8]) {
        let id = self.query.predicate_values.insert(string);
        self.push_predicate_step(PREDICATE_STEP_STRING, id);
    }

    /// `ts_query__parse_pattern`.
    fn pattern(
        &mut self,
        depth: u16,
        is_immediate: bool,
        is_inside_alternation: bool,
        quantifiers: &mut Quantifiers,
    ) -> Result<(), Stop> {
        if self.stream.next == 0 {
            return Err(SYNTAX);
        }
        if self.stream.is_at(b')') || self.stream.is_at(b']') {
            return Err(Stop::ParentDone);
        }
        // C goes on until the stack is full.
        if self.nesting == MAX_NESTING {
            return Err(SYNTAX);
        }
        self.nesting += 1;
        let first_step = self.query.steps.len();
        let offset = StepOffset {
            byte_offset: self.stream.input as u32,
            step_index: first_step as u16,
        };
        if (self.query.step_offsets.last())
            .is_none_or(|last| usize::from(last.step_index) != first_step)
        {
            self.query.step_offsets.push(offset);
        }

        if self.stream.is_at(b'[') {
            self.alternation(depth, is_immediate, quantifiers)?;
        } else if self.stream.is_at(b'(') {
            self.stream.advance();
            self.stream.skip_whitespace();
            if [b'(', b'"', b'[']
                .iter()
                .any(|byte| self.stream.is_at(*byte))
            {
                self.group(depth, is_immediate, is_inside_alternation, quantifiers)?;
            } else if self.stream.is_at(b'.') || self.stream.is_at(b'#') {
                self.stream.advance();
                self.nesting -= 1;
                return self.predicate();
            } else {
                self.node(depth, is_immediate, is_inside_alternation, quantifiers)?;
            }
        } else if self.stream.is_at(b'_') {
            self.stream.advance();
            self.stream.skip_whitespace();
            self.query
                .steps
                .push(Step::new(WILDCARD, depth, is_immediate));
        } else if self.stream.is_at(b'"') {
            let start = self.stream.input;
            self.string_literal()?;
            let symbol = self.symbol(&self.string, false);
            let symbol = symbol.inspect_err(|_| self.stream.reset(start + 1))?;
            self.query
                .steps
                .push(Step::new(symbol, depth, is_immediate));
        } else if self.stream.is_ident_start() {
            self.field(depth, is_immediate, is_inside_alternation, quantifiers)?;
        } else {
            return Err(SYNTAX);
        }
        self.stream.skip_whitespace();

        let quantifier = self.suffixes(first_step, quantifiers)?;
        (self.query).repeat(first_step, depth, is_inside_alternation, quantifier);
        for own in quantifiers {
            update(own, |own| own.mul(quantifier));
        }
        self.nesting -= 1;
        Ok(())
    }

    /// The branches between square brackets.
    fn alternation(
        &mut self,
        depth: u16,
        is_immediate: bool,
        quantifiers: &mut Quantifiers,
    ) -> Result<(), Stop> {
        self.stream.advance();
        self.stream.skip_whitespace();
        let first_step = self.query.steps.len();
        let mut branches = Vec::new();
        let mut branch_quantifiers = Quantifiers::new();
        loop {
            let start = self.query.steps.len();
            match self.pattern(depth, is_immediate, true, &mut branch_quantifiers) {
                Err(Stop::ParentDone) if self.stream.is_at(b']') && !branches.is_empty() => {
                    self.stream.advance();
                    break;
                }
                result => result.map_err(Stop::error)?,
            }
            if start == first_step {
                quantifiers.clone_from(&branch_quantifiers);
            } else {
                join_all(quantifiers, &branch_quantifiers);
            }
            branches.push(start);
            self.query.steps.push(Step::new(0, depth, false));
            branch_quantifiers.clear();
        }
        self.query.steps.pop();
        // Each branch but the last one leads to the next branch at its start,
        // and behind all branches at its end.
        let end = self.query.steps.len() as u16;
        for &[branch, next] in branches.array_windows() {
            (self.query).edit_step(branch, |step| step.alternative = next as u16);
            self.query.edit_step(next - 1, |last| {
                last.alternative = end;
                last.flags |= flag::DEAD_END;
            });
        }
        Ok(())
    }

    /// A sequence of siblings between parentheses.
    fn group(
        &mut self,
        depth: u16,
        is_immediate: bool,
        is_inside_alternation: bool,
        quantifiers: &mut Quantifiers,
    ) -> Result<(), Stop> {
        let mut child_is_immediate = is_immediate;
        let mut child_quantifiers = Quantifiers::new();
        loop {
            if self.stream.is_at(b'.') {
                let anchor = self.stream.input;
                child_is_immediate = true;
                self.stream.advance();
                self.stream.skip_whitespace();
                // At the end there is no sibling for it.
                if self.stream.is_at(b')') {
                    self.stream.reset(anchor);
                    return Err(SYNTAX);
                }
            }
            match self.pattern(
                depth,
                child_is_immediate,
                is_inside_alternation,
                &mut child_quantifiers,
            ) {
                Err(Stop::ParentDone) if self.stream.is_at(b')') => {
                    self.stream.advance();
                    return Ok(());
                }
                result => result.map_err(Stop::error)?,
            }
            add_all(quantifiers, &child_quantifiers);
            child_quantifiers.clear();
            child_is_immediate = false;
        }
    }

    /// A node with a name, and its children. The opening parenthesis is read.
    fn node(
        &mut self,
        depth: u16,
        is_immediate: bool,
        is_inside_alternation: bool,
        quantifiers: &mut Quantifiers,
    ) -> Result<(), Stop> {
        let first_step = self.query.steps.len();
        let start = self.stream.input;
        if !self.stream.is_ident_start() {
            return Err(SYNTAX);
        }
        let language = self.query.language;
        let name = self.stream.scan_identifier();
        let is_missing = name == b"MISSING";
        let symbol = if name == b"_" {
            WILDCARD
        } else if is_missing {
            self.stream.skip_whitespace();
            self.missing_symbol()?
        } else {
            let symbol = self.symbol(name, true);
            symbol.inspect_err(|_| self.stream.reset(start))?
        };

        let mut step = Step::new(symbol, depth, is_immediate);
        if language.symbol_metadata(symbol).supertype {
            (step.supertype, step.symbol) = (symbol, WILDCARD);
        }
        step.flags |= flag::MISSING * u16::from(is_missing);
        step.flags |= flag::NAMED * u16::from(symbol == WILDCARD);
        if self.stream.is_at(b'/') {
            step.symbol = self.subtype(step.supertype, start)?;
        }
        self.query.steps.push(step);
        self.stream.skip_whitespace();

        let mut child_is_immediate = false;
        let mut last_child = 0;
        let mut negated_fields = Vec::new();
        let mut child_quantifiers = Quantifiers::new();
        loop {
            if self.stream.is_at(b'!') {
                self.stream.advance();
                self.stream.skip_whitespace();
                if !self.stream.is_ident_start() {
                    return Err(SYNTAX);
                }
                let start = self.stream.input;
                let name = self.stream.scan_identifier();
                self.stream.skip_whitespace();
                let field = field_for_name(language, name);
                if field == 0 {
                    self.stream.input = start;
                    return Err(FIELD);
                }
                if negated_fields.len() < MAX_NEGATED_FIELDS {
                    negated_fields.push(field);
                }
                continue;
            }
            if self.stream.is_at(b'.') {
                child_is_immediate = true;
                self.stream.advance();
                self.stream.skip_whitespace();
            }
            let mut child = self.query.steps.len();
            let result = self.pattern(
                depth.wrapping_add(1),
                child_is_immediate,
                is_inside_alternation,
                &mut child_quantifiers,
            );
            // A predicate adds no step.
            if child == self.query.steps.len() {
                child -= 1;
            }
            match result {
                Err(Stop::ParentDone) if self.stream.is_at(b')') => {
                    if child_is_immediate {
                        if last_child == 0 {
                            return Err(SYNTAX);
                        }
                        self.query.mark_last_child(last_child);
                    }
                    if !negated_fields.is_empty() {
                        (self.query).add_negated_fields(first_step, &negated_fields);
                    }
                    self.stream.advance();
                    return Ok(());
                }
                result => result.map_err(Stop::error)?,
            }
            add_all(quantifiers, &child_quantifiers);
            last_child = child;
            child_is_immediate = false;
            child_quantifiers.clear();
        }
    }

    /// What follows `MISSING`.
    fn missing_symbol(&mut self) -> Result<TSSymbol, Stop> {
        let start = self.stream.input;
        if self.stream.is_ident_start() {
            let name = self.stream.scan_identifier();
            let symbol = self.symbol(name, true);
            symbol.inspect_err(|_| self.stream.reset(start))
        } else if self.stream.is_at(b'"') {
            self.string_literal()?;
            let symbol = self.symbol(&self.string, false);
            symbol.inspect_err(|_| self.stream.reset(start + 1))
        } else if self.stream.is_at(b')') {
            Ok(WILDCARD)
        } else {
            Err(SYNTAX)
        }
    }

    /// What follows a supertype: a slash and the name of a subtype. `node` is
    /// the start of the supertype.
    fn subtype(&mut self, supertype: TSSymbol, node: usize) -> Result<TSSymbol, Stop> {
        if supertype == 0 {
            self.stream.reset(node - 1);
            return Err(STRUCTURE);
        }
        self.stream.advance();
        let start = self.stream.input;
        let symbol = if self.stream.is_ident_start() {
            let name = self.stream.scan_identifier();
            self.symbol(name, true)
        } else if self.stream.is_at(b'"') {
            self.string_literal()?;
            self.symbol(&self.string, false)
        } else {
            return Err(SYNTAX);
        };
        let symbol = symbol.inspect_err(|_| self.stream.reset(start))?;
        let language = self.query.language;
        if language.abi_version() >= LANGUAGE_VERSION_WITH_RESERVED_WORDS
            && !subtypes(language, supertype).contains(&symbol)
        {
            self.stream.reset(node - 1);
            return Err(STRUCTURE);
        }
        Ok(symbol)
    }

    /// A field name, a colon, and the pattern for the field.
    fn field(
        &mut self,
        depth: u16,
        is_immediate: bool,
        is_inside_alternation: bool,
        quantifiers: &mut Quantifiers,
    ) -> Result<(), Stop> {
        let first_step = self.query.steps.len();
        let start = self.stream.input;
        let name = self.stream.scan_identifier();
        self.stream.skip_whitespace();
        if !self.stream.is_at(b':') {
            self.stream.reset(start);
            return Err(SYNTAX);
        }
        self.stream.advance();
        self.stream.skip_whitespace();
        let mut own = Quantifiers::new();
        (self.pattern(depth, is_immediate, is_inside_alternation, &mut own))
            .map_err(Stop::error)?;
        let field = field_for_name(self.query.language, name);
        if field == 0 {
            self.stream.input = start;
            return Err(FIELD);
        }
        (self.query).for_each_branch(first_step, |step| step.field = field);
        add_all(quantifiers, &own);
        Ok(())
    }

    /// The quantifiers and captures behind a pattern.
    fn suffixes(
        &mut self,
        first_step: usize,
        quantifiers: &mut Quantifiers,
    ) -> Result<Quantifier, Stop> {
        let mut quantifier = ONE;
        loop {
            let repetition = match u8::try_from(self.stream.next) {
                Ok(b'+') => ONE_OR_MORE,
                Ok(b'*') => ZERO_OR_MORE,
                Ok(b'?') => ZERO_OR_ONE,
                Ok(b'@') => {
                    self.stream.advance();
                    if !self.stream.is_ident_start() {
                        return Err(SYNTAX);
                    }
                    let name = self.stream.scan_identifier();
                    self.stream.skip_whitespace();
                    let capture = self.query.captures.insert(name);
                    add_for_id(quantifiers, capture, ONE);
                    (self.query).for_each_branch(first_step, |step| step.add_capture(capture));
                    continue;
                }
                _ => return Ok(quantifier),
            };
            quantifier = repetition.join(quantifier);
            self.stream.advance();
            self.stream.skip_whitespace();
        }
    }
}

impl TSQuery {
    /// Change this step and the first steps of the other branches.
    fn for_each_branch(&mut self, first: usize, mut change: impl FnMut(&mut Step)) {
        let mut index = first;
        // A group with nothing but predicates has no step.
        while let Some(step) = self.steps.get_mut(index) {
            change(step);
            let next = usize::from(step.alternative);
            if step.alternative == NONE || next <= index {
                break;
            }
            index = next;
        }
    }

    /// Follow the alternatives while they lie before `end`, and return the last
    /// step.
    fn last_alternative(&self, first: usize, end: usize) -> usize {
        let mut index = first;
        // A repetition in a repetition can lead back here. Tree-sitter never
        // stops then.
        for _ in 0..self.steps.len() {
            let next = step_at(&self.steps, index).alternative;
            if next == NONE || usize::from(next) >= end {
                break;
            }
            index = next.into();
        }
        index
    }

    /// Mark a step and its alternatives as the last child of the parent.
    fn mark_last_child(&mut self, step: usize) {
        let mut index = step;
        for _ in 0..=self.steps.len() {
            let Some(step) = self.steps.get_mut(index) else {
                return;
            };
            step.flags |= flag::LAST_CHILD;
            index = step.alternative.into();
        }
    }

    /// Add what a quantifier needs behind the steps of a pattern.
    fn repeat(
        &mut self,
        first_step: usize,
        depth: u16,
        is_inside_alternation: bool,
        quantifier: Quantifier,
    ) {
        // A group with nothing but predicates has no step. Only `*` has a
        // meaning there. With `+`, Tree-sitter never stops.
        if first_step >= self.steps.len() && quantifier != ZERO_OR_MORE {
            return;
        }
        if quantifier.1 > 1 {
            let mut step = Step::new(WILDCARD, depth, false);
            step.flags |= flag::INSIDE_ALTERNATION * u16::from(is_inside_alternation);
            step.flags |= flag::PASS_THROUGH;
            step.alternative = first_step as u16;
            self.steps.push(step);
        }
        if quantifier.0 == 0 {
            let end = self.steps.len() - usize::from(quantifier.1 > 1);
            let last = self.last_alternative(first_step, end);
            let behind = self.steps.len() as u16;
            self.edit_step(last, |step| {
                step.alternative = behind;
                step.flags |= flag::ALTERNATIVE_IS_SKIP;
            });
        }
    }

    /// `ts_query__add_negated_fields`.
    fn add_negated_fields(&mut self, step: usize, fields: &[TSFieldId]) {
        let mut start = 0;
        let mut found = None;
        for list in self.negated_fields.split_inclusive(|field| *field == 0) {
            if list.strip_suffix(&[0]) == Some(fields) {
                found = Some(start);
                break;
            }
            start += list.len();
        }
        let list = found.unwrap_or_else(|| {
            let start = self.negated_fields.len();
            self.negated_fields.extend_from_slice(fields);
            self.negated_fields.push(0);
            start
        });
        self.edit_step(step, |step| step.negated_fields = list as u16);
    }

    /// Add the pattern to the pattern map, once for each way to begin it.
    fn add_entries(&mut self, first_step: usize, pattern_index: u16) {
        let mut start = first_step;
        let mut wildcard_alternative = NONE;
        let mut jumps_back = Vec::new();
        loop {
            let mut step = *step_at(&self.steps, start);
            // A wildcard with a child is found through the child. The cursor
            // looks for the parent then.
            if step.symbol == WILDCARD
                && step.depth == 0
                && step.field == 0
                && let Some(second) = self.steps.get(start + 1)
                && second.symbol != WILDCARD
                && second.depth == 1
                && !second.has(flag::IMMEDIATE)
            {
                wildcard_alternative = step.alternative;
                start += 1;
                step = *second;
            }
            let is_rooted = step.depth == 0
                && !(self.steps.iter().skip(start + 1))
                    .take_while(|other| !other.has(flag::DEAD_END))
                    .any(|other| other.depth == step.depth);
            let entry = PatternEntry {
                step_index: start as u16,
                pattern_index,
                is_rooted,
            };
            self.pattern_map_insert(step.symbol, entry);
            if step.symbol == WILDCARD {
                let count = self.wildcard_root_pattern_count;
                self.wildcard_root_pattern_count = count.saturating_add(1);
            }
            let next = if step.alternative == NONE {
                std::mem::replace(&mut wildcard_alternative, NONE)
            } else {
                step.alternative
            };
            if next == NONE {
                break;
            }
            if usize::from(next) <= start {
                // Tree-sitter never stops if this leads back twice.
                let jump = (next, wildcard_alternative);
                if jumps_back.contains(&jump) {
                    break;
                }
                jumps_back.push(jump);
            }
            start = next.into();
        }
    }

    /// A repeated branch of an alternation leads back to its first step, which
    /// also leads to the next branch. Let it lead to a copy without that.
    fn unlink_repeated_branches(&mut self, first_step: usize, end: usize) {
        for index in first_step..end {
            let step = *step_at(&self.steps, index);
            let target = usize::from(step.alternative);
            if !step.has(flag::PASS_THROUGH)
                || !step.has(flag::INSIDE_ALTERNATION)
                || step.alternative == NONE
                || target >= index
            {
                continue;
            }
            let mut copy = *step_at(&self.steps, target);
            let next = usize::from(copy.alternative);
            if copy.alternative == NONE || next <= target || next >= end {
                continue;
            }
            let copy_index = self.steps.len() as u16;
            copy.alternative = NONE;
            self.steps.push(copy);
            let mut redirect = Step::new(0, copy.depth, false);
            redirect.flags |= flag::DEAD_END;
            redirect.alternative = (target + 1) as u16;
            self.steps.push(redirect);
            self.edit_step(index, |step| step.alternative = copy_index);
        }
    }
}
