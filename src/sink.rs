//! Blob storage backends: files on disk (native CLI / WASI with a preopened dir)
//! or in-memory (WASM hosts that read blobs back out of linear memory).

use crate::sha256::sha256_hex;
use std::collections::BTreeMap;

pub trait BlobSink {
    /// Persist `data` and return the path/identifier to show in the pointer.
    fn store(&mut self, ext: &str, data: &[u8]) -> String;
}

fn blob_name(ext: &str, data: &[u8]) -> String {
    format!("{}.{}", &sha256_hex(data)[..16], ext)
}

/// Writes blobs to `dir` (created on demand). Falls back to `memory://` ids if
/// the directory cannot be written (e.g. a read-only sandbox).
pub struct DirSink {
    pub dir: String,
    pub written: Vec<String>,
    fallback: MemorySink,
}

impl DirSink {
    pub fn new(dir: &str) -> Self {
        DirSink { dir: dir.trim_end_matches('/').to_string(), written: Vec::new(), fallback: MemorySink::default() }
    }
}

impl BlobSink for DirSink {
    fn store(&mut self, ext: &str, data: &[u8]) -> String {
        let path = format!("{}/{}", self.dir, blob_name(ext, data));
        if std::fs::create_dir_all(&self.dir).is_ok() && std::fs::write(&path, data).is_ok() {
            if !self.written.contains(&path) {
                self.written.push(path.clone());
            }
            path
        } else {
            self.fallback.store(ext, data)
        }
    }
}

#[derive(Default)]
pub struct MemorySink {
    pub blobs: BTreeMap<String, Vec<u8>>,
}

impl BlobSink for MemorySink {
    fn store(&mut self, ext: &str, data: &[u8]) -> String {
        let id = format!("memory://{}", blob_name(ext, data));
        self.blobs.entry(id.clone()).or_insert_with(|| data.to_vec());
        id
    }
}

/// Discards blob contents but still yields content-addressed pointers
/// (used when the host does not want anything written).
#[derive(Default)]
pub struct NullSink;

impl BlobSink for NullSink {
    fn store(&mut self, ext: &str, data: &[u8]) -> String {
        format!("blob://{}", blob_name(ext, data))
    }
}
