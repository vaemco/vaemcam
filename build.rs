fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/vaemcam.rc");
    println!("cargo:rerun-if-changed=assets/vaemcam.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let assets_dir = std::path::Path::new("assets");
        embed_resource::compile(
            assets_dir.join("vaemcam.rc"),
            embed_resource::ParamsIncludeDirs([assets_dir]),
        )
        .manifest_optional()
        .expect("failed to compile Windows resource file");
    }
}
