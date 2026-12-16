//! Map kernel payloads to the operations in moonrun filesystem/job/runner.rs.
//! The native resource table lives in the TS kernel. A grant comes back as
//! access bits captured on open. Only a relative lookup through a directory
//! needs its base path, never a metadata or locking check on the file itself.

use super::{
    CreateMode, FileGrant, FsError, FsOperation as Op, FsPath, FsTarget, HostFs, OpenAccess, os,
};
use crate::policy::AccessRights;
use std::ffi::OsStr;
use std::path::Path;

const STAT_FILE_KIND: u32 = 0x0001;
const STAT_OPEN_IDENTITY: u32 = STAT_FILE_KIND | 0x0004 | 0x0008;

pub(crate) fn acquired(bits: u32) -> FileGrant {
    FileGrant::acquired(match bits {
        1 => AccessRights::READ,
        2 => AccessRights::WRITE,
        3 => AccessRights::READ_WRITE,
        _ => AccessRights::NONE,
    })
}

pub(crate) fn bits(rights: AccessRights) -> u8 {
    u8::from(rights.contains(AccessRights::READ))
        | (u8::from(rights.contains(AccessRights::WRITE)) << 1)
}

fn rename<'a>(source: &'a OsStr, destination: &'a OsStr, replace: bool) -> Op<'a> {
    Op::Rename {
        source: FsPath::Cwd(source),
        destination: FsPath::Cwd(destination),
        options: os::RenameOptions {
            replace,
            cross_device: os::CrossDevice::Reject,
        },
    }
}

