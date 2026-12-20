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

/// Reject relative path roots (allowlists must not track `cwd`).
pub fn require_absolute_root(root: &Path) -> Result<()> {
    if root.as_os_str().is_empty() || !root.is_absolute() {
        return Err(Error::InvalidArgument(format!(
            "allowed_path_root must be an absolute path: {}",
            root.display()
        )));
    }
    Ok(())
}

/// True when `path` is only a filesystem / drive root (`/`, `C:\`, …).
///
/// Such a “root” is unrestricted-equivalent and must not appear in an allowlist;
/// trusted hosts that need no confinement use an empty root list with an
/// explicit unrestricted opt-in instead.
pub fn is_filesystem_root(path: &Path) -> bool {
    use std::path::Component;
    let mut saw_anchor = false;
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => {
                saw_anchor = true;
            }
            Component::CurDir => {}
            Component::ParentDir | Component::Normal(_) => {
                return false;
            }
        }
    }
    saw_anchor
}

/// Absolute root that actually confines (rejects `/`, `C:\`, and equivalents).
pub fn require_confining_root(root: &Path) -> Result<()> {
    require_absolute_root(root)?;
    if is_filesystem_root(root) {
        return Err(Error::InvalidArgument(format!(
            "allowed_path_root must confine below the filesystem root (use unrestricted opt-in instead): {}",
            root.display()
        )));
    }
    // Walk existing ancestors even when `root` itself is missing, so
    // `/tmp/evil` (0755 under world-writable `/tmp`) cannot slip through.
    reject_world_writable_ancestor_chain(root)?;
    if root.exists() {
        let canon = fs::canonicalize(root).map_err(Error::Io)?;
        if is_filesystem_root(&canon) {
            return Err(Error::InvalidArgument(format!(
                "allowed_path_root canonicalizes to the filesystem root: {}",
                root.display()
            )));
        }
        reject_world_writable_dir(&canon)?;
        reject_world_writable_ancestor_chain(&canon)?;
    }
    Ok(())
}

