// Puts the Hanap icon and version inside hanap.exe (Explorer, shortcuts, taskbar pins),
// and gives the program the git build id. The version has ONE source: Cargo.toml.
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=assets/hanap.ico");

    // Re-run when the checked-out commit changes (new commit, branch switch).
    println!("cargo:rerun-if-changed=.git/HEAD");
    println!("cargo:rerun-if-changed=.git/packed-refs");
    if let Ok(head) = std::fs::read_to_string(".git/HEAD") {
        if let Some(r) = head.trim().strip_prefix("ref: ") {
            println!("cargo:rerun-if-changed=.git/{}", r);
        }
    }
    let build = Command::new("git")
        .args(["rev-parse", "--short=7", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "nogit".to_string());
    println!("cargo:rustc-env=HANAP_BUILD={}", build);

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/hanap.ico");
        // FileVersion / ProductVersion come from CARGO_PKG_VERSION automatically.
        res.set("ProductName", "Hanap");
        res.set("FileDescription", "Hanap");
        res.set("ProductVersion", &format!("{} ({})", std::env::var("CARGO_PKG_VERSION").unwrap_or_default(), build));
        if let Err(e) = res.compile() {
            panic!("could not add the icon to hanap.exe: {}", e);
        }
    }
}
