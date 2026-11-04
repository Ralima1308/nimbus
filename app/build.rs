fn main() {
    slint_build::compile("ui/island.slint").expect("ui/island.slint");
    // nimbus.exe's icon (nimbus.ico, scripts/make-icon.ps1) and its manifest,
    // with the package identity (nimbus.exe.manifest).
    println!("cargo:rerun-if-changed=nimbus.rc");
    println!("cargo:rerun-if-changed=nimbus.ico");
    println!("cargo:rerun-if-changed=nimbus.exe.manifest");
    embed_resource::compile("nimbus.rc", embed_resource::NONE).manifest_required().unwrap();
}
