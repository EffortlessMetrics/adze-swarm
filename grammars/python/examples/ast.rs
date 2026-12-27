//! Print Python files in the layout of CPython's `ast` module.
//!
//! ```bash
//! cargo run -p adze-python --example ast -- FILE
//! ```
//!
//! `--batch` separates the trees with NUL bytes for `tests/cpython_ast.py`.

#[path = "../tests/support/ast.rs"]
mod ast;

fn tree(path: &str) -> Result<String, String> {
    let source = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let module = adze_python::grammar::parse(&source).map_err(|errors| {
        errors.first().map_or("no diagnostic".into(), |error| {
            let line = source[..error.start.min(source.len())]
                .matches('\n')
                .count()
                + 1;
            format!("line {line}: {error}")
        })
    })?;
    Ok(ast::render(&source, &module))
}

fn main() -> std::process::ExitCode {
    let mut paths: Vec<_> = std::env::args().skip(1).collect();
    if paths.first().is_some_and(|first| first == "--batch") {
        paths.remove(0);
        let trees: Vec<_> = paths
            .iter()
            .map(|path| tree(path).unwrap_or_else(|error| format!("error: {error}")))
            .collect();
        print!("{}", trees.join("\0"));
        return std::process::ExitCode::SUCCESS;
    }
    for path in &paths {
        match tree(path) {
            Ok(tree) => println!("{tree}"),
            Err(error) => {
                eprintln!("{path}: {error}");
                return std::process::ExitCode::FAILURE;
            }
        }
    }
    std::process::ExitCode::SUCCESS
}