/// True when `path` is a directory with world/group/everyone write.
fn dir_is_broadly_writable(path: &Path) -> Result<bool> {
    let meta = fs::metadata(path).map_err(Error::Io)?;
    if !meta.is_dir() {
        return Ok(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Reject group-write and other-write so shared deploy dirs cannot be
        // used as confining roots without an explicit unrestricted opt-in.
        Ok(meta.permissions().mode() & 0o022 != 0)
    }
    #[cfg(windows)]
    {
        Ok(windows_dir_broadly_writable(path)? || windows_path_under_temp(path)?)
    }
    #[cfg(all(not(unix), not(windows)))]
    {
        // No ACL oracle: refuse to treat exotic hosts as "not writable".
        let _ = path;
        Ok(true)
    }
}

/// Refuse a world/everyone-writable directory as a path root (e.g. `/tmp`).
pub fn reject_world_writable_dir(path: &Path) -> Result<()> {
    let meta = fs::metadata(path).map_err(Error::Io)?;
    if !meta.is_dir() {
        return Err(Error::InvalidArgument(format!(
            "allowed_path_root must be a directory: {}",
            path.display()
        )));
    }
    if dir_is_broadly_writable(path)? {
        return Err(Error::InvalidArgument(format!(
            "allowed_path_root must not be world-writable: {}",
            path.display()
        )));
    }
    Ok(())
}

/// Maximum ancestor steps when validating a confining path root (Power of 10).
///
/// The walk must reach the filesystem root. Hitting this bound first fails
/// closed so a deep tree cannot hide a world-writable ancestor.
pub const MAX_PATH_ANCESTOR_WALK: u32 = 256;

/// Reject when any existing ancestor directory is world/everyone-writable.
pub fn reject_world_writable_ancestor_chain(path: &Path) -> Result<()> {
    let mut cur = path.to_path_buf();
    let mut steps = 0u32;
    while steps < MAX_PATH_ANCESTOR_WALK {
        steps = steps.saturating_add(1);
        if cur.exists() && dir_is_broadly_writable(&cur)? {
            return Err(Error::InvalidArgument(format!(
                "allowed_path_root is under a world-writable ancestor: {} (via {})",
                path.display(),
                cur.display()
            )));
        }
        if is_filesystem_root(&cur) {
            return Ok(());
        }
        let Some(parent) = cur.parent() else {
            return Ok(());
        };
        if parent.as_os_str().is_empty() || parent == cur.as_path() {
            return Ok(());
        }
        cur = parent.to_path_buf();
    }
    Err(Error::InvalidArgument(format!(
        "allowed_path_root ancestor walk exceeded {MAX_PATH_ANCESTOR_WALK} steps: {}",
        path.display()
    )))
}

#[cfg(windows)]
fn windows_path_under_temp(path: &Path) -> Result<bool> {
    use std::os::windows::ffi::OsStringExt;
    // SAFETY: kernel32 GetTempPathW.
    unsafe extern "system" {
        fn GetTempPathW(buffer_length: u32, buffer: *mut u16) -> u32;
    }
    let mut buf = [0u16; 512];
    // SAFETY: writes into a fixed UTF-16 buffer.
    let n = unsafe { GetTempPathW(buf.len() as u32, buf.as_mut_ptr()) };
    if n == 0 || n as usize >= buf.len() {
        // Fail closed: cannot prove the path is outside the temp tree.
        return Ok(true);
    }
    let temp = std::ffi::OsString::from_wide(&buf[..n as usize]);
    let temp_path = PathBuf::from(temp);
    let Ok(temp_canon) = fs::canonicalize(&temp_path) else {
        // Fail closed when the temp directory cannot be resolved.
        return Ok(true);
    };
    let Ok(path_canon) = fs::canonicalize(path) else {
        // Non-canonical path: prefix-match the logical temp dir.
        return Ok(path.starts_with(&temp_path));
    };
    Ok(path_canon.starts_with(&temp_canon))
}

#[cfg(windows)]
fn windows_dir_broadly_writable(path: &Path) -> Result<bool> {
    use std::os::windows::ffi::OsStrExt;

    // SAFETY: advapi32 ACL query APIs.
    unsafe extern "system" {
        fn ConvertStringSidToSidW(string_sid: *const u16, sid: *mut *mut core::ffi::c_void) -> i32;
        fn LocalFree(mem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
        fn GetNamedSecurityInfoW(
            object_name: *const u16,
            object_type: u32,
            security_info: u32,
            sid_owner: *mut *mut core::ffi::c_void,
            sid_group: *mut *mut core::ffi::c_void,
            dacl: *mut *mut core::ffi::c_void,
            sacl: *mut *mut core::ffi::c_void,
            security_descriptor: *mut *mut core::ffi::c_void,
        ) -> u32;
        fn GetEffectiveRightsFromAclW(
            acl: *mut core::ffi::c_void,
            trustee: *mut TrusteeW,
            access: *mut u32,
        ) -> u32;
    }

    #[repr(C)]
    struct TrusteeW {
        p_multiple_trustee: *mut TrusteeW,
        multiple_trustee_operation: u32,
        trustee_form: u32,
        trustee_type: u32,
        ptstr_name: *mut core::ffi::c_void,
    }

    const SE_FILE_OBJECT: u32 = 1;
    const DACL_SECURITY_INFORMATION: u32 = 0x4;
    const TRUSTEE_IS_SID: u32 = 0;
    const TRUSTEE_IS_WELL_KNOWN_GROUP: u32 = 5;
    const FILE_WRITE_DATA: u32 = 0x2;
    // Everyone, Authenticated Users, Builtin\Users — any write means too broad.
    const BROAD_SIDS: [&str; 3] = ["S-1-1-0", "S-1-5-11", "S-1-5-32-545"];

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(core::iter::once(0))
        .collect();
    let mut sd: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut dacl: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: GetNamedSecurityInfoW for the directory DACL.
    let status = unsafe {
        GetNamedSecurityInfoW(
            wide.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut dacl,
            std::ptr::null_mut(),
            &mut sd,
        )
    };
    if status != 0 || dacl.is_null() {
        // Fail closed: cannot prove the directory is not broadly writable.
        return Ok(true);
    }

    let mut index = 0usize;
    let mut broadly = false;
    while index < BROAD_SIDS.len() {
        let Some(sid_str) = BROAD_SIDS.get(index) else {
            break;
        };
        index = index.saturating_add(1);
        let sid_wide: Vec<u16> = sid_str.encode_utf16().chain(core::iter::once(0)).collect();
        let mut sid: *mut core::ffi::c_void = std::ptr::null_mut();
        // SAFETY: ConvertStringSidToSidW for a well-known SID string.
        let ok = unsafe { ConvertStringSidToSidW(sid_wide.as_ptr(), &mut sid) };
        if ok == 0 || sid.is_null() {
            broadly = true;
            break;
        }
        let mut trustee = TrusteeW {
            p_multiple_trustee: std::ptr::null_mut(),
            multiple_trustee_operation: 0,
            trustee_form: TRUSTEE_IS_SID,
            trustee_type: TRUSTEE_IS_WELL_KNOWN_GROUP,
            ptstr_name: sid,
        };
        let mut access = 0u32;
        // SAFETY: GetEffectiveRightsFromAclW for this trustee on the DACL.
        let acl_status = unsafe { GetEffectiveRightsFromAclW(dacl, &mut trustee, &mut access) };
        // SAFETY: free SID allocated by ConvertStringSidToSidW.
        unsafe {
            let _ = LocalFree(sid);
        }
        if acl_status != 0 {
            broadly = true;
            break;
        }
        if access & FILE_WRITE_DATA != 0 {
            broadly = true;
            break;
        }
    }
    // SAFETY: free security descriptor (DACL is interior).
    unsafe {
        let _ = LocalFree(sd);
    }
    Ok(broadly)
}

/// Parent directory of `path` without following a final-component symlink.
///
/// Canonicalizes the parent only, so a symlink file cannot widen the allowlist
/// to its target's directory.
pub fn confining_parent_of(path: &Path) -> Result<Option<PathBuf>> {
    reject_symlink(path)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            Error::InvalidArgument(format!("path has no parent directory: {}", path.display()))
        })?;
    if !parent.is_absolute() {
        return Ok(None);
    }
    if !parent.exists() {
        return Ok(None);
    }
    let parent_canon = fs::canonicalize(parent).map_err(Error::Io)?;
    if is_filesystem_root(&parent_canon) {
        return Ok(None);
    }
    reject_world_writable_dir(&parent_canon)?;
    reject_world_writable_ancestor_chain(&parent_canon)?;
    Ok(Some(parent_canon))
}

