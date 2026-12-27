//! Find out whether the crate being built asks adze for its GLR engine.

use std::path::Path;

use toml::{Table, Value};

/// Whether an active part of the manifest in `directory` enables `adze/glr`.
///
/// Cargo doesn't tell a build script which features its dependencies have.
/// Another crate can also enable the feature, and that can't be seen here.
pub(super) fn enabled(directory: &Path, is_active: impl Fn(&str) -> bool) -> bool {
    let Some(manifest) = read(directory) else {
        return false;
    };
    let dependencies = dependency_tables(&manifest);
    let shared = || {
        directory.ancestors().find_map(|directory| {
            let workspace = read(directory)?.remove("workspace")?;
            workspace.get("dependencies")?.as_table().cloned()
        })
    };
    let mut names = Vec::new();
    for (name, dependency) in dependencies.into_iter().flatten() {
        let inherited = dependency
            .get("workspace")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            .then(|| shared()?.remove(name))
            .flatten();
        let sources = || inherited.iter().chain([dependency]);
        let package = sources().find_map(|source| source.get("package")?.as_str());
        if package.unwrap_or(name) != "adze" {
            continue;
        }
        if sources().any(|source| lists(source.get("features"), |feature| feature == "glr")) {
            return true;
        }
        names.push(name);
    }
    let requests = |feature: &str| {
        names.iter().any(|name| {
            feature
                .strip_prefix(name.as_str())
                .is_some_and(|rest| rest == "/glr" || rest == "?/glr")
        })
    };
    manifest
        .get("features")
        .and_then(Value::as_table)
        .into_iter()
        .flatten()
        .any(|(name, members)| is_active(name) && lists(Some(members), requests))
}

fn read(directory: &Path) -> Option<Table> {
    let text = std::fs::read_to_string(directory.join("Cargo.toml")).ok()?;
    text.parse().ok()
}

fn dependency_tables(manifest: &Table) -> Vec<&Table> {
    let targets = manifest.get("target").and_then(Value::as_table);
    let targets = targets.into_iter().flat_map(|targets| targets.values());
    std::iter::once(manifest.get("dependencies"))
        .chain(targets.map(|target| target.get("dependencies")))
        .filter_map(|table| table?.as_table())
        .collect()
}

fn lists(features: Option<&Value>, wanted: impl Fn(&str) -> bool) -> bool {
    features
        .and_then(Value::as_array)
        .is_some_and(|features| features.iter().filter_map(Value::as_str).any(wanted))
}

#[cfg(test)]
mod tests {
    use super::enabled;

    fn check(manifest: &str, active: &[&str]) -> bool {
        let workspace = tempfile::tempdir().unwrap();
        let member = workspace.path().join("member");
        std::fs::create_dir(&member).unwrap();
        std::fs::write(
            workspace.path().join("Cargo.toml"),
            r#"
            [workspace.dependencies]
            plain = { package = "adze", version = "1" }
            shared = { package = "adze", version = "1", features = ["glr"] }
            "#,
        )
        .unwrap();
        std::fs::write(member.join("Cargo.toml"), manifest).unwrap();
        enabled(&member, |name| active.contains(&name))
    }

    #[test]
    fn reads_features_of_the_dependency() {
        assert!(check(
            "[dependencies]\nadze = { version = '1', features = ['glr'] }",
            &[]
        ));
        assert!(check(
            "[target.'cfg(unix)'.dependencies]\np = { package = 'adze', features = ['glr'] }",
            &[]
        ));
        assert!(check("[dependencies]\nshared.workspace = true", &[]));
        assert!(check(
            "[dependencies]\nplain = { workspace = true, features = ['glr'] }",
            &[]
        ));
        for manifest in [
            "[dependencies]\nadze = '1'",
            "[dependencies]\nplain.workspace = true",
            "[dependencies]\nother = { version = '1', features = ['glr'] }",
            "[dev-dependencies]\nadze = { version = '1', features = ['glr'] }",
        ] {
            assert!(!check(manifest, &[]), "{manifest}");
        }
    }

    #[test]
    fn reads_active_features_of_the_crate() {
        let manifest = "[dependencies]\nadze = '1'\n[features]\nambiguous = ['adze/glr']";
        assert!(check(manifest, &["ambiguous"]));
        assert!(!check(manifest, &[]));
    }
}
