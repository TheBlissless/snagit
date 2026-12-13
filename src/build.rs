fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/icon.rc");
        println!("cargo:rerun-if-changed=assets/icon.ico");
        if std::path::Path::new("assets/icon.ico").exists() {
            embed_resource::compile("assets/icon.rc", embed_resource::NONE)
                .manifest_optional()
                .unwrap();
        }
    }
}