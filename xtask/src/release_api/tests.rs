use super::*;
use crate::api_snapshot::{extract_items, items_from_rustdoc_json};
use serde_json::{Value, json};

fn module() -> Value {
    json!({
        "format_version":61, "crate_version":"0.10.0", "includes_private":false,"root":1,
        "index":{
            "1":{"crate_id":0,"name":"adapter","inner":{"module":{"items":[2,4,5,7]}}},
            "2":{"crate_id":0,"name":"Packet","visibility":"public","attrs":[{"other":"#[doc(hidden)]"}],
                "inner":{"struct":{"kind":"unit","impls":[3]}}},
            "3":{"crate_id":0,"inner":{"impl":{"for":{"resolved_path":{"id":2,"path":"Packet"}},
                "trait":{"path":"Project","id":7},"generics":{},"items":[6],"is_synthetic":false,
                "blanket_impl":null,"is_negative":false,"is_unsafe":false}}},
            "4":{"crate_id":0,"name":"private","visibility":"crate","inner":{"function":{"sig":{}}}},
            "5":{"crate_id":0,"name":null,"visibility":"public","inner":{"use":{
                "id":66,"name":"Alias","source":"source::Alias","is_glob":false}}},
            "6":{"crate_id":0,"name":"Output","visibility":"default","inner":{"assoc_type":{"type":{"primitive":"u8"}}}},
            "7":{"crate_id":0,"name":"Project","visibility":"public","inner":{"trait":{"items":[8],"implementations":[3]}}},
            "8":{"crate_id":0,"name":"Output","visibility":"default","inner":{"assoc_type":{"type":null}}}
        },
        "paths":{
            "2":{"crate_id":0,"kind":"struct","path":["adapter","Packet"]},
            "7":{"crate_id":0,"kind":"trait","path":["adapter","Project"]},
            "66":{"crate_id":1,"kind":"struct","path":["foreign","Original"]}
        }
    })
}

fn extract(doc: &Value) -> Result<Vec<String>> {
    extract_items(&doc.to_string(), "adapter", Some("0.10.0")).map(|(_, v)| v)
}

#[test]
fn public_only_distinguishes_hidden_items_and_preserves_the_documented_filter() {
    let doc = module();
    let output = extract(&doc).unwrap();
    assert!(
        output
            .iter()
            .any(|l| l.starts_with("hidden-struct adapter::Packet "))
    );
    assert!(
        output
            .iter()
            .any(|l| l.starts_with("assoc_type adapter::Project::Output "))
    );
    assert!(output.iter().all(|l| !l.contains("private")));
    assert!(
        items_from_rustdoc_json(&doc.to_string())
            .unwrap_err()
            .to_string()
            .contains("documented")
    );
    let mut visible = doc;
    visible["index"]["2"]["attrs"] = json!([]);
    assert_ne!(output, extract(&visible).unwrap());
}

#[test]
fn explicit_impl_and_its_associated_binding_are_api() {
    let doc = module();
    let baseline = extract(&doc).unwrap();
    for (pointer, replacement) in [
        ("/index/3/inner/impl/is_negative", json!(true)),
        ("/index/6/inner/assoc_type/type/primitive", json!("u32")),
        ("/index/3/inner/impl/generics", json!({"params":["T"]})),
        ("/index/2/inner/struct/impls", json!([])),
    ] {
        let mut changed = doc.clone();
        *changed.pointer_mut(pointer).unwrap() = replacement;
        if pointer.ends_with("impls") {
            changed["index"]["7"]["inner"]["trait"]["implementations"] = json!([]);
        }
        assert_ne!(baseline, extract(&changed).unwrap(), "{pointer}");
    }
}

#[test]
fn reexport_follows_resolved_definition_but_private_change_is_invisible() {
    let mut doc = module();
    let baseline = extract(&doc).unwrap();
    doc["index"]["4"]["name"] = json!("private_rename");
    assert_eq!(baseline, extract(&doc).unwrap());
    doc["paths"]["66"]["path"] = json!(["other", "Original"]);
    assert_ne!(baseline, extract(&doc).unwrap());
}

#[test]
fn empty_wrong_crate_wrong_version_and_private_are_refused() {
    for (pointer, replacement) in [
        ("/index/1/name", json!("other")),
        ("/index/1/crate_id", json!(1)),
        ("/format_version", json!(0)),
        ("/includes_private", json!(true)),
        ("/crate_version", json!("0.9.0")),
        ("/paths", json!(null)),
        ("/index/1/inner/module/items", json!([99])),
    ] {
        let mut doc = module();
        *doc.pointer_mut(pointer).unwrap() = replacement;
        assert!(extract(&doc).is_err(), "{pointer}");
    }
    let mut empty = module();
    empty["paths"] = json!({});
    empty["index"]["1"]["inner"]["module"]["items"] = json!([]);
    assert!(extract(&empty).is_err());
}

