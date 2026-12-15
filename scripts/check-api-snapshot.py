#!/usr/bin/env python3
"""Run a real pinned rustdoc round-trip against a tiny offline runtime (#1072)."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile


SOURCE = """
pub mod a { pub struct Entry; }
pub mod b { pub struct Entry; }
use a::Entry;
pub struct Token {
    pub position: usize,
    pub name: String,
    secret: u8,
    #[doc(hidden)] pub glue: u16,
}
impl Token {
    pub fn parse(&self, input: &[u8]) -> bool { !input.is_empty() }
    pub fn present(&self, _: Entry) {}
    pub const EMPTY: usize = 0;
    fn local(&self) {}
    pub(crate) fn internal(&self) {}
    #[doc(hidden)] pub fn generated(&self) {}
}
pub struct Tuple(pub u8, u16, pub u32);
pub enum Error { Expected(Token, usize), Missing { at: usize }, #[doc(hidden)] Hidden }
pub trait Extract {
    type Output;
    const LIMIT: usize = 256;
    fn required(&self) -> Self::Output;
    fn entry() -> Entry;
    fn provided() -> u8 { 1 }
    #[doc(hidden)] fn private_glue() -> u8 { 1 }
}
impl Extract for Token {
    type Output = u8;
    fn entry() -> Entry { Entry }
    fn required(&self) -> u8 { self.secret }
}
pub union Slot { pub byte: u8, marker: u16 }
pub struct Generic<T>(pub T);
impl<T: Clone> Generic<T> {
    pub fn cloned(&self) -> T { self.0.clone() }
}
mod hidden { pub struct Target; impl Target { pub fn renamed(&self) {} } }
pub use hidden::Target as Alias;
mod hidden_glob { pub struct Shared; impl Shared { pub fn glob(&self) {} } }
pub use hidden_glob::*;
#[doc(hidden)] pub fn glue() {}
#[cfg(feature = "glr")] pub fn glr_only() {}
""" + "".join(f"pub const PAD_{n}: u32 = {n};\n" for n in range(20))


def verify(xtask: Path, root: Path) -> None:
    runtime = root / "runtime"
    runtime.mkdir()
    (root / "Cargo.toml").write_text('[workspace]\nmembers = ["runtime"]\nresolver = "3"\n')
    (runtime / "Cargo.toml").write_text(
        '[package]\nname = "adze"\nversion = "0.0.1"\nedition = "2024"\n'
        '[lib]\npath = "lib.rs"\n[features]\ndefault = ["pure-rust"]\npure-rust = []\nglr = []\n'
    )
    src = runtime / "lib.rs"
    src.write_text(SOURCE)
    env = dict(os.environ, CARGO_NET_OFFLINE="true", CARGO_TARGET_DIR=str(root / "artifacts"),
               CARGO_BUILD_BUILD_DIR=str(root / "cache"))
    subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=root, env=env, check=True)
    snapshot = root / "snapshot.json"
    command = [xtask, "api-snapshot", "--profile", "default", "--output", snapshot]
    subprocess.run(command, cwd=root, env=env, check=True)
    baseline = snapshot.read_bytes()
    lines = json.loads(baseline)["items"]
    visible = {line.split(" ")[1] for line in lines}
    for member in (
        "Token::position", "Token::name", "Token::parse", "Token::EMPTY",
        "Tuple::0", "Tuple::2", "Slot::byte", "Error::Expected::0", "Error::Expected::1",
        "Error::Missing::at", "Extract::Output", "Extract::LIMIT", "Extract::required",
        "Extract::provided", "Generic::cloned", "Alias", "hidden::Target::renamed",
        "hidden_glob::Shared::glob",
    ):
        if f"adze::{member}" not in visible:
            raise AssertionError(f"missing {member}")
    for forbidden in (
        "secret", "glue", "generated", "private_glue", "Hidden", "local", "internal",
        "Tuple::1", "marker", "Token::required", "glr_only",
    ):
        if any(f"::{forbidden}" in path for path in visible):
            raise AssertionError(f"undocumented or impl-only member {forbidden}")

    glr = root / "glr.json"
    subprocess.run([xtask, "api-snapshot", "--profile", "native-glr", "--output", glr],
                   cwd=root, env=env, check=True)
    changes = set(lines) ^ set(json.loads(glr.read_bytes())["items"])
    if len(changes) != 1 or not next(iter(changes)).startswith("function adze::glr_only "):
        raise AssertionError(f"unexpected feature-only changes: {changes}")

    def compare(source: str, change: str | None, replacement: str | None = None) -> None:
        src.write_text(source)
        result = subprocess.run([*command, "--check"], cwd=root, env=env,
                                capture_output=True, text=True)
        if snapshot.read_bytes() != baseline:
            raise AssertionError("--check rewrote the baseline")
        if not change:
            result.check_returncode()
        elif (result.returncode != 1 or f"- {change} " not in result.stderr
              or f"+ {replacement or change} " not in result.stderr):
            raise AssertionError(f"expected removal and addition of {change}\n{result.stderr}")

    compare(SOURCE.replace("secret: u8", "another: u64, secret: u8"), None)
    for before, after, change in (
        ("position: usize", "position: u64", "struct_field adze::Token::position"),
        ("input: &[u8]", "input: &[u16]", "function adze::Token::parse"),
        ("provided() -> u8", "provided() -> u32", "function adze::Extract::provided"),
        ("Expected(Token, usize)", "Expected(Token, u16)", "struct_field adze::Error::Expected::1"),
        ("impl<T: Clone>", "impl<T: Copy>", "function adze::Generic::cloned"),
    ):
        compare(SOURCE.replace(before, after), change)
    compare(SOURCE.replace("as Alias", "as Renamed"), "reexport adze::Alias", "reexport adze::Renamed")
    changed_import = SOURCE.replace("use a::Entry;", "use b::Entry;")
    for path in ("Token::present", "Extract::entry"):
        compare(changed_import, f"function adze::{path}")
    alias = (SOURCE.replace("use a::Entry;", "use a::Entry as Local;")
             .replace("_: Entry", "_: Local").replace("-> Entry", "-> Local")
             .replace("{ Entry }", "{ Local }"))
    compare(alias, None)
    compare(SOURCE, None)
    print("Members, visibility, features, private edit, re-export, five signatures, import identity and restoration passed.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("xtask", type=Path, help="path to a locally built xtask executable")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="adze-api-") as directory:
        verify(args.xtask.resolve(strict=True), Path(directory))
