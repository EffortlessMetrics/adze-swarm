#![no_main]

use adze::external_scanner::adapter::TSLexerAdapter;
use adze::external_scanner::{ExternalScanner, ExternalScannerRuntime, StringScanner};
use libfuzzer_sys::fuzz_target;
use std::collections::HashSet;

fuzz_target!(|data: &[u8]| {
    let Some((&mask, input)) = data.split_first() else {
        return;
    };
    if input.len() > 10_000 {
        return;
    }

    // Compare a continuous scan to the runtime restoring state into a
    // fresh scanner before every token. Vary the enabled symbols by index.
    let valid = [mask & 1 != 0, mask & 2 != 0, mask & 4 != 0];
    let ids = [11, 23, 37];
    let enabled: HashSet<_> = ids
        .into_iter()
        .zip(valid)
        .filter_map(|(id, ok)| ok.then_some(id))
        .collect();
    let mut runtime = ExternalScannerRuntime::new(ids.to_vec());
    let mut continuous = StringScanner::new();
    let mut remaining = input;
    while !remaining.is_empty() {
        let lexer = || {
            TSLexerAdapter::new(
                remaining,
                0,
                &[0],
                std::iter::once(0..remaining.len()).collect(),
            )
        };
        let expected = continuous
            .scan(&mut lexer(), &valid)
            .map(|result| (result.symbol, result.length));
        let actual = runtime.scan(&mut StringScanner::new(), &mut lexer(), &enabled);
        assert_eq!(actual, expected);
        let Some((index, length)) = actual else { break };
        assert!(valid[usize::from(index)]);
        assert!((1..=remaining.len()).contains(&length));
        remaining = &remaining[length..];
    }
});