pub(crate) enum Job<'a> {
    Open {
        path: &'a OsStr,
        access: i32,
        create: i32,
        append: bool,
        mask: u32,
    },
    FileMetadata(FileGrant, Option<u32>),
    PathMetadata {
        parent: Option<Option<&'a Path>>,
        path: &'a OsStr,
        follow: bool,
    },
    Read(&'a OsStr),
    Watch(&'a OsStr),
    Access(&'a OsStr, i32),
    Chmod(&'a OsStr),
    Lock(FileGrant, bool),
    Remove(&'a OsStr),
    Rename(&'a OsStr, &'a OsStr, bool),
    Symlink(&'a OsStr, &'a OsStr),
    Mkdir(&'a OsStr, u32),
    Rmdir(&'a OsStr),
    Flush(FileGrant),
    ListDirectory(FileGrant),
    ReadResource(FileGrant),
    WriteResource(FileGrant),
}

impl Job<'_> {
    pub(crate) fn check_policy(&self, fs: &HostFs) -> Result<AccessRights, FsError> {
        let joined;
        let operation = match self {
            Self::Open {
                path,
                access,
                create,
                append,
                mask,
            } => Op::Open {
                path: FsPath::Cwd(path),
                access: match access {
                    0 => Some(OpenAccess::Read),
                    1 => Some(OpenAccess::Write),
                    2 => Some(OpenAccess::ReadWrite),
                    3 => Some(OpenAccess::ListDirectory),
                    _ => None,
                },
                create: match create {
                    0 => Some(CreateMode::Open),
                    1 => Some(CreateMode::Truncate),
                    2 => Some(CreateMode::Create),
                    3 => Some(CreateMode::CreateOrTruncate),
                    4 => Some(CreateMode::Exclusive),
                    _ => None,
                },
                append: *append,
                read_metadata: mask & !STAT_OPEN_IDENTITY != 0,
            },
            Self::FileMetadata(file, Some(STAT_FILE_KIND)) => Op::Kind(FsTarget::File(file)),
            Self::FileMetadata(file, _) => Op::Metadata(FsTarget::File(file)),
            Self::PathMetadata {
                parent,
                path,
                follow,
            } => {
                let target = match parent {
                    None => FsPath::Cwd(path),
                    Some(Some(base)) => {
                        joined = base.join(path);
                        FsPath::Cwd(joined.as_os_str())
                    }
                    // Unknown parent: do not fall back to cwd. The directory
                    // adapter refuses to recover a path from an invalid handle.
                    Some(None) => FsPath::AtHandle {
                        directory: -1,
                        path,
                    },
                };
                if *follow {
                    Op::Metadata(FsTarget::Path(target))
                } else {
                    Op::InspectEntry(target)
                }
            }
            Self::Read(path) => Op::Read(FsPath::Cwd(path)),
            Self::Watch(path) => Op::Watch(FsTarget::Path(FsPath::Cwd(path))),
            Self::Access(path, access) => Op::AccessCheck {
                path: FsPath::Cwd(path),
                access: *access,
            },
            Self::Chmod(path) => Op::Chmod(FsPath::Cwd(path)),
            Self::Lock(file, exclusive) => Op::Lock {
                file,
                exclusive: *exclusive,
            },
            Self::Remove(path) => Op::RemoveEntry(FsPath::Cwd(path)),
            Self::Rename(from, to, replace) => rename(from, to, *replace),
            Self::Symlink(path, target) => Op::CreateSymlink {
                path: FsPath::Cwd(path),
                target,
                force_symlink: false,
            },
            Self::Mkdir(path, mode) => Op::CreateDirectory {
                path: FsPath::Cwd(path),
                mode: Some(*mode),
            },
            Self::Rmdir(path) => Op::RemoveDirectory(FsPath::Cwd(path)),
            Self::Flush(file) => Op::Flush(file),
            Self::ListDirectory(file) => Op::ListDirectory(FsTarget::File(file)),
            Self::ReadResource(file) => Op::ReadResource(file),
            Self::WriteResource(file) => Op::WriteResource(file),
        };
        fs.authorize(operation)
    }
}

/// The authorization each WASI path operation performs through HostFs (moon 454d7df
/// `wasi/mod.rs`): `base` is the directory descriptor's path, `path` the guest's path
/// relative to it, `host_path` the resolved host path. moonrun-js performs the
/// operation itself after this check.
pub(crate) enum WasiCheck<'a> {
    /// `HostFs::open_file_at` with these `FileOpenOptions` (read, any write effect).
    OpenFileAt {
        base: &'a Path,
        path: &'a OsStr,
        read: bool,
        write: bool,
    },
    /// `HostFs::open_directory_at`.
    OpenDirectoryAt { base: &'a Path, path: &'a OsStr },
    /// `HostFs::read_link`.
    ReadLink { host_path: &'a OsStr },
    /// `HostFs::create_directory`.
    CreateDirectory { host_path: &'a OsStr },
    /// `HostFs::rename`.
    Rename {
        old_host_path: &'a OsStr,
        new_host_path: &'a OsStr,
    },
    /// `HostFs::remove_directory_at` / `HostFs::unlink_file_at`.
    RemoveAt { base: &'a Path, path: &'a OsStr },
    /// `HostFs::read_directory`.
    ReadDirectory { host_path: &'a OsStr },
}

/// `relative_path(base, path)` of host/directory.rs for a Unix relative guest path: kept as is,
/// `.` when empty. (An absolute guest path resolves to itself.)
fn relative(path: &OsStr) -> &OsStr {
    if path.is_empty() {
        OsStr::new(".")
    } else {
        path
    }
}

pub(crate) fn check_wasi(filesystem: &HostFs, check: WasiCheck<'_>) -> Result<(), FsError> {
    let joined;
    let op = match check {
        WasiCheck::OpenFileAt {
            base,
            path,
            read,
            write,
        } => {
            joined = base.join(relative(path));
            Op::Open {
                path: FsPath::Cwd(joined.as_os_str()),
                access: Some(match (read, write) {
                    (true, true) => OpenAccess::ReadWrite,
                    (false, true) => OpenAccess::Write,
                    _ => OpenAccess::Read,
                }),
                create: Some(CreateMode::Open),
                append: false,
                read_metadata: false,
            }
        }
        WasiCheck::OpenDirectoryAt { base, path } => {
            joined = base.join(relative(path));
            Op::ListDirectory(FsTarget::Path(FsPath::Cwd(joined.as_os_str())))
        }
        WasiCheck::ReadLink { host_path } => Op::InspectEntry(FsPath::Cwd(host_path)),
        WasiCheck::CreateDirectory { host_path } => Op::CreateDirectory {
            path: FsPath::Cwd(host_path),
            mode: None,
        },
        WasiCheck::Rename {
            old_host_path,
            new_host_path,
        } => rename(old_host_path, new_host_path, true),
        WasiCheck::RemoveAt { base, path } => {
            joined = base.join(relative(path));
            Op::RemoveEntry(FsPath::Cwd(joined.as_os_str()))
        }
        WasiCheck::ReadDirectory { host_path } => {
            Op::ListDirectory(FsTarget::Path(FsPath::Cwd(host_path)))
        }
    };
    filesystem.authorize(op).map(drop)
}
