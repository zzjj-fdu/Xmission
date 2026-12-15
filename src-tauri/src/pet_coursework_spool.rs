#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn writes_large_files_in_order_and_reopens_from_start() {
        let path = test_path("large");
        let chunk = vec![0x52; CHUNK_BYTES];
        let expected = 257 * CHUNK_BYTES as u64 + 3;
        let mut writer = DraftWriter::new(&path, expected).unwrap();
        for i in 0..257 {
            writer.append(i * CHUNK_BYTES as u64, &chunk).unwrap();
        }
        writer.append(expected - 3, b"end").unwrap();
        let draft = writer.finish().unwrap();
        assert_eq!(draft.size, expected);
        for _ in 0..2 {
            let mut file = draft.open_for_upload().unwrap();
            let mut first = [0; 4];
            file.read_exact(&mut first).unwrap();
            assert_eq!(first, [0x52; 4]);
            assert_eq!(file.metadata().unwrap().len(), expected);
        }
        drop(draft);
        assert!(!path.exists());
    }

    #[test]
    fn rejects_missing_replayed_and_oversized_chunks() {
        let path = test_path("sequence");
        let mut writer = DraftWriter::new(&path, 6).unwrap();
        assert!(writer.append(1, b"abc").is_err());
        assert!(writer.append(0, b"abcdefgh").is_err());
        writer.append(0, b"abc").unwrap();
        assert!(writer.append(0, b"abc").is_err());
        assert!(writer.finish().is_err());
        assert!(!path.exists());
    }

    #[test]
    fn streaming_digest_matches_existing_pending_journal() {
        use std::hash::{Hash, Hasher};
        let path = test_path("digest");
        let payload = b"test in varied parts";
        let mut legacy = std::collections::hash_map::DefaultHasher::new();
        payload.as_slice().hash(&mut legacy);
        let mut writer = DraftWriter::new(&path, payload.len() as u64).unwrap();
        writer.append(0, &payload[..3]).unwrap();
        writer.append(3, &payload[3..]).unwrap();
        assert_eq!(writer.finish().unwrap().digest, format!("{:016x}", legacy.finish()));
    }

    fn test_path(label: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("xmission-pet-{}-{label}.tmp", std::process::id()))
    }
}
// Bounded writes into an anonymous draft. Closing the last handle discards it.
use std::collections::hash_map::DefaultHasher;
use std::fs::{File, OpenOptions};
use std::hash::{Hash, Hasher};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::Path;

pub const CHUNK_BYTES: usize = 1024 * 1024;

pub struct DraftWriter {
    file: File,
    expected: u64,
    written: u64,
    hasher: DefaultHasher,
}

pub struct DraftFile {
    file: File,
    pub size: u64,
    pub digest: String,
}

impl DraftWriter {
    pub fn new(path: &Path, expected: u64) -> io::Result<Self> {
        if expected == 0 {
            return Err(io::Error::other("请选择非空文件"));
        }
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
            options.custom_flags(FILE_FLAG_DELETE_ON_CLOSE);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(path)?;
        #[cfg(not(windows))]
        std::fs::remove_file(path)?;
        let mut hasher = DefaultHasher::new();
        // Match the old Hash impl for &[u8] to recover in-flight receipts from
        // an older version. This digest identifies files, not authorization.
        (expected as usize).hash(&mut hasher);
        Ok(Self { file, expected, written: 0, hasher })
    }

    pub fn append(&mut self, offset: u64, chunk: &[u8]) -> io::Result<()> {
        let next = offset.checked_add(chunk.len() as u64);
        if offset != self.written || chunk.is_empty() || chunk.len() > CHUNK_BYTES || next.is_none_or(|end| end > self.expected) {
            return Err(io::Error::other("文件分块顺序或大小无效，请重新选择文件"));
        }
        self.file.write_all(chunk)?;
        self.hasher.write(chunk);
        self.written = next.unwrap();
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<DraftFile> {
        if self.written != self.expected {
            return Err(io::Error::other("文件未接收完整，请重新选择文件"));
        }
        self.file.flush()?;
        self.file.seek(SeekFrom::Start(0))?;
        Ok(DraftFile { file: self.file, size: self.expected, digest: format!("{:016x}", self.hasher.finish()) })
    }
}

impl DraftFile {
    pub fn open_for_upload(&self) -> io::Result<File> {
        let mut file = self.file.try_clone()?;
        file.seek(SeekFrom::Start(0))?;
        Ok(file)
    }
}