#[test]
fn profile_membership_is_checked_even_with_equal_items() {
    let baseline = "one\ntwo\n";
    assert!(compare(baseline, baseline).is_ok());
    for mutated in ["one\ntwo\nthree\n", "one\n", "one\nother\n", "other\ntwo\n"] {
        assert!(compare(baseline, mutated).is_err());
    }
    let profiles = compiler::selections("adze");
    assert_eq!(profiles.len(), 7);
    assert!(profiles.iter().all(|p| p.expected.is_some()));
    assert_eq!(compiler::selections("adze-macro").len(), 2);
    assert_eq!(compiler::selections("another-contract").len(), 1);
}

#[test]
#[ignore = "uses the pinned nightly rustdoc to build a temporary dependency-free crate"]
fn isolated_compiler_mutations() -> Result<()> {
    const SAMPLE: &str = r#"
        fn private_detail() {}
        pub mod first {pub struct Note;}
        pub mod second {pub struct Note;}
        pub use first::Note as Alias;
        #[doc(hidden)] pub struct Handle { pub count: u8 }
        pub trait Project {type Output;}
        impl Project for Handle {type Output = u8;}
        #[cfg(feature="opt")] pub fn extra() -> u8 { 0 }
    "#;
    let project = tempfile::tempdir()?;
    let root = project.path().canonicalize()?;
    fs::create_dir(root.join("src"))?;
    fs::write(
        root.join("Cargo.toml"),
        r#"
        [package]
        name = "consumer-api"
        version = "0.10.0"
        edition = "2024"
        [features]
        opt = []
        [workspace]
    "#,
    )?;
    let source = root.join("src/lib.rs");
    fs::write(&source, SAMPLE)?;
    checked_stdout(
        pinned(&root, "cargo").args(["generate-lockfile", "--offline"]),
        "isolated lockfile",
    )?;
    let metadata = Metadata::read(&root)?;
    let host = checked_stdout(pinned(&root, "rustc").arg("-vV"), "rustc")?
        .lines()
        .find_map(|l| l.strip_prefix("host: "))
        .context("expected host")?
        .to_owned();
    let package = &metadata.packages[0];
    let target = library(package)?.context("missing test library")?;
    let base = Selection {
        name: "default",
        args: vec![],
        expected: Some(&[]),
        facade: None,
    };
    let opt = Selection {
        name: "opt",
        args: vec!["--features".into(), "opt".into()],
        expected: Some(&["opt"]),
        facade: None,
    };
    let run = |profile: &Selection, contents: &str| -> Result<Vec<String>> {
        fs::write(&source, contents)?;
        Ok(metadata.extract(&host, package, target, profile)?.lines)
    };
    let original = run(&base, SAMPLE)?;
    assert!(
        original
            .iter()
            .any(|item| item.starts_with("hidden-struct consumer_api::Handle "))
    );
    assert!(
        original
            .iter()
            .any(|item| item.contains("consumer_api::Project::Output "))
    );
    assert!(original.iter().all(|item| !item.contains("private_detail")));
    let feature = run(&opt, SAMPLE)?;
    assert!(
        feature
            .iter()
            .any(|item| item.starts_with("function consumer_api::extra "))
    );
    let cfg_change = SAMPLE.replace("extra() -> u8", "extra() -> u16");
    assert_eq!(original, run(&base, &cfg_change)?);
    assert_ne!(feature, run(&opt, &cfg_change)?);
    assert_eq!(
        original,
        run(&base, &SAMPLE.replace("private_detail", "renamed_private"))?
    );
    // These attributes affect exhaustive matching, layout and diagnostics
    // without changing the declaration's type signature.
    let mut missed = Vec::new();
    for attr in [
        "#[non_exhaustive]",
        "#[repr(C)]",
        "#[must_use]",
        "#[deprecated(since=\"0.9.0\", note=\"use a replacement\")]",
    ] {
        let input = SAMPLE.replace("pub struct Handle", &format!("{attr} pub struct Handle"));
        if original == run(&base, &input)? {
            missed.push(attr);
        }
    }
    assert!(missed.is_empty(), "missing compiler attributes {missed:?}");
    let mut invisible = Vec::new();
    for name in ["id", "impls", "implementations"] {
        let named = SAMPLE.replace("Output", name);
        let modified = named.replace(&format!("type {name} = u8"), &format!("type {name} = u16"));
        if run(&base, &named)? == run(&base, &modified)? {
            invisible.push(name);
        }
    }
    let methods = "impl Handle { pub fn ping(&self) {} }";
    let public = run(&base, &format!("{SAMPLE}\n{methods}"))?;
    let hidden = run(&base, &format!("{SAMPLE}\n#[doc(hidden)] {methods}"))?;
    if public == hidden {
        invisible.push("hidden impl");
    }
    assert!(
        invisible.is_empty(),
        "missing API differences {invisible:?}"
    );
    for (before, after) in [
        ("fn private_detail", "pub fn private_detail"),
        ("pub use first::Note as Alias;", ""),
        ("pub use first", "pub use second"),
        ("count: u8", "count: u16"),
        ("Output = u8", "Output = u16"),
        ("#[doc(hidden)]", ""),
        (
            "pub struct Handle",
            "#[derive(PartialEq)] pub struct Handle",
        ),
    ] {
        assert_ne!(
            original,
            run(&base, &SAMPLE.replace(before, after))?,
            "{before} -> {after}"
        );
    }
    let broken = run(&base, &SAMPLE.replace("count: u8", "count: Unknown"))
        .unwrap_err()
        .to_string();
    assert!(broken.contains("Unknown"), "{broken}");
    assert_eq!(original, run(&base, SAMPLE)?);
    Ok(())
}

