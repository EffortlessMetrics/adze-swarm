// This source is embedded in the generated runner and compiled by the
// protocol tests. Only the runtime's compact document JSON enters here.
use serde_json::value::RawValue;
use std::borrow::Cow;
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Borrow complete sections without materializing or dropping a recursive
/// Value. The runtime remains the sole source of document fields and order.
fn projection<'a>(document: &'a str, operation: &str) -> Result<Cow<'a, str>> {
    let fields: BTreeMap<&str, &RawValue> = serde_json::from_str(document)?;
    let (schema, field) = match operation {
        "document-json" => return Ok(Cow::Borrowed(document)),
        "tree-json" => ("adze.tree.v1", "tree"),
        "diagnostics-json" => ("adze.diagnostics.v1", "diagnostics"),
        "ambiguity-json" => ("adze.ambiguity.v1", "ambiguities"),
        other => return Err(format!("unsupported output format: {other}").into()),
    };
    let get = |key: &str| {
        fields
            .get(key)
            .copied()
            .ok_or_else(|| format!("missing document field {key}"))
    };
    // The schema and field are fixed literals. Each borrowed fragment is valid JSON.
    Ok(Cow::Owned(format!(
        r#"{{"schema":"{schema}","document_schema":{},"language":{},"{field}":{}}}"#,
        get("schema")?,
        get("language")?,
        get(field)?,
    )))
}

/// Insert serde_json's default pretty whitespace at structural byte offsets.
/// After validation above, only punctuation outside strings needs inspection.
/// Each insertion specifies an offset, one separator and a count of spaces.
fn padding(bytes: &[u8], mut insert: impl FnMut(usize, u8, usize) -> Result<()>) -> Result<()> {
    let mut tokens = bytes.iter().copied().enumerate().peekable();
    let mut indent = 0;
    while let Some((i, byte)) = tokens.next() {
        match byte {
            b'"' => {
                while let Some((_, byte)) = tokens.next() {
                    match byte {
                        b'"' => break,
                        b'\\' => {
                            tokens.next();
                        }
                        _ => {}
                    }
                }
            }
            b'[' | b'{' if matches!(tokens.peek(), Some((_, b']' | b'}'))) => {
                tokens.next(); // Empty arrays and objects stay on one line.
            }
            b'[' | b'{' => {
                indent += 2;
                insert(i + 1, b'\n', indent)?;
            }
            b']' | b'}' => {
                indent -= 2;
                insert(i, b'\n', indent)?;
            }
            b',' => insert(i + 1, b'\n', indent)?,
            b':' => insert(i + 1, b' ', 0)?,
            _ => {}
        }
    }
    insert(bytes.len(), b'\n', 0) // Exactly one final LF.
}

/// Measure indentation before allocating. Deep trees can have quadratic
/// pretty output. Include the private header and both LFs in the byte limit.
pub(super) fn frame(
    document: &str,
    operation: &str,
    protocol: &str,
    version: u32,
    stdout_limit: usize,
) -> Result<Vec<u8>> {
    let compact = projection(document, operation)?;
    let bytes = compact.as_bytes();
    let mut payload_bytes = bytes.len();
    padding(bytes, |_, _, spaces| {
        payload_bytes = payload_bytes.saturating_add(1 + spaces);
        Ok(())
    })?;
    let mut frame = serde_json::to_vec(&serde_json::json!({
        "protocol": protocol,
        "version": version,
        "operation": operation,
        "terminal": "output",
        "payload_bytes": payload_bytes,
    }))?;
    frame.push(b'\n');
    if payload_bytes > stdout_limit.saturating_sub(frame.len()) {
        let required = payload_bytes.saturating_add(frame.len());
        let advice = match operation {
            "document-json" | "tree-json" => "Try --output diagnostics-json or a smaller input.",
            _ => "Try a smaller input.",
        };
        return Err(format!(
            "{operation} requires {required} bytes. The stdout limit is {stdout_limit} bytes. {advice}"
        )
        .into());
    }
    frame.try_reserve_exact(payload_bytes)?;
    let mut start = 0;
    padding(bytes, |end, separator, spaces| {
        let fragment = bytes
            .get(start..end)
            .ok_or("invalid byte range while formatting document JSON")?;
        frame.extend_from_slice(fragment);
        start = end;
        frame.push(separator);
        frame.resize(frame.len() + spaces, b' ');
        Ok(())
    })?;
    Ok(frame)
}
