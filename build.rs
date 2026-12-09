// Puts the Hanap icon inside hanap.exe (Explorer, shortcuts, taskbar pins).
fn main() {
    println!("cargo:rerun-if-changed=assets/hanap.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/hanap.ico");
        if let Err(e) = res.compile() {
            panic!("could not add the icon to hanap.exe: {}", e);
        }
    }
}
