use std::{env, path::Path};

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=assets/app.ico");
    println!("cargo:rerun-if-env-changed=ASSISTOOLS_SKIP_MANIFEST");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // The UAC manifest is required by the application, but it prevents Windows
    // from launching the generated test harness without an interactive prompt.
    // Tests may opt out explicitly; normal and release builds keep elevation.
    if env::var_os("ASSISTOOLS_SKIP_MANIFEST").is_some() {
        return;
    }

    let mut resource = winres::WindowsResource::new();
    resource
        .set_manifest_file("app.manifest")
        .set("ProductName", "Assistools")
        .set("FileDescription", "Assistools")
        .set("CompanyName", "Assistools")
        .set("LegalCopyright", "Copyright (c) Assistools")
        .set("ProductVersion", "4.0.107.0")
        .set("FileVersion", "4.0.107.0");

    if Path::new("assets/app.ico").is_file() {
        resource.set_icon("assets/app.ico");
    }

    resource.compile().expect("l'integration des ressources Windows a echoue");
}
