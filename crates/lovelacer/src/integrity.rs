//! Binary / artifact integrity helpers (SHA-256 verify + restore).

use crate::error::{Error, Result};
use crate::paths::{
    create_exclusive_regular, distinct_file_pair, ensure_under_roots, open_existing_regular,
    reject_symlink, require_existing_file,
};
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

/// Digest of the image this process started from, captured on first use.
static RUNNING_IMAGE_DIGEST: OnceLock<IntegrityDigest> = OnceLock::new();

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

/// Cryptographic content digest used for integrity / self-heal (SHA-256).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct IntegrityDigest {
    bytes: [u8; 32],
}

impl IntegrityDigest {
    /// Digest raw bytes (errors when larger than [`MAX_INTEGRITY_BYTES`]).
    pub fn of_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_INTEGRITY_BYTES {
            return Err(Error::InvalidArgument(format!(
                "integrity buffer too large: {} bytes (max {MAX_INTEGRITY_BYTES})",
                bytes.len()
            )));
        }
        let mut hasher = Sha256::new();
        let mut index = 0usize;
        while index < bytes.len() {
            let end = (index + 4096).min(bytes.len());
            hasher.update(&bytes[index..end]);
            index = end;
        }
        let out = hasher.finalize();
        let mut arr = [0u8; 32];
        arr.copy_from_slice(&out);
        Ok(Self { bytes: arr })
    }

    /// Raw SHA-256 bytes.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.bytes
    }

    /// Lowercase hex encoding (64 chars).
    pub fn to_hex(self) -> String {
        let mut out = String::with_capacity(64);
        for b in self.bytes {
            out.push_str(&format!("{b:02x}"));
        }
        out
    }
}

impl fmt::Debug for IntegrityDigest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "IntegrityDigest({})", self.to_hex())
    }
}

impl fmt::Display for IntegrityDigest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// Integrity policy for the binary-integrity strategy.
#[derive(Debug, Clone, Default)]
pub struct IntegrityPolicy {
    /// Artifact to verify (defaults to current executable when empty).
    pub artifact_path: Option<PathBuf>,
    /// Known-good image copied over the artifact on heal.
    pub known_good_path: Option<PathBuf>,
    /// Expected digest; when `None`, captured on first [`prepare_digest`].
    pub expected_digest: Option<IntegrityDigest>,
    /// Optional path roots; empty disables the restriction.
    pub allowed_path_roots: Vec<PathBuf>,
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

/// Legacy non-cryptographic FNV-1a 64-bit digest (tests / non-adversarial IDs only).
///
/// Integrity and self-heal use [`IntegrityDigest`] (SHA-256), not this function.
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;
    let mut hash = OFFSET;
    let mut index = 0usize;
    const MAX: usize = MAX_INTEGRITY_BYTES;
    while index < bytes.len() && index < MAX {
        let Some(byte) = bytes.get(index) else {
            break;
        };
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(PRIME);
        index = index.saturating_add(1);
    }
    hash
}

/// SHA-256 a file, rejecting oversized artifacts and final-component symlinks.
pub fn digest_file(path: &Path) -> Result<IntegrityDigest> {
    let file = open_existing_regular(path)?;
    digest_reader(file)
}

fn digest_reader(mut file: fs::File) -> Result<IntegrityDigest> {
    // `File::try_clone` shares the descriptor offset. Always hash from byte 0
    // so a retained running-image handle can be re-read after the first pass.
    file.seek(SeekFrom::Start(0)).map_err(Error::Io)?;
    let meta = file.metadata().map_err(Error::Io)?;
    let len = meta.len();
    if len > MAX_INTEGRITY_BYTES as u64 {
        return Err(Error::InvalidArgument(format!(
            "integrity artifact too large: {len} bytes"
        )));
    }
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    let mut total = 0usize;
    loop {
        let n = file.read(&mut buf).map_err(Error::Io)?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n);
        if total > MAX_INTEGRITY_BYTES {
            return Err(Error::InvalidArgument(
                "integrity artifact too large while reading".into(),
            ));
        }
        hasher.update(&buf[..n]);
    }
    let out = hasher.finalize();
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&out);
    Ok(IntegrityDigest { bytes: arr })
}

/// Capture the running image digest before on-disk replacement can hide it.
///
/// Call this during process startup, before any self-heal of a possibly
/// replaced executable path. Engine construction and env self-heal also
/// capture the digest on first use.
pub fn cache_running_image_digest() {
    let _ = running_image_digest();
}

/// Digest of the process image that is actually executing.
pub(crate) fn running_image_digest() -> Result<IntegrityDigest> {
    if let Some(digest) = RUNNING_IMAGE_DIGEST.get() {
        return Ok(*digest);
    }
    let digest = hash_running_image()?;
    Ok(*RUNNING_IMAGE_DIGEST.get_or_init(|| digest))
}

