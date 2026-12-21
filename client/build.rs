// Embeds the app icon and version info into macremote-client.exe.
fn main() {
    println!("cargo:rerun-if-changed=../assets/icons/macremote.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../assets/icons/macremote.ico")
            .set("ProductName", "MacRemote")
            .set("FileDescription", "MacRemote — bureau à distance du Mac")
            .set("OriginalFilename", "macremote-client.exe");
        res.compile().expect("embed Windows resources (needs the Windows SDK's rc.exe)");
    }
}
