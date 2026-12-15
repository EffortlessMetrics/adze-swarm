//! Journal starter Cargo requests and reconcile the resulting observations.
//! A bounded capture is not proof of immutable process or filesystem custody.

use std::ffi::{OsStr, OsString};
#[cfg(test)]
use std::fs;
use std::path::Path;
#[cfg(test)]
use std::process::Command;

#[cfg(windows)]
use anyhow::bail;
use anyhow::{Context, Result};

use super::CapturedCommand;
use super::starter_inputs::StarterInputs;
use crate::local_release_command::{
    CapturePolicy, CommandJournal, EnvironmentChange, JournalLimits, JournalSlice,
    RecordedObservation, ReleaseCommand,
};

pub(crate) const PLAN: [(&str, &[&str]); 3] = [
    ("starter-cargo-test", &["test"]),
    (
        "starter-parse-valid",
        &["run", "--example", "parse", "--", "1 + 2 * 3"],
    ),
    (
        "starter-parse-invalid",
        &["run", "--example", "parse", "--", "1 + @"],
    ),
];

fn limits() -> JournalLimits {
    JournalLimits {
        commands: PLAN.len() as u32,
        request_bytes: 64 * 1024,
        completion_bytes: 64 * 1024,
    }
}

fn policy() -> CapturePolicy {
    CapturePolicy {
        stdout_bytes: 4 * 1024 * 1024,
        stderr_bytes: crate::local_release_capture::stderr_limit(4 * 1024 * 1024),
        total_millis: 600_000,
        drain_millis: 5_000,
        cleanup_millis: 5_000,
    }
}

