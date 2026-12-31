fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "linux") {
        // Some packages contain libraries, see installer/package.sh. The old kind of path also applies to their dependencies.
        println!("cargo::rustc-link-arg-bins=-Wl,--disable-new-dtags,-rpath,$ORIGIN/lib");
    }
    println!("cargo::rerun-if-changed=../desktop/assets/app.ico");
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        winresource::WindowsResource::new()
            .set_icon("../desktop/assets/app.ico")
            .set("ProductName", "QaisLaib Download Manager")
            .set("FileDescription", "QaisLaib Download Manager")
            .set("LegalCopyright", "Copyright (c) 2026 Muhammad Qaisar Ali")
            .compile()
            .expect("the Windows resource compiler (rc.exe) of the C++ Build Tools");
    }
}
