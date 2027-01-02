//! Content-addressed sidecar storage for draft and stashed prompt images (`<config>/stash-attachments/<sha256>.<ext>`),
//! keeping `composer.json` lightweight while surviving restarts and deduplicating identical attachments.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ccm_domain::backend::chat::ImageAttachment;
use claude_code_manager_core::image_file::MAX_IMAGE_BYTES;

use super::file;

/// How long a blob no document names is left alone: each is written ahead of the draft or stash naming it.
const ORPHAN_GRACE: Duration = Duration::from_secs(60);

/// Computes the deterministic content-addressed filename `<64-hex-sha256>.<ext>` for `bytes` and `media_type`.
pub fn stash_blob_name(bytes: &[u8], media_type: &str) -> String {
    let ext = ext_for_media_type(media_type);
    format!("{}.{ext}", sha256_hex(bytes))
}

/// Validates that `blob` is a strict `<64 lowercase hex>.<ext>` filename with no path separators or traversal.
pub fn valid_blob_name(blob: &str) -> bool {
    let Some((stem, ext)) = blob.split_once('.') else { return false };
    stem.len() == 64 && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) && matches!(ext, "png" | "jpg" | "gif" | "webp")
}

fn ext_for_media_type(media_type: &str) -> &'static str {
    match media_type {
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => "png",
    }
}

fn sniff_media_type(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

/// Sidecar directory holding raw image bytes for composer drafts and stashed prompts.
#[derive(Clone, Debug)]
pub struct StashBlobStore {
    dir: PathBuf,
}

impl StashBlobStore {
    pub fn new(dir: impl Into<PathBuf>) -> StashBlobStore {
        StashBlobStore { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Writes `image`'s decoded bytes to `<dir>/<blob>` atomically, skipping if the content-addressed file exists.
    pub fn write(&self, blob: &str, image: &ImageAttachment) -> io::Result<()> {
        if !valid_blob_name(blob) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid stash attachment name"));
        }
        let bytes = STANDARD.decode(&image.base64).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        if bytes.len() as u64 > MAX_IMAGE_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "too_large"));
        }
        let media = sniff_media_type(&bytes).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "not_image"))?;
        let expected = stash_blob_name(&bytes, media);
        if blob != expected {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "stash attachment digest mismatch"));
        }
        let path = self.dir.join(blob);
        if path.exists() {
            return Ok(());
        }
        file::write_atomic(&path, &bytes)
    }

    /// Reads `<dir>/<blob>` back as a base64 `ImageAttachment`, returning a short reason on failure.
    pub fn read(&self, blob: &str) -> Result<ImageAttachment, String> {
        if !valid_blob_name(blob) {
            return Err("invalid_name".into());
        }
        let path = self.dir.join(blob);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err("not_found".into()),
            Err(e) => return Err(e.to_string()),
        };
        if bytes.len() as u64 > MAX_IMAGE_BYTES {
            return Err("too_large".into());
        }
        let media_type = sniff_media_type(&bytes).ok_or_else(|| "not_image".to_owned())?;
        Ok(ImageAttachment { media_type: media_type.to_owned(), base64: STANDARD.encode(&bytes) })
    }

    /// Removes specific blobs that are no longer referenced after a composer edit.
    pub fn remove_many<'a>(&self, blobs: impl IntoIterator<Item = &'a str>) {
        for blob in blobs {
            if valid_blob_name(blob) {
                let _ = file::remove_if_present(&self.dir.join(blob));
            }
        }
    }

    /// Removes every blob file in `<dir>` not named in `referenced`, but for in-flight `.tmp` files and those younger than
    /// `ORPHAN_GRACE`, whose draft or stash may be right behind them.
    pub fn gc(&self, referenced: &BTreeSet<&str>) -> io::Result<usize> {
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(e),
        };
        let mut removed = 0;
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else { continue };
            if name.ends_with(".tmp") || referenced.contains(name) {
                continue;
            }
            let age = entry.metadata().and_then(|m| m.modified()).ok().and_then(|at| at.elapsed().ok());
            if age.is_some_and(|age| age < ORPHAN_GRACE) {
                continue;
            }
            if entry.file_type().is_ok_and(|t| t.is_file()) && std::fs::remove_file(entry.path()).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }
}

/// Pure-Rust FIPS 180-4 SHA-256 digest rendered as 64 lowercase hex characters.
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be,
        0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa,
        0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85,
        0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3,
        0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f,
        0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, &word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }
    let mut out = String::with_capacity(64);
    for word in h {
        use std::fmt::Write;
        let _ = write!(&mut out, "{word:08x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const TINY_PNG: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D', b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
        0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0a, b'I', b'D', b'A', b'T', 0x78, 0x9c, 0x63,
        0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60,
        0x82,
    ];

    #[test]
    fn sha256_matches_standard_test_vectors() {
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn blob_store_writes_dedups_reads_validates_and_gcs_orphans() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let store = StashBlobStore::new(dir.path().join("stash-attachments"));
        let image = ImageAttachment { media_type: "image/png".into(), base64: STANDARD.encode(TINY_PNG) };
        let blob = stash_blob_name(TINY_PNG, "image/png");
        assert!(valid_blob_name(&blob));
        assert!(!valid_blob_name("../escape.png"));
        assert!(!valid_blob_name("not-hex.png"));

        store.write(&blob, &image).unwrap_or_else(|e| panic!("{e}"));
        store.write(&blob, &image).unwrap_or_else(|e| panic!("dedup write: {e}"));
        assert_eq!(store.read(&blob), Ok(image.clone()));

        let bogus = format!("{}.png", "0".repeat(64));
        assert_eq!(store.read(&bogus), Err("not_found".into()));
        assert!(store.write(&bogus, &image).is_err(), "digest mismatch rejected");
        assert!(store.write("../escape.png", &image).is_err(), "traversal rejected");

        // Orphan GC keeps referenced blobs and removes unreferenced ones.
        let orphan = store.dir().join(format!("{}.png", "a".repeat(64)));
        std::fs::write(&orphan, TINY_PNG).unwrap_or_else(|e| panic!("{e}"));
        let kept = BTreeSet::from([blob.as_str()]);
        assert_eq!(store.gc(&kept).unwrap_or_else(|e| panic!("{e}")), 0, "its draft or stash may be right behind it");
        let old = std::time::SystemTime::now() - ORPHAN_GRACE;
        let file = std::fs::File::options().write(true).open(&orphan).unwrap_or_else(|e| panic!("{e}"));
        file.set_modified(old).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(store.gc(&kept).unwrap_or_else(|e| panic!("{e}")), 1);
        assert!(!orphan.exists());
        assert!(store.dir().join(&blob).exists());

        store.remove_many([blob.as_str()]);
        assert!(!store.dir().join(&blob).exists());
    }
}
