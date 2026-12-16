//! C ABI of moonrun-policy (the tls-engine style: inputs copied in through
//! `policy_alloc`, the variable-size result read through `policy_result_ptr`/`_len`,
//! state kept in this instance). Error chains are JSON arrays of strings, outermost
//! context first. Authorization results are `AsyncHostError` codes: 0 allowed,
//! 1 Fault, 2 Inval, 3 Io, 4 Badf, 5 PermissionDenied, 6 Native.
//!
//! Lengths of `usize::MAX` mean "absent" where an argument is optional.

use std::cell::RefCell;
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::sync::Arc;

use anyhow::Context;

use crate::async_host::{AsyncHostError, AsyncHostResult};
use crate::filesystem::{FileGrant, FsOperation, FsPath, HostFs, Job, PolicyAuthorizer};
use crate::os::unix::ffi::OsStrExt;
use crate::policy::{self, LoadedPolicy, NetOperation, NetPolicy, Policy, ProcessPolicy, ResolvedConnectRule};
use crate::runtime::{Env, WorkingDirectory};
use crate::unstable_api::bridge::{self, Results, WriteBytesError};

const ABSENT: usize = usize::MAX;
/// A file resource without a known directory base.
const NO_CANONICAL_PATH: usize = usize::MAX - 1;
/// A stdio Resource (`FileGrant::STDIO`).
const STDIO: usize = usize::MAX - 2;

struct Run {
    filesystem: HostFs,
    environment: Arc<Env>,
    net: Option<NetPolicy>,
    process: Option<ProcessPolicy>,
    resolved: Vec<ResolvedConnectRule>,
    inheritance: Option<Vec<u8>>,
    results: Results,
}

thread_local! {
    static RUN: RefCell<Option<Run>> = const { RefCell::new(None) };
    static RESULT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn set_result(bytes: Vec<u8>) {
    RESULT.with(|result| *result.borrow_mut() = bytes);
}

fn with_run<R>(f: impl FnOnce(&mut Run) -> R) -> R {
    RUN.with(|run| match run.borrow_mut().as_mut() {
        Some(run) => f(run),
        None => panic!("moonrun-policy: no run (call policy_load_* or policy_init_ambient first)"),
    })
}

unsafe fn input<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if len == 0 { &[] } else { unsafe { std::slice::from_raw_parts(ptr, len) } }
}

unsafe fn os_input<'a>(ptr: *const u8, len: usize) -> &'a OsStr {
    OsStr::from_bytes(unsafe { input(ptr, len) })
}

unsafe fn optional_os<'a>(ptr: *const u8, len: usize) -> Option<&'a OsStr> {
    (len != ABSENT).then(|| unsafe { os_input(ptr, len) })
}

/// The guest strings these imports receive are `string_lossy` values (always UTF-8).
unsafe fn str_input<'a>(ptr: *const u8, len: usize) -> &'a str {
    std::str::from_utf8(unsafe { input(ptr, len) }).unwrap_or_default()
}

fn host_code(result: AsyncHostResult<()>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(AsyncHostError::Fault) => 1,
        Err(AsyncHostError::Inval) => 2,
        Err(AsyncHostError::Io) => 3,
        Err(AsyncHostError::Badf) => 4,
        Err(AsyncHostError::PermissionDenied) => 5,
        Err(AsyncHostError::Native(_)) => 6,
    }
}

fn chain(error: &anyhow::Error) -> Vec<u8> {
    let chain: Vec<String> = error.chain().map(ToString::to_string).collect();
    serde_json::to_vec(&chain).unwrap_or_default()
}

#[unsafe(no_mangle)]
pub extern "C" fn policy_alloc(len: usize) -> *mut u8 {
    let mut buffer = Vec::<u8>::with_capacity(len);
    let ptr = buffer.as_mut_ptr();
    std::mem::forget(buffer);
    ptr
}

/// # Safety
/// `ptr`/`len` must come from `policy_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn policy_free(ptr: *mut u8, len: usize) {
    drop(unsafe { Vec::from_raw_parts(ptr, 0, len) });
}

