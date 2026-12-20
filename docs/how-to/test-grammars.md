# Test a generated grammar

Start with the `calc` arithmetic project from [Build your first parser](../tutorials/quickstart-10-minutes.md).
Run this command from the Adze checkout root.

```sh
cargo run --locked -p adze-cli -- test calc
```

If `adze` is already on your path, `adze test calc` and
`adze test calc/Cargo.toml` select the same project. The CLI runs Cargo
from that directory so the project's Cargo settings apply. Look for the
three starter tests in `tests/parse.rs`. A separate report of zero doc
tests says nothing about the parser.

For the remaining examples, work inside the generated project.

```sh
cd calc
```

If you chose another name, use the library name from your generated
`tests/parse.rs` in the imports below.

## Test what the application receives

Create `tests/limits.rs`. A number can be valid syntax and still be too
large for the application's type. This test checks the largest valid value
and makes sure a conversion error points to the whole operand.

```rust
use adze::document::ParseOutcome;
use adze::errors::ParseErrorReason;
use calc::grammar::{self, Expr};

#[test]
fn operand_bounds() {
    assert_eq!(
        grammar::parse("2147483647").expect("largest i32"),
        Expr::Number(i32::MAX)
    );

    let source = "2 * 2147483648";
    let document = grammar::parse_document(source).expect("valid syntax");
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert!(document.diagnostics().is_empty());

    for result in [grammar::parse(source), document.ast::<Expr>()] {
        let errors = result.expect_err("operand exceeds i32::MAX");
        assert_eq!(errors.len(), 1);
        assert!(matches!(
            errors[0].reason,
            ParseErrorReason::ConversionFailed(_)
        ));
        assert_eq!(errors[0].byte_span(), 4..14);
    }
}
```

```sh
cargo test --test limits
```

Expect one passing test. Change the expected range to `4..13` and rerun it
to see the failing assertion. Restore `4..14` and check that it passes.

## Run a corpus of valid inputs

Keep small, real inputs under `tests/corpus/`. Start with
`tests/corpus/precedence.txt` containing `1 + 2 * 3`. In a POSIX shell
you can create it with these commands.

```sh
mkdir -p tests/corpus
printf '%s\n' '1 + 2 * 3' > tests/corpus/precedence.txt
```

Save the following test as `tests/corpus.rs`. It reads regular `.txt`
files directly inside the directory. An empty selection fails, so a
misspelled extension cannot silently skip the entire corpus.

```rust
use calc::grammar;
use std::{fs, io};

#[test]
fn accepts_corpus() -> io::Result<()> {
    let mut checked = 0;
    for entry in fs::read_dir("tests/corpus")? {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_type()?.is_file() || path.extension().is_none_or(|ext| ext != "txt") {
            continue;
        }

        let source = fs::read_to_string(&path)?;
        if let Err(errors) = grammar::parse(&source) {
            panic!("{}: {errors:?}", path.display());
        }
        checked += 1;
    }
    assert!(checked > 0, "add a .txt input to tests/corpus");
    Ok(())
}
```

```sh
cargo test --test corpus
```

One test checks every selected input. Try replacing the expression with
`1 + @`. The failure names the file. Restore the valid expression and
rerun. Keep intentional failures in their own tests with assertions on
the diagnostic, like `test_bad_input_reports_diagnostics` in the starter.

## Review optional snapshots

An `insta` snapshot records the printed shape of a tree. Keep the value and
error checks above so a formatting change cannot hide a parsing mistake.
If your project does not already have `insta` as a development dependency,
add it. Install the separate review tool once.

```sh
cargo add --dev insta@1
cargo install cargo-insta --locked
```

Create `tests/tree.rs`.

```rust
use calc::grammar;

#[test]
fn tree_shape() {
    let tree = grammar::parse("1 + 2 * 3").expect("valid arithmetic");
    insta::assert_debug_snapshot!(tree);
}
```

Generate a proposed snapshot and review it locally. The first command is
expected to fail the first time and leave a `.snap.new` file in
`tests/snapshots/`.

```sh
INSTA_UPDATE=new cargo test --test tree
```

```sh
cargo insta review
```

In the diff, check that the right child of `Add` is `Mul`. Accept the
snapshot if that is the intended tree. Review the resulting `.snap` file
with your test. Then run all tests without writing updates.

```sh
INSTA_UPDATE=no cargo test --locked
```

## Choose the snapshot policy

| Goal | Command from the project directory |
| --- | --- |
| Run Cargo tests with the project's usual snapshot settings | `adze test .` |
| Review changes individually | `INSTA_UPDATE=new cargo test`, then `cargo insta review` |
| Accept all snapshot changes produced by this run | `adze test --update` |
| Check a locked project in CI without updating snapshots | `INSTA_UPDATE=no cargo test --locked` |

The CLI removes an inherited `INSTA_UPDATE` before a normal test run.
`--update` sets it to `always` for the Cargo child and can overwrite accepted
snapshots without a review prompt. Use Cargo directly when selecting a
policy through the environment. The inline environment syntax here assumes
a POSIX shell.

For more cases, see [document outcomes](../reference/parser-cookbook.md#clean-versus-recovered-documents)
and [diagnostics](../reference/diagnostics-and-recovery.md).
