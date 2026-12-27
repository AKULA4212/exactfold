//! File access for the opt-in stdio reader only. No shell, directory listing,
//! shared snapshot store, path canonicalization race, or fallback on old kernels.
use anyhow::{Context, Result, bail, ensure};
use exactfold::{MAX, input, navigation::Language};
use std::ffi::{CStr, CString};
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::{
    ffi::OsStrExt,
    fs::{MetadataExt, OpenOptionsExt},
};
use std::path::{Component, Path};

pub(super) struct Project(File);
const CLOSED: &str = "File unavailable. Use a relative path to an allowed regular project file.";

fn allowed(path: &str) -> bool {
    if path.len() > 4096
        || path.contains('\\')
        || path.chars().any(char::is_control)
        || path
            .split('/')
            .any(|p| p.is_empty() || p.starts_with('.') || p.trim() != p)
    {
        return false;
    }
    let file = Path::new(path);
    let Some(name) = file.file_name().and_then(|f| f.to_str()) else {
        return false;
    };
    let ext = file
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let code = Language::from_path(path).is_some();
    let extra = matches!(
        ext.as_str(),
        "txt"
            | "log"
            | "json"
            | "jsonl"
            | "csv"
            | "tsv"
            | "toml"
            | "yaml"
            | "yml"
            | "xml"
            | "rst"
            | "sql"
            | "css"
            | "scss"
            | "html"
            | "diff"
            | "patch"
            | "php"
            | "rb"
            | "kt"
            | "swift"
            | "cs"
            | "vue"
            | "svelte"
            | "zig"
            | "ex"
            | "exs"
            | "hs"
            | "r"
            | "dart"
            | "proto"
            | "graphql"
    );
    if !code
        && !extra
        && !matches!(
            name,
            "Makefile" | "Dockerfile" | "LICENSE" | "README" | "CMakeLists.txt"
        )
    {
        return false;
    }
    // A convenience guard for common mistakes, never a secret detector.
    let lower = path.to_ascii_lowercase();
    if [
        "credential",
        "secret",
        "private_key",
        "private-key",
        "id_rsa",
        "id_ed25519",
        "kubeconfig",
        "keystore",
        "password",
        "service-account",
        "service_account",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
    {
        return false;
    }
    code || !lower.split(['.', '/', '-', '_']).any(|s| {
        matches!(
            s,
            "key"
                | "keys"
                | "apikey"
                | "env"
                | "auth"
                | "oauth"
                | "cookies"
                | "session"
                | "sessions"
                | "token"
                | "tokens"
        )
    })
}

// Linux openat2(2) resolves every component relative to a pinned directory.
// O_PATH first so even a regular-file-to-device swap cannot trigger device I/O.
#[cfg(target_os = "linux")]
fn pin(dir: RawFd, path: &CStr, root: bool) -> io::Result<File> {
    // SAFETY: all fields in struct open_how are integer flags; the Linux
    // ABI requires unused and future fields to be initialized to zero.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = (libc::O_PATH | libc::O_CLOEXEC) as u64;
    how.resolve = libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_MAGICLINKS;
    if root {
        how.flags |= libc::O_DIRECTORY as u64;
    } else {
        how.resolve |= libc::RESOLVE_BENEATH | libc::RESOLVE_NO_XDEV;
    }
    // SAFETY: path is NUL terminated, how lives across the syscall, and
    // a successful syscall yields a fresh descriptor owned by this File.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            dir,
            path.as_ptr(),
            &how,
            std::mem::size_of_val(&how),
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openat2 returned a new descriptor and no other owner exists.
    Ok(unsafe { File::from_raw_fd(fd as RawFd) })
}

#[cfg(not(target_os = "linux"))]
fn pin(_: RawFd, _: &CStr, _: bool) -> io::Result<File> {
    Err(io::ErrorKind::Unsupported.into())
}

fn regular(m: &Metadata) -> bool {
    m.is_file() && m.nlink() == 1 && m.len() <= MAX as u64
}

fn same(a: &Metadata, b: &Metadata) -> bool {
    regular(b)
        && a.dev() == b.dev()
        && a.ino() == b.ino()
        && a.len() == b.len()
        && a.mtime() == b.mtime()
        && a.mtime_nsec() == b.mtime_nsec()
        && a.ctime() == b.ctime()
        && a.ctime_nsec() == b.ctime_nsec()
}

impl Project {
    pub(super) fn open(root: &Path) -> Result<Self> {
        ensure!(
            root.is_absolute()
                && root != Path::new("/")
                && !root.components().any(|c| matches!(c, Component::ParentDir))
                && !std::env::var_os("HOME").is_some_and(|home| Path::new(&home).starts_with(root)),
            "Use an absolute trusted project directory below a filesystem or home root"
        );
        let p = CString::new(root.as_os_str().as_bytes())?;
        let directory = pin(libc::AT_FDCWD, &p, true)
            .context("Need a real directory with no symlink components and Linux openat2")?;
        Ok(Self(directory))
    }

    pub(super) fn read(&self, path: &str) -> Result<String> {
        ensure!(allowed(path), CLOSED);
        let raw = self
            .read_checked(path)
            .map_err(|_| anyhow::anyhow!(CLOSED))?;
        input::decode(raw).map_err(|_|anyhow::anyhow!(
            "Input rejected. Check size, encoding, terminal controls and sensitive data at source."
        ))
    }

    fn read_checked(&self, path: &str) -> Result<Vec<u8>> {
        let handle = pin(self.0.as_raw_fd(), &CString::new(path)?, false)?;
        let before = handle.metadata()?;
        ensure!(regular(&before), CLOSED);
        // Only reopen our own live, checked descriptor. Never resolve a
        // client-provided path through procfs. Require a working procfs.
        let proc_fd = format!("/proc/self/fd/{}", handle.as_raw_fd());
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
            .open(proc_fd)?;
        ensure!(same(&before, &file.metadata()?), CLOSED);
        let mut bytes = Vec::with_capacity(before.len() as usize);
        (&file).take((MAX + 1) as u64).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != before.len() || !same(&before, &file.metadata()?) {
            bail!(CLOSED);
        }
        Ok(bytes)
    }
}