#[unsafe(no_mangle)]
pub extern "C" fn policy_result_ptr() -> *const u8 {
    RESULT.with(|result| result.borrow().as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn policy_result_len() -> usize {
    RESULT.with(|result| result.borrow().len())
}

// ----- construction (moonrun `Engine::with_policy_file`, `RuntimeConfig::realize_policy`, `Runtime::new`) -----

const POLICY_CONTEXT: &str =
    "failed to load sandbox policy (experimental); run `moonrun --help` for policy format notes";

fn install(policy: Option<Policy>, environment: Env) {
    let inheritance = policy
        .as_ref()
        .and_then(|policy| policy.open_transfer(None).ok())
        .and_then(|transfer| transfer.read().ok());
    let environment = Arc::new(environment);
    let cwd = Arc::new(WorkingDirectory::Ambient);
    let authorizer = PolicyAuthorizer::new(policy.as_ref().map(Policy::filesystem), Arc::clone(&cwd), None);
    let filesystem = HostFs::new(authorizer, Arc::clone(&environment), cwd);
    RUN.with(|run| {
        *run.borrow_mut() = Some(Run {
            filesystem,
            environment,
            net: policy.as_ref().map(Policy::network),
            process: policy.as_ref().map(Policy::process),
            resolved: Vec::new(),
            inheritance,
            results: Results::default(),
        });
    });
}

thread_local! {
    /// The policy file read by `policy_select`, until `policy_realize` composes it.
    static SELECTED: RefCell<Option<LoadedPolicy>> = const { RefCell::new(None) };
}

/// `--policy PATH [--policy-source-dir DIR]` (`dir_len` ABSENT without the option):
/// moonrun reads and resolves the file while preparing the run, before the Wasm is
/// loaded (`RunOptions::with_policy_file_source_dir`). 0 = read (result: bit 0
/// `process.virtualize`, bit 1 `process.ipc`, as one byte); 1 = failed, result = the
/// error chain, outermost first.
///
/// # Safety
/// The buffers must come from `policy_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn policy_select(path: *const u8, path_len: usize, dir: *const u8, dir_len: usize) -> i32 {
    let path = Path::new(unsafe { os_input(path, path_len) });
    let dir = unsafe { optional_os(dir, dir_len) }.map(Path::new);
    match policy::read_file(path, dir).context(POLICY_CONTEXT) {
        Ok(selected) => {
            let session = u8::from(selected.virtualize) | (u8::from(selected.ipc) << 1);
            SELECTED.with(|slot| *slot.borrow_mut() = Some(selected));
            set_result(vec![session]);
            0
        }
        Err(error) => {
            set_result(chain(&error));
            1
        }
    }
}

/// `Runtime::new`: the source environment (ambient, or an owned snapshot of it for an
/// external child, `inherited_len` ABSENT otherwise), then `realize_policy`: decode the
/// inherited transfer, intersect the selected policy and provision Env. 0 = installed;
/// 1 = failed, result = the error chain.
///
/// # Safety
/// The buffer must come from `policy_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn policy_realize(inherited: *const u8, inherited_len: usize) -> i32 {
    let inherited = (inherited_len != ABSENT).then(|| unsafe { input(inherited, inherited_len) }.to_vec());
    let selected = SELECTED.with(|slot| slot.borrow_mut().take());
    let realized = (|| -> anyhow::Result<(Option<Policy>, Env)> {
        let source = if inherited.is_some() {
            Env::owned(Env::ambient().entries())?
        } else {
            Env::ambient()
        };
        (|| -> anyhow::Result<(Option<Policy>, Env)> {
            let inherited = inherited.map(policy::InheritedPolicyInput::Transfer);
            let policy = Policy::for_run(inherited.as_ref(), selected.as_ref().map(|s| &s.policy))?;
            let environment = match selected {
                Some(selected) => selected.environment.provision(&source)?,
                None => source,
            };
            Ok((policy, environment))
        })()
        .context(POLICY_CONTEXT)
    })();
    match realized {
        Ok((policy, environment)) => {
            install(policy, environment);
            set_result(Vec::new());
            0
        }
        Err(error) => {
            set_result(chain(&error));
            1
        }
    }
}

