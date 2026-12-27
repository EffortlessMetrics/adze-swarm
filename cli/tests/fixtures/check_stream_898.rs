//! Downstream comparison for the native CLI projection test.
use adze::__private::EngineDispatch;
use adze::__private::engine_observation::{Event, observe};
use adze::document::ParseOutcome;
use parsejsonrecovery::stream::{
    CALLS,
    grammar::{self, Expr},
};
use std::sync::atomic::Ordering::SeqCst;

// Observe a single downstream call. A previous successful parse must
// not supply evidence for the next input or hide an LR retry.
fn streaming<R>(parse: impl FnOnce() -> R) -> R {
    let (result, events) = observe(parse);
    assert_eq!(
        events,
        [
            Event::Selected(EngineDispatch::StreamingGlr),
            Event::StreamingInput
        ]
    );
    result
}

fn main() {
    for input in std::env::args_os().skip(1).map(std::path::PathBuf::from) {
        let text = std::fs::read_to_string(&input).unwrap();
        CALLS.store(0, SeqCst);
        let doc = streaming(|| grammar::parse_document(&text)).unwrap();
        assert_eq!(CALLS.load(SeqCst), 0);
        std::fs::write(input.with_extension("direct.json"), doc.to_json_string()).unwrap();

        let conversions = match text.as_str() {
            "7 + 2" => 2,
            "2147483648" => 1,
            _ => 0,
        };
        let direct = streaming(|| grammar::parse(&text));
        assert_eq!(CALLS.swap(0, SeqCst), conversions);
        let root = doc.tree().root_id();
        let from_doc = doc.ast::<Expr>();
        assert_eq!(CALLS.swap(0, SeqCst), conversions);
        let from_root = doc.ast_from_node::<Expr>(root);
        assert_eq!(CALLS.swap(0, SeqCst), conversions);
        match text.as_str() {
            "7 + 2" => {
                let value = Expr::Binary(
                    Box::new(Expr::Number(7)),
                    "+".into(),
                    Box::new(Expr::Number(2)),
                );
                assert_eq!(direct.unwrap(), value);
                assert_eq!(from_doc.unwrap(), value);
                assert_eq!(from_root.unwrap().into_value(), value);
            }
            "2147483648" => {
                assert_eq!(doc.outcome(), ParseOutcome::Complete);
                assert!(doc.diagnostics().is_empty());
                for errors in [
                    direct.unwrap_err(),
                    from_doc.unwrap_err(),
                    from_root.unwrap_err(),
                ] {
                    assert_eq!(errors.len(), 1);
                    assert_eq!(errors[0].byte_span(), 0..text.len());
                }
            }
            _ => {
                assert_eq!(doc.diagnostics().len(), 1);
                for errors in [
                    direct.unwrap_err(),
                    from_doc.unwrap_err(),
                    from_root.unwrap_err(),
                ] {
                    assert_eq!(errors.len(), 1);
                    assert_eq!(errors[0].byte_span(), doc.diagnostics()[0].byte_span());
                    assert_eq!(errors[0].expected, ["number"]);
                }
            }
        }
    }
}
