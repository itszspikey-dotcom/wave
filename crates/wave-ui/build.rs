fn main() {
    // Resource 1 is the icon GPUI, the tray and Explorer use.
    println!("cargo:rerun-if-changed=wave.ico");
    embed_resource::compile("wave.rc", embed_resource::NONE)
        .manifest_required()
        .expect("embed wave.ico");
}
