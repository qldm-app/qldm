fn main() {
    println!("cargo::rerun-if-changed=assets/app.ico");
    println!("cargo::rerun-if-changed=assets/app.manifest");
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        winresource::WindowsResource::new()
            .set_icon("assets/app.ico")
            .set_manifest_file("assets/app.manifest")
            .set("ProductName", "QaisLaib Download Manager")
            .set("FileDescription", "QaisLaib Download Manager")
            .set("LegalCopyright", "Copyright (c) 2026 Muhammad Qaisar Ali")
            .compile()
            .expect("the Windows resource compiler (rc.exe) of the C++ Build Tools");
    }
}
