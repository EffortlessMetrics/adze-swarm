//! Native toolchain fixture. Only the integration test compiles this file.
use std::env;
use std::fs;
use std::io::Write;
use std::process::Command;
use std::time::Duration;

#[cfg(windows)]
static SWALLOW_MARKER: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    #[link_name = "SetConsoleCtrlHandler"]
    fn set_console_handler(handler: Option<unsafe extern "system" fn(u32) -> i32>, add: i32)
    -> i32;
}

#[cfg(windows)]
unsafe extern "system" fn swallow_group_break(event: u32) -> i32 {
    // Swallow Ctrl-C (0) and Ctrl-Break (1) so a group event addressed at a
    // doctor child cannot kill the probe directly. Other events keep the
    // default disposition.
    if event != 0 && event != 1 {
        return 0;
    }
    if let Some(marker) = SWALLOW_MARKER.get() {
        // Best effort: proves the event reached a live probe. The direct
        // probe test polls for this file; the doctor test never waits on it
        // (the doctor may win the race to stop the probe).
        let _ = fs::write(marker, b"swallowed");
    }
    1
}

fn hold() {
    let path = env::var_os("ADZE_FIXTURE_LEASE").unwrap();
    #[cfg(windows)]
    {
        // Install the swallow handler before the lease is visible so no group
        // event can kill the probe directly: with the handler present the
        // doctor must stop the probe through job cleanup (non-vacuous), and
        // the fixture-level test can prove the event reached a live probe.
        // Best effort: without a console the install fails and the probe
        // simply holds; event delivery then fails too and the tests skip.
        let _ = SWALLOW_MARKER.set(std::path::Path::new(&path).with_extension("swallowed"));
        // SAFETY: static handler with static lifetime; fixture process only.
        unsafe {
            set_console_handler(Some(swallow_group_break), 1);
        }
    }
    let mut file = fs::File::create(path).unwrap();
    file.lock().unwrap();
    file.write_all(b"running").unwrap();
    file.flush().unwrap();
    std::thread::sleep(Duration::from_secs(45));
    drop(file);
}

/// Stand in for rustc compiling and linking doctor's empty program.
fn link(mode: &str) {
    let source = env::args().next_back().unwrap();
    assert_eq!(fs::read_to_string(source).unwrap(), "fn main() {}\n");
    match mode {
        "# no-linker" => eprintln!("error: linker `sensitive-canary` not found"),
        "# broken-linker" => {
            eprintln!("error: linking with `sensitive-canary` failed: exit status: 1");
        }
        "# unstartable-linker" => {
            eprintln!("error: could not exec the linker `sensitive-canary`");
        }
        "# no-std" => eprintln!("error[E0463]: can't find crate for `std` sensitive-canary"),
        // The probe runs in the project. No entry may point into it.
        _ => {
            let path = env::var_os("PATH").unwrap();
            assert!(env::split_paths(&path).all(|entry| entry.is_absolute()));
            return;
        }
    }
    std::process::exit(1);
}

fn main() {
    if env::args().nth(1).as_deref() == Some("--hold") {
        return hold();
    }
    let exe = env::current_exe().unwrap();
    let program = exe.file_stem().unwrap().to_str().unwrap();
    let scenario = fs::read_to_string(".cargo/config.toml").unwrap_or_default();
    let mode = scenario.lines().next().unwrap_or_default();
    if program == "rustc" && env::args().any(|arg| arg.starts_with("--crate-name")) {
        return link(mode);
    }
    assert_eq!(env::args().skip(1).collect::<Vec<_>>(), ["--version"]);
    match mode {
        "# good"
        | "# no-linker"
        | "# broken-linker"
        | "# unstartable-linker"
        | "# no-std"
        | "# held"
        | "# timeout"
        | "# silent" => {}
        // Stand in for a rustup proxy: the inherited override wins over the
        // project's own selection, which is the final 1.95.0 line.
        "# override" => match env::var("RUSTUP_TOOLCHAIN").as_deref() {
            Ok("newer") => return println!("{program} 1.96.0 (abcde0123 2026-05-01)"),
            Ok("old") => return println!("{program} 1.42.0 (abcde0123 2020-01-01)"),
            Ok("broken") => std::process::exit(13),
            Ok(other) => panic!("unexpected override {other}"),
            Err(_) => {}
        },
        "# old" => return println!("{program} 1.42.0 (abcde0123 2020-01-01)"),
        "# old-cargo" if program == "cargo" => return println!("cargo 1.70.0"),
        "# old-cargo" => {}
        "# malformed" => return println!("not-{program} 99.0.0"),
        "# unstable" => return println!("{program} 1.99.0-nightly"),
        "# custom" => return println!("{program} 1.99.0+custom"),
        "# bad-month" => return println!("{program} 1.99.0 (abcde0123 2026-99-99)"),
        "# bad-day" => return println!("{program} 1.99.0 (abcde0123 2026-04-31)"),
        "# non-leap" => return println!("{program} 1.99.0 (abcde0123 2100-02-29)"),
        "# leap" => return println!("{program} 1.99.0 (abcde0123 2000-02-29)"),
        "# short-stable" => return println!("{program} 1.99.0"),
        "# garbage" => return println!("{program} 1.99.0\nunexpected"),
        "# stdout" => return println!("{program} 1.99.0 {}", "x".repeat(32768)),
        "# stderr" => eprintln!("sensitive-canary{}", "x".repeat(32768)),
        "# nonzero" => {
            eprintln!("sensitive-canary");
            std::process::exit(13);
        }
        _ => std::process::exit(33),
    }
    if program == "rustc" && mode == "# timeout" {
        eprintln!("sensitive-canary");
        return hold();
    }
    if program == "rustc" && matches!(mode, "# held" | "# silent") {
        // A descendant can retain the lease with or without the output pipes.
        // Wait until the lock is held before the successful leader exits.
        let mut child = Command::new(&exe);
        child.arg("--hold");
        if mode == "# silent" {
            child
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
        }
        let _child = child.spawn().unwrap();
        let path = env::var_os("ADZE_FIXTURE_LEASE").unwrap();
        while !fs::read(&path).is_ok_and(|value| value == b"running") {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    assert_eq!(env::var("CARGO_NET_OFFLINE").as_deref(), Ok("true"));
    assert_eq!(env::var("RUSTUP_AUTO_INSTALL").as_deref(), Ok("0"));
    println!("{program} 1.95.0 (abcde0123 2026-04-01)");
}
