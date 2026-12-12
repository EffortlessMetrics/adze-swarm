#![cfg(feature = "with-grammars")]

use ts_bridge::{ParseTableData, extract_language, json_language};

#[test]
fn counts_and_names_match_runtime() {
    let lang = json_language().expect("linked grammar");
    let data = extract_language(&lang).expect("extract failed");
    assert_eq!(data.ts_language_version, lang.version());

    let (symc, stc, tokc, extc, _lstc) = lang.counts();
    // Note: data.symbol_count includes 1 extra for our synthetic EOF sentinel
    assert_eq!(data.symbol_count, symc + 1);
    assert_eq!(data.state_count, stc);
    assert!(tokc > 0);
    assert_eq!(data.token_count + data.external_token_count, tokc);
    assert_eq!(data.external_token_count, extc);

    for (i, sym) in data.symbols.iter().enumerate().take(10) {
        let name = lang.symbol_name(i as u32);
        assert_eq!(sym.name, name, "symbol name mismatch at {i}");
        let meta = lang.symbol_metadata(i as u32);
        assert_eq!(sym.visible, meta.visible, "visible mismatch at {i}");
        assert_eq!(sym.named, meta.named, "named mismatch at {i}");
    }
}

#[test]
fn extract_json_stdout_is_one_parse_table() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_extract-json"))
        .output()
        .expect("run extract-json");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let table: ParseTableData =
        serde_json::from_slice(&output.stdout).expect("complete JSON on stdout");
    let lang = json_language().expect("linked grammar");
    let (symbols, states, ..) = lang.counts();
    assert_eq!(table.symbol_count, symbols + 1);
    assert_eq!(table.state_count, states);
    assert_eq!(
        table.symbols[usize::from(table.start_symbol)].name,
        "document"
    );
    assert!(table.actions.iter().any(|cell| {
        cell.symbol == table.eof_symbol
            && cell
                .actions
                .iter()
                .any(|a| matches!(a, ts_bridge::Action::Accept))
    }));
    assert!(!table.gotos.is_empty());
}
