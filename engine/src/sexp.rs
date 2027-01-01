//! Trees as text: `ts_subtree_string` and `ts_subtree_print_dot_graph`.

use crate::abi::*;
use crate::language::Lang;
use crate::language_api::{field_name, symbol_name};
use crate::subtree::{Subtree, flag};
use std::ffi::{CStr, c_char, c_int};
use std::io::Write as _;

/// A name from the tables, as `printf` shows it.
fn name_bytes<'a>(name: *const c_char) -> &'a [u8] {
    if name.is_null() {
        return b"(null)";
    }
    // SAFETY: the names of a language end with a zero and live as long as it
    // does, see `Lang`.
    unsafe { CStr::from_ptr(name) }.to_bytes()
}

/// `ts_subtree__write_char_to_string`.
fn write_char(out: &mut Vec<u8>, character: i32) {
    match character {
        -1 => out.extend_from_slice(b"INVALID"),
        0 => out.extend_from_slice(b"'\\0'"),
        10 => out.extend_from_slice(b"'\\n'"),
        9 => out.extend_from_slice(b"'\\t'"),
        13 => out.extend_from_slice(b"'\\r'"),
        32..127 => out.extend_from_slice(&[b'\'', character as u8, b'\'']),
        _ => out.extend_from_slice(character.to_string().as_bytes()),
    }
}

/// A child as its parent sees it.
#[derive(Clone, Copy)]
struct Seen<'a> {
    subtree: Subtree,
    alias: TSSymbol,
    alias_is_named: bool,
    /// The name of the field, if it has one.
    field: Option<&'a [u8]>,
}

/// `WriteToStringFrame`, for a node with children.
struct Frame<'a> {
    children: std::slice::Iter<'a, Subtree>,
    structural_child_index: u32,
    /// The field of a hidden node goes to its children.
    field: Option<&'a [u8]>,
    production_id: u16,
    is_visible: bool,
}

/// `ts_subtree_string`, without the zero at the end.
#[must_use]
pub(crate) fn subtree_string(
    root: Subtree,
    alias: TSSymbol,
    alias_is_named: bool,
    language: Lang,
    include_all: bool,
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut stack: Vec<Frame<'_>> = Vec::new();
    let root = Seen {
        subtree: root,
        alias,
        alias_is_named,
        // A quirk of C: it shows at the children of a root that does not show.
        field: Some(b"__ROOT__"),
    };
    let is_visible = write_start(&mut out, root, language, include_all, true);
    push_frame(&mut stack, &mut out, root, is_visible);
    while let Some(frame) = stack.last_mut() {
        let Some(&child) = frame.children.next() else {
            if frame.is_visible {
                out.push(b')');
            }
            stack.pop();
            continue;
        };
        let mut seen = Seen {
            subtree: child,
            alias: 0,
            alias_is_named: false,
            field: None,
        };
        if !child.is_extra() {
            let index = frame.structural_child_index;
            seen.alias = language.alias_at(frame.production_id, index);
            seen.alias_is_named = seen.alias != 0 && language.symbol_metadata(seen.alias).named;
            let own = (language.field_map(frame.production_id).iter())
                .find(|entry| !entry.inherited && u32::from(entry.child_index) == index);
            seen.field = match own {
                Some(entry) => Some(name_bytes(field_name(language, entry.field_id))),
                None if frame.is_visible => None,
                None => frame.field,
            };
            frame.structural_child_index += 1;
        }
        let is_visible = write_start(&mut out, seen, language, include_all, false);
        push_frame(&mut stack, &mut out, seen, is_visible);
    }
    out
}

fn push_frame<'a>(stack: &mut Vec<Frame<'a>>, out: &mut Vec<u8>, node: Seen<'a>, is_visible: bool) {
    if node.subtree.child_count() > 0 {
        stack.push(Frame {
            children: node.subtree.children().iter(),
            structural_child_index: 0,
            field: node.field,
            production_id: node.subtree.production_id(),
            is_visible,
        });
    } else if is_visible {
        out.push(b')');
    }
}

/// Write what comes before the children. Returns whether the node shows.
fn write_start(
    out: &mut Vec<u8>,
    node: Seen<'_>,
    language: Lang,
    include_all: bool,
    is_root: bool,
) -> bool {
    let subtree = node.subtree;
    let flags = subtree.flags();
    let is_named = flags & flag::NAMED != 0;
    let is_missing = flags & flag::MISSING != 0;
    let is_visible = include_all
        || is_missing
        || if node.alias != 0 {
            node.alias_is_named
        } else {
            is_named && flags & flag::VISIBLE != 0
        };
    if !is_visible && !is_root {
        return false;
    }
    let symbol = if node.alias != 0 {
        node.alias
    } else {
        subtree.symbol()
    };
    let name = name_bytes(symbol_name(language, symbol));
    if !is_visible {
        // A root that does not show still has a name. As in C, nothing closes
        // the one of a root with children.
        let (before, after): (&[u8], &[u8]) = if subtree.child_count() > 0 {
            (b"(", b"")
        } else if is_named {
            (b"(", b")")
        } else {
            (b"(\"", b"\")")
        };
        for part in [before, name, after] {
            out.extend_from_slice(part);
        }
        return false;
    }
    if !is_root {
        out.push(b' ');
        if let Some(field) = node.field {
            out.extend_from_slice(field);
            out.extend_from_slice(b": ");
        }
    }
    if subtree.is_error() && subtree.child_count() == 0 && subtree.size().bytes > 0 {
        out.extend_from_slice(b"(UNEXPECTED ");
        write_char(out, lookahead_char(subtree));
    } else if is_missing {
        out.extend_from_slice(b"(MISSING ");
        let quote: &[u8] = if node.alias_is_named || is_named {
            b""
        } else {
            b"\""
        };
        for part in [quote, name, quote] {
            out.extend_from_slice(part);
        }
    } else {
        out.push(b'(');
        out.extend_from_slice(name);
    }
    true
}

