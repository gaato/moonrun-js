//! JS hosts do not expose native openat handles. Authorize each entry before
//! asking the host to remove a tree. Never descend into symbolic links.
use super::{FsError, HostFs};
use crate::filesystem::{FsOperation, FsPath, FsTarget};
use crate::os::fs;
use std::path::Path;

impl HostFs {
    pub(crate) fn remove_directory_all(&self, path: &Path) -> Result<(), FsError> {
        let root = self.resolve_path(path.as_os_str());
        let mut pending = vec![Path::new(&root).to_owned()];
        while let Some(entry) = pending.pop() {
            let name = FsPath::Cwd(entry.as_os_str());
            self.authorize(FsOperation::RemoveEntry(name))?;
            let metadata = fs::symlink_metadata(&entry)?;
            if metadata.is_dir() && !metadata.is_symlink() {
                self.authorize(FsOperation::ListDirectory(FsTarget::Path(name)))?;
                for child in fs::read_dir(&entry)? {
                    pending.push(child?.path());
                }
            }
        }
        Ok(fs::remove_dir_all(root)?)
    }
}
