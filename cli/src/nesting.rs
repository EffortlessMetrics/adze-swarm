//! Refuse Rust source that nests too deeply to parse.
//!
//! `syn` and every walk over its syntax tree use a call frame per level, so
//! nesting without a limit aborts the process instead of returning an error.
use proc_macro2::{Delimiter, Spacing, TokenStream, TokenTree, token_stream};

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
    let limit = LIMIT.saturating_sub(outer);
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    // The parser skips a leading `#!` line unless it is an attribute. Check
    // both readings, since the line can also fail to lex or open a comment
    // that hides the code below it. Keep the line break for the positions.
    let body = text.strip_prefix("#!").map(|rest| {
        rest.find('\n')
            .and_then(|end| rest.get(end..))
            .unwrap_or("")
    });
    [Some(text), body]
        .into_iter()
        .flatten()
        .filter_map(|source| source.parse::<TokenStream>().ok())
        .try_fold(0, |deepest, tokens| Ok(deepest.max(depth(tokens, limit)?)))
}

struct Level {
    tokens: token_stream::IntoIter,
    // Tokens since the last separator. Each could open a nested node, as in
    // `&&&T`, `Box<Box<T>>` or `a = b = c`.
    chain: usize,
    // The chain at each unclosed `<` and closure bar. A comma between type
    // arguments or closure parameters leaves everything before them open.
    marks: Vec<Mark>,
    last: Last,
}

struct Mark {
    chain: usize,
    angle: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Last {
    Other,
    Braces,
    Hash,
    Attribute,
    ArrowStart,
}

// Lexing and dropping a TokenStream do not recurse, and neither does this.
fn depth(tokens: TokenStream, limit: usize) -> syn::Result<usize> {
    let level = |tokens: TokenStream| Level {
        tokens: tokens.into_iter(),
        chain: 0,
        marks: Vec::new(),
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
            (TokenTree::Punct(p), _) if p.as_char() == ',' => {
                let kept = current.marks.last().map_or(0, |mark| mark.chain);
                current.chain.saturating_sub(kept)
            }
            (TokenTree::Punct(p), _) if p.as_char() == ';' => current.chain,
            (TokenTree::Ident(word), Last::Braces) if word == "else" || word == "as" => 0,
            (TokenTree::Punct(p), Last::Braces) if p.as_char() != '#' => 0,
            (_, Last::Braces) => current.chain,
            (_, Last::Attribute) => 1,
            _ => 0,
        };
        current.chain -= ended;
        open -= ended;
        if current.chain == 0 {
            current.marks.clear();
        }

        let last = std::mem::replace(&mut current.last, Last::Other);
        match &token {
            TokenTree::Punct(p) if matches!(p.as_char(), ',' | ';') => continue,
            TokenTree::Punct(p)
                if p.as_char() == '#' || (p.as_char() == '!' && last == Last::Hash) =>
            {
                current.last = Last::Hash;
                continue;
            }
            TokenTree::Punct(p) if matches!(p.as_char(), '<' | '|') => {
                current.marks.push(Mark {
                    chain: current.chain + 1,
                    angle: p.as_char() == '<',
                });
            }
            TokenTree::Punct(p) if p.as_char() == '>' && last != Last::ArrowStart => {
                current.marks.pop_if(|mark| mark.angle);
            }
            // The `>` of `->` and `=>` closes nothing.
            TokenTree::Punct(p)
                if matches!(p.as_char(), '-' | '=') && p.spacing() == Spacing::Joint =>
            {
                current.last = Last::ArrowStart;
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
            ("fn f(a: Map<A, B>, b: C) -> Map<A, B> {}\n", 32),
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
            ("Map<A, B, ", "T", ">"),
            ("Fn(A) -> Map<A, ", "T", ">"),
            ("|a, b, c| ", "1", ""),
            ("|a| b > |a, b| ", "1", ""),
            ("a = ", "1", ""),
            ("|x| ", "1", ""),
            ("if a { 1 } else ", "{ 1 }", ""),
            ("{ 1 } + ", "1", ""),
            ("mod a { ", "", "}"),
        ] {
            let text = |n: usize| format!("{}{inner}{}", open.repeat(n), close.repeat(n));
            assert!(check(&text(LIMIT / 16), 0).unwrap() >= LIMIT / 16, "{open}");
            assert!(check(&text(LIMIT + 1), 0).is_err(), "{open}");
        }
    }

    #[test]
    fn a_first_line_for_the_shell_hides_nothing() {
        let deep = "(".repeat(LIMIT + 1) + &")".repeat(LIMIT + 1);
        for line in [
            "#!/usr/bin/env -S a\\_b",
            "#!/bin/sh",
            "#!/*",
            "#!\"",
            "\u{feff}#!\\",
        ] {
            for end in ["", "//*/", "//\""] {
                let error = check(&format!("{line}\n{deep}{end}"), 0).unwrap_err();
                assert_eq!(error.span().start().line, 2, "{line}");
            }
        }
        assert!(check("#![allow(dead_code)]\nfn f() {}", 0).unwrap() < 16);
        assert_eq!(check("#!", 0).unwrap(), 0);
    }

    #[test]
    fn a_comma_keeps_what_encloses_the_type_arguments() {
        let level = format!("{}Map<A, ", "&".repeat(63));
        let text = |n: usize| format!("{}T{}", level.repeat(n), ">".repeat(n));
        assert!(check(&text(LIMIT / 65 - 1), 0).unwrap() > LIMIT - 200);
        assert!(check(&text(LIMIT / 65 + 1), 0).is_err());
    }

    #[test]
    fn enclosing_files_use_up_the_limit() {
        assert!(check("((1))", LIMIT - 3).is_ok());
        assert!(check("((1))", LIMIT - 2).is_err());
    }
}
