//! One definition of the commands, fixtures and limitations for each profile.
use super::{MANIFEST, ManifestCase, Profile, product_cases, verify};
use serde_json::{Value, json};

/// No hostname or process environment is persisted. Unknown fields stay null.
pub(super) fn host() -> Value {
    host_with(|p| {
        std::fs::read_to_string(p)
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    })
}

fn host_with(read: impl Fn(&str) -> Option<String>) -> Value {
    let memory_kib = read("/proc/meminfo").and_then(|s| {
        s.lines().find_map(|l| {
            l.strip_prefix("MemTotal:")?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
        })
    });
    let membership = read("/proc/self/cgroup");
    let group = membership
        .as_deref()
        .and_then(|s| s.lines().find_map(|line| line.strip_prefix("0::")))
        .filter(|group| {
            group.starts_with('/') && !group.split('/').any(|part| matches!(part, "." | ".."))
        });
    json!({
        "available_parallelism":std::thread::available_parallelism().ok().map(|v|v.get()),
        "kernel_release":read("/proc/sys/kernel/osrelease"),
        "memory_kib":memory_kib,
        "cgroup_memory_max":group.and_then(|p| visible_limit(&read, p, "memory.max")),
        "cgroup_cpu_max":group.and_then(|p| visible_limit(&read, p, "cpu.max")),
    })
}

/// Linux cgroup v2 on its standard mount. Check each visible ancestor,
/// including the root. Never persist a session name or the membership path.
fn visible_limit(
    read: impl Fn(&str) -> Option<String>,
    group: &str,
    controller: &str,
) -> Option<String> {
    // A finite CPU limit is quota / period. Compare by cross multiplication
    // so different periods and large quotas do not lose precision. A zero
    // denominator here represents the kernel's unlimited "max".
    let groups = std::iter::successors(Some(group.trim_end_matches('/')), |p| {
        p.rsplit_once('/').map(|(parent, _)| parent)
    });
    groups
        .filter_map(|p| {
            let raw = read(&format!("/sys/fs/cgroup{p}/{controller}"))?;
            let mut fields = raw.split_whitespace();
            let quantity = fields.next()?;
            let period = if controller == "cpu.max" {
                fields.next()?.parse::<u64>().ok().filter(|v| *v > 0)?
            } else {
                1
            };
            if fields.next().is_some() {
                return None;
            }
            let (numerator, denominator) = if quantity == "max" {
                (1, 0)
            } else {
                (quantity.parse::<u64>().ok()?, period)
            };
            Some((u128::from(numerator), u128::from(denominator), raw))
        })
        .min_by(|(a, b, _), (c, d, _)| (a * d).cmp(&(c * b)))
        .map(|(_, _, raw)| raw)
}

#[cfg(test)]
mod tests {
    use super::host_with;

    #[test]
    fn cgroup_root_is_visible_but_unknown_or_unreachable_memberships_stay_null() {
        let probe = |membership: &str| {
            host_with(|p| {
                Some(
                    match p {
                        "/proc/self/cgroup" => membership,
                        "/sys/fs/cgroup/memory.max" => "max",
                        "/sys/fs/cgroup/cpu.max" => "200000 100000",
                        _ => return None,
                    }
                    .to_owned(),
                )
            })
        };
        let root = probe("0::/");
        assert_eq!(root["cgroup_memory_max"], "max");
        assert_eq!(root["cgroup_cpu_max"], "200000 100000");
        assert_eq!(probe("0::/child")["cgroup_cpu_max"], "200000 100000");
        for invalid in ["0::/../outside", "1:cpu:/v1", "0::relative", ""] {
            let host = probe(invalid);
            assert!(host["cgroup_memory_max"].is_null());
            assert!(host["cgroup_cpu_max"].is_null());
        }
    }

    #[test]
    fn host_includes_visible_cgroup_limits_without_persisting_the_group_name() {
        let probe = |bytes: &str| {
            host_with(|path| {
                Some(
                    match path {
                        "/proc/self/cgroup" => "1:cpu:/v1\n0::/group/session.scope",
                        "/sys/fs/cgroup/group/session.scope/memory.max" => bytes,
                        "/sys/fs/cgroup/group/session.scope/cpu.max" => "10000 10000",
                        "/sys/fs/cgroup/group/memory.max" => "8589934592",
                        "/sys/fs/cgroup/group/cpu.max" => "150000 200000",
                        "/sys/fs/cgroup/cpu.max" => "max 100000",
                        _ => return None,
                    }
                    .to_owned(),
                )
            })
        };
        let first = probe("4294967296");
        assert_eq!(first["cgroup_memory_max"], "4294967296");
        assert_eq!(first["cgroup_cpu_max"], "150000 200000");
        assert!(!first.to_string().contains("session.scope"));
        let second = probe("max");
        assert_eq!(second["cgroup_memory_max"], "8589934592");
        assert_ne!(first, second);
    }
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