/// No policy: the Host Filesystem over the ambient environment, nothing is checked.
#[unsafe(no_mangle)]
pub extern "C" fn policy_init_ambient() {
    install(None, Env::ambient());
}

/// The payload a child moonrun receives (result). 0 = present, 1 = no policy.
#[unsafe(no_mangle)]
pub extern "C" fn policy_inheritance() -> i32 {
    with_run(|run| match &run.inheritance {
        Some(bytes) => {
            set_result(bytes.clone());
            0
        }
        None => 1,
    })
}

// ----- the Run's environment (`Env`) -----

/// Result: NUL-terminated `name=value` entries (`Env::entries`).
#[unsafe(no_mangle)]
pub extern "C" fn env_entries() {
    let entries = with_run(|run| run.environment.entries());
    let mut out = Vec::new();
    for (name, value) in entries {
        out.extend_from_slice(name.as_bytes());
        out.push(b'=');
        out.extend_from_slice(value.as_bytes());
        out.push(0);
    }
    set_result(out);
}

/// `Env::get`: 1 with the value as result, 0 when unset.
///
/// # Safety
/// The buffer must come from `policy_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn env_get(name: *const u8, len: usize) -> i32 {
    let name = unsafe { os_input(name, len) };
    match with_run(|run| run.environment.get(name)) {
        Some(value) => {
            set_result(value.as_bytes().to_vec());
            1
        }
        None => 0,
    }
}

/// `Env::set`: 0, or 1 with the `EnvError` text as result.
///
/// # Safety
/// The buffers must come from `policy_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn env_set(name: *const u8, name_len: usize, value: *const u8, value_len: usize) -> i32 {
    let name = unsafe { os_input(name, name_len) }.to_owned();
    let value = unsafe { os_input(value, value_len) }.to_owned();
    match with_run(|run| run.environment.set(name, value)) {
        Ok(()) => 0,
        Err(error) => {
            set_result(error.to_string().into_bytes());
            1
        }
    }
}

/// `Env::unset`: 0, or 1 with the `EnvError` text as result.
///
/// # Safety
/// The buffer must come from `policy_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn env_unset(name: *const u8, len: usize) -> i32 {
    let name = unsafe { os_input(name, len) };
    match with_run(|run| run.environment.unset(name)) {
        Ok(()) => 0,
        Err(error) => {
            set_result(error.to_string().into_bytes());
            1
        }
    }
}

// ----- Host Filesystem: the `__moonbit_fs_unstable` operations (unstable_api/filesystem.rs) -----

/// The legacy (panicking) operations: 0 = ok (value as result where there is one),
/// 1 = failed (result = the error text the import panics with).
fn legacy<T>(result: Result<T, String>, value: impl FnOnce(T) -> Vec<u8>) -> i32 {
    match result {
        Ok(v) => {
            set_result(value(v));
            0
        }
        Err(error) => {
            set_result(error.into_bytes());
            1
        }
    }
}

fn nothing(_: ()) -> Vec<u8> {
    Vec::new()
}

fn names(files: Vec<String>) -> Vec<u8> {
    let mut out = Vec::new();
    for file in files {
        out.extend_from_slice(file.as_bytes());
        out.push(0);
    }
    out
}

