//! Binary / artifact integrity helpers (checksum verify + restore).

use crate::error::{Error, Result};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

static LAST_RESTORE: AtomicBool = AtomicBool::new(false);

/// Whether the most recent [`restore_from_known_good`] rewrote the artifact.
pub fn last_restore_occurred() -> bool {
    LAST_RESTORE.load(Ordering::SeqCst)
}

/// Clear the restore flag (tests / self-heal bootstrap).
pub fn clear_restore_flag() {
    LAST_RESTORE.store(false, Ordering::SeqCst);
}

/// Maximum artifact size hashed in one pass (64 MiB).
pub const MAX_INTEGRITY_BYTES: usize = 64 * 1024 * 1024;

/// Integrity policy for the binary-integrity strategy.
#[derive(Debug, Clone, Default)]
pub struct IntegrityPolicy {
    /// Artifact to verify (defaults to current executable when empty).
    pub artifact_path: Option<PathBuf>,
    /// Known-good image copied over the artifact on heal.
    pub known_good_path: Option<PathBuf>,
    /// Expected digest; when `None`, captured on first [`prepare_digest`].
    pub expected_digest: Option<u64>,
}

fn policy() -> &'static Mutex<IntegrityPolicy> {
    static POLICY: OnceLock<Mutex<IntegrityPolicy>> = OnceLock::new();
    POLICY.get_or_init(|| Mutex::new(IntegrityPolicy::default()))
}

fn lock_policy() -> std::sync::MutexGuard<'static, IntegrityPolicy> {
    policy()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Replace the process-global integrity policy.
pub fn set_integrity_policy(new_policy: IntegrityPolicy) {
    *lock_policy() = new_policy;
}

/// Borrow a clone of the current policy.
pub fn get_integrity_policy() -> IntegrityPolicy {
    lock_policy().clone()
}

/// Clear integrity policy (tests).
pub fn clear_integrity_policy() {
    *lock_policy() = IntegrityPolicy::default();
}

/// FNV-1a 64-bit digest over `bytes`.
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;
    let mut hash = OFFSET;
    let mut index = 0usize;
    const MAX: usize = MAX_INTEGRITY_BYTES;
    while index < bytes.len() && index < MAX {
        // Bounds proven by loop condition; prefer get for lint cleanliness.
        let Some(byte) = bytes.get(index) else {
            break;
        };
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(PRIME);
        index = index.saturating_add(1);
    }
    hash
}

/// Hash a file, rejecting oversized artifacts.
pub fn digest_file(path: &Path) -> Result<u64> {
    let meta = fs::metadata(path).map_err(Error::Io)?;
    let len = meta.len();
    if len > MAX_INTEGRITY_BYTES as u64 {
        return Err(Error::InvalidArgument(format!(
            "integrity artifact too large: {len} bytes"
        )));
    }
    let mut file = fs::File::open(path).map_err(Error::Io)?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).map_err(Error::Io)?;
    Ok(fnv1a64(&buf))
}

/// Resolve the artifact path (configured or current exe).
pub fn resolve_artifact_path() -> Result<PathBuf> {
    let policy = get_integrity_policy();
    if let Some(path) = policy.artifact_path {
        return Ok(path);
    }
    std::env::current_exe().map_err(Error::Io)
}

/// Capture expected digest if not already set.
pub fn prepare_digest() -> Result<u64> {
    {
        let policy = lock_policy();
        if let Some(digest) = policy.expected_digest {
            return Ok(digest);
        }
    }
    let path = resolve_artifact_path()?;
    let digest = digest_file(&path)?;
    lock_policy().expected_digest = Some(digest);
    Ok(digest)
}

/// Verify the artifact matches the expected digest.
pub fn verify_artifact() -> Result<()> {
    let expected = {
        let policy = get_integrity_policy();
        policy.expected_digest
    };
    let Some(expected) = expected else {
        return Err(Error::Internal(
            "reported:integrity expected digest missing".into(),
        ));
    };
    let path = resolve_artifact_path()?;
    let actual = digest_file(&path)?;
    if actual != expected {
        return Err(Error::Internal(format!(
            "reported:integrity mismatch expected={expected:#x} actual={actual:#x}"
        )));
    }
    Ok(())
}

/// Restore artifact bytes from the known-good image.
pub fn restore_from_known_good() -> Result<()> {
    let policy = get_integrity_policy();
    let Some(good) = policy.known_good_path.as_ref() else {
        return Err(Error::Internal(
            "reported:integrity heal failed: no known_good_path configured".into(),
        ));
    };
    let artifact = resolve_artifact_path()?;
    if good == &artifact {
        return Err(Error::InvalidArgument(
            "known_good_path must differ from artifact_path".into(),
        ));
    }
    // Replace via temp+rename so platforms that reject in-place writes to a
    // mapped executable (ETXTBSY) can still restore on-disk images.
    let mut tmp = artifact.clone();
    let mut tmp_name = tmp
        .file_name()
        .map(|s| s.to_os_string())
        .unwrap_or_else(|| "lovelacer_restore".into());
    tmp_name.push(".restore_tmp");
    tmp.set_file_name(tmp_name);
    fs::copy(good, &tmp).map_err(Error::Io)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(good)
            .map(|m| m.permissions().mode())
            .unwrap_or(0o755);
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(mode));
    }
    if let Err(err) = fs::rename(&tmp, &artifact) {
        let _ = fs::remove_file(&tmp);
        return Err(Error::Io(err));
    }
    LAST_RESTORE.store(true, Ordering::SeqCst);
    // Refresh expected digest to the restored image.
    let digest = digest_file(&artifact)?;
    lock_policy().expected_digest = Some(digest);
    Ok(())
}
