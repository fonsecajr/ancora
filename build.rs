//! Embute no executável o manifest (comctl32 v6 = controles com o visual do
//! Windows 11, e DPI por monitor) e o ícone da âncora.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=assets/ancora.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_manifest_file("app.manifest")
            .set_icon("assets/ancora.ico")
            .compile()
            .expect("falha ao embutir manifest e ícone");
    }
}