macro_rules! path_export {
    ($(#[$doc:meta])* $name:ident, |$fs:ident, $path:ident| $body:expr) => {
        $(#[$doc])*
        /// # Safety
        /// The buffer must come from `policy_alloc`.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name(path: *const u8, path_len: usize) -> i32 {
            let $path = unsafe { str_input(path, path_len) };
            with_run(|run| {
                let $fs = &run.filesystem;
                $body
            })
        }
    };
}

path_export!(hostfs_read_file_to_string, |fs, path| legacy(
    bridge::read_file_to_string(fs, path),
    String::into_bytes
));
path_export!(hostfs_create_dir, |fs, path| legacy(bridge::create_dir(fs, path), nothing));
path_export!(
    /// Result: NUL-terminated names.
    hostfs_read_dir,
    |fs, path| legacy(bridge::read_dir(fs, path), names)
);
path_export!(hostfs_is_file, |fs, path| i32::from(bridge::is_file(fs, path)));
path_export!(hostfs_is_dir, |fs, path| i32::from(bridge::is_dir(fs, path)));
path_export!(hostfs_remove_file, |fs, path| legacy(bridge::remove_file(fs, path), nothing));
path_export!(hostfs_remove_dir, |fs, path| legacy(bridge::remove_dir(fs, path), nothing));
path_export!(hostfs_path_exists, |fs, path| i32::from(bridge::path_exists(fs, path)));

/// # Safety
/// The buffers must come from `policy_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hostfs_write_string_to_file(path: *const u8, path_len: usize, data: *const u8, data_len: usize) -> i32 {
    let path = unsafe { str_input(path, path_len) };
    let contents = unsafe { str_input(data, data_len) };
    with_run(|run| legacy(bridge::write_string_to_file(&run.filesystem, path, contents), nothing))
}

/// `write_bytes_to_file`: the contents are decoded only after authorization. `data_len`
/// ABSENT means the guest value was not a byte array. 0 ok, 1 failed (result = text),
/// 2 = the value is not a byte array (the import panics with its own unwrap message).
///
/// # Safety
/// The buffers must come from `policy_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hostfs_write_bytes_to_file(path: *const u8, path_len: usize, data: *const u8, data_len: usize) -> i32 {
    let path = unsafe { str_input(path, path_len) };
    let result = with_run(|run| {
        bridge::write_bytes_to_file(&run.filesystem, path, || {
            (data_len != ABSENT).then(|| unsafe { input(data, data_len) }.to_vec())
        })
    });
    match result {
        Ok(()) => 0,
        Err(WriteBytesError::Fs(error)) => {
            set_result(error.into_bytes());
            1
        }
        Err(WriteBytesError::NotBytes) => 2,
    }
}

/// Core keeps a denied directory distinct from an empty legacy string.
#[unsafe(no_mangle)]
pub extern "C" fn core_current_dir() -> i32 {
    with_run(|run| host_code(run.filesystem.current_directory()
        .map(|dir| set_result(dir.as_os_str().as_bytes().to_vec()))
        .map_err(Into::into)))
}

/// Result: `UnstableFs::current_dir` (empty when denied).
#[unsafe(no_mangle)]
pub extern "C" fn hostfs_current_dir() {
    let dir = with_run(|run| bridge::current_dir(&run.filesystem));
    set_result(dir.into_bytes());
}

macro_rules! status_export {
    ($name:ident, $function:ident) => {
        /// Status-code operation; details through the `hostfs_*` getters.
        ///
        /// # Safety
        /// The buffer must come from `policy_alloc`.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name(path: *const u8, path_len: usize) -> i32 {
            let path = unsafe { str_input(path, path_len) };
            with_run(|run| bridge::$function(&run.filesystem, &mut run.results, path))
        }
    };
}

status_export!(hostfs_read_file_to_bytes_new, read_file_to_bytes_new);
status_export!(hostfs_create_dir_new, create_dir_new);
status_export!(hostfs_read_dir_new, read_dir_new);
status_export!(hostfs_is_file_new, is_file_new);
status_export!(hostfs_is_dir_new, is_dir_new);
status_export!(hostfs_remove_file_new, remove_file_new);
status_export!(hostfs_remove_dir_new, remove_dir_new);

/// `write_bytes_to_file_new`; when the guest value is not a byte array, `error` (with
/// `data_len` ABSENT) is the conversion message, reported only after authorization.
///
/// # Safety
/// The buffers must come from `policy_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hostfs_write_bytes_to_file_new(
    path: *const u8,
    path_len: usize,
    data: *const u8,
    data_len: usize,
    error: *const u8,
    error_len: usize,
) -> i32 {
    let path = unsafe { str_input(path, path_len) };
    with_run(|run| {
        bridge::write_bytes_to_file_new(&run.filesystem, &mut run.results, path, || {
            if data_len == ABSENT {
                Err(unsafe { str_input(error, error_len) }.to_owned())
            } else {
                Ok(unsafe { input(data, data_len) }.to_vec())
            }
        })
    })
}

