//! Reuse the sample's edits, test names and complete Cargo output checks.
//! Compiled with rustc, separately from the version-only consumer.
#[allow(dead_code, reason = "only the source harness needs source_cargo_args")]
#[path = "../../../samples/config-dsl/tests/support/edit_debug_contract.rs"]
mod contract;

use contract::Phase;
use std::ffi::OsString;
use std::fs;
use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let (mode, rest) = args.split_first().ok_or("missing mode")?;
    let plan = Path::new("config/plan");
    if mode == "prepare" && rest.is_empty() {
        fs::create_dir(plan)?;
        let base = fs::read_to_string("config/sample/src/lib.rs")?;
        for phase in Phase::ORDERED {
            let dir = plan.join(phase.label());
            fs::create_dir(&dir)?;
            let (grammar, oracle) = phase.inputs(&base);
            fs::write(dir.join("grammar.rs"), grammar)?;
            fs::write(dir.join("oracle.rs"), oracle)?;
            // The caller prepares the lock before the very first test.
            println!("{}\t{}", phase.label(), phase.cargo_args(true).join("\t"));
        }
    } else if mode == "audit" {
        audit(rest)?;
    } else {
        return Err("expected prepare or audit followed by the Cargo exit codes".into());
    }
    Ok(())
}

fn audit(statuses: &[OsString]) -> Result<(), Box<dyn std::error::Error>> {
    if statuses.len() != Phase::ORDERED.len() {
        return Err("missing or extra phase status".into());
    }
    for (phase, status) in Phase::ORDERED.into_iter().zip(statuses) {
        let dir = Path::new(phase.label());
        phase.audit_output(
            Some(status.to_str().ok_or("invalid exit status")?.parse()?),
            &fs::read(dir.join("stdout.bin"))?,
            &fs::read(dir.join("stderr.bin"))?,
        )?;
        println!("{} verified", phase.label());
    }
    Ok(())
}
