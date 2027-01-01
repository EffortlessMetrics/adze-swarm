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
const KEY_WORDS: usize = MAX_KEY / 8;
const MAX_LEVEL: u64 = 2;
const MIN_ENTRIES: usize = 1 << 7;
const MAX_ENTRIES: usize = 1 << 16;
/// Below this size the table grows as soon as it is full.
const FREE_ENTRIES: usize = 1 << 11;
/// A larger table grows if the tree takes so many times as much memory. The new
/// table is four times as large.
const TREE_SHARE: usize = 32;
/// It also grows once if it has had so many times as many entries as it can
/// hold.
const ENTRY_USES: usize = 8;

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
    text: [u64; KEY_WORDS],
    /// An inline token without its parse state.
    pub(crate) token: Subtree,
    /// The same with the symbol of the keyword, or null.
    pub(crate) keyword: Subtree,
    pub(crate) keyword_symbol: u16,
    pub(crate) kind: Kind,
}

const EMPTY: Entry = Entry {
    header: 0,
    text: [0; KEY_WORDS],
    token: Subtree::NULL,
    keyword: Subtree::NULL,
    keyword_symbol: 0,
    kind: Kind::TooLong,
};

/// A key for which there is no entry.
pub(crate) struct Probe {
    key: Key,
    level: u64,
    /// Bytes of white space before the key.
    pub(crate) space: u32,
}

/// The table. It is small at first and grows with the number of tokens.
pub(crate) struct Memo {
    entries: Vec<Entry>,
    /// The slot is in the bits of the hash from here on.
    shift: u32,
    inserted: usize,
    /// For each state of the lexer, whether it has tokens that begin with a
    /// newline.
    newline_states: Vec<bool>,
}

const FIRST_FACTOR: u64 = 0x9e37_79b9_7f4a_7c15;
const OTHER_FACTORS: [u64; KEY_WORDS - 1] = [
    0xbf58_476d_1ce4_e5b9,
    0x94d0_49bb_1331_11eb,
    0xd6e8_feb8_6659_fd93,
];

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

const OTHER: u8 = 0;
const WORD: u8 = 1;
const SPACE: u8 = 2;
/// For each byte whether it can begin a word, or is white space or a control
/// character.
static CLASSES: [u8; 256] = {
    let mut classes = [OTHER; 256];
    let mut rest = classes.as_mut_slice();
    let mut byte = 0u8;
    while let Some((class, others)) = rest.split_first_mut() {
        if byte <= b' ' {
            *class = SPACE;
        } else if byte.is_ascii_alphanumeric() || byte == b'_' {
            *class = WORD;
        }
        byte = byte.wrapping_add(1);
        rest = others;
    }
    classes
};

#[inline]
fn class_of(byte: u8) -> u8 {
    CLASSES.get(usize::from(byte)).copied().unwrap_or(OTHER)
}

