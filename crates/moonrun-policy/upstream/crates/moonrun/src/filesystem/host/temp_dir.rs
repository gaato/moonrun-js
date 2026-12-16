//! The kernel handles temporary paths. Keep the Unix convention in HostFs too.
use super::FsError;
use crate::runtime::Env;
use std::ffi::OsString;

pub(super) fn resolve(environment: &Env) -> Result<OsString, FsError> {
    let mut dir = environment.get("TMPDIR".as_ref()).filter(|v| !v.is_empty()).unwrap_or_else(|| "/tmp/".into());
    if !dir.as_encoded_bytes().ends_with(b"/") { dir.push("/"); }
    Ok(dir)
}
