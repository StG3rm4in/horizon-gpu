//! Receipts for successful executable-header checks of loose package payloads.
use crate::content::LooseFile;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Once, OnceLock},
    time::UNIX_EPOCH,
};

// Bump when the executable-header rules change.
const CHECK_VERSION: u32 = 1;
static PROCESS_STORE: OnceLock<PayloadReceipts> = OnceLock::new();
static WRITE_WARNING: Once = Once::new();

/// One receipt per mod ID, kept in the writable game home.
pub struct PayloadReceipts {
    directory: PathBuf,
}

impl PayloadReceipts {
    pub fn in_home(home: &Path) -> Self {
        Self {
            directory: home.join(".horizon-cache/package-headers"),
        }
    }

    /// Set the default for this game process before reading packages. Pass an absolute home.
    pub fn configure_process(home: &Path) {
        let _ = PROCESS_STORE.set(Self::in_home(home));
    }

    pub(crate) fn process() -> Option<&'static Self> {
        PROCESS_STORE.get()
    }

    /// The caller obtained the ID from a validated manifest.
    pub(crate) fn for_inventory(&self, id: &str, files: &[LooseFile]) -> Option<Receipt> {
        Some(Receipt {
            path: self.directory.join(format!("{id}.sha256")),
            digest: inventory_digest(files, CHECK_VERSION)?,
        })
    }

    /// The receipt of a `.hmod` archive, apart from a folder of the same ID: one may replace
    /// the other, and each must prove its own checks.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn for_archive(&self, id: &str, digest: ArchiveDigest) -> Option<Receipt> {
        Some(Receipt {
            path: self.directory.join(format!("{id}.hmod.sha256")),
            digest: digest.finish()?,
        })
    }
}

fn inventory_digest(files: &[LooseFile], version: u32) -> Option<[u8; 32]> {
    let mut files: Vec<_> = files.iter().collect();
    files.sort_unstable_by_key(|&file| file.name.as_str());

    let mut hash = Sha256::new();
    hash.update(version.to_le_bytes());
    for file in files {
        let name = file.name.as_bytes();
        hash.update((name.len() as u64).to_le_bytes());
        hash.update(name);
        hash.update(file.metadata.len().to_le_bytes());
        // Missing timestamps make the whole inventory ineligible for a receipt.
        hash_modified(&mut hash, &file.metadata)?;
    }
    Some(hash.finalize().into())
}

fn hash_modified(hash: &mut Sha256, metadata: &fs::Metadata) -> Option<()> {
    let modified = metadata.modified().ok()?;
    let (before_epoch, duration) = match modified.duration_since(UNIX_EPOCH) {
        Ok(duration) => (false, duration),
        Err(error) => (true, error.duration()),
    };
    hash.update([u8::from(before_epoch)]);
    hash.update(duration.as_secs().to_le_bytes());
    hash.update(duration.subsec_nanos().to_le_bytes());
    Some(())
}

/// What a `.hmod` receipt covers: the archive file's size and modification time, then every
/// central-directory entry in archive order (name, sizes, CRC-32 and mode). The directory is
/// already in memory once the archive is open, so the key costs no entry read; any rewrite that
/// changes an entry's bytes changes its CRC or size.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct ArchiveDigest(Option<Sha256>);

#[cfg(not(target_arch = "wasm32"))]
impl ArchiveDigest {
    pub(crate) fn new(archive: &fs::Metadata) -> Self {
        let mut hash = Sha256::new();
        hash.update(CHECK_VERSION.to_le_bytes());
        hash.update(b"hmod");
        hash.update(archive.len().to_le_bytes());
        // As for folders: no timestamp, no receipt.
        Self(hash_modified(&mut hash, archive).map(|()| hash))
    }

    pub(crate) fn entry(&mut self, name: &str, size: u64, compressed: u64, crc32: u32, mode: u32) {
        if let Some(hash) = &mut self.0 {
            hash.update((name.len() as u64).to_le_bytes());
            hash.update(name.as_bytes());
            hash.update(size.to_le_bytes());
            hash.update(compressed.to_le_bytes());
            hash.update(crc32.to_le_bytes());
            hash.update(mode.to_le_bytes());
        }
    }

    fn finish(self) -> Option<[u8; 32]> {
        self.0.map(|hash| hash.finalize().into())
    }
}

pub(crate) struct Receipt {
    path: PathBuf,
    digest: [u8; 32],
}

impl Receipt {
    pub(crate) fn matches(&self) -> bool {
        fs::symlink_metadata(&self.path)
            .is_ok_and(|meta| meta.is_file() && meta.len() == self.digest.len() as u64)
            && File::open(&self.path).is_ok_and(|mut file| {
                let mut digest = [0; 32];
                file.read_exact(&mut digest).is_ok()
                    && digest == self.digest
                    && matches!(file.read(&mut [0]), Ok(0))
            })
    }

    pub(crate) fn record(&self) {
        if let Err(error) = self.write() {
            WRITE_WARNING.call_once(|| {
                let message = format!(
                    "Cannot write package header receipt {}: {error}",
                    self.path.display()
                );
                if log::max_level() == log::LevelFilter::Off {
                    // Initial native validation runs before the game installs its logger.
                    eprintln!("Horizon: {message}");
                } else {
                    log::warn!("{message}");
                }
            });
        }
    }

    fn write(&self) -> io::Result<()> {
        let directory = self.path.parent().expect("receipt in its store");
        fs::create_dir_all(directory)?;
        let mut pending = tempfile::NamedTempFile::new_in(directory)?;
        pending.write_all(&self.digest)?;
        pending.persist(&self.path)?;
        Ok(())
    }
}

#[cfg(all(test, unix))]
#[path = "payload_receipts_tests.rs"]
mod tests;
