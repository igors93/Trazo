//! On Windows, embeds `installer/trazo.ico` and `VERSIONINFO` into `trazo.exe`
//! so Windows Explorer, Alt+Tab, shortcuts and `.trazo` file associations show
//! the Trazo mark without needing a running window.
//!
//! On other targets (or local toolchains without a resource compiler), this
//! emits a warning instead of breaking builds unless `TRAZO_REQUIRE_WINRES` is set.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=installer/trazo.ico");
    println!("cargo:rerun-if-env-changed=TRAZO_REQUIRE_WINRES");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let mut res = winresource::WindowsResource::new();
    res.set_icon("installer/trazo.ico")
        .set("ProductName", "Trazo")
        .set(
            "FileDescription",
            "Trazo — Planejamento arquitetônico e verificação residencial",
        )
        .set("CompanyName", "Trazo Contributors")
        .set(
            "LegalCopyright",
            "Copyright (c) Trazo Contributors. MIT OR Apache-2.0.",
        )
        .set("OriginalFilename", "trazo.exe")
        .set("InternalName", "trazo");

    if let Err(e) = res.compile() {
        if std::env::var_os("TRAZO_REQUIRE_WINRES").is_some() {
            eprintln!("embedding Windows resources failed: {e}");
            std::process::exit(1);
        }
        println!("cargo:warning=trazo.exe built without icon/version resources: {e}");
    }
}
