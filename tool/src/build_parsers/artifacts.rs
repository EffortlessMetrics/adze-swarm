//! Generated parser artifact materialization.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::Value;

use super::BuildParserOptions;

pub(crate) struct GrammarArtifacts {
    pub(crate) dir: PathBuf,
    _tempdir: Option<tempfile::TempDir>,
}

impl GrammarArtifacts {
    pub(crate) fn create(
        grammar_name: &str,
        grammar: &Value,
        grammar_c: &str,
        options: &BuildParserOptions,
    ) -> Result<Self> {
        let (dir, _tempdir) = if options.emit_artifacts {
            let grammar_dir =
                PathBuf::from(&options.out_dir).join(format!("grammar_{grammar_name}"));
            // The Rust generator and authored scanners share this directory.
            // Materialize only our owned files; never clear other producers.
            std::fs::create_dir_all(&grammar_dir)
                .with_context(|| format!("creating {}", grammar_dir.display()))?;
            (grammar_dir, None)
        } else {
            let tempfile = tempfile::Builder::new()
                .prefix("grammar")
                .tempdir()
                .context("creating temporary C parser directory")?;
            (tempfile.path().into(), Some(tempfile))
        };

        write_artifact(&dir.join("parser.c"), grammar_c.as_bytes())?;
        let json = serde_json::to_vec_pretty(grammar).context("encoding grammar artifact")?;
        write_artifact(&dir.join(format!("{grammar_name}.json")), &json)?;
        let header_dir = dir.join("tree_sitter");
        std::fs::create_dir_all(&header_dir)
            .with_context(|| format!("creating {}", header_dir.display()))?;
        write_artifact(
            &header_dir.join("parser.h"),
            tree_sitter::PARSER_HEADER.as_bytes(),
        )?;

        Ok(Self { dir, _tempdir })
    }
}

pub(crate) fn dump_path(options: &BuildParserOptions) -> PathBuf {
    PathBuf::from(&options.out_dir).join("last_grammar.json")
}

fn write_artifact(path: &Path, contents: &[u8]) -> Result<()> {
    std::fs::write(path, contents).with_context(|| format!("writing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn required_artifact_errors_keep_the_destination_and_io_error() {
        for path in [
            &["parser.c"][..],
            &["fixture.json"],
            &["tree_sitter", "parser.h"],
        ] {
            let root = tempfile::tempdir().unwrap();
            let mut blocked = root.path().join("grammar_fixture");
            blocked.extend(path);
            std::fs::create_dir_all(&blocked).unwrap();
            let sentinel = blocked.join("retain");
            std::fs::write(&sentinel, "other owner").unwrap();
            let options = BuildParserOptions {
                out_dir: root.path().display().to_string(),
                emit_artifacts: true,
                use_pure_rust: false,
            };
            let error =
                GrammarArtifacts::create("fixture", &serde_json::json!({}), "int x;", &options)
                    .err()
                    .expect("a directory cannot serve as a generated file");
            assert!(error.downcast_ref::<std::io::Error>().is_some());
            assert!(format!("{error:#}").contains(&blocked.display().to_string()));
            assert_eq!(std::fs::read_to_string(&sentinel).unwrap(), "other owner");
        }
    }

    #[test]
    fn test_c_artifacts_preserve_other_owners_and_refresh_idempotently() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("grammar_fixture");
        std::fs::create_dir_all(dir.join("tree_sitter")).unwrap();
        let retained = [
            ("parser_fixture.rs", "independent Rust parser"),
            ("grammar.ir.json", "independent Rust IR"),
            ("NODE_TYPES.json", "independent node types"),
            ("fixture.parsetable", "independent serialized table"),
            ("scanner.c", "independent scanner source"),
            ("tree_sitter/custom.h", "independent scanner header"),
        ];
        for (name, bytes) in retained {
            std::fs::write(dir.join(name), bytes).unwrap();
        }
        let options = BuildParserOptions {
            out_dir: root.path().display().to_string(),
            emit_artifacts: true,
            use_pure_rust: false,
        };
        for c_source in ["first generated C", "updated generated C"] {
            let grammar = serde_json::json!({"name":"fixture", "source":c_source});
            let artifacts =
                GrammarArtifacts::create("fixture", &grammar, c_source, &options).unwrap();
            assert_eq!(artifacts.dir, dir);
            for (name, bytes) in retained {
                assert_eq!(
                    std::fs::read_to_string(dir.join(name)).unwrap(),
                    bytes,
                    "{name}"
                );
            }
            assert_eq!(
                std::fs::read_to_string(dir.join("parser.c")).unwrap(),
                c_source
            );
            let emitted: Value =
                serde_json::from_str(&std::fs::read_to_string(dir.join("fixture.json")).unwrap())
                    .unwrap();
            assert_eq!(emitted, grammar);
            assert_eq!(
                std::fs::read(dir.join("tree_sitter/parser.h")).unwrap(),
                tree_sitter::PARSER_HEADER.as_bytes()
            );
        }
    }
}
