//! Generates compile-time verified message catalogs from `locales/` and
//! embeds Windows PE metadata and the application icon on Windows targets.

use std::env;
use std::path::{Path, PathBuf};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR missing"));
    rune_i18n::codegen::generate(Path::new("locales"), &out).expect("generate rune-i18n catalogs");

    #[cfg(windows)]
    embed_windows_resources();
}

#[cfg(windows)]
fn embed_windows_resources() {
    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    println!("cargo:rerun-if-changed=../../packaging/windows/shiv.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("../../packaging/windows/shiv.ico")
        .set("ProductName", "Shiv")
        .set("FileDescription", "Shiv — Deadlock mod manager")
        .set("CompanyName", "baxter-society")
        .set("OriginalFilename", "shiv.exe")
        .set("InternalName", "shiv")
        .set(
            "LegalCopyright",
            "Copyright (c) Shiv contributors (GPL-3.0)",
        );
    res.compile().expect("compile Windows resources");
}
