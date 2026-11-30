// SPDX-License-Identifier: GPL-3.0-or-later

//! Generates the Rust for the service's collection messages (`collection2v2.proto`),
//! which librespot carries as a `.proto` file and does not compile itself.

use std::path::{Path, PathBuf};

fn main() {
    let protos =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../app/third_party/librespot/protocol/proto");
    let collection = protos.join("collection2v2.proto");
    println!("cargo:rerun-if-changed={}", collection.display());
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    protobuf_codegen::Codegen::new()
        .pure()
        .out_dir(&out)
        .include(&protos)
        .input(&collection)
        .run_from_script();
}
