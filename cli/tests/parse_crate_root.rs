//! `adze parse src/lib.rs` for a crate whose modules refer to each other.

use assert_cmd::cargo::cargo_bin_cmd;
use predicates::prelude::*;
use std::fs;
use std::path::Path;

const HELPERS: &str = "
pub fn count(text: &str) -> Result<u8, std::num::ParseIntError> {
    text.parse()
}
pub fn total(series: &crate::grammar::Series) -> u32 {
    series.numbers.iter().map(|n| u32::from(*n)).sum()
}
";

fn library(visibility: &str) -> String {
    format!(
        r#"//! A parser crate.
mod values;
pub use values::total;

#[adze::grammar("series")]
{visibility} mod grammar {{
    use crate::values::count;

    #[adze::language]
    pub struct Series {{
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        #[adze::leaf(pattern = "[0-9]+", try_transform = |s| count(s))]
        pub numbers: Vec<u8>,
    }}
}}
"#
    )
}

fn parse(source: &Path, input: &Path) -> assert_cmd::assert::Assert {
    cargo_bin_cmd!("adze")
        .arg("parse")
        .arg(source)
        .arg(input)
        .assert()
}

#[test]
fn test_parse_accepts_a_crate_root_with_crate_paths() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("src");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("values.rs"), HELPERS).unwrap();
    let root = source.join("lib.rs");
    let input = temp.path().join("input.txt");
    fs::write(&input, "9,0,42").unwrap();

    fs::write(&root, library("pub")).unwrap();
    parse(&root, &input)
        .success()
        .stdout(predicate::str::contains("Series"))
        .stdout(predicate::str::contains("[4..6]"));

    // Another crate cannot reach a private grammar module. The message says
    // how the temporary crate differs from the author's.
    fs::write(&root, library("pub(crate)")).unwrap();
    parse(&root, &input)
        .failure()
        .stderr(predicate::str::contains("unresolved import"))
        .stderr(predicate::str::contains(
            "compiles this file as its own crate",
        ));
}
