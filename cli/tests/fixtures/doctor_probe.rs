//! Native toolchain fixture. Only the integration test compiles this file.
use std::env;
use std::fs;
use std::io::Write;
use std::process::Command;
use std::time::Duration;

fn hold() {
    let path = env::var_os("ADZE_FIXTURE_LEASE").unwrap();
    let mut file = fs::File::create(path).unwrap();
    file.lock().unwrap();
    file.write_all(b"running").unwrap();
    file.flush().unwrap();
    std::thread::sleep(Duration::from_secs(45));
    drop(file);
}

fn main() {
    if env::args().nth(1).as_deref() == Some("--hold") {
        return hold();
    }
    assert_eq!(env::args().skip(1).collect::<Vec<_>>(), ["--version"]);
    let exe = env::current_exe().unwrap();
    let program = exe.file_stem().unwrap().to_str().unwrap();
    let scenario = fs::read_to_string(".cargo/config.toml").unwrap_or_default();
    let mode = scenario.lines().next().unwrap_or_default();
    match mode {
        "# good" | "# held" | "# timeout" => {}
        "# old" => return println!("{program} 1.42.0 (abcde0123 2020-01-01)"),
        "# old-cargo" if program == "cargo" => return println!("cargo 1.70.0"),
        "# old-cargo" => {}
        "# malformed" => return println!("not-{program} 99.0.0"),
        "# unstable" => return println!("{program} 1.99.0-nightly"),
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
        return hold();
    }
    if program == "rustc" && mode == "# held" {
        // Leave the pipe open after the immediate child succeeds. Wait for
        // positive evidence that a live descendant owns the file lock.
        let _child = Command::new(&exe).arg("--hold").spawn().unwrap();
        let path = env::var_os("ADZE_FIXTURE_LEASE").unwrap();
        while !fs::read(&path).is_ok_and(|value| value == b"running") {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    assert_eq!(env::var("CARGO_NET_OFFLINE").as_deref(), Ok("true"));
    assert_eq!(env::var("RUSTUP_AUTO_INSTALL").as_deref(), Ok("0"));
    println!("{program} 1.95.0 (abcde0123 2026-04-01)");
}
