//! Private Cargo target directory that keeps compiled dependencies between
//! `adze parse` runs (issue #1067).
//!
//! Only dependencies are kept. Each parse still writes a new runner project,
//! gives its package a name no other run uses, and asks Cargo to build it. The
//! grammar's parser is therefore generated and compiled from the current files
//! every time, whatever their timestamps say, and Cargo decides whether each
//! dependency is current. No executable from an earlier run is ever started.
//!
//! The dormant runner cache keeps its dependencies in a directory of its own, so
//! that they are only ever built in one pinned environment. It holds that
//! directory alone, because its package name is the same for every grammar.
//!
//! Anything that prevents safe use of the directory returns `None`, and the
//! caller builds in its temporary project as before.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Compiled dependencies for one toolchain take well under a third of this.
const MAX_BYTES: u64 = 2 << 30;

/// Present beside the pinned target while its build may have running processes.
const IN_USE: &str = "in-use";

/// The Microsoft linker cannot open longer paths, whatever Windows allows.
const WINDOWS_PATH_UNITS: usize = 259;

/// Room for the longest file a build links, including a target triple.
const BUILD_PATH_UNITS: usize = 160;

/// Cargo target selection the user already made. It wins over this directory.
const TARGET_DIR_VARIABLES: [&str; 2] = ["CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR"];

/// Directories Cargo creates for the dev profile, below the target directory or
/// below a build target's own directory inside it.
const BUILD_DIRECTORIES: [&str; 6] = [
    "debug",
    "debug/deps",
    "debug/build",
    "debug/.fingerprint",
    "debug/examples",
    "debug/incremental",
];

/// One run's use of the shared directory. Dropping it removes the files built
/// for that run's own package, then releases the directory.
pub(crate) struct RunnerBuildDir {
    target: PathBuf,
    package: String,
    /// Shared while in use, or exclusive for a pinned build. Emptying the
    /// directory needs an exclusive lock.
    lock: File,
}

impl RunnerBuildDir {
    /// Claim the directory below `root` for a build of a package named after
    /// `package`. Keep that name short, because Cargo repeats it in long paths.
    pub(crate) fn claim(root: &Path, package: &str) -> Option<Self> {
        Self::claim_within(root, package, MAX_BYTES, accepts_files)
    }

    /// Whether the user has not already told Cargo where to build.
    pub(crate) fn is_unclaimed_by_user() -> bool {
        let unclaimed = TARGET_DIR_VARIABLES
            .iter()
            .all(|name| std::env::var_os(name).is_none())
            && !cargo_config_files()
                .iter()
                .any(|path| may_set_target_dir(path));
        if !unclaimed {
            log::debug!("runner target directory is left to the user's Cargo settings");
        }
        unclaimed
    }

    fn claim_within(
        root: &Path,
        package: &str,
        max_bytes: u64,
        accepts_files: impl Fn(&Path) -> std::io::Result<()>,
    ) -> Option<Self> {
        // A new CLI version resolves different Adze packages.
        let home = root.join(concat!("runner-deps-", env!("CARGO_PKG_VERSION")));
        let (target, lock) = Self::prepare(&home, None, max_bytes, accepts_files)?;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_nanos();
        Some(Self {
            target,
            package: format!("{package}-{:x}-{nanos:x}", std::process::id()),
            lock,
        })
    }

    /// Claim the separate directory for pinned builds, alone. Dependencies built
    /// in another `context` (compiler, environment, configuration) are removed
    /// first, because Cargo does not notice every such difference.
    pub(crate) fn claim_pinned(root: &Path, package: &str, context: &str) -> Option<Self> {
        let home = root.join(concat!(
            "runner-deps-",
            env!("CARGO_PKG_VERSION"),
            "-pinned"
        ));
        let (target, lock) = Self::prepare(&home, Some(context), MAX_BYTES, accepts_files)?;
        let claimed = Self {
            target,
            package: package.to_owned(),
            lock,
        };
        // An interrupted build can have left a runner under the same name.
        claimed.remove_own_files();
        Some(claimed)
    }