/// The character of an error without children, which is never inline.
fn lookahead_char(subtree: Subtree) -> i32 {
    // SAFETY: `Subtree::new_error` made the node. If an error node with no
    // children at all got here, the number is a zero of another part.
    unsafe { subtree.header().detail.lookahead_char }
}

/// `ts_language_write_symbol_as_dot_string`.
pub(crate) fn write_symbol_as_dot_string(out: &mut Vec<u8>, language: Lang, symbol: TSSymbol) {
    for &byte in name_bytes(symbol_name(language, symbol)) {
        match byte {
            b'"' | b'\\' => out.extend_from_slice(&[b'\\', byte]),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\t' => out.extend_from_slice(b"\\t"),
            _ => out.push(byte),
        }
    }
}

/// A file that the caller of a C function opened and will close.
pub(crate) struct BorrowedFile(pub(crate) Fd);

impl std::io::Write for BorrowedFile {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        #[cfg(unix)]
        unsafe extern "C" {
            fn write(file: c_int, bytes: *const u8, count: usize) -> isize;
        }
        #[cfg(windows)]
        unsafe extern "C" {
            #[link_name = "_write"]
            fn write(file: c_int, bytes: *const u8, count: u32) -> c_int;
        }
        // One write has to fit into all types of the count.
        let count = bytes.len().min(1 << 20);
        #[cfg(any(unix, windows))]
        {
            // SAFETY: there are so many bytes. A file that is not open gives
            // an error.
            let written = unsafe { write(self.0, bytes.as_ptr(), count as _) };
            usize::try_from(written).map_err(|_| std::io::Error::last_os_error())
        }
        #[cfg(not(any(unix, windows)))]
        {
            // As in C, there is no file to write to.
            Ok(count)
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// `ts_subtree_print_dot_graph`. As in C, an error while writing is lost.
pub(crate) fn print_dot_graph(root: &Subtree, language: Lang, file: Fd) {
    let mut file = BorrowedFile(file);
    _ = write_dot_graph(root, language, &mut file);
}

fn write_dot_graph(root: &Subtree, language: Lang, file: &mut BorrowedFile) -> std::io::Result<()> {
    /// A node whose children are being written.
    struct Open<'a> {
        place: &'a Subtree,
        child_index: usize,
        /// The entry for the next child in the table of aliases, or zero.
        alias_index: u32,
        child_start: u32,
    }
    let mut out = b"digraph tree {\nedge [arrowhead=none]\n".to_vec();
    write_dot_node(&mut out, root, 0, 0, language);
    let open = |place, child_start| Open {
        place,
        child_index: 0,
        alias_index: 0,
        child_start,
    };
    let mut stack = vec![open(root, 0)];
    while let Some(node) = stack.last_mut() {
        if out.len() >= 1 << 16 {
            file.write_all(&out)?;
            out.clear();
        }
        let Some(child) = node.place.children().get(node.child_index) else {
            stack.pop();
            // The edge comes behind all that is below the child.
            if let Some(parent) = stack.last_mut()
                && let Some(child) = parent.place.children().get(parent.child_index)
            {
                let (from, to, index) = (parent.place, child, parent.child_index);
                writeln!(out, "tree_{from:p} -> tree_{to:p} [tooltip={index}]")?;
                parent.child_start = (parent.child_start).wrapping_add(child.total_bytes());
                parent.child_index += 1;
            }
            continue;
        };
        let mut alias = 0;
        if !child.is_extra() {
            alias = language.alias_at(node.place.production_id(), node.alias_index);
            node.alias_index += 1;
        }
        let start = node.child_start;
        write_dot_node(&mut out, child, start, alias, language);
        stack.push(open(child, start));
    }
    out.extend_from_slice(b"}\n");
    file.write_all(&out)
}

fn write_dot_node(out: &mut Vec<u8>, place: &Subtree, start: u32, alias: TSSymbol, language: Lang) {
    let tree = *place;
    let symbol = if alias != 0 { alias } else { tree.symbol() };
    _ = write!(out, "tree_{place:p} [label=\"");
    write_symbol_as_dot_string(out, language, symbol);
    out.push(b'"');
    for (is_so, text) in [
        (tree.child_count() == 0, ", shape=plaintext"),
        (tree.is_extra(), ", fontcolor=gray"),
        (tree.has_changes(), ", color=green, penwidth=2"),
    ] {
        if is_so {
            out.extend_from_slice(text.as_bytes());
        }
    }
    _ = write!(
        out,
        ", tooltip=\"range: {start} - {}\nstate: {}\nerror-cost: {}\nhas-changes: {}\n\
         depends-on-column: {}\ndescendant-count: {}\nrepeat-depth: {}\nlookahead-bytes: {}",
        start.wrapping_add(tree.total_bytes()),
        tree.parse_state(),
        tree.error_cost(),
        u8::from(tree.has_changes()),
        u8::from(tree.depends_on_column()),
        tree.visible_descendant_count(),
        tree.repeat_depth(),
        tree.lookahead_bytes(),
    );
    if tree.is_error() && tree.child_count() == 0 {
        let character = lookahead_char(tree);
        if character != 0 {
            out.extend_from_slice(b"\ncharacter: '");
            out.extend_from_slice(&[character as u8, b'\'']);
        }
    }
    out.extend_from_slice(b"\"]\n");
}
