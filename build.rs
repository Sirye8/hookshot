fn main() {
    println!("cargo:rerun-if-changed=assets/hookshot.rc");
    println!("cargo:rerun-if-changed=assets/hookshot.ico");
    embed_resource::compile("assets/hookshot.rc", embed_resource::NONE).manifest_optional().unwrap();
}
