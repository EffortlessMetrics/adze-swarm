//! Read registered Adze specs with the very same allow-policy library that
//! Cargo built for the pinned cargo-allow binary. The top-level command
//! currently reports artifacts and links, without embedded requirements.
use allow_policy::spec_system::{
    GraphCompileInput, compile_spec_graph, parse_requirement_blocks_for_document_at,
};
use std::{env, error::Error, fs, io, path::Path};

fn main() -> Result<(), Box<dyn Error>> {
    let mut input = GraphCompileInput::default();
    let mut args = env::args().skip(1);
    while let Some(id) = args.next() {
        let file = args.next().ok_or("expected the registered spec path")?;
        let path = Path::new(&file);
        let text = fs::read_to_string(path)?;
        let parsed = parse_requirement_blocks_for_document_at(&id, Some(path), &text)
            .map_err(|error| format!("{id} ({file}): {error}"))?;
        input.requirement_graphs.push(parsed);
    }
    if input.requirement_graphs.is_empty() {
        return Err("no registered requirement documents".into());
    }
    let graph = compile_spec_graph(input.clone());
    if !graph.diagnostics.is_empty() {
        return Err(serde_json::to_string_pretty(&graph.diagnostics)?.into());
    }
    let output = serde_json::json!({
        "documents": input.requirement_graphs,
        "graph": graph,
    });
    serde_json::to_writer_pretty(io::stdout().lock(), &output)?;
    Ok(())
}