    /// Lock the directory and check that a build can use it.
    fn prepare(
        home: &Path,
        pinned: Option<&str>,
        max_bytes: u64,
        accepts_files: impl Fn(&Path) -> std::io::Result<()>,
    ) -> Option<(PathBuf, File)> {
        let target = home.join("target");
        if cfg!(windows)
            && target.to_string_lossy().encode_utf16().count() + BUILD_PATH_UNITS
                > WINDOWS_PATH_UNITS
        {
            log::debug!("shared runner dependencies: {target:?} is too long for the linker");
            return None;
        }
        let claimed = (|| -> std::io::Result<Option<File>> {
            std::fs::create_dir_all(home)?;
            refuse_non_directory(home)?;
            refuse_non_directory(&target)?;
            let lock = OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(home.join("lock"))?;
            if let Some(context) = pinned {
                if lock.try_lock().is_err() {
                    return Ok(None);
                }
                if home.join(IN_USE).try_exists()? {
                    log::debug!(
                        "a build in {} was interrupted; delete it to use it again",
                        home.display()
                    );
                    return Ok(None);
                }
                let record = home.join("context");
                let same = std::fs::read_to_string(&record).is_ok_and(|found| found == context);
                if !same || tree_bytes(&target) > max_bytes {
                    if target.try_exists()? {
                        std::fs::remove_dir_all(&target)?;
                    }
                    std::fs::write(&record, context)?;
                }
            } else if tree_bytes(&target) > max_bytes && lock.try_lock().is_ok() {
                // No other run holds the lock, so nothing here is in use.
                let removed = std::fs::remove_dir_all(&target);
                lock.unlock()?;
                removed?;
            }
            // Another run may be emptying the directory. Do not wait for it.
            if pinned.is_none() && lock.try_lock_shared().is_err() {
                return Ok(None);
            }
            // A failed Cargo run is never repeated elsewhere, so find out now
            // whether it can write and run files here.
            std::fs::create_dir_all(&target)?;
            if !allows_execution(&target) {
                return Err(std::io::Error::other("the filesystem is mounted noexec"));
            }
            for base in std::iter::once(target.clone()).chain(subdirectories(&target)) {
                for dir in BUILD_DIRECTORIES {
                    refuse_non_directory(&base.join(dir))?;
                }
            }
            accepts_files(&target)?;
            for dir in subdirectories(&target) {
                accepts_files(&dir)?;
                for dir in subdirectories(&dir) {
                    accepts_files(&dir)?;
                }
            }
            Ok(Some(lock))
        })();
        match claimed {
            Ok(Some(lock)) => Some((target, lock)),
            Ok(None) => {
                log::debug!("shared runner dependencies are held by another run");
                None
            }
            Err(error) => {
                log::debug!("shared runner dependencies are unavailable: {error}");
                None
            }
        }
    }

    pub(crate) fn target(&self) -> &Path {
        &self.target
    }

    /// Record that a pinned build may have running processes. The record
    /// outlives this process and its lock, and keeps later builds out.
    pub(crate) fn mark_in_use(&self) -> std::io::Result<()> {
        std::fs::write(self.target.with_file_name(IN_USE), "")
    }

    /// The build's processes are proved gone.
    pub(crate) fn mark_idle(&self) -> std::io::Result<()> {
        std::fs::remove_file(self.target.with_file_name(IN_USE))
    }

    /// Package name used by this run alone.
    pub(crate) fn package(&self) -> &str {
        &self.package
    }

