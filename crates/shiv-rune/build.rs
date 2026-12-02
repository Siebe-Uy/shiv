//! Generates compile-time verified message catalogs from `locales/`.

use std::env;
use std::path::{Path, PathBuf};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR missing"));
    rune_i18n::codegen::generate(Path::new("locales"), &out).expect("generate rune-i18n catalogs");
}
