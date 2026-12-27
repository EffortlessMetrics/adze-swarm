use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=src/lib.rs");
    // SAFETY: A build script changes its environment before it starts a thread.
    unsafe {
        std::env::set_var("ADZE_USE_PURE_RUST", "1");
    }
    adze_tool::build_parsers(&PathBuf::from("src/lib.rs"));
}
