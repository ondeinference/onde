//! Where the queue goes when the host does not say: a directory of this app's
//! own, never one shared between apps such as the model cache.

use std::path::PathBuf;

/// `None` where there is no safe guess, which keeps the queue in memory.
/// Android hosts pass their files directory with `set_data_dir`.
pub(crate) fn default_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let name = exe.file_stem()?.to_owned();
    Some(base()?.join(name).join("onde-pulse"))
}

fn from_env(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

fn base() -> Option<PathBuf> {
    if cfg!(target_os = "android") {
        None
    } else if cfg!(target_vendor = "apple") {
        Some(from_env("HOME")?.join("Library/Application Support"))
    } else if cfg!(windows) {
        from_env("LOCALAPPDATA")
    } else if cfg!(unix) {
        from_env("XDG_DATA_HOME").or_else(|| Some(from_env("HOME")?.join(".local/share")))
    } else {
        None
    }
}
