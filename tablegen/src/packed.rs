//! Large numeric tables as one literal each.
//!
//! A list such as `[17u16, 4u16, ...]` costs two tokens for every number. The
//! generator builds and prints all of them, and rustc reads them again. The
//! tables of a large grammar have millions of numbers, so those are written as
//! one byte string. Small tables stay readable lists.

use proc_macro2::{Literal, TokenStream};
use quote::{ToTokens, quote};

/// Tables with fewer numbers than this stay lists.
const PACKED_FROM: usize = 4096;

/// An expression of type `[u16; values.len()]`.
pub(crate) fn u16_array(values: &[u16]) -> TokenStream {
    u16_array_of(values, Literal::u16_suffixed)
}

/// As [`u16_array`], but a list writes each number with `number`.
pub(crate) fn u16_array_of(values: &[u16], number: fn(u16) -> Literal) -> TokenStream {
    if values.len() < PACKED_FROM {
        let numbers = values.iter().copied().map(number);
        return quote! { [#(#numbers),*] };
    }
    let bytes = values.iter().flat_map(|value| value.to_le_bytes());
    integers(&quote! { u16 }, bytes.collect(), values.len())
}

/// An expression of type `[u32; values.len()]`.
pub(crate) fn u32_array(values: &[u32]) -> TokenStream {
    if values.len() < PACKED_FROM {
        return list(values);
    }
    let bytes = values.iter().flat_map(|value| value.to_le_bytes());
    integers(&quote! { u32 }, bytes.collect(), values.len())
}

/// An expression of type `[bool; values.len()]`.
pub(crate) fn bool_array(values: &[bool]) -> TokenStream {
    if values.len() < PACKED_FROM {
        return list(values);
    }
    let count = values.len();
    let bytes = values.iter().copied().map(u8::from).collect::<Vec<_>>();
    let literal = Literal::byte_string(&bytes);
    quote! {
        // SAFETY: every byte is 0 or 1.
        unsafe { ::core::mem::transmute::<[u8; #count], [bool; #count]>(*#literal) }
    }
}

/// An expression of type `[TSLexState; modes.len()]`.
pub(crate) fn lex_mode_array(modes: &[adze_glr_core::LexMode]) -> TokenStream {
    let count = modes.len();
    if count < PACKED_FROM {
        let modes = modes.iter().map(|mode| {
            let lex_state = mode.lex_state;
            let external_lex_state = mode.external_lex_state;
            quote! {
                TSLexState {
                    lex_state: #lex_state,
                    external_lex_state: #external_lex_state,
                }
            }
        });
        return quote! { [#(#modes),*] };
    }
    let words = modes
        .iter()
        .flat_map(|mode| [mode.lex_state, mode.external_lex_state])
        .collect::<Vec<_>>();
    let word_count = words.len();
    let words = u16_array(&words);
    quote! {
        {
            // The table is outside the block below, which it would nest in.
            let words = #words;
            // SAFETY: `TSLexState` is `repr(C)` with two `u16` fields in this order.
            unsafe { ::core::mem::transmute::<[u16; #word_count], [TSLexState; #count]>(words) }
        }
    }
}

fn list<T: ToTokens>(values: &[T]) -> TokenStream {
    quote! { [#(#values),*] }
}

/// `bytes` holds `count` little-endian integers of type `integer`.
fn integers(integer: &TokenStream, bytes: Vec<u8>, count: usize) -> TokenStream {
    let byte_count = bytes.len();
    let literal = Literal::byte_string(&bytes);
    quote! {
        {
            // SAFETY: any bytes are valid integers. The value is copied, so the
            // literal needs no alignment.
            let values = unsafe {
                ::core::mem::transmute::<[u8; #byte_count], [#integer; #count]>(*#literal)
            };
            #[cfg(target_endian = "big")]
            #[allow(long_running_const_eval)]
            let values = {
                let mut values = values;
                let mut index = 0;
                while index < #count {
                    values[index] = #integer::from_le(values[index]);
                    index += 1;
                }
                values
            };
            values
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_glr_core::LexMode;

    fn words(count: usize) -> Vec<u16> {
        (0..=u16::MAX).rev().step_by(7).take(count).collect()
    }

    #[test]
    fn small_tables_stay_lists() {
        assert_eq!(
            u16_array(&[7, 65_535]).to_string(),
            quote! { [7u16, 65535u16] }.to_string(),
        );
        assert_eq!(
            u16_array_of(&[7], Literal::u16_unsuffixed).to_string(),
            quote! { [7] }.to_string(),
        );
        let last_list = u16_array(&words(PACKED_FROM - 1)).to_string();
        assert!(!last_list.contains("transmute"));
        let first_packed = u16_array(&words(PACKED_FROM)).to_string();
        assert!(first_packed.contains("transmute"));
    }

    /// rustc reads a packed table and the same table as a list. The two must be
    /// equal, also with the byte order swapped as a big-endian target does it.
    #[test]
    #[cfg_attr(miri, ignore = "runs rustc")]
    fn packed_tables_hold_the_listed_values() {
        let short = words(PACKED_FROM);
        let long = short
            .iter()
            .map(|value| u32::from(*value) * 65_536 + 258)
            .collect::<Vec<_>>();
        let flags = short.iter().map(|value| value % 3 == 0).collect::<Vec<_>>();
        let modes = short
            .iter()
            .map(|value| LexMode {
                lex_state: *value,
                external_lex_state: value / 2,
            })
            .collect::<Vec<_>>();

        let packed_short = u16_array(&short);
        let packed_long = u32_array(&long);
        let packed_flags = bool_array(&flags);
        let packed_modes = lex_mode_array(&modes);
        for packed in [&packed_short, &packed_long, &packed_flags, &packed_modes] {
            assert!(packed.to_string().contains("transmute"));
        }
        // On this host the swap has to undo itself: it runs on swapped bytes.
        let swapped = short
            .iter()
            .map(|value| value.swap_bytes())
            .collect::<Vec<_>>();
        let swapped = u16_array(&swapped)
            .to_string()
            .replace("target_endian = \"big\"", "all()")
            .replace("from_le", "swap_bytes")
            .parse::<TokenStream>()
            .unwrap();
        let (lex_states, external_lex_states): (Vec<_>, Vec<_>) = modes
            .iter()
            .map(|mode| (mode.lex_state, mode.external_lex_state))
            .unzip();
        let program = quote! {
            #[repr(C)]
            pub struct TSLexState { lex_state: u16, external_lex_state: u16 }
            static SHORT: &[u16] = &#packed_short;
            static SWAPPED: &[u16] = &#swapped;
            static LONG: &[u32] = &#packed_long;
            static FLAGS: &[bool] = &#packed_flags;
            static MODES: &[TSLexState] = &#packed_modes;
            fn main() {
                assert!(SHORT == [#(#short),*]);
                assert!(SWAPPED == SHORT);
                assert!(LONG == [#(#long),*]);
                assert!(FLAGS == [#(#flags),*]);
                assert!(MODES.iter().map(|mode| mode.lex_state).eq([#(#lex_states),*]));
                assert!(
                    MODES.iter().map(|mode| mode.external_lex_state).eq([#(#external_lex_states),*])
                );
            }
        };

        let nonce = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let directory =
            std::env::temp_dir().join(format!("adze-packed-{}-{nonce}", std::process::id()));
        // Refuse a directory that already exists: someone else may own it.
        std::fs::create_dir(&directory).unwrap();
        let source = directory.join("tables.rs");
        let executable = directory.join(format!("tables{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&source, program.to_string()).unwrap();
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let compiled = std::process::Command::new(rustc)
            .args(["--edition=2024", "-o"])
            .arg(&executable)
            .arg(&source)
            .output()
            .unwrap();
        assert!(
            compiled.status.success(),
            "{}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        let ran = std::process::Command::new(&executable).status().unwrap();
        std::fs::remove_dir_all(&directory).unwrap();
        assert!(ran.success());
    }
}
