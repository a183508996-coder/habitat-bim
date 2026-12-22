fn main() {
    println!("cargo:rerun-if-changed=assets/habitat-bim.rc");
    println!("cargo:rerun-if-changed=assets/habitat-bim.ico");
    embed_resource::compile_for(
        "assets/habitat-bim.rc",
        ["habitat-bim"],
        embed_resource::NONE,
    )
    .manifest_required()
    .expect("compile the Windows application icon");
}
