//! Path validation for integrity restore and worker executables.

use crate::error::{Error, Result};
use std::fs;
use std::path::{Path, PathBuf};

/// Canonicalize an existing regular file (rejects dirs/symlinks-to-dir).
pub fn require_existing_file(path: &Path) -> Result<PathBuf> {
    let meta = fs::symlink_metadata(path).map_err(Error::Io)?;
    if meta.file_type().is_symlink() {
        // Follow once via canonicalize; still require final target is a file.
    }
    let canon = fs::canonicalize(path).map_err(Error::Io)?;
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
/// Parent must exist; final component may be created by restore.
pub fn require_overwrite_target(path: &Path) -> Result<PathBuf> {
    if path.as_os_str().is_empty() {
        return Err(Error::InvalidArgument("empty overwrite path".into()));
    }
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
    Ok(parent_canon.join(name))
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