/// Update the cached running-image digest after a local resign republish.
pub(crate) fn reseal_running_image_digest(digest: IntegrityDigest) {
    *resealed_running_digest()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(digest);
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn running_image_file() -> &'static Mutex<Option<fs::File>> {
    static SLOT: OnceLock<Mutex<Option<fs::File>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn resealed_running_digest() -> &'static Mutex<Option<IntegrityDigest>> {
    static SLOT: OnceLock<Mutex<Option<IntegrityDigest>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// Running-image digest, preferring a post-resign reseal when present.
pub(crate) fn current_running_image_digest() -> Result<IntegrityDigest> {
    if let Some(digest) = *resealed_running_digest()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
    {
        return Ok(digest);
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        if let Some(file) = running_image_file()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .and_then(|file| file.try_clone().ok())
        {
            return digest_reader(file);
        }
    }
    running_image_digest()
}

fn hash_running_image() -> Result<IntegrityDigest> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        // `/proc/self/exe` is the mapped image even after the path is replaced.
        let file = fs::File::open("/proc/self/exe").map_err(Error::Io)?;
        digest_reader(file)
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        // Non-Linux hosts have no `/proc/self/exe`. Open the launch path once
        // and keep that descriptor so a later rename cannot change an already
        // captured digest.
        let exe = std::env::current_exe().map_err(Error::Io)?;
        let file = fs::File::open(&exe).map_err(Error::Io)?;
        let kept = file.try_clone().map_err(Error::Io)?;
        *running_image_file()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(kept);
        digest_reader(file)
    }
}

/// True when `artifact` is the current process executable path.
pub(crate) fn artifact_is_current_exe(artifact: &Path) -> bool {
    let Ok(exe) = crate::paths::current_exe_path() else {
        return false;
    };
    let artifact_canon = fs::canonicalize(artifact).unwrap_or_else(|_| artifact.to_path_buf());
    let exe_canon = fs::canonicalize(&exe).unwrap_or(exe);
    artifact_canon == exe_canon
}

/// Resolve the artifact path (configured or current exe).
pub fn resolve_artifact_path() -> Result<PathBuf> {
    let policy = get_integrity_policy();
    if let Some(path) = policy.artifact_path {
        return Ok(path);
    }
    crate::paths::current_exe_path()
}

/// Capture expected digest if not already set.
pub fn prepare_digest() -> Result<IntegrityDigest> {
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
            "reported:integrity mismatch expected={expected} actual={actual}"
        )));
    }
    Ok(())
}

/// Restore artifact bytes from the known-good image.
///
/// Verifies the known-good file still matches the sealed expected digest
/// **before** copy, and verifies the artifact matches that same digest
/// **after** replace (does not reseal to an untrusted source).
pub fn restore_from_known_good() -> Result<()> {
    let policy = get_integrity_policy();
    let Some(good_raw) = policy.known_good_path.as_ref() else {
        return Err(Error::Internal(
            "reported:integrity heal failed: no known_good_path configured".into(),
        ));
    };
    let Some(expected) = policy.expected_digest else {
        return Err(Error::Internal(
            "reported:integrity heal failed: expected digest missing before restore".into(),
        ));
    };
    let artifact_raw = resolve_artifact_path()?;
    ensure_under_roots(good_raw, &policy.allowed_path_roots)?;
    ensure_under_roots(&artifact_raw, &policy.allowed_path_roots)?;
    let (good, artifact) = distinct_file_pair(good_raw, &artifact_raw)?;

    // TOCTOU guard: known-good must still match the sealed digest.
    let good_digest = digest_file(&good)?;
    if good_digest != expected {
        return Err(Error::Internal(format!(
            "reported:integrity known-good digest drift expected={expected} actual={good_digest}"
        )));
    }
    // Re-confirm path is still a regular file after digest read.
    let _ = require_existing_file(&good)?;
    reject_symlink(&artifact)?;

    let tmp = random_sidecar_path(&artifact, "stage")?;
    let bak = random_sidecar_path(&artifact, "bak")?;
    {
        let mut out = create_exclusive_regular(&tmp)?;
        let mut input = open_existing_regular(&good)?;
        let mut buf = [0u8; 8192];
        loop {
            let n = input.read(&mut buf).map_err(Error::Io)?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).map_err(Error::Io)?;
        }
        out.flush().map_err(Error::Io)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&good)
            .map(|m| m.permissions().mode())
            .unwrap_or(0o755);
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(mode));
    }
    let staged = digest_file(&tmp)?;
    if staged != expected {
        let _ = fs::remove_file(&tmp);
        return Err(Error::Internal(format!(
            "reported:integrity staged restore digest mismatch expected={expected} actual={staged}"
        )));
    }

    let had_artifact = artifact.exists();
    if had_artifact {
        reject_symlink(&artifact)?;
        fs::rename(&artifact, &bak).map_err(Error::Io)?;
    }
    if let Err(err) = fs::rename(&tmp, &artifact) {
        let _ = fs::remove_file(&tmp);
        if had_artifact {
            let _ = fs::rename(&bak, &artifact);
        }
        return Err(Error::Io(err));
    }
    let after = digest_file(&artifact)?;
    if after != expected {
        let _ = fs::remove_file(&artifact);
        if had_artifact {
            let _ = fs::rename(&bak, &artifact);
        }
        return Err(Error::Internal(format!(
            "reported:integrity post-restore digest mismatch expected={expected} actual={after}"
        )));
    }
    if had_artifact {
        let _ = fs::remove_file(&bak);
    }
    LAST_RESTORE.store(true, Ordering::SeqCst);
    lock_policy().expected_digest = Some(expected);
    Ok(())
}

fn random_sidecar_path(artifact: &Path, tag: &str) -> Result<PathBuf> {
    let mut rand = [0u8; 8];
    getrandom::getrandom(&mut rand)
        .map_err(|err| Error::Io(std::io::Error::other(format!("getrandom failed: {err}"))))?;
    let mut hex = String::with_capacity(16);
    for b in rand {
        hex.push_str(&format!("{b:02x}"));
    }
    let stem = artifact
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "lovelacer".into());
    let name = format!("{stem}.lovelacer-{tag}-{hex}");
    let mut out = artifact.to_path_buf();
    out.set_file_name(name);
    reject_symlink(&out)?;
    Ok(out)
}
