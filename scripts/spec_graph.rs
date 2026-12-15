//! Use cargo-allow's own parser, compiler and promotion validator.
//! Input is a pair of maps keyed by repository-relative source path. The
//! caller supplies the spec IDs from Adze's registry instead of YAML headers.
use allow_policy::spec_system::{
    GraphCompileInput, compile_spec_graph, parse_implementation_slice_at,
    parse_requirement_blocks_for_document_at, validate_runtime_promotion,
};
use serde_json::json;
use std::{collections::BTreeMap, error::Error, io, path::Path};

type Specs = BTreeMap<String, (String, String)>;
type Slices = BTreeMap<String, String>;

fn main() -> Result<(), Box<dyn Error>> {
    let (specs, files): (Specs, Slices) = serde_json::from_reader(io::stdin().lock())?;
    let mut requirements = Vec::new();
    let mut slices = BTreeMap::new();
    let mut findings = Vec::new();

    for (path, (id, text)) in specs {
        match parse_requirement_blocks_for_document_at(&id, Some(Path::new(&path)), &text) {
            Ok(doc) => requirements.push(doc),
            Err(error) => findings.push(json!({
                "code": "invalid_requirement_block", "subject": path, "message": error.to_string()
            })),
        }
    }
    for (path, text) in files {
        match parse_implementation_slice_at(Some(Path::new(&path)), &text) {
            Ok(slice) => {
                // This validator takes one document. A slice can reference
                // several. The complete graph below checks all references,
                // including deltas that resolve to no document.
                for doc in &requirements {
                    let mut local = slice.clone();
                    local.requirement_delta.retain(|delta| {
                        doc.requirements
                            .iter()
                            .any(|r| r.id == delta.requirement_id)
                    });
                    if !local.requirement_delta.is_empty() {
                        for finding in validate_runtime_promotion(doc, &local) {
                            findings.push(json!({
                                "code": finding.code, "subject": path, "message": finding.message
                            }));
                        }
                    }
                }
                slices.insert(path, slice);
            }
            Err(error) => findings.push(json!({
                "code": "invalid_slice", "subject": path, "message": error.to_string()
            })),
        }
    }
    let graph = compile_spec_graph(GraphCompileInput {
        requirement_graphs: requirements.clone(),
        implementation_slices: slices.values().cloned().collect(),
        ..GraphCompileInput::default()
    });
    serde_json::to_writer(
        io::stdout().lock(),
        &json!({
            "cargo_allow_revision": env!("ADZE_CARGO_ALLOW_REVISION"),
            "graph": graph, "documents": requirements, "slices": slices, "findings": findings
        }),
    )?;
    Ok(())
}
