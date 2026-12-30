use std::{
    fmt,
    fs::File,
    io::{self, Read, Write},
    path::Path,
    sync::Arc,
};

use tempfile::{NamedTempFile, TempPath};

pub const DEFAULT_RESPONSE_BODY_MEMORY_LIMIT_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone)]
pub struct ResponseBody {
    backing: Arc<ResponseBodyBacking>,
}

enum ResponseBodyBacking {
    Memory(Vec<u8>),
    File { path: TempPath, len: u64 },
}

impl ResponseBody {
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        Self {
            backing: Arc::new(ResponseBodyBacking::Memory(bytes)),
        }
    }

    pub fn len(&self) -> u64 {
        match self.backing.as_ref() {
            ResponseBodyBacking::Memory(bytes) => bytes.len() as u64,
            ResponseBodyBacking::File { len, .. } => *len,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn is_file_backed(&self) -> bool {
        matches!(self.backing.as_ref(), ResponseBodyBacking::File { .. })
    }

    pub fn read_prefix(&self, limit: usize) -> io::Result<Vec<u8>> {
        let length = self.len().min(limit as u64) as usize;
        match self.backing.as_ref() {
            ResponseBodyBacking::Memory(bytes) => Ok(bytes[..length].to_vec()),
            ResponseBodyBacking::File { path, .. } => {
                let mut prefix = Vec::with_capacity(length);
                File::open(path)?
                    .take(limit as u64)
                    .read_to_end(&mut prefix)?;
                Ok(prefix)
            }
        }
    }

    pub fn read_all(&self) -> io::Result<Vec<u8>> {
        match self.backing.as_ref() {
            ResponseBodyBacking::Memory(bytes) => Ok(bytes.clone()),
            ResponseBodyBacking::File { path, .. } => {
                let mut file = File::open(path)?;
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes)?;
                Ok(bytes)
            }
        }
    }

    pub fn write_to<W: Write>(&self, writer: &mut W) -> io::Result<u64> {
        match self.backing.as_ref() {
            ResponseBodyBacking::Memory(bytes) => {
                writer.write_all(bytes)?;
                Ok(bytes.len() as u64)
            }
            ResponseBodyBacking::File { path, .. } => {
                let mut file = File::open(path)?;
                io::copy(&mut file, writer)
            }
        }
    }

    pub(crate) fn with_bytes<T>(&self, inspect: impl FnOnce(&[u8]) -> T) -> io::Result<T> {
        match self.backing.as_ref() {
            ResponseBodyBacking::Memory(bytes) => Ok(inspect(bytes)),
            ResponseBodyBacking::File { path, .. } => with_private_file_contents(path, inspect),
        }
    }

    #[cfg(test)]
    fn file_path(&self) -> Option<&Path> {
        match self.backing.as_ref() {
            ResponseBodyBacking::Memory(_) => None,
            ResponseBodyBacking::File { path, .. } => Some(path.as_ref()),
        }
    }
}

pub(crate) fn with_private_file_contents<T>(
    path: &Path,
    inspect: impl FnOnce(&[u8]) -> T,
) -> io::Result<T> {
    let file = File::open(path)?;
    if file.metadata()?.len() == 0 {
        return Ok(inspect(&[]));
    }
    // SAFETY: callers provide a PocketFox-owned temporary file finalized before inspection.
    // The file is opened read-only, and this function never exposes a writable handle.
    let mapped = unsafe { memmap2::MmapOptions::new().map(&file)? };
    Ok(inspect(&mapped))
}

impl From<Vec<u8>> for ResponseBody {
    fn from(bytes: Vec<u8>) -> Self {
        Self::from_bytes(bytes)
    }
}

impl fmt::Debug for ResponseBody {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ResponseBody")
            .field("len", &self.len())
            .field("file_backed", &self.is_file_backed())
            .finish()
    }
}

impl PartialEq for ResponseBody {
    fn eq(&self, other: &Self) -> bool {
        if Arc::ptr_eq(&self.backing, &other.backing) {
            return true;
        }
        if self.len() != other.len() {
            return false;
        }
        match (self.read_all(), other.read_all()) {
            (Ok(left), Ok(right)) => left == right,
            _ => false,
        }
    }
}

impl Eq for ResponseBody {}

pub(crate) struct ResponseBodyWriter {
    memory_limit_bytes: u64,
    len: u64,
    memory: Vec<u8>,
    file: Option<NamedTempFile>,
}

impl ResponseBodyWriter {
    pub fn new(memory_limit_bytes: u64) -> Self {
        Self {
            memory_limit_bytes,
            len: 0,
            memory: Vec::new(),
            file: None,
        }
    }

    #[cfg(test)]
    fn is_file_backed(&self) -> bool {
        self.file.is_some()
    }

    pub fn finish(self) -> io::Result<ResponseBody> {
        let backing = match self.file {
            Some(file) => ResponseBodyBacking::File {
                path: file.into_temp_path(),
                len: self.len,
            },
            None => ResponseBodyBacking::Memory(self.memory),
        };
        Ok(ResponseBody {
            backing: Arc::new(backing),
        })
    }

    fn start_file(&mut self) -> io::Result<()> {
        if self.file.is_none() {
            let mut file = NamedTempFile::new()?;
            file.write_all(&self.memory)?;
            self.memory.clear();
            self.file = Some(file);
        }
        Ok(())
    }
}

impl Write for ResponseBodyWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.file.is_none()
            && self.len.saturating_add(bytes.len() as u64) <= self.memory_limit_bytes
        {
            self.memory.extend_from_slice(bytes);
        } else {
            self.start_file()?;
            self.file
                .as_mut()
                .expect("response spool was just initialized")
                .write_all(bytes)?;
        }
        self.len = self.len.saturating_add(bytes.len() as u64);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some(file) = &mut self.file {
            file.flush()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_body_spills_after_limit_and_preserves_exact_bytes() {
        let mut writer = ResponseBodyWriter::new(4);
        writer.write_all(&[0, 1, 2, 3]).unwrap();
        assert!(!writer.is_file_backed());
        writer.write_all(&[255, 10]).unwrap();
        assert!(writer.is_file_backed());

        let body = writer.finish().unwrap();
        assert_eq!(body.len(), 6);
        assert!(body.is_file_backed());
        assert_eq!(body.read_all().unwrap(), [0, 1, 2, 3, 255, 10]);
    }

    #[test]
    fn file_backed_body_reads_only_prefix_and_streams_to_writer() {
        let mut writer = ResponseBodyWriter::new(0);
        writer.write_all(b"response-body").unwrap();
        let body = writer.finish().unwrap();

        assert_eq!(body.read_prefix(8).unwrap(), b"response");
        let mut copied = Vec::new();
        assert_eq!(body.write_to(&mut copied).unwrap(), 13);
        assert_eq!(copied, b"response-body");
    }

    #[test]
    fn cloned_file_backed_body_removes_temporary_file_after_last_drop() {
        let mut writer = ResponseBodyWriter::new(0);
        writer.write_all(b"temporary").unwrap();
        let body = writer.finish().unwrap();
        let path = body.file_path().unwrap().to_path_buf();
        let clone = body.clone();
        drop(body);
        assert!(path.exists());
        drop(clone);
        assert!(!path.exists());
    }
}