    /// Cargo settings for a build in this directory. Debug information and
    /// incremental state make up most of an ordinary target directory, and a
    /// runner that is compiled once and discarded uses neither.
    pub(crate) fn environment(&self) -> Vec<(OsString, OsString)> {
        let mut environment = vec![
            ("CARGO_TARGET_DIR".into(), self.target.clone().into()),
            // Cargo can be configured to put intermediate files elsewhere,
            // where neither the cleanup nor the size limit would reach them.
            ("CARGO_BUILD_BUILD_DIR".into(), self.target.clone().into()),
        ];
        for (name, value) in [("CARGO_INCREMENTAL", "0"), ("CARGO_PROFILE_DEV_DEBUG", "0")] {
            if std::env::var_os(name).is_none() {
                environment.push((name.into(), value.into()));
            }
        }
        environment
    }

    /// Remove everything Cargo wrote for this run's own package.
    fn remove_own_files(&self) {
        // Cargo writes to target/<profile>, or target/<triple>/<profile> when a
        // build target is configured. Crate names replace '-' with '_'.
        let crate_name = self.package.replace('-', "_");
        for profile in subdirectories(&self.target)
            .into_iter()
            .flat_map(|dir| std::iter::once(dir.clone()).chain(subdirectories(&dir)))
        {
            for dir in ["", "deps", "build", ".fingerprint", "incremental"] {
                let Ok(entries) = std::fs::read_dir(profile.join(dir)) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    let Some(name) = name.to_str() else { continue };
                    let name = name.strip_prefix("lib").unwrap_or(name);
                    if !name.starts_with(&self.package) && !name.starts_with(&crate_name) {
                        continue;
                    }
                    let path = entry.path();
                    let removed = if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                        std::fs::remove_dir_all(&path)
                    } else {
                        std::fs::remove_file(&path)
                    };
                    if let Err(error) = removed {
                        // Left-over files count toward the size limit.
                        log::debug!("cannot remove {}: {error}", path.display());
                    }
                }
            }
        }
    }
}

impl Drop for RunnerBuildDir {
    fn drop(&mut self) {
        if !self.target.with_file_name(IN_USE).exists() {
            self.remove_own_files();
        }
        // Closing the file is not enough: a process another thread is starting
        // can briefly hold a copy of it, and the lock with it.
        if let Err(error) = self.lock.unlock() {
            log::debug!("cannot unlock {}: {error}", self.target.display());
        }
    }
}

/// Configuration files Cargo reads for this process: the working directory, its
/// ancestors and Cargo home. The runner inherits that working directory.
fn cargo_config_files() -> Vec<PathBuf> {
    let Ok(cwd) = std::env::current_dir() else {
        return Vec::new();
    };
    let cargo_home = match std::env::var_os("CARGO_HOME") {
        Some(home) => Some(cwd.join(home)),
        None => std::env::home_dir().map(|home| home.join(".cargo")),
    };
    cwd.ancestors()
        .map(|dir| dir.join(".cargo"))
        .chain(cargo_home)
        .flat_map(|dir| [dir.join("config"), dir.join("config.toml")])
        .filter(|path| path.is_file())
        .collect()
}

/// Whether a file sets a key, or `None` for a file we cannot interpret or one
/// that includes other files.
fn config_sets(config: &Path, table: &str, key: &str) -> Option<bool> {
    let config: toml::Table = std::fs::read_to_string(config).ok()?.parse().ok()?;
    if config
        .get(table)
        .is_some_and(|table| table.get(key).is_some())
    {
        return Some(true);
    }
    (!config.contains_key("include")).then_some(false)
}

/// When in doubt the directory counts as set. Cargo then builds exactly where
/// the user's own configuration says.
fn may_set_target_dir(config: &Path) -> bool {
    config_sets(config, "build", "target-dir").unwrap_or(true)
}

/// Resolver 1 would also accept releases that need a newer compiler. Prefer
/// ones that support the installed compiler, like the default for edition 2024,
/// unless the user has chosen. That is only a preference, so apply it in doubt.
pub(crate) fn rust_version_policy() -> Option<(OsString, OsString)> {
    const VARIABLE: &str = "CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS";
    let chosen = std::env::var_os(VARIABLE).is_some()
        || cargo_config_files()
            .iter()
            .any(|path| sets_rust_version_policy(path));
    (!chosen).then(|| (VARIABLE.into(), "fallback".into()))
}

