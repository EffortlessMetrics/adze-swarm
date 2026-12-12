//! Preserve the original u16 encoding whenever it fits. A valid stack
//! always includes the zero column, so a zero length is available as an
//! escape before a snapshot with little-endian u64 counts and columns.
use super::IndentationScanner;

impl IndentationScanner {
    pub(super) fn write_snapshot(&self, buffer: &mut Vec<u8>) {
        let wide = self.indent_stack.len() > usize::from(u16::MAX)
            || self.indent_stack.last().copied().unwrap_or(0) > usize::from(u16::MAX)
            || self.pending_dedents > usize::from(u16::MAX);
        let width = if wide {
            buffer.extend_from_slice(&0u16.to_le_bytes());
            8
        } else {
            2
        };
        let write = |output: &mut Vec<u8>, value: usize| {
            output.extend_from_slice(&(value as u64).to_le_bytes()[..width]);
        };
        write(buffer, self.indent_stack.len());
        for &indent in &self.indent_stack {
            write(buffer, indent);
        }
        buffer.push(u8::from(self.at_line_start));
        write(buffer, self.pending_dedents);
    }

    pub(super) fn read_snapshot(buffer: &[u8]) -> Option<Self> {
        let (width, mut input) = match buffer.strip_prefix(&[0, 0]) {
            Some(rest) => (8, rest),
            None => (2, buffer),
        };
        let read = |input: &mut &[u8]| -> Option<usize> {
            let (bytes, rest) = input.split_at_checked(width)?;
            let mut number = [0; 8];
            number[..width].copy_from_slice(bytes);
            *input = rest;
            usize::try_from(u64::from_le_bytes(number)).ok()
        };

        let len = read(&mut input)?;
        // Check the entire payload, including the flag and pending count,
        // before trusting a potentially very large declared length.
        if len == 0 || len.checked_mul(width)?.checked_add(1 + width)? != input.len() {
            return None;
        }
        let mut indent_stack = Vec::with_capacity(len);
        for _ in 0..len {
            let column = read(&mut input)?;
            match indent_stack.last() {
                None if column != 0 => return None,
                Some(&prior) if column <= prior => return None,
                _ => indent_stack.push(column),
            }
        }
        let (&flag, rest) = input.split_first()?;
        let at_line_start = match flag {
            0 => false,
            1 => true,
            _ => return None,
        };
        input = rest;
        let pending_dedents = read(&mut input)?;
        Some(Self {
            indent_stack,
            at_line_start,
            pending_dedents,
        })
    }
}
