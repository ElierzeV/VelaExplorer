fn main() {
    println!("cargo:rerun-if-changed=recursos");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("recursos/vela.ico");
        r.set_manifest_file("recursos/vela.manifest");
        r.set("ProductName", "Vela");
        r.set("FileDescription", "Vela");
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") && !cfg!(windows) {
            r.set_windres_path("x86_64-w64-mingw32-windres");
            r.set_ar_path("x86_64-w64-mingw32-ar");
        }
        r.compile().expect("no se pudieron compilar los recursos");
    }
}
