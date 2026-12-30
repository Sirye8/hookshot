fn main() {
    println!("cargo:rerun-if-changed=assets/hookshot.rc");
    println!("cargo:rerun-if-changed=assets/hookshot.ico");
    embed_resource::compile("assets/hookshot.rc", embed_resource::NONE).manifest_optional().unwrap();
    // While Hookshot waits it draws nothing and sends nothing, so load the libraries for that on first use.
    // `main.rs` makes sure they come from System32.
    if std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|e| e == "msvc") {
        for dll in ["winhttp", "dwrite", "d3d11", "d2d1", "dxgi", "dcomp", "coremessaging", "winmm", "crypt32"] {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}.dll");
        }
        // The test program leaves some of them out.
        println!("cargo:rustc-link-arg-bins=/IGNORE:4199");
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
}