/// The high bit of each letter, digit and `_`.
#[inline]
const fn word_bytes(text: u64) -> u64 {
    let ascii = text & !HIGH;
    (is_between(ascii | (ONES * 0x20), b'a', b'z')
        | is_between(ascii, b'0', b'9')
        | equals(ascii, b'_'))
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

/// Masks for a key of each length.
static MASKS: [[u64; KEY_WORDS]; MAX_KEY + 1] = {
    let mut masks = [[0; KEY_WORDS]; MAX_KEY + 1];
    let mut rest = masks.as_mut_slice();
    let mut length = 0;
    while let Some((key, others)) = rest.split_first_mut() {
        let mut words = key.as_mut_slice();
        let mut left: usize = length;
        while let Some((word, other_words)) = words.split_first_mut() {
            *word = match left {
                0..8 => (1 << (left * 8)) - 1,
                _ => u64::MAX,
            };
            left = left.saturating_sub(8);
            words = other_words;
        }
        length += 1;
        rest = others;
    }
    masks
};

/// The length of the run of bytes for which `class` has its high bit, or
/// [`MAX_KEY`] if it is longer.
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

/// What a lookup begins with.
struct Start {
    /// The text behind the white space.
    text: *const u8,
    /// The bytes of white space.
    space: usize,
    /// State of the lexer and white space, for the header.
    state: u64,
    is_word: bool,
}

struct Key {
    header: u64,
    text: [u64; KEY_WORDS],
    length: usize,
}

impl Start {
    /// It contains the length, so two keys with the same header are equal if the
    /// words of that length are.
    #[inline]
    fn header(&self, length: usize, level: u64) -> u64 {
        self.state | (length as u64) << 48 | level << 56 | 1 << 63
    }

    /// The key of a level, or `None` if it would be too long.
    ///
    /// # Safety
    ///
    /// The text has [`MAX_KEY`] bytes.
    #[inline]
    unsafe fn key(&self, level: u64) -> Option<Key> {
        // SAFETY: see above.
        let length = 1 + unsafe {
            match (level, self.is_word) {
                (0, true) => run_length(self.text, word_bytes),
                (0, false) => 1,
                (1, false) => 3,
                _ => run_length(self.text, string_bytes).max(1),
            }
        };
        let mut text = *MASKS.get(length)?;
        for (index, word) in text.iter_mut().enumerate() {
            // SAFETY: see above.
            *word &= unsafe { load(self.text, index * 8) };
        }
        Some(Key {
            header: self.header(length, level),
            text,
            length,
        })
    }
}

impl Memo {
    pub(crate) fn new() -> Self {
        Self {
            entries: Vec::new(),
            shift: 0,
            inserted: 0,
            newline_states: Vec::new(),
        }
    }

    /// Forget everything, because the language is another one.
    pub(crate) fn clear(&mut self) {
        *self = Self::new();
    }

    /// The entry for the token at the start of `text`.
    ///
    /// # Safety
    ///
    /// The text has [`MARGIN`] bytes.
    #[inline]
    pub(crate) unsafe fn find(
        &self,
        text: *const u8,
        lex_state: u16,
        external: u16,
    ) -> Option<&Entry> {
        // SAFETY: see above.
        unsafe {
            let start = self.start(text, lex_state, external)?;
            // Most keys are in one word.
            let word = load(start.text, 0);
            let length = if start.is_word {
                run(word_bytes(word)) + 1
            } else {
                2
            };
            if length <= 8 {
                let word = word & u64::MAX >> (64 - length * 8);
                let header = start.header(length, 0);
                let slot = self.place(Self::short_hash(header, word));
                // The text of an entry ends with zeros.
                let is_it =
                    |entry: &&Entry| entry.header == header && entry.text.first() == Some(&word);
                let entry = (self.entries.get(slot).filter(is_it))
                    .or_else(|| self.entries.get(slot ^ 1).filter(is_it))?;
                if entry.kind == Kind::Token {
                    return Some(entry);
                }
                return self.find_longer(&start);
            }
            let key = start.key(0)?;
            let entry = self.entry(&key)?;
            if entry.kind == Kind::Token {
                return Some(entry);
            }
            self.find_longer(&start)
        }
    }

    /// # Safety
    ///
    /// The text has [`MAX_KEY`] bytes.
    unsafe fn find_longer(&self, start: &Start) -> Option<&Entry> {
        for level in 1..=MAX_LEVEL {
            // SAFETY: see above.
            let entry = self.entry(&unsafe { start.key(level) }?)?;
            match entry.kind {
                Kind::Token => return Some(entry),
                Kind::Longer => {}
                Kind::TooLong => return None,
            }
        }
        None
    }

    /// The key for which [`Self::find`] found nothing, if the lexer can help.
    ///
    /// # Safety
    ///
    /// The text has [`MARGIN`] bytes.
    pub(crate) unsafe fn probe(
        &self,
        text: *const u8,
        lex_state: u16,
        external: u16,
    ) -> Option<Probe> {
        // SAFETY: see above.
        let start = unsafe { self.start(text, lex_state, external) }?;
        for level in 0..=MAX_LEVEL {
            // SAFETY: see above.
            let key = unsafe { start.key(level) }?;
            match self.entry(&key).map(|entry| entry.kind) {
                None => {
                    let is_ascii = key.text.iter().all(|word| word & HIGH == 0);
                    return is_ascii.then_some(Probe {
                        key,
                        level,
                        space: start.space as u32,
                    });
                }
                Some(Kind::Longer) => {}
                Some(_) => return None,
            }
        }
        None
    }

    /// # Safety
    ///
    /// The text has [`MARGIN`] bytes.
    #[inline]
    unsafe fn start(&self, text: *const u8, lex_state: u16, external: u16) -> Option<Start> {
        // SAFETY: see above.
        let first = unsafe { text.read() };
        let class = class_of(first);
        let (mut space, mut code, mut is_word) = (0, 0, class == WORD);
        if class == SPACE {
            // SAFETY: see above.
            let second = class_of(unsafe { text.add(1).read() });
            if first == b' ' && second != SPACE {
                (space, code, is_word) = (1, 1, second == WORD);
            } else {
                // SAFETY: see above.
                (space, code, is_word) = unsafe { self.white_space(text, lex_state) }?;
            }
        }
        Some(Start {
            // SAFETY: the white space is shorter than the text.
            text: unsafe { text.add(space) },
            space,
            state: u64::from(lex_state) | u64::from(external) << 16 | code << 32,
            is_word,
        })
    }

    /// The length of newlines and then spaces or tabs, a number for just this
    /// white space, and whether a word follows. `None` for other white space.
    ///
    /// # Safety
    ///
    /// The text has [`MARGIN`] bytes.
    unsafe fn white_space(&self, text: *const u8, lex_state: u16) -> Option<(usize, u64, bool)> {
        // SAFETY: the white space has less than `MAX_SPACE` bytes.
        let byte = |index: usize| unsafe { text.add(index).read() };
        let mut space = 0;
        if !self.has_newline_tokens(lex_state) {
            while byte(space) == b'\n' && space < 15 {
                space += 1;
            }
        }
        let newlines = space;
        let first = byte(space);
        let mut code = (newlines as u64) << 8;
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
        }
        let next = byte(space);
        let class = class_of(next);
        (class != SPACE || next == b'\n').then_some((space, code, class == WORD))
    }

    #[inline]
    fn entry(&self, key: &Key) -> Option<&Entry> {
        self.entry_at(self.slot(key), key)
    }

    /// An entry is in its slot, or in the one next to it if a later one took the
    /// slot.
    #[inline]
    fn entry_at(&self, slot: usize, key: &Key) -> Option<&Entry> {
        let is_it = |entry: &&Entry| entry.header == key.header && entry.text == key.text;
        (self.entries.get(slot).filter(is_it)).or_else(|| self.entries.get(slot ^ 1).filter(is_it))
    }

    /// The sum of products with random odd numbers. Its high bits depend on all
    /// bits of the key.
    #[inline]
    fn slot(&self, key: &Key) -> usize {
        let [first, others @ ..] = &key.text;
        let mut sum = Self::short_hash(key.header, *first);
        for (word, factor) in others.iter().zip(&OTHER_FACTORS) {
            sum = sum.wrapping_add(word.wrapping_mul(*factor));
        }
        self.place(sum)
    }

    /// The same for a key of one word.
    #[inline]
    fn short_hash(header: u64, word: u64) -> u64 {
        (header.wrapping_mul(0xa076_1d64_78bd_642f)).wrapping_add(word.wrapping_mul(FIRST_FACTOR))
    }

    #[inline]
    fn place(&self, hash: u64) -> usize {
        (hash >> self.shift) as usize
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
        if let Some(flag) = self.newline_states.get_mut(index) {
            *flag = true;
        }
    }

    /// Remember what the lexer found. It asked for the first `reach` bytes.
    /// `tree_bytes` tells how much memory the tree takes so far.
    pub(crate) fn insert(
        &mut self,
        probe: &Probe,
        reach: u32,
        token: Subtree,
        keyword: Option<(Subtree, u16)>,
        tree_bytes: impl FnOnce() -> usize,
    ) {
        let mut entry = Entry {
            header: probe.key.header,
            text: probe.key.text,
            ..EMPTY
        };
        if reach <= probe.space + probe.key.length as u32 {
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
        let length = self.entries.len();
        if self.inserted > length && length < MAX_ENTRIES {
            let is_due = length < FREE_ENTRIES
                || length == FREE_ENTRIES && self.inserted > length * ENTRY_USES;
            if is_due || length * size_of::<Entry>() * TREE_SHARE <= tree_bytes() {
                self.grow();
            }
        }
        self.put(entry);
    }

    fn put(&mut self, entry: Entry) {
        let key = Key {
            header: entry.header,
            text: entry.text,
            length: 0,
        };
        let slot = self.slot(&key);
        if let Some(place) = self.entries.get_mut(slot) {
            let old = std::mem::replace(place, entry);
            if old.header != 0
                && let Some(next) = self.entries.get_mut(slot ^ 1)
            {
                *next = old;
            }
        }
    }

    #[cold]
    fn grow(&mut self) {
        let size = (self.entries.len() * 4).clamp(MIN_ENTRIES, MAX_ENTRIES);
        let old = std::mem::replace(&mut self.entries, vec![EMPTY; size]);
        self.shift = 64 - size.trailing_zeros();
        self.inserted = 0;
        for entry in old {
            if entry.header != 0 {
                self.put(entry);
                self.inserted += 1;
            }
        }
    }
}

impl Probe {
    /// Whether the white space begins with a newline.
    pub(crate) fn has_newline(&self) -> bool {
        self.key.header >> 40 & 0xf != 0
    }
}
