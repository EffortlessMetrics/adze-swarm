//! Refuse Rust source that nests too deeply to parse.
//!
//! `syn` and every walk over its syntax tree use a call frame per level, so
//! nesting without a limit aborts the process instead of returning an error.
use proc_macro2::{Delimiter, TokenStream, TokenTree, token_stream};

/// The deepest accepted nesting, counted in unseparated tokens.
///
/// Hand-written source stays far below this. The largest file in this
/// repository reaches about 220.
const LIMIT: usize = 4_096;

/// Enough for `LIMIT` levels in an unoptimized build. The system commits
/// only the pages that are used.
const STACK_BYTES: usize = 512 << 20;

/// Run the command on a stack that fits source nested up to `LIMIT`.
pub(super) fn with_parser_stack<T: Send>(run: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new()
            .name("main".to_owned())
            .stack_size(STACK_BYTES);
        match thread.spawn_scoped(scope, run) {
            Ok(thread) => thread
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            Err(error) => {
                eprintln!("error: could not start the command: {error}");
                std::process::exit(1);
            }
        }
    })
}

/// Check source that is read below `outer` tokens of other files. Return its
/// own deepest nesting. Source that does not lex is left to the parser, which
/// lexes first and reports the error.
pub(super) fn check(text: &str, outer: usize) -> syn::Result<usize> {
    match text.parse::<TokenStream>() {
        Ok(tokens) => depth(tokens, LIMIT.saturating_sub(outer)),
        Err(_) => Ok(0),
    }
}

struct Level {
    tokens: token_stream::IntoIter,
    // Tokens since the last separator. Each could open a nested node, as in
    // `&&&T`, `Box<Box<T>>` or `a = b = c`.
    chain: usize,
    last: Last,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Last {
    Other,
    Braces,
    Hash,
    Attribute,
}

// Lexing and dropping a TokenStream do not recurse, and neither does this.
fn depth(tokens: TokenStream, limit: usize) -> syn::Result<usize> {
    let level = |tokens: TokenStream| Level {
        tokens: tokens.into_iter(),
        chain: 0,
        last: Last::Other,
    };
    let mut current = level(tokens);
    let mut parents: Vec<Level> = Vec::new();
    let mut open = 0;
    let mut deepest = 0;
    loop {
        let Some(token) = current.tokens.next() else {
            open -= current.chain;
            match parents.pop() {
                Some(parent) => current = parent,
                None => return Ok(deepest),
            }
            continue;
        };

        // Items, statements and attributes follow each other without a
        // separator, so a long file must not count as one chain.
        let ended = match (&token, current.last) {
            (TokenTree::Punct(p), _) if matches!(p.as_char(), ',' | ';') => current.chain,
            (TokenTree::Ident(word), Last::Braces) if word == "else" || word == "as" => 0,
            (TokenTree::Punct(p), Last::Braces) if p.as_char() != '#' => 0,
            (_, Last::Braces) => current.chain,
            (_, Last::Attribute) => 1,
            _ => 0,
        };
        current.chain -= ended;
        open -= ended;

        let last = std::mem::replace(&mut current.last, Last::Other);
        match &token {
            TokenTree::Punct(p) if matches!(p.as_char(), ',' | ';') => continue,
            TokenTree::Punct(p)
                if p.as_char() == '#' || (p.as_char() == '!' && last == Last::Hash) =>
            {
                current.last = Last::Hash;
                continue;
            }
            TokenTree::Group(group) if group.delimiter() == Delimiter::Brace => {
                current.last = Last::Braces;
            }
            TokenTree::Group(_) if last == Last::Hash => current.last = Last::Attribute,
            _ => {}
        }

        current.chain += 1;
        open += 1;
        deepest = deepest.max(open);
        if deepest > limit {
            return Err(syn::Error::new(
                token.span(),
                format!("this code nests too deeply; the limit is {LIMIT} levels"),
            ));
        }
        if let TokenTree::Group(group) = token {
            parents.push(std::mem::replace(&mut current, level(group.stream())));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{LIMIT, check};

    #[test]
    fn long_files_are_not_deep() {
        for (part, most) in [
            ("/// A line.\n", 8),
            ("struct A { b: C }\n", 8),
            ("fn f() { if a { b } else { c } }\n", 16),
            ("const A: [u8; 2] = [1, 2];\n", 16),
        ] {
            let text = part.repeat(LIMIT * 2);
            assert!(check(&text, 0).unwrap() <= most, "{part}");
        }
        let arms = format!("fn f() {{ match a {{ {} }} }}", "B => { c } ".repeat(LIMIT));
        assert!(check(&arms, 0).unwrap() < 16);
    }

    #[test]
    fn every_kind_of_nesting_counts() {
        for (open, inner, close) in [
            ("(", "1", ")"),
            ("Box<", "T", ">"),
            ("&", "T", ""),
            ("a = ", "1", ""),
            ("|x| ", "1", ""),
            ("if a { 1 } else ", "{ 1 }", ""),
            ("{ 1 } + ", "1", ""),
            ("mod a { ", "", "}"),
        ] {
            let text = |n: usize| format!("{}{inner}{}", open.repeat(n), close.repeat(n));
            assert!(check(&text(LIMIT / 8), 0).unwrap() >= LIMIT / 8, "{open}");
            assert!(check(&text(LIMIT + 1), 0).is_err(), "{open}");
        }
    }

    #[test]
    fn enclosing_files_use_up_the_limit() {
        assert!(check("((1))", LIMIT - 3).is_ok());
        assert!(check("((1))", LIMIT - 2).is_err());
    }
}
