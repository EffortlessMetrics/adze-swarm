//! Find out whether the crate being built asks adze for its GLR engine.

use std::path::Path;

use toml::{Table, Value};

/// Whether an active part of the manifest in `directory` enables `adze/glr`.
///
/// Cargo doesn't tell a build script which features its dependencies have.
/// Another crate can also enable the feature, and that can't be seen here.
/// `environment` reads the variables that Cargo sets for a build script.
pub(super) fn enabled(directory: &Path, environment: impl Fn(&str) -> Option<String>) -> bool {
    let Some(manifest) = read(directory) else {
        return false;
    };
    let dependencies = dependency_tables(&manifest, &environment);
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
        .any(|(name, members)| {
            let variable = format!("CARGO_FEATURE_{}", variable_name(name));
            environment(&variable).is_some() && lists(Some(members), requests)
        })
}

fn read(directory: &Path) -> Option<Table> {
    let text = std::fs::read_to_string(directory.join("Cargo.toml")).ok()?;
    text.parse().ok()
}

fn dependency_tables<'a>(
    manifest: &'a Table,
    environment: &impl Fn(&str) -> Option<String>,
) -> Vec<&'a Table> {
    let targets = manifest.get("target").and_then(Value::as_table);
    let targets = targets.into_iter().flatten();
    let targets = targets.filter(|(name, _)| is_target(name, environment));
    std::iter::once(manifest.get("dependencies"))
        .chain(targets.map(|(_, target)| target.get("dependencies")))
        .filter_map(|table| table?.as_table())
        .collect()
}

/// Whether the build is for `target`, a triple or a `cfg(...)` expression.
fn is_target(target: &str, environment: &impl Fn(&str) -> Option<String>) -> bool {
    match syn::parse_str::<syn::Meta>(target) {
        Ok(syn::Meta::List(list)) if list.path.is_ident("cfg") => list
            .parse_args()
            .is_ok_and(|predicate| holds(&predicate, environment)),
        _ => environment("TARGET").is_some_and(|triple| triple == target),
    }
}

/// Evaluate a `cfg` predicate. One that can't be read doesn't hold.
fn holds(predicate: &syn::Meta, environment: &impl Fn(&str) -> Option<String>) -> bool {
    let value = |path: &syn::Path| {
        let name = path.get_ident()?.to_string();
        environment(&format!("CARGO_CFG_{}", variable_name(&name)))
    };
    match predicate {
        syn::Meta::Path(path) if path.is_ident("true") => true,
        syn::Meta::Path(path) => value(path).is_some(),
        syn::Meta::NameValue(pair) => {
            let syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(wanted),
                ..
            }) = &pair.value
            else {
                return false;
            };
            // Cargo joins several values, such as target features, with commas.
            value(&pair.path)
                .is_some_and(|values| values.split(',').any(|value| value == wanted.value()))
        }
        syn::Meta::List(list) => {
            type Parts = syn::punctuated::Punctuated<syn::Meta, syn::Token![,]>;
            let Ok(parts) = list.parse_args_with(Parts::parse_terminated) else {
                return false;
            };
            let mut parts = parts.iter().map(|part| holds(part, environment));
            if list.path.is_ident("all") {
                parts.all(|part| part)
            } else if list.path.is_ident("any") {
                parts.any(|part| part)
            } else {
                list.path.is_ident("not") && parts.next() == Some(false)
            }
        }
    }
}

fn variable_name(name: &str) -> String {
    name.to_uppercase().replace('-', "_")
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
        let linux = [
            ("TARGET", "x86_64-unknown-linux-gnu"),
            ("CARGO_CFG_UNIX", ""),
            ("CARGO_CFG_TARGET_OS", "linux"),
            ("CARGO_CFG_TARGET_FEATURE", "fxsr,sse2"),
        ];
        enabled(&member, |name| {
            let feature = name.strip_prefix("CARGO_FEATURE_");
            if feature.is_some_and(|feature| active.contains(&feature)) {
                return Some("1".to_owned());
            }
            let found = linux.iter().find(|(known, _)| *known == name);
            found.map(|(_, value)| (*value).to_owned())
        })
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
    fn ignores_dependencies_of_other_targets() {
        let on = |target: &str| {
            check(
                &format!(
                    "[dependencies]\nadze = '1'\n[target.'{target}'.dependencies]\nadze = {{ features = ['glr'] }}"
                ),
                &[],
            )
        };
        for target in [
            "x86_64-unknown-linux-gnu",
            "cfg(target_os = \"linux\")",
            "cfg(all(unix, target_feature = \"sse2\"))",
            "cfg(any(windows, not(target_os = \"macos\")))",
        ] {
            assert!(on(target), "{target}");
        }
        for target in [
            "x86_64-pc-windows-msvc",
            "cfg(windows)",
            "cfg(not(unix))",
            "cfg(all(unix, target_os = \"macos\"))",
            "cfg(target_feature = \"sse\")",
        ] {
            assert!(!on(target), "{target}");
        }
    }

    #[test]
    fn reads_active_features_of_the_crate() {
        let manifest = "[dependencies]\nadze = '1'\n[features]\nambiguous = ['adze/glr']";
        assert!(check(manifest, &["AMBIGUOUS"]));
        assert!(!check(manifest, &[]));
    }
}
