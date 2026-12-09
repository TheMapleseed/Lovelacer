//! Path validation for integrity restore and worker executables.

use crate::error::{Error, Result};
use std::fs;
use std::path::{Path, PathBuf};

/// Reject path if the final component is a symbolic link.
pub fn reject_symlink(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(Error::InvalidArgument(format!(
            "refusing symlink path: {}",
            path.display()
        ))),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(Error::Io(err)),
    }
}

/// Canonicalize an existing regular file (final path must not be a symlink).
pub fn require_existing_file(path: &Path) -> Result<PathBuf> {
    reject_symlink(path)?;
    let canon = fs::canonicalize(path).map_err(Error::Io)?;
    reject_symlink(&canon)?;
    let meta = fs::metadata(&canon).map_err(Error::Io)?;
    if !meta.is_file() {
        return Err(Error::InvalidArgument(format!(
            "path is not a regular file: {}",
            path.display()
        )));
    }
    Ok(canon)
}

/// Canonicalize a path that will be overwritten (file may be missing).
///
/// Parent must exist; final component may be created by restore. Existing
/// symlink targets are refused.
pub fn require_overwrite_target(path: &Path) -> Result<PathBuf> {
    if path.as_os_str().is_empty() {
        return Err(Error::InvalidArgument("empty overwrite path".into()));
    }
    reject_symlink(path)?;
    if path.exists() {
        return require_existing_file(path);
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            Error::InvalidArgument(format!(
                "overwrite path has no parent directory: {}",
                path.display()
            ))
        })?;
    let parent_canon = fs::canonicalize(parent).map_err(Error::Io)?;
    let name = path.file_name().ok_or_else(|| {
        Error::InvalidArgument(format!(
            "overwrite path has no file name: {}",
            path.display()
        ))
    })?;
    let joined = parent_canon.join(name);
    reject_symlink(&joined)?;
    Ok(joined)
}

/// Ensure known-good and artifact resolve to distinct paths after canonicalization.
pub fn distinct_file_pair(known_good: &Path, artifact: &Path) -> Result<(PathBuf, PathBuf)> {
    let good = require_existing_file(known_good)?;
    let art = require_overwrite_target(artifact)?;
    if good == art {
        return Err(Error::InvalidArgument(
            "known_good_path must differ from artifact_path (after canonicalize)".into(),
        ));
    }
    Ok((good, art))
}

/// When `roots` is non-empty, `path` must canonicalize under one of them.
pub fn ensure_under_roots(path: &Path, roots: &[PathBuf]) -> Result<()> {
    if roots.is_empty() {
        return Ok(());
    }
    let canon = if path.exists() {
        fs::canonicalize(path).map_err(Error::Io)?
    } else {
        require_overwrite_target(path)?
    };
    let mut index = 0usize;
    while index < roots.len() {
        let Some(root) = roots.get(index) else {
            break;
        };
        index = index.saturating_add(1);
        let Ok(root_canon) = fs::canonicalize(root) else {
            continue;
        };
        if canon.starts_with(&root_canon) {
            return Ok(());
        }
    }
    Err(Error::InvalidArgument(format!(
        "path escapes allowed_path_roots: {}",
        path.display()
    )))
}

/// Validate a worker executable path from config.
pub fn require_worker_exe(path: &Path) -> Result<PathBuf> {
    let canon = require_existing_file(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&canon)
            .map_err(Error::Io)?
            .permissions()
            .mode();
        if mode & 0o111 == 0 {
            return Err(Error::InvalidArgument(format!(
                "worker_exe is not executable: {}",
                path.display()
            )));
        }
    }
    Ok(canon)
}

/// Create an exclusive new regular file (no symlink follow) and return its path.
pub fn create_exclusive_regular(path: &Path) -> Result<fs::File> {
    reject_symlink(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
            .map_err(Error::Io)
    }
    #[cfg(not(unix))]
    {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(Error::Io)
    }
}
