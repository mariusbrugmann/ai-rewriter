fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/app.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico")
            .set_manifest_file("assets/app.manifest")
            .set("ProductName", "AI Rewriter")
            .set("FileDescription", "AI Rewriter - a tiny bar that rewrites what you type")
            .set("LegalCopyright", "AI Rewriter");
        if let Err(e) = res.compile() {
            println!("cargo:warning=could not embed icon/manifest: {e}");
        }
    }
}
