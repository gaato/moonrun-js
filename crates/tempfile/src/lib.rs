//! `tempfile::tempfile()` for policy inheritance: the payload stays in memory; the host
//! materializes the descriptor for a child process itself.

pub fn tempfile() -> std::io::Result<os::MemFile> {
    Ok(os::MemFile::default())
}

// An in-memory transfer never creates a host file in the chosen directory.
pub fn tempfile_in(_dir: &std::path::Path) -> std::io::Result<os::MemFile> {
    tempfile()
}
