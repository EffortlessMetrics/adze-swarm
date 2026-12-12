use std::io::Write;

fn main() -> anyhow::Result<()> {
    let data = ts_bridge::extract_language(&ts_bridge::json_language()?)?;
    let mut out = std::io::stdout().lock();
    serde_json::to_writer_pretty(&mut out, &data)?;
    out.write_all(b"\n")?;
    Ok(())
}
