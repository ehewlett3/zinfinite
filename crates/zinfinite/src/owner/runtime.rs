//! Where the owner lives: a private directory, an election by `flock`, and a peer check.
//! None of it exists on Windows, where the game lives in the window it was started in.

#[cfg(unix)]
pub use here::*;
use std::fs;

/// Version, size and modification time of this binary, so a rebuilt client can tell it
/// is talking to an owner still running the old code.
pub fn build_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        let stamp = std::env::current_exe()
            .and_then(fs::metadata)
            .and_then(|m| {
                Ok((m.len(), m.modified()?.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()))
            })
            .map(|(len, at)| format!("{len}-{at}"))
            .unwrap_or_default();
        format!("{}+{stamp}", env!("CARGO_PKG_VERSION"))
    })
}

#[cfg(unix)]
mod here {
    use std::fs;
    use std::io;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
    use std::path::{Path, PathBuf};

    #[derive(Debug, Clone)]
    pub struct Paths {
        pub dir: PathBuf,
        pub lock: PathBuf,
        pub socket: PathBuf,
    }

    pub fn uid() -> u32 {
        // SAFETY: getuid has no preconditions and cannot fail.
        unsafe { libc::getuid() }
    }

    impl Paths {
        /// `$ZINFINITE_RUNTIME_DIR`, else `/run/user/<uid>/zinfinite`, else under `/tmp`.
        pub fn find() -> io::Result<Paths> {
            let dir = match std::env::var_os("ZINFINITE_RUNTIME_DIR") {
                Some(d) if !d.is_empty() => PathBuf::from(d),
                _ => {
                    let run = PathBuf::from(format!("/run/user/{}", uid()));
                    match fs::symlink_metadata(&run) {
                        Ok(m) if m.is_dir() && m.uid() == uid() => run.join("zinfinite"),
                        _ => std::env::temp_dir().join(format!("zinfinite-{}", uid())),
                    }
                }
            };
            Paths::at(&dir)
        }

        pub fn at(dir: &Path) -> io::Result<Paths> {
            ensure_private(dir)?;
            Ok(Paths { dir: dir.into(), lock: dir.join("owner.lock"), socket: dir.join("owner.sock") })
        }
    }

    /// Creates `dir` as `0700`, and refuses one that anybody else could have set up.
    fn ensure_private(dir: &Path) -> io::Result<()> {
        match fs::DirBuilder::new().mode(0o700).create(dir) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        let m = fs::symlink_metadata(dir)?;
        let why = if !m.is_dir() {
            "is not a directory"
        } else if m.uid() != uid() {
            "belongs to another user"
        } else if m.mode() & 0o077 != 0 {
            "is accessible to other users (expected mode 0700)"
        } else {
            return Ok(());
        };
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("refusing runtime directory {}: it {why}", dir.display()),
        ))
    }

    /// Held for as long as the owner lives; the kernel releases it however the owner dies.
    pub struct OwnerLock {
        _file: fs::File,
    }

    /// `Ok(None)` means another owner holds it.
    pub fn try_lock(paths: &Paths) -> io::Result<Option<OwnerLock>> {
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&paths.lock)?;
        // SAFETY: flock on a descriptor we own; non-blocking.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(Some(OwnerLock { _file: file }));
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EWOULDBLOCK) { Ok(None) } else { Err(err) }
    }

    /// Refuses a peer running as anybody else.
    pub fn check_peer(stream: &tokio::net::UnixStream) -> io::Result<()> {
        let peer = stream.peer_cred()?.uid();
        if peer == uid() {
            Ok(())
        } else {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("peer uid {peer} is not ours")))
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    #[test]
    fn one_owner_and_a_private_directory() {
        let dir = std::env::temp_dir().join(format!("zi-rt-{}", crate::random_hex(6)));
        let paths = Paths::at(&dir).unwrap();
        assert_eq!(fs::metadata(&dir).unwrap().mode() & 0o777, 0o700);
        let first = try_lock(&paths).unwrap();
        assert!(first.is_some());
        assert!(try_lock(&paths).unwrap().is_none(), "a second owner is refused");
        drop(first);
        assert!(try_lock(&paths).unwrap().is_some(), "the lock dies with its owner");

        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(Paths::at(&dir).is_err());
        let link = dir.with_extension("link");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        assert!(Paths::at(&link).is_err());
        let _ = fs::remove_file(link);
        let _ = fs::remove_dir_all(dir);
    }
}
