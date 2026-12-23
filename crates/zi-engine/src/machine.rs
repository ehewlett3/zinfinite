//! What differs from one kind of machine to another: private files, home folders and finding programs.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

/// To be created readable only by its owner. On Windows a user's own folders are private already.
pub fn private(o: &mut std::fs::OpenOptions) -> &mut std::fs::OpenOptions {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(o, 0o600);
    o
}
pub fn private_dir(dir: &Path) -> io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.recursive(true).create(dir)
}
/// Takes away what others on this machine may do with a file written by hand.
pub fn make_private(file: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if std::fs::metadata(file).is_ok_and(|m| m.permissions().mode() & 0o077 != 0) {
            let _ = std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600));
        }
    }
    #[cfg(not(unix))]
    let _ = file;
}

fn var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}
fn home() -> PathBuf {
    var("HOME").or(var("USERPROFILE")).unwrap_or_else(|| ".".into())
}
/// Where saved games go: `~/.local/share/zinfinite`, or `%LOCALAPPDATA%\zinfinite` on Windows.
pub fn data_dir() -> PathBuf {
    let base = if cfg!(windows) { var("LOCALAPPDATA") } else { var("XDG_DATA_HOME") };
    base.unwrap_or_else(|| home().join(".local/share")).join("zinfinite")
}
/// `~/.config/zinfinite`, or `%APPDATA%\zinfinite` on Windows.
pub fn config_dir() -> PathBuf {
    let base = if cfg!(windows) { var("APPDATA") } else { var("XDG_CONFIG_HOME") };
    base.unwrap_or_else(|| home().join(".config")).join("zinfinite")
}

/// A program on the path. On Windows, those installed by npm end in `.cmd`, which has to be said.
pub fn program(name: &str) -> OsString {
    if cfg!(windows) {
        let path = std::env::var_os("PATH").unwrap_or_default();
        for ext in ["exe", "cmd"] {
            if let Some(p) = std::env::split_paths(&path).map(|d| d.join(format!("{name}.{ext}"))).find(|p| p.is_file())
            {
                return p.into();
            }
        }
    }
    name.into()
}
/// The parts of the environment a helper program needs to run at all. Everything else is kept from it, keys above all.
pub fn bare_env() -> Vec<(&'static str, OsString)> {
    const ALL: [&str; 4] = ["HOME", "PATH", "USER", "LANG"];
    const WINDOWS: [&str; 11] = [
        "USERPROFILE",
        "USERNAME",
        "APPDATA",
        "LOCALAPPDATA",
        "SYSTEMROOT",
        "SYSTEMDRIVE",
        "COMSPEC",
        "PATHEXT",
        "TEMP",
        "TMP",
        "PROGRAMFILES",
    ];
    let more: &[&str] = if cfg!(windows) { &WINDOWS } else { &[] };
    ALL.iter().chain(more).filter_map(|k| Some((*k, std::env::var_os(k)?))).collect()
}
