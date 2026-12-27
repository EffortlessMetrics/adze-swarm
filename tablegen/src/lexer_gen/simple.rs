//! Small additional matcher shapes used by existing builder inputs. Lower
//! only the entire parsed expression. No captures, backtracking or nested
//! repetition. Unsupported concatenations remain generation errors.

use proc_macro2::{Literal, TokenStream};
use quote::quote;
use regex_syntax::hir::{Class, Hir, HirKind};

#[derive(Debug, Clone)]
pub(super) struct SimplePattern {
    code: TokenStream,
    pub(super) max_length: usize,
    reads_run_or_class: bool,
}

impl SimplePattern {
    pub(super) fn lower(pattern: &str) -> Option<Self> {
        let hir = regex_syntax::Parser::new().parse(pattern).ok()?;
        let properties = hir.properties();
        if properties.minimum_len()? == 0 {
            return None;
        }
        let code = match hir.kind() {
            HirKind::Literal(literal) => literal_match(&literal.0)?,
            HirKind::Alternation(choices) => {
                // All branches must be exact literals. Preserve the regex's
                // leftmost choice, then let normal token competition run. An
                // imported token instead takes the longest branch.
                let mut choices: Vec<&Hir> = choices.iter().collect();
                if pattern.starts_with(super::LONGEST_MATCH_PREFIX) {
                    choices.sort_by_key(|item| std::cmp::Reverse(item.properties().maximum_len()));
                }
                let options = choices
                    .iter()
                    .map(|item| match item.kind() {
                        HirKind::Literal(lit) => literal_match(&lit.0),
                        _ => None,
                    })
                    .collect::<Option<Vec<_>>>()?;
                quote! {
                    #(if let Some(matched) = { #options } { return Some(matched); })*
                    None
                }
            }
            HirKind::Class(_) => {
                let read = scalar(hir.kind())?;
                quote! { let pos = 0usize; #read }
            }
            HirKind::Repetition(_) => run(None, &hir)?,
            HirKind::Concat(parts) if parts.len() == 2 => run(Some(&parts[0]), &parts[1])?,
            _ => return None,
        };
        Some(Self {
            reads_run_or_class: !matches!(
                hir.kind(),
                HirKind::Literal(_) | HirKind::Alternation(_)
            ),
            max_length: properties.maximum_len().unwrap_or(usize::MAX),
            code,
        })
    }

    pub(super) fn generate(&self, literal_limit: Option<usize>) -> TokenStream {
        let code = &self.code;
        // Only run() lowers unbounded expressions. Always allow the first
        // scalar after its mandatory prefix, even if that prefix is longer
        // than the longest literal in this mode.
        let limit = (self.max_length == usize::MAX).then(|| {
            let end = literal_limit.map_or_else(|| quote! { remaining }, |n| quote! { #n });
            quote! { let run_limit = #end; }
        });
        // Fixed literals check their own length and never use this.
        let remaining = self.reads_run_or_class.then(|| {
            quote! {
                let remaining = (*lexer_view(lexer)).input_len.saturating_sub(lexer_pos(lexer));
            }
        });
        quote! {
            #remaining
            #limit
            #code
        }
    }
}

fn literal_match(bytes: &[u8]) -> Option<TokenStream> {
    if bytes.is_empty() || !bytes.is_ascii() {
        return None;
    }
    let value = Literal::byte_string(bytes);
    let size = bytes.len();
    Some(quote! {
        (lexer_has(lexer, #size) && #value.iter().enumerate()
            .all(|(i, b)| lexer_byte_at_rel(lexer, i) == u32::from(*b))).then_some(#size)
    })
}

// An optional fixed prefix followed by exactly one greedy, unbounded run.
// Each iteration consumes a single scalar. There is no following subpattern
// for which the run might have to backtrack.
fn run(prefix: Option<&Hir>, tail: &Hir) -> Option<TokenStream> {
    let HirKind::Repetition(repetition) = tail.kind() else {
        return None;
    };
    if !repetition.greedy || repetition.max.is_some() || repetition.min > 1 {
        return None;
    }
    let read = scalar(repetition.sub.kind())?;
    let first = match prefix.map(Hir::kind) {
        Some(HirKind::Literal(literal)) => {
            let check = literal_match(&literal.0)?;
            quote! { (#check)? }
        }
        Some(kind) => {
            let read = scalar(kind)?;
            quote! { { let pos = 0usize; (#read)? } }
        }
        None => quote! { 0usize },
    };
    // Generated parsers compile in the user's crate. Folding this choice into
    // a constant condition fails Clippy's default `overly_complex_bool_expr`.
    let accept = if repetition.min == 1 {
        quote! { (pos > start).then_some(pos) }
    } else {
        quote! { Some(pos) }
    };
    Some(quote! {
        let start = #first;
        let mut pos = start;
        while pos < remaining && (pos == start || pos <= run_limit) {
            let Some(width) = (#read) else { break };
            pos += width;
        }
        #accept
    })
}

// A non-ASCII scalar is eligible only when the class excludes a finite
// ASCII set, as in a line comment. A positive non-ASCII class is unsupported.
fn scalar(kind: &HirKind) -> Option<TokenStream> {
    let (mask, negative) = match kind {
        HirKind::Literal(lit) if lit.0.len() == 1 && lit.0[0].is_ascii() => {
            (1u128 << lit.0[0], false)
        }
        HirKind::Class(Class::Unicode(class)) => {
            let mut class = class.clone();
            let negative = class.ranges().last()?.end() > '\x7f';
            if negative {
                class.negate();
            }
            let mut mask = 0u128;
            for range in class.ranges() {
                if range.end() > '\x7f' {
                    return None;
                }
                for byte in range.start() as u8..=range.end() as u8 {
                    mask |= 1u128 << byte;
                }
            }
            (mask, negative)
        }
        _ => return None,
    };
    let non_ascii = if negative {
        quote! {
            let width = match first {
                0xc2..=0xdf => 2usize,
                0xe0..=0xef => 3usize,
                0xf0..=0xf4 => 4usize,
                _ => 0usize,
            };
            if width == 0 || !lexer_has(lexer, pos + width) {
                None
            } else {
                let mut bytes = [0u8; 4];
                for (i, slot) in bytes.iter_mut().take(width).enumerate() {
                    *slot = lexer_byte_at_rel(lexer, pos + i) as u8;
                }
                ::std::str::from_utf8(&bytes[..width]).ok().map(|_| width)
            }
        }
    } else {
        quote! {None}
    };
    let compare = if negative {
        quote! { == }
    } else {
        quote! { != }
    };
    Some(quote! {{
        if pos >= remaining {
            None
        } else {
            let first = lexer_byte_at_rel(lexer, pos);
            if first < 128 {
                ((#mask & (1u128 << first)) #compare 0).then_some(1usize)
            } else {
                #non_ascii
            }
        }
    }})
}
