//! Parse one file so that Callgrind can count the instructions.
//!
//! Usage: `adze-instruction-counts LANGUAGE FILE`

include!(concat!(env!("OUT_DIR"), "/grammars.rs"));

/// The allocator of the C library changes with the system, and with it the count.
#[global_allocator]
static ALLOCATOR: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

/// How often the source is repeated, so that the parse outweighs its setup.
const COPIES: usize = 16;

/// Callgrind counts while this function runs, and finds it by its name.
#[unsafe(no_mangle)]
#[inline(never)]
fn adze_counted_parse(parse: &mut dyn FnMut()) {
    parse();
}

macro_rules! count {
    ($language:ident, $source:expr) => {{
        let source: &str = $source;
        // The first parse decodes the tables. Keep that out of the count.
        $language::parse_document("").ok();
        let mut document = None;
        adze_counted_parse(&mut || document = Some($language::parse_document(source)));
        match document {
            Some(Ok(document)) => {
                // A fast wrong answer must not pass.
                let root = document.tree().root();
                assert!(
                    document.diagnostics().is_empty(),
                    "the source has errors: {:?}",
                    document.diagnostics().first()
                );
                assert!(
                    root.byte_range().end >= source.trim_end().len() && root.child_count() > 0,
                    "the tree ends at byte {} of {}",
                    root.byte_range().end,
                    source.len()
                );
            }
            Some(Err(error)) => panic!("no document: {error:?}"),
            None => unreachable!("the closure always runs"),
        }
    }};
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let (Some(language), Some(file)) = (arguments.next(), arguments.next()) else {
        panic!("usage: adze-instruction-counts LANGUAGE FILE");
    };
    let text = std::fs::read_to_string(&file)
        .unwrap_or_else(|error| panic!("cannot read {file}: {error}"));
    let source = if language == "json" {
        format!("[{}]\n", vec![text.trim_end(); COPIES].join(",\n"))
    } else {
        text.repeat(COPIES)
    };
    match language.as_str() {
        "css" => count!(css, &source),
        "json" => count!(json, &source),
        "lua" => count!(lua, &source),
        "java" => count!(java, &source),
        "python" => count!(python, &source),
        _ => panic!("no {language} grammar in this build"),
    }
}
