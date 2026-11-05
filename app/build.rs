fn main() {
    // The fonts and images go into the exe, so the installed app needs no
    // files beside it.
    let config = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui/island.slint", config).expect("ui/island.slint");
    // nimbus.exe's icon (nimbus.ico, scripts/make-icon.ps1) and its manifest,
    // with the package identity (nimbus.exe.manifest).
    println!("cargo:rerun-if-changed=nimbus.rc");
    println!("cargo:rerun-if-changed=nimbus.ico");
    println!("cargo:rerun-if-changed=nimbus.exe.manifest");
    embed_resource::compile("nimbus.rc", embed_resource::NONE).manifest_required().unwrap();
}