/// Validate every root is absolute (no-op when `roots` is empty).
pub fn require_absolute_roots(roots: &[PathBuf]) -> Result<()> {
    let mut index = 0usize;
    while index < roots.len() {
        let Some(root) = roots.get(index) else {
            break;
        };
        index = index.saturating_add(1);
        require_absolute_root(root)?;
    }
    Ok(())
}

/// Validate every root is absolute and confining (no-op when `roots` is empty).
pub fn require_confining_roots(roots: &[PathBuf]) -> Result<()> {
    let mut index = 0usize;
    while index < roots.len() {
        let Some(root) = roots.get(index) else {
            break;
        };
        index = index.saturating_add(1);
        require_confining_root(root)?;
    }
    Ok(())
}

/// When `roots` is non-empty, `path` must canonicalize under one of them.
///
/// Empty `roots` means unrestricted (callers must only pass empty roots when
/// [`crate::EngineConfig::allow_unrestricted_paths`] was explicitly opted in;
/// [`crate::normalize_path_policy`] fills defaults otherwise).
pub fn ensure_under_roots(path: &Path, roots: &[PathBuf]) -> Result<()> {
    if roots.is_empty() {
        return Ok(());
    }
    require_confining_roots(roots)?;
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
        // Re-check after canonicalize so a root swapped to `/` cannot widen.
        if is_filesystem_root(&root_canon) {
            return Err(Error::InvalidArgument(format!(
                "allowed_path_root canonicalizes to the filesystem root: {}",
                root.display()
            )));
        }
        if canon.starts_with(&root_canon) {
            return Ok(());
        }
    }
    Err(Error::InvalidArgument(format!(
        "path escapes allowed_path_roots: {}",
        path.display()
    )))
}

