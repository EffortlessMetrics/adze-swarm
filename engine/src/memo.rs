//! Remembers which token the lexer found for which text.
//!
//! Most tokens of a document come again and again. A generated lexer is a pure
//! function of its start state and of the characters that it asks for, so the
//! same text up to the last character that it asked for gives the same token.
//! An entry has that whole text as its key, and nothing is ever guessed.
//!
//! The same is true for an external scanner that has no data of its own, which
//! is one whose `create` returns null. Its answer "nothing found" is part of
//! the entry then.

use crate::subtree::Subtree;

/// A lookup reads at most this far.
pub(crate) const MARGIN: usize = MAX_SPACE + MAX_KEY + 8;
const MAX_SPACE: usize = 120;
/// The longest key without the white space before it.
const MAX_KEY: usize = 32;
const MAX_LEVEL: u64 = 2;
const MIN_ENTRIES: usize = 1 << 7;
const MAX_ENTRIES: usize = 1 << 16;

/// What an entry says.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Kind {
    /// The token.
    Token,
    /// Look with the key of the next level, because this one is too short.
    Longer,
    /// The text is too long for a key.
    TooLong,
}

#[derive(Clone, Copy)]
#[repr(C, align(64))]
pub(crate) struct Entry {
    /// Lexer state, white space, and length of the key. Zero if empty.
    header: u64,
    text: [u64; MAX_KEY / 8],
    /// An inline token without its parse state.
    pub(crate) token: Subtree,
    /// The same with the symbol of the keyword, or null.
    pub(crate) keyword: Subtree,
    pub(crate) keyword_symbol: u16,
    pub(crate) kind: Kind,
}

const EMPTY: Entry = Entry {
    header: 0,
    text: [0; MAX_KEY / 8],
    token: Subtree::NULL,
    keyword: Subtree::NULL,
    keyword_symbol: 0,
    kind: Kind::TooLong,
};

/// A key for which there is no entry.
#[derive(Clone, Copy)]
pub(crate) struct Probe {
    header: u64,
    text: [u64; MAX_KEY / 8],
    level: u64,
    /// Bytes of white space before the key.
    pub(crate) space: u32,
    /// Bytes in the key, and whether all are ASCII.
    pub(crate) length: u32,
    is_ascii: bool,
}

pub(crate) enum Found<'a> {
    Token(&'a Entry),
    /// Ask the lexer, and remember the result.
    Missing(Probe),
    /// Ask the lexer.
    Unknown,
}

/// The table. It is small at first and grows with the number of tokens.
pub(crate) struct Memo {
    entries: Vec<Entry>,
    inserted: usize,
    /// For each state of the lexer, whether it has tokens that begin with a
    /// newline.
    newline_states: Vec<bool>,
}

const ONES: u64 = 0x0101_0101_0101_0101;
const HIGH: u64 = ONES << 7;

/// The high bit of each byte that is `value`. All bytes are ASCII.
#[inline]
const fn equals(text: u64, value: u8) -> u64 {
    !((text ^ (ONES * value as u64)) + (ONES * 0x7f)) & HIGH
}

/// The high bit of each byte from `first` to `last`. All bytes are ASCII.
#[inline]
const fn is_between(text: u64, first: u8, last: u8) -> u64 {
    (text + ONES * (0x80 - first as u64)) & !(text + ONES * (0x7f - last as u64)) & HIGH
}

/// The high bit of each letter, digit, `_` and `$`.
#[inline]
const fn word_bytes(text: u64) -> u64 {
    let ascii = text & !HIGH;
    (is_between(ascii | (ONES * 0x20), b'a', b'z')
        | is_between(ascii, b'0', b'9')
        | equals(ascii, b'_')
        | equals(ascii, b'$'))
        & !text
}

/// The high bit of each byte that cannot be the end of a string or a line.
#[inline]
const fn string_bytes(text: u64) -> u64 {
    let ascii = text & !HIGH;
    !(equals(ascii, b'"') | equals(ascii, b'\\') | equals(ascii, b'\n')) & HIGH & !text
}

/// The first byte without its high bit, or 8.
#[inline]
const fn run(bits: u64) -> usize {
    (!bits & HIGH).trailing_zeros() as usize / 8
}

/// The eight bytes from `index` on.
///
/// # Safety
///
/// They are valid.
#[inline]
unsafe fn load(text: *const u8, index: usize) -> u64 {
    // SAFETY: see above.
    u64::from_le(unsafe { text.add(index).cast::<u64>().read_unaligned() })
}

/// The length of the run of bytes for which `class` has its high bit, or a
/// larger number if it is too long.
///
/// # Safety
///
/// The text has [`MAX_KEY`] bytes.
#[inline]
unsafe fn run_length(text: *const u8, class: impl Fn(u64) -> u64) -> usize {
    let mut length = 0;
    while length < MAX_KEY {
        // SAFETY: see above.
        let count = run(class(unsafe { load(text, length) }));
        length += count;
        if count < 8 {
            break;
        }
    }
    length
}

impl Memo {
    pub(crate) fn new() -> Self {
        Self {
            entries: Vec::new(),
            inserted: 0,
            newline_states: Vec::new(),
        }
    }

    /// Forget everything, because the language is another one.
    pub(crate) fn clear(&mut self) {
        *self = Self::new();
    }