pub(super) fn run(
    inputs: &mut StarterInputs,
    cargo: &OsStr,
    cargo_home: &Path,
    target: &Path,
    prior_journals: &[JournalSlice<'_>],
) -> Result<Vec<CapturedCommand>> {
    let before = inputs.observe(None, "not_started");
    if inputs.changed || before.is_err() {
        let reason = if inputs.changed {
            "starter inputs changed before the first command"
        } else {
            "starter input preflight unavailable"
        };
        let all = PLAN.map(|(name, _)| name);
        let recorded = with_evidence(before, inputs.stopped(reason, &all));
        return with_evidence(
            Err(anyhow::anyhow!("{reason}; no starter command started")),
            recorded,
        );
    }
    let result = run_commands(inputs, cargo, cargo_home, target, prior_journals);
    let verified = inputs.verify(result.is_ok());
    with_evidence(result, verified)
}

fn with_evidence<T>(result: Result<T>, evidence: Result<()>) -> Result<T> {
    match (result, evidence) {
        (Ok(value), Ok(())) => Ok(value),
        (Err(error), Ok(())) | (Ok(_), Err(error)) => Err(error),
        (Err(original), Err(secondary)) => Err(original.context(format!(
            "also failed to retain/verify starter inputs: {secondary:#}"
        ))),
    }
}

fn run_commands(
    inputs: &mut StarterInputs,
    cargo: &OsStr,
    cargo_home: &Path,
    target: &Path,
    prior_journals: &[JournalSlice<'_>],
) -> Result<Vec<CapturedCommand>> {
    let mut journal = CommandJournal::create(&inputs.root, inputs.source.clone(), limits())?;
    let env = [("CARGO_HOME", cargo_home), ("CARGO_TARGET_DIR", target)].map(|(name, value)| {
        EnvironmentChange::Set {
            name: name.into(),
            value: value.as_os_str().into(),
            record_value: true,
        }
    });
    let mut observations = Vec::new();
    let mut snapshots = Ok(());
    for (index, (name, args)) in PLAN.into_iter().enumerate() {
        let request = ReleaseCommand::new(
            name.into(),
            cargo.into(),
            args.iter().map(OsString::from).collect(),
            inputs.project.clone(),
            env.to_vec(),
            policy(),
        )?;
        let observation = capture(&mut journal, request);
        let outcome = match &observation {
            Ok(obs) if obs.natural_status().is_some_and(|s| s.success()) => "status_success",
            Ok(_) => "status_unsuccessful",
            Err(_) => "capture_or_recording_error",
        };
        let evidence = inputs.observe(Some((index + 1, name)), outcome);
        snapshots = with_evidence(snapshots, evidence);
        match observation {
            Err(original) => {
                let remaining: Vec<_> = PLAN[index + 1..].iter().map(|(name, _)| *name).collect();
                let reason = if inputs.changed {
                    "command capture or recording failed; input change observed"
                } else {
                    "command capture or recording failed"
                };
                let stopped = inputs.stopped(reason, &remaining);
                return with_evidence(Err(original), with_evidence(snapshots, stopped));
            }
            Ok(observed) => observations.push(observed),
        }

        // Confirmed drift or unreadable inputs stop further launches. A
        // failed sidecar write after stable inputs were observed still vetoes
        // the final result, without hiding an existing Cargo diagnostic.
        if inputs.changed || !inputs.inputs_read {
            let reason = if inputs.changed {
                "starter inputs changed"
            } else {
                "starter input observation unavailable"
            };
            let remaining: Vec<_> = PLAN[index + 1..].iter().map(|(name, _)| *name).collect();
            let stopped = inputs.stopped(reason, &remaining);
            let actual = observations
                .iter()
                .map(|obs| {
                    let diagnostic = std::str::from_utf8(obs.stderr())
                        .ok()
                        .unwrap_or("[see binary stderr]");
                    format!(
                        "{} ({}); {}: {}",
                        obs.request().name(),
                        obs.natural_status()
                            .map_or_else(|| "no natural status".into(), |s| s.to_string()),
                        obs.completion_path().display(),
                        diagnostic.chars().take(400).collect::<String>()
                    )
                })
                .collect::<Vec<_>>()
                .join("; ");
            return with_evidence(
                Err(anyhow::anyhow!(
                    "{reason} after {name}; not run: {remaining:?}; recorded: {actual}"
                )),
                with_evidence(snapshots, stopped),
            );
        }
    }
    let journey = project_plan(&inputs.root, &observations).and_then(|commands| {
        if prior_journals.is_empty() {
            crate::local_release_command::write_whole_run_receipt(
                &inputs.root,
                "starter",
                &PLAN.map(|(name, _)| name),
                &observations,
            )?;
            crate::local_release_command::verify_whole_run_receipt(
                &inputs.root,
                "starter",
                &PLAN.map(|(name, _)| name),
                &observations,
            )?;
        } else {
            // Single receipt for the whole run: prior install/init journals
            // plus this starter journal, one file at the provenance root
            // (which is also the starter journal root). No per-journal
            // receipt is written for install or init.
            let starter_names = PLAN.map(|(name, _)| name);
            let mut journals: Vec<JournalSlice<'_>> = prior_journals.to_vec();
            journals.push(JournalSlice {
                name: "starter",
                root: &inputs.root,
                ordered_names: &starter_names,
                observations: &observations,
            });
            crate::local_release_command::write_multi_journal_whole_run_receipt(
                &inputs.root,
                &journals,
            )?;
            crate::local_release_command::verify_multi_journal_whole_run_receipt(
                &inputs.root,
                &journals,
            )?;
        }
        crate::local_release_receipt::validate_starter_proof(&commands)?;
        Ok(commands)
    });
    with_evidence(journey, snapshots)
}

fn capture(journal: &mut CommandJournal, request: ReleaseCommand) -> Result<RecordedObservation> {
    let pending = journal.begin(request)?;
    crate::local_release_capture::execute_pending(pending)
}

fn project_plan(root: &Path, observations: &[RecordedObservation]) -> Result<Vec<CapturedCommand>> {
    crate::local_release_command::reconcile_observations(
        root,
        "starter",
        &PLAN.map(|(name, _)| name),
        observations,
        project,
    )
}

fn project(obs: &RecordedObservation) -> Result<CapturedCommand> {
    let request = obs.request();
    let status = obs
        .natural_status()
        .context("no natural starter process status")?;
    let exit_code = status.code().with_context(|| {
        format!(
            "starter command {} terminated without an exit code: {status}",
            request.name()
        )
    })?;
    #[cfg(windows)]
    if exit_code < 0 {
        bail!(
            "native Windows status {:#x} is not a portable starter exit code",
            exit_code as u32
        );
    }
    // These UTF-8-only fields are the legacy consumer view. Refuse an
    // unrepresentable value rather than feeding replacement characters into
    // the parser oracle. The raw evidence has already been persisted.
    let argv = std::iter::once(request.program())
        .chain(request.arguments().iter().map(OsString::as_os_str))
        .map(|arg| {
            arg.to_str()
                .context("starter argv is not Unicode")
                .map(str::to_owned)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(CapturedCommand {
        name: request.name().to_owned(),
        argv,
        exit_code,
        stdout: std::str::from_utf8(obs.stdout())
            .context("starter stdout is not UTF-8")?
            .to_owned(),
        stderr: std::str::from_utf8(obs.stderr())
            .context("starter stderr is not UTF-8")?
            .to_owned(),
    })
}

#[cfg(test)]
#[path = "local_registry_starter_tests.rs"]
mod tests;
