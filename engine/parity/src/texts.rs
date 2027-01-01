//! Texts for the comparison. They depend only on a number, so that each run
//! has the same ones.

use crate::Place;

/// Random numbers (xorshift64*).
pub struct Random(u64);

impl Random {
    /// The numbers that belong to a seed.
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    /// A number below the limit, which is not zero.
    pub fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let number = self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32;
        ((number * limit as u64) >> 32) as usize
    }

    /// One of the items.
    pub fn pick<'a, T: ?Sized>(&mut self, items: &[&'a T]) -> &'a T {
        items[self.below(items.len())]
    }
}

/// A JSON document with at least so many bytes.
pub fn document(random: &mut Random, size: usize) -> String {
    let mut text = String::from("[");
    while text.len() < size {
        if text.len() > 1 {
            text.push_str(random.pick(&[",", ", ", ",\n"]));
        }
        value(random, 4, &mut text);
    }
    text.push_str("]\n");
    text
}

fn value(random: &mut Random, depth: u32, text: &mut String) {
    let kind = random.below(if depth == 0 { 6 } else { 10 });
    match kind {
        0 => text.push_str(random.pick(&["0", "-1", "3.25", "6e7", "-0.5E-3", "1234567890"])),
        1..=3 => string(random, text),
        4 => text.push_str(random.pick(&["true", "false", "null"])),
        5 => text.push_str(random.pick(&["[]", "{}", "/* note */ 1", "\"\"", "2 // end\n"])),
        6 | 7 => {
            text.push('[');
            for index in 0..random.below(6) {
                if index > 0 {
                    text.push_str(random.pick(&[",", ", ", ",\n  "]));
                }
                value(random, depth - 1, text);
            }
            text.push(']');
        }
        _ => {
            text.push('{');
            for index in 0..random.below(6) {
                if index > 0 {
                    text.push_str(random.pick(&[",", ", ", ",\n  "]));
                }
                string(random, text);
                text.push_str(random.pick(&[":", ": ", " :\t"]));
                value(random, depth - 1, text);
            }
            text.push('}');
        }
    }
}

fn string(random: &mut Random, text: &mut String) {
    text.push('"');
    for _ in 0..random.below(4) {
        text.push_str(random.pick(&[
            "name", "id", " of ", "\\n", "\\u00e9", "ä", "→", "𝄞", "//", "\\\"", "x",
        ]));
    }
    text.push('"');
}

/// A change of a text, for `ts_tree_edit`.
#[derive(Clone, Copy, Debug)]
pub struct Change {
    /// Where the change begins.
    pub start: u32,
    /// Where it ends in the old text.
    pub old_end: u32,
    /// Where it ends in the new text.
    pub new_end: u32,
    /// The row and column of `start`.
    pub start_place: Place,
    /// The row and column of `old_end`.
    pub old_end_place: Place,
    /// The row and column of `new_end`.
    pub new_end_place: Place,
}

fn place(text: &[u8], end: usize) -> Place {
    let before = &text[..end];
    let row = before.iter().filter(|byte| **byte == b'\n').count();
    let line = before.iter().rposition(|byte| *byte == b'\n');
    (row as u32, (end - line.map_or(0, |line| line + 1)) as u32)
}

impl Change {
    /// Put some bytes in the place of others.
    pub fn replace(text: &mut Vec<u8>, start: usize, old_end: usize, new: &[u8]) -> Self {
        let (start_place, old_end_place) = (place(text, start), place(text, old_end));
        text.splice(start..old_end, new.iter().copied());
        let new_end = start + new.len();
        Self {
            start: start as u32,
            old_end: old_end as u32,
            new_end: new_end as u32,
            start_place,
            old_end_place,
            new_end_place: place(text, new_end),
        }
    }

    /// A small change at any place. Most of them break the document.
    pub fn random(random: &mut Random, text: &mut Vec<u8>) -> Self {
        let start = random.below(text.len() + 1);
        let old_end = (start + random.below(3) * random.below(8)).min(text.len());
        let new = random.pick(&[
            "",
            "",
            "1",
            "\"",
            ",",
            "[",
            "]",
            "{",
            "}",
            ":",
            " ",
            "\n",
            "null",
            "\\",
            "/*",
            "//",
            "{\"a\": [1]}",
            "é",
            "@",
            "-",
        ]);
        Self::replace(text, start, old_end, new.as_bytes())
    }
}
