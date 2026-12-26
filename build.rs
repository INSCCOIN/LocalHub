fn main() {
    println!("cargo:rerun-if-changed=ui");
    println!("cargo:rerun-if-changed=assets");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/localhub.ico")
            .set("ProductName", "LocalHub")
            .set("FileDescription", "LocalHub")
            .set("LegalCopyright", "MIT License")
            .set_manifest(include_str!("assets/app.manifest"));
        r.compile().expect("Windows resources");
    }
}
