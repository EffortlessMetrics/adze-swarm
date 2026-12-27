//! Format a generated parser module.
//!
//! The tables of a large grammar hold hundreds of thousands of numbers.
//! Parsing each one as an expression and laying it out takes several seconds
//! in an unoptimized build script. Long tables of integers are therefore
//! written directly, in the layout that `prettyplease` gives them.

use proc_macro2::{Delimiter, Group, Ident, Span, TokenStream, TokenTree};

/// Shorter tables could fit on one line, so `prettyplease` lays them out.
const MIN_ELEMENTS: usize = 100;
const LINE_WIDTH: usize = 89;
const INDENT: &str = "    ";
const PLACEHOLDER: &str = "__adze_table_";

/// Parse the items of a module and lay them out.
pub(super) fn format_module(code: TokenStream) -> syn::Result<String> {
    let mut tables = Vec::new();
    let skeleton = code
        .into_iter()
        .map(|token| match token {
            TokenTree::Group(group) if group.delimiter() == Delimiter::Bracket => {
                let Some(table) = integers(group.stream()) else {
                    return TokenTree::Group(group);
                };
                let name = format!("{PLACEHOLDER}{}", tables.len());
                tables.push(table);
                let name = TokenTree::Ident(Ident::new(&name, Span::call_site()));
                TokenTree::Group(Group::new(Delimiter::Bracket, name.into()))
            }
            other => other,
        })
        .collect();
    let formatted = prettyplease::unparse(&syn::parse2(skeleton)?);

    let mut result = String::new();
    let mut rest = formatted.as_str();
    for (index, table) in tables.iter().enumerate() {
        let marker = format!("[{PLACEHOLDER}{index}]");
        if let Some((before, after)) = rest.split_once(&marker) {
            result.push_str(before);
            push_table(&mut result, table);
            rest = after;
        }
    }
    result.push_str(rest);
    Ok(result)
}

/// The elements of a long array that contains only integers.
fn integers(elements: TokenStream) -> Option<Vec<String>> {
    let mut result = Vec::new();
    let mut expect_literal = true;
    for token in elements {
        match token {
            TokenTree::Literal(literal) if expect_literal => {
                let text = literal.to_string();
                // `prettyplease` gives each string or float its own line.
                if text.starts_with(|c: char| !c.is_ascii_digit()) || text.contains('.') {
                    return None;
                }
                result.push(text);
            }
            TokenTree::Punct(punct) if !expect_literal && punct.as_char() == ',' => {}
            _ => return None,
        }
        expect_literal = !expect_literal;
    }
    (result.len() >= MIN_ELEMENTS).then_some(result)
}

fn push_table(out: &mut String, elements: &[String]) {
    out.push_str("[\n");
    out.push_str(INDENT);
    let mut column = INDENT.len();
    for (index, element) in elements.iter().enumerate() {
        let width = element.len() + 1;
        if index > 0 {
            // The comma after the last element does not count.
            let needed = width - usize::from(index + 1 == elements.len());
            if column + 1 + needed > LINE_WIDTH {
                out.push('\n');
                out.push_str(INDENT);
                column = INDENT.len();
            } else {
                out.push(' ');
                column += 1;
            }
        }
        out.push_str(element);
        out.push(',');
        column += width;
    }
    out.push_str("\n]");
}

#[cfg(test)]
mod tests {
    use super::*;
    use quote::quote;

    fn reference(code: TokenStream) -> String {
        prettyplease::unparse(&syn::parse2(code).unwrap())
    }

    #[test]
    fn test_long_tables_keep_the_layout_of_prettyplease() {
        // Vary the widths so that lines end at, before and after the margin.
        for seed in 1..40u32 {
            for count in [99usize, 100, 101, 700] {
                let values: Vec<_> = (0..count as u32)
                    .map(|i| ((i * seed * 7919) >> (i % 17)) as u16)
                    .collect();
                let bytes = values.iter().map(|value| *value as u8);
                let code = quote! {
                    /// A table.
                    pub static WORDS: &[u16] = &[#(#values),*];
                    static BYTES: [u8; #count] = [#(#bytes),*];
                    fn untouched() -> [u8; 3] { [1, 2, 3] }
                };
                assert_eq!(format_module(code.clone()).unwrap(), reference(code));
            }
        }
    }

    #[test]
    fn test_arrays_with_other_elements_are_left_to_prettyplease() {
        let values = 0..200i32;
        let ratios = (0..200).map(f64::from);
        let names = (0..200).map(|i| format!("name \" {i}"));
        let code = quote! {
            static NEGATIVE: &[i32] = &[#(-#values),*];
            static NAMES: &[&str] = &[#(#names),*];
            static RATIOS: &[f64] = &[#(#ratios),*];
            static EMPTY: &[u8] = &[];
        };
        assert_eq!(format_module(code.clone()).unwrap(), reference(code));
    }

    #[test]
    fn test_invalid_items_are_reported() {
        assert!(format_module(quote! { static X: = 1; }).is_err());
    }
}