/// Resolve the running image path, including a Linux restore that replaced the
/// on-disk file while `/proc/self/exe` still names the deleted inode.
pub fn current_exe_path() -> Result<PathBuf> {
    let exe = std::env::current_exe().map_err(Error::Io)?;
    if exe.exists() {
        return Ok(exe);
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let text = exe.to_string_lossy();
        if let Some(stripped) = text.strip_suffix(" (deleted)") {
            let restored = PathBuf::from(stripped);
            if restored.exists() {
                return Ok(restored);
            }
        }
    }
    Ok(exe)
}

/// Default self-heal confinement: parent directory of the current executable.
pub fn default_self_heal_path_roots() -> Result<Vec<PathBuf>> {
    let exe = current_exe_path()?;
    let parent = exe.parent().ok_or_else(|| {
        Error::InvalidArgument(format!(
            "current executable has no parent directory: {}",
            exe.display()
        ))
    })?;
    let parent = if parent.exists() {
        fs::canonicalize(parent).map_err(Error::Io)?
    } else {
        parent.to_path_buf()
    };
    require_absolute_root(&parent)?;
    Ok(vec![parent])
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

/// Open an existing path for reading without following a final-component symlink.
///
/// On Unix the FD is opened with `O_NOFOLLOW` and re-checked as a regular file
/// via the opened file metadata, closing the reject-then-open TOCTOU window.
pub fn open_existing_regular(path: &Path) -> Result<fs::File> {
    reject_symlink(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
            .map_err(Error::Io)?;
        let meta = file.metadata().map_err(Error::Io)?;
        if !meta.file_type().is_file() {
            return Err(Error::InvalidArgument(format!(
                "path is not a regular file: {}",
                path.display()
            )));
        }
        Ok(file)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        // Open the reparse point itself rather than its target.
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .map_err(Error::Io)?;
        let meta = file.metadata().map_err(Error::Io)?;
        if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(Error::InvalidArgument(format!(
                "path is not a regular file: {}",
                path.display()
            )));
        }
        Ok(file)
    }
    #[cfg(all(not(unix), not(windows)))]
    {
        // Fail closed: without O_NOFOLLOW / reparse guards, refuse integrity opens.
        let _ = path;
        Err(Error::InvalidArgument(
            "integrity file open requires Unix or Windows (no symlink-safe open on this host)"
                .into(),
        ))
    }
}

/// Create an exclusive new regular file (no symlink follow) and return its handle.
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
    #[cfg(windows)]
    {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .map_err(Error::Io)?;
        let meta = file.metadata().map_err(Error::Io)?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            let _ = fs::remove_file(path);
            return Err(Error::InvalidArgument(format!(
                "refusing reparse point path: {}",
                path.display()
            )));
        }
        Ok(file)
    }
    #[cfg(all(not(unix), not(windows)))]
    {
        let _ = path;
        Err(Error::InvalidArgument(
            "integrity file create requires Unix or Windows (no symlink-safe create on this host)"
                .into(),
        ))
    }
}
