//! One definition of the commands, fixtures and limitations for each profile.
use super::{MANIFEST, ManifestCase, Profile, product_cases, verify};
use serde_json::{Value, json};

/// No hostname or process environment is persisted. Unknown fields stay null.
pub(super) fn host() -> Value {
    let read = |p: &str| {
        std::fs::read_to_string(p)
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    };
    let memory_kib = read("/proc/meminfo").and_then(|s| {
        s.lines().find_map(|l| {
            l.strip_prefix("MemTotal:")?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
        })
    });
    json!({
        "available_parallelism":std::thread::available_parallelism().ok().map(|v|v.get()),
        "kernel_release":read("/proc/sys/kernel/osrelease"),
        "memory_kib":memory_kib,
        "cgroup_memory_max":read("/sys/fs/cgroup/memory.max"),
        "cgroup_cpu_max":read("/sys/fs/cgroup/cpu.max"),
    })
}

impl Profile {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::ProductSmoke => "product-smoke",
            Self::ProductPaths => "product-paths",
        }
    }

    pub(super) fn schema(self) -> u32 {
        match self {
            Self::ProductSmoke => 1,
            Self::ProductPaths => product_cases::SCHEMA,
        }
    }

    pub(super) fn grammar(self) -> &'static str {
        match self {
            Self::ProductSmoke => verify::GRAMMAR,
            Self::ProductPaths => product_cases::GRAMMAR,
        }
    }

    pub(super) fn features(self) -> &'static str {
        match self {
            Self::ProductSmoke => {
                "adze-benchmarks defaults (adze pure-rust, serialization); adze-cli defaults"
            }
            Self::ProductPaths => {
                "adze-benchmarks defaults + product-paths (adze pure-rust, serialization, glr, query, ts-compat); adze-cli defaults"
            }
        }
    }

    pub(super) fn scope(self) -> &'static str {
        match self {
            Self::ProductSmoke => {
                "deterministic arithmetic only; GLR conflict, recovered-invalid, UTF-8/multiline, CST, query, diagnostics and tablegen surfaces are deferred in the manifest"
            }
            Self::ProductPaths => {
                "Selected generated grammars and a small table fixture only. Table construction excludes grammar import. ABI emission excludes compilation. Query timing covers one supported field query."
            }
        }
    }

    fn base_args(self, command: &'static [&'static str]) -> Vec<&'static str> {
        let mut args = command.to_vec();
        args.extend(["--locked", "--release", "-p", "adze-benchmarks"]);
        if self == Self::ProductPaths {
            args.extend(["--features", "product-paths"]);
        }
        args
    }

    pub(super) fn oracle_args(self) -> Vec<&'static str> {
        let mut args = self.base_args(&["test"]);
        args.extend([
            "--test",
            "verify_fixture_parsing",
            verify::ORACLE,
            "--",
            "--exact",
            "--nocapture",
            "--format=pretty",
            "--color=never",
        ]);
        args
    }

    pub(super) fn oracle_command(self) -> String {
        format!("cargo {}", self.oracle_args().join(" "))
    }

    pub(super) fn runner_args<'a>(self, warmup: &'a str, iterations: &'a str) -> Vec<&'a str> {
        let mut args: Vec<&'a str> = self.base_args(&["run", "-q"]);
        args.extend([
            "--bin",
            "perf_runner",
            "--",
            "--warmup",
            warmup,
            "--iterations",
            iterations,
        ]);
        args
    }

    pub(super) fn runner_command(self, warmup: u32, iterations: u32) -> String {
        format!(
            "cargo {}",
            self.runner_args(&warmup.to_string(), &iterations.to_string())
                .join(" ")
        )
    }

    pub(super) fn common(self) -> impl Iterator<Item = &'static ManifestCase> {
        MANIFEST.iter().filter(move |case| {
            self == Self::ProductSmoke
                || case.status == "measured"
                || case.surface == "incremental_edit"
        })
    }

    pub(super) fn extra(self) -> &'static [product_cases::Case] {
        match self {
            Self::ProductSmoke => &[],
            Self::ProductPaths => product_cases::CASES,
        }
    }

    pub(super) fn manifest(self, warmup: u32, iterations: u32) -> Vec<Value> {
        let runner = self.runner_command(warmup, iterations);
        let common = self.common().map(|c| {
            let command = if self == Self::ProductSmoke || c.status != "measured" {
                c.command
            } else if c.surface == "cli_starter" {
                "xtask perf-receipt --profile product-paths --run (spawns the CLI emitted by Cargo)"
            } else {
                &runner
            };
            json!({
                "surface": c.surface, "fixture": c.fixture, "command": command,
                "oracle": c.oracle, "claim_boundary": c.claim_boundary, "status": c.status,
            })
        });
        common
            .chain(self.extra().iter().map(|c| {
                json!({
                    "surface":c.surface,"fixture":c.fixture,"command":runner,"origin":c.origin,
                    "query":c.query(),
                    "oracle":c.oracle,"claim_boundary":c.boundary,"status":"measured"
                })
            }))
            .collect()
    }
}
