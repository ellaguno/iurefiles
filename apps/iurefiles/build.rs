//! Icono y datos de versión del `.exe`: lo que muestran el Explorador y «Propiedades».

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/iurefiles.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/iurefiles.ico")
        .set("ProductName", "IureFiles")
        .set("FileDescription", "IureFiles")
        .set("CompanyName", "Iurefficient")
        .set("LegalCopyright", "Apache-2.0")
        .set("OriginalFilename", "iurefiles.exe")
        .set("InternalName", "iurefiles");
    // Sin la herramienta de recursos sale sin icono, pero sale.
    if let Err(e) = res.compile() {
        println!("cargo:warning=iurefiles.exe queda sin icono ({e})");
    }
}
