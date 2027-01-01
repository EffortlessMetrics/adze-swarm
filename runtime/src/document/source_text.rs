//! The text of a document.
//!
//! A small edit in a long text keeps the text before it, and only joins the
//! parts once somebody reads the new text as a whole.

use std::ops::Range;
use std::sync::{Arc, OnceLock};

/// Texts up to this size are always copied. That takes less than a look at the
/// clock, and parts would keep the older text in memory.
const SMALL: usize = 1 << 16;

/// Texts from more parts than this are joined at once.
const MANY: usize = 32;

/// A piece of another text.
#[derive(Clone)]
struct Part {
    text: Arc<String>,
    range: Range<usize>,
}

impl Part {
    fn as_str(&self) -> &str {
        self.text.get(self.range.clone()).unwrap_or_default()
    }
}

#[derive(Clone)]
pub(super) struct Source {
    whole: OnceLock<Arc<String>>,
    /// The text in parts. Not used if `whole` is there.
    parts: Vec<Part>,
}

impl From<String> for Source {
    fn from(text: String) -> Self {
        Self {
            whole: OnceLock::from(Arc::new(text)),
            parts: Vec::new(),
        }
    }
}

impl std::fmt::Debug for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.as_str().fmt(f)
    }
}

/// A range that a new text takes over, and where it starts there. Both ends are
/// between characters.
pub(super) struct Same {
    pub(super) old: Range<usize>,
    pub(super) new_start: usize,
}

impl Source {
    pub(super) fn as_str(&self) -> &str {
        self.whole.get_or_init(|| {
            let mut whole = String::with_capacity(self.len());
            self.parts.iter().for_each(|part| whole += part.as_str());
            Arc::new(whole)
        })
    }

    pub(super) fn len(&self) -> usize {
        match self.whole.get() {
            Some(whole) => whole.len(),
            None => self.parts.iter().map(|part| part.range.len()).sum(),
        }
    }

    /// See [`str::is_char_boundary`].
    pub(super) fn is_char_boundary(&self, at: usize) -> bool {
        if let Some(whole) = self.whole.get() {
            return whole.is_char_boundary(at);
        }
        let mut start = 0;
        for part in &self.parts {
            if at - start < part.range.len() {
                return part.text.is_char_boundary(part.range.start + at - start);
            }
            start += part.range.len();
        }
        at == start
    }

    /// The parts that a range of the text consists of.
    fn parts_in(&self, range: Range<usize>) -> impl Iterator<Item = Part> {
        let whole = self.whole.get().map(|whole| Part {
            text: whole.clone(),
            range: 0..whole.len(),
        });
        let parts = if whole.is_some() { &[] } else { &*self.parts };
        let mut start = 0;
        (whole.into_iter().chain(parts.iter().cloned())).filter_map(move |mut part| {
            let (from, to) = (start, start + part.range.len());
            start = to;
            let inside = range.start.max(from)..range.end.min(to);
            part.range = part.range.start + inside.start.checked_sub(from)?
                ..part.range.start + inside.end.checked_sub(from)?;
            (!part.range.is_empty()).then_some(part)
        })
    }

    /// Call `see` with the pieces of a range of the text, in order.
    pub(super) fn read(&self, range: Range<usize>, mut see: impl FnMut(&str)) {
        self.parts_in(range).for_each(|part| see(part.as_str()));
    }

    /// The text `new` as a source, if it has all of `same`. The ranges are in
    /// the order of the text.
    pub(super) fn with_edits(&self, new: &str, same: &[Same]) -> Option<Self> {
        let mut parts = Vec::new();
        let mut end = 0;
        for Same { old, new_start } in same {
            add(&mut parts, new, end..*new_start)?;
            end = *new_start;
            for part in self.parts_in(old.clone()) {
                let here = new.get(end..end + part.range.len())?;
                if here != part.as_str() {
                    return None;
                }
                end += part.range.len();
                parts.push(part);
            }
            if end != new_start + old.len() {
                return None;
            }
        }
        add(&mut parts, new, end..new.len())?;
        if new.len() <= SMALL || parts.len() > MANY {
            return Some(Self::from(new.to_owned()));
        }
        Some(Self {
            whole: OnceLock::new(),
            parts,
        })
    }
}

/// Add a range that only the new text has.
fn add(parts: &mut Vec<Part>, new: &str, range: Range<usize>) -> Option<()> {
    let text = new.get(range)?;
    if !text.is_empty() {
        parts.push(Part {
            range: 0..text.len(),
            text: Arc::new(text.to_owned()),
        });
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_from_parts_is_the_text() {
        let mut texts = vec!["é = [1, 2]\n".repeat(SMALL / 8)];
        let mut source = Source::from(texts[0].clone());
        for step in 0..3 * MANY {
            let old = &texts[step];
            let at = old.floor_char_boundary(step * 7919 % old.len());
            let end = old.ceil_char_boundary(at + step % 3);
            let new = format!("{}{}{}", &old[..at], "ü\n".repeat(step % 4), &old[end..]);
            let same = [
                Same {
                    old: 0..at,
                    new_start: 0,
                },
                Same {
                    old: end..old.len(),
                    new_start: new.len() - (old.len() - end),
                },
            ];
            let other = new.replacen('1', "3", 1);
            assert!(source.with_edits(&other, &same).is_none());
            source = source.with_edits(&new, &same).unwrap();
            let mut read = String::new();
            let start = new.floor_char_boundary(at / 2);
            source.read(start..new.len(), |part| read += part);
            assert_eq!(read, new[start..]);
            assert_eq!(source.len(), new.len());
            if step % 5 == 0 {
                assert_eq!(source.as_str(), new);
            }
            texts.push(new);
        }
        assert_eq!(source.as_str(), texts[3 * MANY]);
    }
}
