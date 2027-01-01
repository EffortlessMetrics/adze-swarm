//! Reads characters from bytes, as in Tree-sitter's `unicode.h`.

/// `TS_DECODE_ERROR`: the bytes are no character.
pub const DECODE_ERROR: i32 = -1;

/// `ts_decode_utf8`. Returns the character and how many bytes were used. A
/// wrong sequence gives [`DECODE_ERROR`].
#[must_use]
pub fn decode_utf8(text: &[u8]) -> (i32, u32) {
    let at = |index: usize| text.get(index).copied();
    let trail = |index: usize| at(index).filter(|byte| byte & 0xc0 == 0x80);
    let Some(first) = at(0) else {
        return (DECODE_ERROR, 0);
    };
    let bits = |byte: u8| i32::from(byte & 0x3f);
    match first {
        0..0x80 => (first.into(), 1),
        0xc2..0xe0 => match trail(1) {
            Some(last) => (i32::from(first & 0x1f) << 6 | bits(last), 2),
            None => (DECODE_ERROR, 1),
        },
        0xe0..0xf0 => {
            let allowed = match first {
                0xe0 => 0xa0..0xc0,
                0xed => 0x80..0xa0,
                _ => 0x80..0xc0,
            };
            let Some(second) = at(1).filter(|byte| allowed.contains(byte)) else {
                return (DECODE_ERROR, 1);
            };
            match trail(2) {
                Some(last) => (
                    i32::from(first & 0xf) << 12 | bits(second) << 6 | bits(last),
                    3,
                ),
                None => (DECODE_ERROR, 2),
            }
        }
        0xf0..0xf5 => {
            let allowed = match first {
                0xf0 => 0x90..0xc0,
                0xf4 => 0x80..0x90,
                _ => 0x80..0xc0,
            };
            let Some(second) = at(1).filter(|byte| allowed.contains(byte)) else {
                return (DECODE_ERROR, 1);
            };
            let Some(third) = trail(2) else {
                return (DECODE_ERROR, 2);
            };
            match trail(3) {
                Some(last) => {
                    let high = i32::from(first & 7) << 18 | bits(second) << 12;
                    (high | bits(third) << 6 | bits(last), 4)
                }
                None => (DECODE_ERROR, 3),
            }
        }
        _ => (DECODE_ERROR, 1),
    }
}

/// `ts_decode_utf16_le`, and `ts_decode_utf16_be` if `big` is set.
#[must_use]
pub fn decode_utf16(text: &[u8], big: bool) -> (i32, u32) {
    let unit = |index: usize| {
        let bytes = text.get(index * 2..index * 2 + 2)?;
        let bytes = <[u8; 2]>::try_from(bytes).ok()?;
        Some(if big {
            u16::from_be_bytes(bytes)
        } else {
            u16::from_le_bytes(bytes)
        })
    };
    let Some(first) = unit(0) else {
        return (DECODE_ERROR, text.len() as u32);
    };
    if let (0xd800..0xdc00, Some(second @ 0xdc00..0xe000)) = (first, unit(1)) {
        let high = i32::from(first - 0xd800) << 10;
        return (0x10000 + high + i32::from(second - 0xdc00), 4);
    }
    (first.into(), 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_agrees_with_the_standard_library() {
        for code in (0..=0x10ffff).filter_map(char::from_u32) {
            let mut bytes = [0; 4];
            let text = code.encode_utf8(&mut bytes).as_bytes();
            let expected = (code as i32, text.len() as u32);
            assert_eq!(decode_utf8(text), expected);
            if text.len() > 1 {
                assert_eq!(decode_utf8(&text[..text.len() - 1]).0, DECODE_ERROR);
            }
        }
        for bytes in [
            &b"\xc0\x80"[..],
            b"\xed\xa0\x80",
            b"\xf4\x90\x80\x80",
            b"\x80",
        ] {
            assert_eq!(decode_utf8(bytes), (DECODE_ERROR, 1));
        }
        assert_eq!(decode_utf8(b"\xe2\x82x"), (DECODE_ERROR, 2));
    }

    #[test]
    fn utf16_reads_pairs_and_lone_halves() {
        assert_eq!(decode_utf16(&[0x3d, 0xd8, 0, 0xde], false), (0x1f600, 4));
        assert_eq!(decode_utf16(&[0xd8, 0x3d, 0xde, 0], true), (0x1f600, 4));
        assert_eq!(decode_utf16(&[0x3d, 0xd8, 65, 0], false), (0xd83d, 2));
        assert_eq!(decode_utf16(&[0x3d], false), (DECODE_ERROR, 1));
    }
}
