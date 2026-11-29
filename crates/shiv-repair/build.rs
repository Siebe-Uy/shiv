//! Compresses the embedded VData history asset at compile time so the
//! release binary stores an LZMA2 stream rather than 10 MB of raw index bytes.

use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use lzma_rust2::{Lzma2Options, Lzma2Writer};

fn main() {
    println!("cargo:rerun-if-changed=assets/vdata-history.bin");
    let raw = fs::read("assets/vdata-history.bin")
        .unwrap_or_else(|e| panic!("failed to read assets/vdata-history.bin: {e}"));
    let raw_len = u32::try_from(raw.len()).expect("vdata-history.bin must fit in u32");
    let preset = if env::var("PROFILE").as_deref() == Ok("release") {
        6
    } else {
        1
    };
    let options = Lzma2Options::with_preset(preset);
    let dict_size = options.lzma_options.dict_size;

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR must be set"));
    let out_path = out_dir.join("vdata-history.bin.lzma2");
    let file = File::create(&out_path)
        .unwrap_or_else(|e| panic!("failed to create {}: {e}", out_path.display()));
    let mut writer = BufWriter::new(file);
    writer
        .write_all(&raw_len.to_le_bytes())
        .unwrap_or_else(|e| panic!("failed to write vdata-history.bin.lzma2 header: {e}"));
    writer
        .write_all(&dict_size.to_le_bytes())
        .unwrap_or_else(|e| panic!("failed to write vdata-history.bin.lzma2 dict header: {e}"));
    let mut encoder = Lzma2Writer::new(writer, options);
    encoder
        .write_all(&raw)
        .unwrap_or_else(|e| panic!("failed to compress vdata-history.bin: {e}"));
    let mut writer = encoder
        .finish()
        .unwrap_or_else(|e| panic!("failed to finalize vdata-history.bin.lzma2: {e}"));
    writer
        .flush()
        .unwrap_or_else(|e| panic!("failed to flush vdata-history.bin.lzma2: {e}"));
}
