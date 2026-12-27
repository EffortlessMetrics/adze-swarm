//! Copied into the isolated downstream demo by api_consumer.rs.
use adze::errors::{ParseError, ParseErrorReason};
use adze::{Extract, ParsedNode, ParsedNodeBuilder};
use downstream_demo::{
    grammar::{self, Expr},
    prelude_shadowing_fixture::grammar as shadowed,
};

struct OriginalLeaf;

impl Extract<u8> for OriginalLeaf {
    type LeafFn = ();

    fn extract(node: Option<&ParsedNode>, source: &[u8], _: usize, _: Option<&()>) -> u8 {
        let node = node.expect("expected a leaf");
        std::str::from_utf8(&source[node.start_byte()..node.end_byte()])
            .unwrap()
            .parse()
            .unwrap()
    }
}

struct CheckedLeaf;

impl Extract<u8> for CheckedLeaf {
    type LeafFn = ();

    fn extract(_: Option<&ParsedNode>, _: &[u8], _: usize, _: Option<&()>) -> u8 {
        panic!("a fallible override must bypass infallible extraction")
    }

    fn try_extract(
        node: Option<&ParsedNode>,
        source: &[u8],
        _: usize,
        _: Option<&()>,
    ) -> Result<u8, ParseError> {
        let node = node.expect("expected a leaf");
        let start = node.start_byte();
        let end = node.end_byte();
        std::str::from_utf8(&source[start..end])
            .unwrap()
            .parse()
            .map_err(|e: std::num::ParseIntError| ParseError {
                reason: ParseErrorReason::ConversionFailed(e.to_string()),
                start,
                end,
                expected: Vec::new(),
            })
    }
}

fn leaf<T: Extract<u8>>(input: &str) -> Result<u8, ParseError> {
    let node = ParsedNodeBuilder::new(1, Vec::new(), 4, input.len()).build();
    T::try_extract(Some(&node), input.as_bytes(), 0, None)
}

fn check_error(error: &ParseError, span: std::ops::Range<usize>) {
    assert_eq!(error.byte_span(), span);
    assert!(matches!(
        error.reason,
        ParseErrorReason::ConversionFailed(_)
    ));
}

#[allow(deprecated)]
fn main() {
    // Existing code can still name these accidental implementation helpers
    // after the documentation cleanup. There is no stable metrics API.
    let stats = adze::optimizations::PerfStats::new();
    stats.record_parse(12, 42);
    assert_eq!(
        stats
            .total_bytes_parsed
            .load(std::sync::atomic::Ordering::Relaxed),
        12
    );

    assert_eq!(leaf::<OriginalLeaf>("1 + 42").unwrap(), 42);
    assert_eq!(OriginalLeaf::GRAMMAR_NAME, "unknown");
    assert_eq!(leaf::<CheckedLeaf>("1 + 255").unwrap(), 255);
    check_error(&leaf::<CheckedLeaf>("1 + 256").unwrap_err(), 4..7);

    let source = "1 + 42";
    let expected = Expr::Add(Box::new(Expr::Number(1)), (), Box::new(Expr::Number(42)));
    assert_eq!(grammar::parse(source).unwrap(), expected);
    let document = grammar::parse_document(source).unwrap();
    assert!(document.diagnostics().is_empty());
    assert_eq!(document.ast::<Expr>().unwrap(), expected);
    assert_eq!(document.tree().root().utf8_text().unwrap(), source);
    assert!(
        !grammar::parse_document("1 +")
            .unwrap()
            .diagnostics()
            .is_empty()
    );

    let too_large = "1 + 2147483648";
    let document = grammar::parse_document(too_large).unwrap();
    assert!(document.diagnostics().is_empty());
    for result in [grammar::parse(too_large), document.ast::<Expr>()] {
        let errors = result.unwrap_err();
        assert_eq!(errors.len(), 1);
        check_error(&errors[0], 4..14);
    }
    assert_eq!(shadowed::parse("42").unwrap(), shadowed::Expr::Number(42));
    let errors = shadowed::parse("2147483648").unwrap_err();
    assert_eq!(errors.len(), 1);
    check_error(&errors[0], 0..10);

    println!(
        "downstream demo passed open Extract, checked override, generated AST, document, diagnostics and shadowing"
    );
}