    /// Look for the token at the start of `text`.
    ///
    /// # Safety
    ///
    /// The text has [`MARGIN`] bytes.
    #[inline]
    pub(crate) unsafe fn find(&self, text: *const u8, lex_state: u16, external: u16) -> Found<'_> {
        // SAFETY: the white space has less than `MAX_SPACE` bytes, and the key
        // less than `MAX_KEY`.
        let byte = |index: usize| unsafe { text.add(index).read() };
        let mut space = 0;
        let mut code = 0;
        let mut first = byte(0);
        if first <= b' ' {
            if first == b'\n' && !self.has_newline_tokens(lex_state) {
                while first == b'\n' && space < 15 {
                    space += 1;
                    first = byte(space);
                }
                code = (space as u64) << 8;
            }
            let newlines = space;
            if first == b' ' || first == b'\t' {
                code |= u64::from(first == b'\t') << 15;
                let pattern = ONES * u64::from(first);
                while space < MAX_SPACE - 16 {
                    // SAFETY: as above.
                    let different = unsafe { load(text, space) } ^ pattern;
                    space += different.trailing_zeros() as usize / 8;
                    if different != 0 {
                        break;
                    }
                }
                code |= (space - newlines) as u64;
                first = byte(space);
            }
            if first <= b' ' && first != b'\n' {
                return Found::Unknown;
            }
        }
        // SAFETY: the text goes on for `MAX_KEY` bytes and eight more.
        unsafe {
            let text = text.add(space);
            let state = u64::from(lex_state) | u64::from(external) << 16 | code << 32;
            self.find_key(text, first, state, space as u32)
        }
    }

    /// # Safety
    ///
    /// The text has [`MAX_KEY`] and eight more bytes.
    #[inline]
    unsafe fn find_key(&self, text: *const u8, first: u8, state: u64, space: u32) -> Found<'_> {
        let is_word = first.is_ascii_alphanumeric() || first == b'_' || first == b'$';
        let mut level = 0;
        loop {
            // SAFETY: see above.
            let length = 1 + match (level, is_word) {
                (0, true) => unsafe { run_length(text, word_bytes) },
                (0, false) => 1,
                (1, false) => 3,
                _ => unsafe { run_length(text, string_bytes) }.max(1),
            };
            if length > MAX_KEY {
                return Found::Unknown;
            }
            let mut key = [0; MAX_KEY / 8];
            let words = length.div_ceil(8);
            for (index, word) in key.iter_mut().enumerate().take(words) {
                // SAFETY: see above.
                *word = unsafe { load(text, index * 8) };
            }
            key[words - 1] &= u64::MAX >> ((words * 8 - length) * 8);
            let header = state | (length as u64) << 48 | level << 56 | 1 << 63;
            let Some(entry) = self.entries.get(self.slot(header, &key)) else {
                return Found::Missing(Probe::new(header, key, level, space, length));
            };
            if entry.header != header || entry.text != key {
                return Found::Missing(Probe::new(header, key, level, space, length));
            }
            match entry.kind {
                Kind::Token => return Found::Token(entry),
                Kind::Longer => level += 1,
                Kind::TooLong => return Found::Unknown,
            }
        }
    }

    #[inline]
    fn slot(&self, header: u64, key: &[u64; MAX_KEY / 8]) -> usize {
        const FACTOR: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut hash = (header ^ key[0].rotate_left(29)).wrapping_mul(FACTOR);
        for word in &key[1..] {
            hash = (hash.rotate_left(23) ^ word).wrapping_mul(FACTOR);
        }
        (hash >> 32) as usize & self.entries.len().wrapping_sub(1)
    }

    #[inline]
    fn has_newline_tokens(&self, lex_state: u16) -> bool {
        (self.newline_states.get(usize::from(lex_state))).is_some_and(|flag| *flag)
    }

    /// From now on a newline is not white space in this state.
    pub(crate) fn set_newline_tokens(&mut self, lex_state: u16) {
        let index = usize::from(lex_state);
        if self.newline_states.len() <= index {
            self.newline_states.resize(index + 1, false);
        }
        self.newline_states[index] = true;
    }

    /// Remember what the lexer found. It asked for the first `reach` bytes.
    pub(crate) fn insert(
        &mut self,
        probe: &Probe,
        reach: u32,
        token: Subtree,
        keyword: Option<(Subtree, u16)>,
    ) {
        if !probe.is_ascii {
            return;
        }
        let mut entry = Entry {
            header: probe.header,
            text: probe.text,
            ..EMPTY
        };
        if reach <= probe.space + probe.length {
            entry.kind = Kind::Token;
            entry.token = token;
            if let Some((keyword, symbol)) = keyword {
                entry.keyword = keyword;
                entry.keyword_symbol = symbol;
            }
        } else if probe.level < MAX_LEVEL {
            entry.kind = Kind::Longer;
        }
        self.inserted += 1;
        if self.inserted > self.entries.len() && self.entries.len() < MAX_ENTRIES {
            self.grow();
        }
        let slot = self.slot(entry.header, &entry.text);
        self.entries[slot] = entry;
    }

    #[cold]
    fn grow(&mut self) {
        let size = (self.entries.len() * 4).clamp(MIN_ENTRIES, MAX_ENTRIES);
        let old = std::mem::replace(&mut self.entries, vec![EMPTY; size]);
        self.inserted = 0;
        for entry in old {
            if entry.header != 0 {
                let slot = self.slot(entry.header, &entry.text);
                self.entries[slot] = entry;
                self.inserted += 1;
            }
        }
    }
}

impl Probe {
    /// Whether the white space begins with a newline.
    pub(crate) fn has_newline(&self) -> bool {
        self.header >> 40 & 0xf != 0
    }

    fn new(header: u64, text: [u64; MAX_KEY / 8], level: u64, space: u32, length: usize) -> Self {
        Self {
            header,
            text,
            level,
            space,
            length: length as u32,
            is_ascii: text.iter().all(|word| word & HIGH == 0),
        }
    }
}