/// Result: the last file content.
#[unsafe(no_mangle)]
pub extern "C" fn hostfs_file_content() {
    set_result(with_run(|run| run.results.file_content().to_vec()));
}

/// Result: the last directory listing, NUL-terminated names.
#[unsafe(no_mangle)]
pub extern "C" fn hostfs_dir_files() {
    set_result(with_run(|run| names(run.results.dir_files().to_vec())));
}

/// Result: the last error message.
#[unsafe(no_mangle)]
pub extern "C" fn hostfs_error_message() {
    set_result(with_run(|run| run.results.error_message().as_bytes().to_vec()));
}

// ----- Host Filesystem authorization for the async Filesystem Jobs -----

/// Resource path is used only as a directory base. File operations use
/// `c`, the grant captured at open, independently of subsequent renames.
/// Open returns that grant in the component's result byte. All calls return
/// host_code and never forward an unknown operation to the kernel.
///
/// # Safety
/// The buffers must come from `policy_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn policy_check_job(
    kind: i32,
    a: i32,
    b: i32,
    c: u32,
    d: u32,
    path: *const u8,
    path_len: usize,
    path2: *const u8,
    path2_len: usize,
    resource: *const u8,
    resource_len: usize,
) -> i32 {
    let path = unsafe { os_input(path, path_len) };
    let second = unsafe { os_input(path2, path2_len) };
    let file = || match resource_len {
        STDIO => FileGrant::STDIO,
        ABSENT => FileGrant::UNTRACKED,
        _ => crate::filesystem::acquired(c),
    };
    let job = match kind {
        0 => Job::Open { path, access: a, create: b, append: c != 0, mask: d },
        1 => Job::FileMetadata(file(), (a == 0).then_some(d)),
        2 | 3 => Job::PathMetadata {
            parent: (a != 0).then(|| match resource_len {
                ABSENT | STDIO | NO_CANONICAL_PATH => None,
                _ => Some(Path::new(unsafe { os_input(resource, resource_len) })),
            }),
            path, follow: b != 0,
        },
        4 => Job::Read(path),
        5 => Job::Access(path, a),
        6 => Job::Chmod(path),
        7 => Job::Lock(file(), a != 0),
        8 => Job::Remove(path),
        9 => Job::Rename(path, second, a != 0),
        10 => Job::Symlink(path, second),
        11 => Job::Mkdir(path, a as u32),
        12 => Job::Rmdir(path),
        13 => Job::Watch(path),
        14 => Job::Flush(file()),
        15 => Job::ListDirectory(file()),
        16 => Job::ReadResource(file()),
        17 => Job::WriteResource(file()),
        _ => return host_code(Err(AsyncHostError::Inval)),
    };
    with_run(|run| host_code(job.check_policy(&run.filesystem).map(|granted| {
        if kind == 0 {
            set_result(vec![crate::filesystem::bits(granted)]);
        }
    }).map_err(Into::into)))
}

/// The HostFs authorization of a WASI path operation (`filesystem/job` stub
/// `check_wasi`). `op`: 0 open file (read = a != 0, write = b != 0), 1 open directory,
/// 2 read_link, 3 create_directory, 4 rename(path, path2), 5 remove_directory / unlink,
/// 6 read_directory. `base` is the directory's path for 0, 1 and 5; `path` is the guest
/// path for those and the resolved host path otherwise. 0 = allowed, 1 = denied (the
/// denial line is printed), 2 = an I/O error while authorizing.
///
/// # Safety
/// The buffers must come from `policy_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn policy_check_wasi(
    op: i32,
    a: i32,
    b: i32,
    base: *const u8,
    base_len: usize,
    path: *const u8,
    path_len: usize,
    path2: *const u8,
    path2_len: usize,
) -> i32 {
    use crate::filesystem::WasiCheck;
    let base = Path::new(unsafe { os_input(base, base_len) });
    let path = unsafe { os_input(path, path_len) };
    let path2 = unsafe { os_input(path2, path2_len) };
    let check = match op {
        0 => WasiCheck::OpenFileAt { base, path, read: a != 0, write: b != 0 },
        1 => WasiCheck::OpenDirectoryAt { base, path },
        2 => WasiCheck::ReadLink { host_path: path },
        3 => WasiCheck::CreateDirectory { host_path: path },
        4 => WasiCheck::Rename { old_host_path: path, new_host_path: path2 },
        5 => WasiCheck::RemoveAt { base, path },
        _ => WasiCheck::ReadDirectory { host_path: path },
    };
    with_run(|run| match crate::filesystem::check_wasi(&run.filesystem, check) {
        Ok(()) => 0,
        Err(crate::filesystem::FsError::Denied) => 1,
        Err(crate::filesystem::FsError::Io(_)) => 2,
    })
}

