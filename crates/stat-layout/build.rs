//! Compile the actual stat encoder independently of the native syscall layer.
use std::path::PathBuf;

fn read(file: &str) -> String {
    let source = format!("upstream/crates/moonrun/src/filesystem/{file}");
    println!("cargo:rerun-if-changed={source}");
    std::fs::read_to_string(&source).expect("run scripts/sync-upstream.ts")
}

fn section<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
    let rest = &source[source.find(start).expect("stat section start")..];
    &rest[..rest.find(end).expect("stat section end")]
}

fn main() {
    println!("cargo:rustc-cfg=unix");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let stat = read("os/stat.rs");
    let definitions = section(&stat, "pub(in crate::filesystem) const KIND:", "pub(in crate::filesystem) fn query_handle");
    let metadata = read("metadata/mod.rs");
    let codes = section(&metadata, "pub(super) const FILE_KIND_UNKNOWN:", "// Callers authorize");
    let function = &metadata[metadata.find("pub(super) fn file_kind_code(").expect("file_kind_code")..];
    let function = &function[..function.find("\n}\n").expect("end of file_kind_code") + 3];
    let job = read("job/stat.rs");
    let encoder = section(&job, "pub(super) const STAT_FILE_KIND:", "pub(super) fn run_fstatx_job(");
    std::fs::write(out.join("stat_types.rs"), definitions).unwrap();
    std::fs::write(out.join("kinds.rs"), format!("{codes}\n{function}")).unwrap();
    std::fs::write(out.join("pack.rs"), encoder).unwrap();
}