#[test]
fn bind_one_cargo_artifact_to_the_selected_package_target_and_features() -> Result<()> {
    let target = json!({
        "name": "adapter", "kind": ["lib"], "crate_types": ["lib"], "src_path": "src/lib.rs"
    });
    let package: Package = serde_json::from_value(json!({
        "name":"adapter", "version":"0.10.0", "id":"id#adapter",
        "manifest_path":"Cargo.toml", "features":{"opt":[]}, "targets":[target]
    }))?;
    let selection = Selection {
        name: "with-opt",
        args: vec!["--features".into(), "opt".into()],
        expected: Some(&["opt"]),
        facade: None,
    };
    let message = json!({
        "reason":"compiler-artifact", "package_id":"id#adapter", "manifest_path":"Cargo.toml",
        "target":target, "features":["opt"], "filenames":["doc/adapter.json"]
    });
    let verify = |messages: &str| {
        compiler::artifact(
            messages,
            &package,
            &package.targets[0],
            &selection,
            Path::new("doc/adapter.json"),
        )
    };
    let valid = message.to_string();
    assert_eq!(verify(&valid)?, ["opt"]);
    assert!(verify("").is_err());
    assert!(verify(&format!("{valid}\n{valid}")).is_err());
    for (key, value) in [
        ("/package_id", json!("dependency#adapter")),
        ("/manifest_path", json!("nested/Cargo.toml")),
        ("/target/name", json!("wrong")),
        ("/target/src_path", json!("src/moved.rs")),
        ("/target/kind/0", json!("proc-macro")),
        ("/target/crate_types/0", json!("cdylib")),
        ("/features", json!([])),
        ("/filenames", json!(["other/adapter.json"])),
        ("/filenames", json!(["doc/adapter.json", "doc/other.json"])),
        ("/reason", json!("compiler-message")),
    ] {
        let mut altered = message.clone();
        *altered.pointer_mut(key).unwrap() = value;
        assert!(verify(&altered.to_string()).is_err(), "accepted {key}");
    }
    Ok(())
}

#[test]
fn hidden_macro_entry_points_have_a_separate_disposition() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut policy = Policy::load(root)?;
    let selection = compiler::selections("adze").remove(0);
    for (path, visible) in [
        ("adze::Extract::__adze_extract", "intended"),
        (
            "adze::document::typed_conversion::selected_vector",
            "experimental",
        ),
    ] {
        let entry = format!("function {path} {{}}");
        let hidden = policy
            .classify(
                "adze",
                &selection,
                &format!("hidden-{entry}"),
                &BTreeSet::new(),
            )?
            .unwrap();
        assert!(hidden.starts_with("macro-only -> macro-only "), "{hidden}");
        let documented = policy
            .classify("adze", &selection, &entry, &BTreeSet::new())?
            .unwrap();
        assert!(documented.starts_with(visible), "{documented}");
    }
    assert!(
        policy
            .classify(
                "adze",
                &selection,
                "function adze::new_root {}",
                &BTreeSet::new()
            )?
            .is_none()
    );
    Ok(())
}

#[test]
fn descendants_require_a_hidden_ancestor_in_the_same_selection() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut policy = Policy::load(root)?;
    let selection = compiler::selections("adze").remove(0);
    let entry = "function adze::optimizations::PerfStats::new {}";
    let lines = ["hidden-module adze::optimizations".to_owned()];
    let hidden = hidden_modules(&lines)?;
    let class = policy
        .classify("adze", &selection, entry, &hidden)?
        .unwrap();
    assert!(class.starts_with("accidental -> not-public "), "{class}");
    for lines in [
        vec![],
        vec!["module adze::optimizations".to_owned()],
        vec!["hidden-module adze::optimization".to_owned()],
    ] {
        let modules = hidden_modules(&lines)?;
        assert!(
            policy
                .classify("adze", &selection, entry, &modules)?
                .is_none()
        );
    }
    // A glob re-export inside the module carries the module's own path.
    let glob = "reexport adze::optimizations -> other::*";
    assert!(
        policy
            .classify("adze", &selection, glob, &hidden)?
            .is_some()
    );
    assert!(
        policy
            .classify("adze", &selection, glob, &BTreeSet::new())?
            .is_none()
    );
    let alias = "reexport adze::NewVisible -> crate::optimizations::PerfStats = adze::optimizations::PerfStats";
    assert!(
        policy
            .classify("adze", &selection, alias, &hidden)?
            .is_none()
    );
    Ok(())
}