/// `HostFs::authorize_read` (TLS key/certificate files, SQLite databases).
///
/// # Safety
/// The buffer must come from `policy_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn policy_authorize_read(path: *const u8, len: usize) -> i32 {
    let path = unsafe { os_input(path, len) };
    with_run(|run| host_code(run.filesystem.authorize(FsOperation::Read(FsPath::Cwd(path))).map(drop).map_err(Into::into)))
}

/// `HostFs::authorize_write`.
///
/// # Safety
/// The buffer must come from `policy_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn policy_authorize_write(path: *const u8, len: usize) -> i32 {
    let path = unsafe { os_input(path, len) };
    with_run(|run| host_code(run.filesystem.authorize(FsOperation::Write(FsPath::Cwd(path))).map(drop).map_err(Into::into)))
}

// ----- SQLite (sqlite/policy.rs) -----

/// moonrun `open_database`'s admission: `normalize_open_flags`, then `ensure_valid_database`
/// with the normalized flags. `vfs` is the guest's u64 split into halves. Returns the
/// normalized flags, or the SQLite result code negated.
///
/// # Safety
/// The buffer must come from `policy_alloc`; it holds the filename without its NUL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn policy_sqlite_admit(filename: *const u8, len: usize, flags: i32, vfs_low: u32, vfs_high: u32) -> i32 {
    let Ok(filename) = std::ffi::CString::new(unsafe { input(filename, len) }) else {
        return -libsqlite3_sys::SQLITE_CANTOPEN;
    };
    let vfs = (u64::from(vfs_high) << 32) | u64::from(vfs_low);
    let flags = crate::sqlite_policy::normalize_open_flags(flags);
    with_run(|run| match crate::sqlite_policy::ensure_valid_database(&run.filesystem, &filename, flags, vfs) {
        Ok(()) => flags,
        Err(code) => -code,
    })
}

/// Upstream `untrusted_authorizer` for one authorizer call of the engine. Each string is
/// absent (`len == usize::MAX`) for a NULL argument.
///
/// # Safety
/// The buffers must come from `policy_alloc`; they hold the strings without their NUL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn policy_sqlite_authorize(
    action: i32,
    argument1: *const u8,
    argument1_len: usize,
    argument2: *const u8,
    argument2_len: usize,
    database: *const u8,
    database_len: usize,
    trigger: *const u8,
    trigger_len: usize,
) -> i32 {
    if libsqlite3_sys::recorded_authorizer().is_none() {
        // Upstream installs the authorizer per connection; the stand-in records it.
        crate::sqlite_policy::install_authorizer(std::ptr::NonNull::dangling());
    }
    let Some(authorizer) = libsqlite3_sys::recorded_authorizer() else {
        return libsqlite3_sys::SQLITE_DENY;
    };
    let text = |ptr: *const u8, len: usize| {
        (len != ABSENT).then(|| std::ffi::CString::new(unsafe { input(ptr, len) }).unwrap_or_default())
    };
    let arguments = [
        text(argument1, argument1_len),
        text(argument2, argument2_len),
        text(database, database_len),
        text(trigger, trigger_len),
    ];
    let pointer = |i: usize| arguments[i].as_ref().map_or(std::ptr::null(), |s| s.as_ptr());
    unsafe { authorizer(std::ptr::null_mut(), action, pointer(0), pointer(1), pointer(2), pointer(3)) }
}

// ----- network and process -----

