//! Compresses the embedded VData history asset at compile time so the
//! release binary stores a gzip stream rather than 10 MB of raw index bytes.

use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use flate2::Compression;
use flate2::write::GzEncoder;

fn main() {
    println!("cargo:rerun-if-changed=assets/vdata-history.bin");
    let raw = fs::read("assets/vdata-history.bin")
        .unwrap_or_else(|e| panic!("failed to read assets/vdata-history.bin: {e}"));
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR must be set"));
    let out_path = out_dir.join("vdata-history.bin.gz");
    let file = File::create(&out_path)
        .unwrap_or_else(|e| panic!("failed to create {}: {e}", out_path.display()));
    let mut encoder = GzEncoder::new(BufWriter::new(file), Compression::best());
    encoder
        .write_all(&raw)
        .unwrap_or_else(|e| panic!("failed to compress vdata-history.bin: {e}"));
    encoder
        .finish()
        .unwrap_or_else(|e| panic!("failed to finalize vdata-history.bin.gz: {e}"));
}