fn sets_rust_version_policy(config: &Path) -> bool {
    config_sets(config, "resolver", "incompatible-rust-versions").unwrap_or(false)
}

#[cfg(target_os = "linux")]
fn allows_execution(dir: &Path) -> bool {
    rustix::fs::statvfs(dir)
        .is_ok_and(|stat| !stat.f_flag.contains(rustix::fs::StatVfsMountFlags::NOEXEC))
}

#[cfg(not(target_os = "linux"))]
fn allows_execution(_dir: &Path) -> bool {
    true
}

/// Cargo fails where it needs a directory and finds a file, and a link could
/// lead outside the private root. The caller leaves either one as it is.
fn refuse_non_directory(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(found) if found.is_dir() => Ok(()),
        Ok(_) => Err(std::io::Error::other(format!(
            "{} is not a directory",
            path.display()
        ))),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(())
        }
        Err(error) => Err(error),
    }
}

/// Create, write and remove a file, which also catches a full disk or quota
/// that a permission check would miss.
fn accepts_files(dir: &Path) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut probe = tempfile::Builder::new()
        .prefix(".adze-probe-")
        .tempfile_in(dir)?;
    probe.write_all(b"adze")?;
    probe.close()
}

fn subdirectories(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

/// Sum file lengths. Hard links count twice, so this can only overestimate.
fn tree_bytes(dir: &Path) -> u64 {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .flatten()
        .filter(|entry| entry.file_type().is_file())
        .filter_map(|entry| entry.metadata().ok())
        .map(|metadata| metadata.len())
        .sum()
}

#[cfg(test)]
mod tests {
    use super::RunnerBuildDir;

    fn claim(root: &std::path::Path, max_bytes: u64) -> Option<RunnerBuildDir> {
        RunnerBuildDir::claim_within(root, "runner", max_bytes, super::accepts_files)
    }

    fn write(path: std::path::PathBuf, len: usize) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![0; len]).unwrap();
    }

    #[test]
    fn test_concurrent_claims_use_distinct_packages_and_remove_only_their_own_files() {
        let root = tempfile::tempdir().unwrap();
        let first = claim(root.path(), 1 << 20).unwrap();
        let second = claim(root.path(), 1 << 20).unwrap();
        assert_ne!(first.package(), second.package());

        let debug = first.target.join("debug");
        let cross = first.target.join("some-triple/debug");
        let mut own = Vec::new();
        for profile in [&debug, &cross] {
            let crate_name = first.package().replace('-', "_");
            own.push(profile.join(first.package()));
            own.push(profile.join(format!("deps/{crate_name}-01")));
            own.push(profile.join(format!("build/{}-01/output", first.package())));
            own.push(profile.join(format!(".fingerprint/{}-01/dep", first.package())));
        }
        let kept = [
            debug.join(second.package()),
            debug.join("deps/libadze-01.rlib"),
            debug.join(".fingerprint/adze-01/dep"),
        ];
        for path in own.iter().chain(&kept) {
            write(path.clone(), 1);
        }
        drop(first);
        assert!(own.iter().all(|path| !path.exists()));
        assert!(kept.iter().all(|path| path.exists()));
    }

    #[test]
    fn test_pinned_directory_is_held_alone_and_keeps_dependencies_of_one_context() {
        let root = tempfile::tempdir().unwrap();
        let pinned = |context| RunnerBuildDir::claim_pinned(root.path(), "runner", context);
        let first = pinned("a").unwrap();
        assert!(pinned("a").is_none(), "a second build must not share it");
        // The ordinary directory is another one.
        let ordinary = claim(root.path(), 1 << 20).unwrap();
        assert_ne!(ordinary.target, first.target);
        let dependency = first.target.join("debug/deps/libadze-01.rlib");
        let runner = first.target.join("debug/runner");
        write(dependency.clone(), 1);
        write(runner.clone(), 1);
        drop(first);
        assert!(dependency.exists() && !runner.exists());

        // An interrupted build leaves its runner behind.
        write(runner.clone(), 1);
        drop(pinned("a").unwrap());
        assert!(dependency.exists() && !runner.exists());
        write(runner.clone(), 1);
        let same = pinned("a").unwrap();
        assert!(
            !runner.exists(),
            "a stale runner was there before the build"
        );
        drop(same);
        drop(pinned("b").unwrap());
        assert!(!dependency.exists(), "built in another context");

        // Processes of an interrupted build may still write here.
        let interrupted = pinned("b").unwrap();
        interrupted.mark_in_use().unwrap();
        write(runner.clone(), 1);
        drop(interrupted);
        assert!(runner.exists());
        assert!(pinned("b").is_none() && pinned("a").is_none());
        assert!(runner.exists());
    }

    #[cfg(unix)]
    #[test]
    fn test_pinned_directory_behind_a_link_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let home = root.path().join(concat!(
            "runner-deps-",
            env!("CARGO_PKG_VERSION"),
            "-pinned"
        ));
        std::os::unix::fs::symlink(elsewhere.path(), &home).unwrap();
        write(elsewhere.path().join("target/kept"), 1);
        assert!(RunnerBuildDir::claim_pinned(root.path(), "runner", "a").is_none());
        assert!(elsewhere.path().join("target/kept").exists());
    }

    #[test]
    fn test_oversized_directory_is_emptied_only_when_unused() {
        let root = tempfile::tempdir().unwrap();
        let active = claim(root.path(), 10).unwrap();
        let dependency = active.target.join("debug/deps/libadze-01.rlib");
        write(dependency.clone(), 11);

        let joined = claim(root.path(), 10).unwrap();
        assert!(dependency.exists(), "another run still uses this directory");
        drop((active, joined));

        let emptied = claim(root.path(), 10).unwrap();
        assert!(!dependency.exists());
        drop(emptied);
    }

    #[test]
    fn test_only_an_explicit_or_unreadable_target_dir_counts_as_configured() {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join("config.toml");
        for (text, expected) in [
            ("", false),
            ("[build]\njobs = 2\nbuild-dir = \"/elsewhere\"\n", false),
            ("[build]\ntarget-dir = \"/scratch\"\n", true),
            ("build.target-dir = \"/scratch\"\n", true),
            ("include = [\"other.toml\"]\n", true),
            ("not toml", true),
        ] {
            std::fs::write(&config, text).unwrap();
            assert_eq!(super::may_set_target_dir(&config), expected, "{text:?}");
        }
    }

    #[test]
    fn test_only_an_explicit_rust_version_policy_counts_as_chosen() {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join("config.toml");
        for (text, expected) in [
            ("", false),
            ("[resolver]\n", false),
            ("[resolver]\nincompatible-rust-versions = \"allow\"\n", true),
            ("resolver.incompatible-rust-versions = \"fallback\"\n", true),
            ("include = [\"other.toml\"]\n", false),
            ("not toml", false),
        ] {
            std::fs::write(&config, text).unwrap();
            assert_eq!(
                super::sets_rust_version_policy(&config),
                expected,
                "{text:?}"
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_noexec_mount_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        assert!(super::allows_execution(temp.path()));
        // Use whichever noexec mount this machine has; /proc normally is one.
        let mounts = std::fs::read_to_string("/proc/mounts").unwrap();
        let noexec = mounts.lines().find_map(|line| {
            let fields: Vec<_> = line.split(' ').collect();
            let is_noexec = fields.get(3)?.split(',').any(|option| option == "noexec");
            (is_noexec && !fields[1].contains('\\')).then(|| fields[1].to_owned())
        });
        let noexec = noexec.expect("a noexec mount");
        assert!(!super::allows_execution(noexec.as_ref()), "{noexec}");
    }

    #[test]
    fn test_target_that_is_not_a_directory_is_refused_and_kept() {
        let root = tempfile::tempdir().unwrap();
        let claimed = claim(root.path(), 1).unwrap();
        let target = claimed.target.clone();
        drop(claimed);
        std::fs::remove_dir(&target).unwrap();
        // Over the size limit too, so clearing would otherwise remove it.
        std::fs::write(&target, "mine").unwrap();
        assert!(claim(root.path(), 1).is_none());
        assert_eq!(std::fs::read(&target).unwrap(), b"mine");

        #[cfg(unix)]
        {
            std::fs::remove_file(&target).unwrap();
            let elsewhere = tempfile::tempdir().unwrap();
            let file = elsewhere.path().join("keep");
            std::fs::write(&file, "mine").unwrap();
            std::os::unix::fs::symlink(elsewhere.path(), &target).unwrap();
            assert!(claim(root.path(), 1).is_none());
            assert_eq!(std::fs::read(&file).unwrap(), b"mine");
        }
    }

    #[test]
    fn test_file_in_place_of_a_build_directory_is_refused_and_kept() {
        for base in ["", "some-triple"] {
            for dir in super::BUILD_DIRECTORIES {
                let root = tempfile::tempdir().unwrap();
                let claimed = claim(root.path(), 1 << 20).unwrap();
                let file = claimed.target.join(base).join(dir);
                drop(claimed);
                write(file.clone(), 3);
                assert!(claim(root.path(), 1 << 20).is_none(), "{}", file.display());
                assert_eq!(std::fs::read(&file).unwrap(), [0; 3]);
            }
        }
    }

    #[test]
    fn test_directory_that_rejects_files_is_refused_at_every_level() {
        let root = tempfile::tempdir().unwrap();
        let claimed = claim(root.path(), 1 << 20).unwrap();
        let target = claimed.target.clone();
        drop(claimed);
        let dependency = target.join("debug/deps/libadze-01.rlib");
        write(dependency.clone(), 1);
        for rejected in [
            target.clone(),
            target.join("debug"),
            target.join("debug/deps"),
        ] {
            // Injected, because root can write to a directory in any mode.
            let result = RunnerBuildDir::claim_within(root.path(), "runner", 1 << 20, |dir| {
                if dir == rejected {
                    return Err(std::io::ErrorKind::PermissionDenied.into());
                }
                super::accepts_files(dir)
            });
            assert!(result.is_none(), "{}", rejected.display());
            assert!(dependency.exists());
        }
        // The refusals released the lock and the probes left nothing behind.
        drop(claim(root.path(), 1 << 20).unwrap());
        assert_eq!(super::tree_bytes(&target), 1);
        assert!(super::accepts_files(&target.join("absent")).is_err());
    }

    #[test]
    fn test_finished_run_unlocks_even_if_another_process_inherited_the_file() {
        let root = tempfile::tempdir().unwrap();
        let claimed = claim(root.path(), 10).unwrap();
        let home = claimed.target.parent().unwrap().to_owned();
        let _inherited = claimed.lock.try_clone().unwrap();
        drop(claimed);
        let next = std::fs::File::open(home.join("lock")).unwrap();
        next.try_lock().unwrap();
    }

    #[test]
    fn test_directory_being_emptied_is_not_used() {
        let root = tempfile::tempdir().unwrap();
        let claimed = claim(root.path(), 10).unwrap();
        let home = claimed.target.parent().unwrap().to_owned();
        drop(claimed);
        let clearing = std::fs::File::open(home.join("lock")).unwrap();
        clearing.try_lock().unwrap();
        assert!(claim(root.path(), 10).is_none());
    }
}