/// 1 when a network policy is enforced (moonrun builds `HostNetwork` checks only then).
#[unsafe(no_mangle)]
pub extern "C" fn policy_has_net() -> i32 {
    with_run(|run| i32::from(run.net.is_some()))
}

/// 1 when a process policy is enforced.
#[unsafe(no_mangle)]
pub extern "C" fn policy_has_process() -> i32 {
    with_run(|run| i32::from(run.process.is_some()))
}

/// `NetPolicy::check_dns`.
///
/// # Safety
/// The buffer must come from `policy_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn policy_check_dns(host: *const u8, len: usize) -> i32 {
    let host = unsafe { os_input(host, len) };
    with_run(|run| run.net.as_ref().map_or(0, |net| host_code(net.check_dns(host))))
}

/// Decode the kernel's Linux sockaddr representation (network/os/address.rs).
/// Port and address are in network order, the family is little-endian.
fn socket_addr(bytes: &[u8]) -> AsyncHostResult<std::net::SocketAddr> {
    use std::net::{IpAddr, SocketAddr};
    let Some((family, _)) = bytes.split_first_chunk::<2>() else {
        return Err(AsyncHostError::Fault);
    };
    let ip = match u16::from_le_bytes(*family) {
        2 if bytes.len() >= 16 => IpAddr::from(*bytes[4..].first_chunk::<4>().unwrap()),
        10 if bytes.len() >= 28 => IpAddr::from(*bytes[8..].first_chunk::<16>().unwrap()),
        2 | 10 => return Err(AsyncHostError::Fault),
        _ => return Err(AsyncHostError::Inval),
    };
    Ok(SocketAddr::new(ip, u16::from_be_bytes([bytes[2], bytes[3]])))
}

/// After a getaddrinfo result was fetched: `addresses` is a sequence of
/// (u32 little-endian length, Linux sockaddr) records (`resolved_connect_rules`).
///
/// # Safety
/// The buffers must come from `policy_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn policy_record_resolved(host: *const u8, host_len: usize, addresses: *const u8, addresses_len: usize) -> i32 {
    let host = unsafe { os_input(host, host_len) };
    let mut rest = unsafe { input(addresses, addresses_len) };
    let mut list = Vec::new();
    while let Some((len, tail)) = rest.split_first_chunk::<4>() {
        let len = u32::from_le_bytes(*len) as usize;
        let Some(address) = tail.get(..len) else { break };
        list.push(socket_addr(address).map(|addr| addr.ip()));
        rest = &tail[len..];
    }
    with_run(|run| {
        let Some(net) = run.net.as_ref() else { return 0 };
        match net.resolved_connect_rules(host, list) {
            Ok(rules) => {
                run.resolved.extend(rules);
                0
            }
            Err(error) => host_code(Err(error)),
        }
    })
}

/// `NetPolicy::check_socket`; `op` 0 connect, 1 bind; `address` is a Linux sockaddr.
///
/// # Safety
/// The buffer must come from `policy_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn policy_check_socket(op: i32, address: *const u8, len: usize) -> i32 {
    let address = unsafe { input(address, len) };
    let operation = if op == 0 { NetOperation::Connect } else { NetOperation::Bind };
    with_run(|run| {
        run.net
            .as_ref()
            .map_or(0, |net| host_code(socket_addr(address).and_then(|addr| net.check_socket(operation, addr, &run.resolved))))
    })
}

/// `ProcessPolicy::allows_unix`; `argv` is NUL-terminated entries (argv[0] included).
///
/// # Safety
/// The buffers must come from `policy_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn policy_check_spawn(program: *const u8, program_len: usize, argv: *const u8, argv_len: usize) -> i32 {
    let program = unsafe { os_input(program, program_len) };
    let mut argv: Vec<OsString> = unsafe { input(argv, argv_len) }
        .split(|&b| b == 0)
        .map(|arg| OsStr::from_bytes(arg).to_owned())
        .collect();
    argv.pop();
    with_run(|run| {
        run.process
            .as_ref()
            .map_or(0, |process| host_code(process.allows_unix(program, &argv)))
    })
}
