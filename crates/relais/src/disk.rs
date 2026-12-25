//! The engine's disk orders, carried out on a directory.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use engine::{DiskOp, Reading};

pub struct Disk {
    directory: PathBuf,
    files: HashMap<u32, File>,
    /// Kept open for its lock: two services must not share a directory. The
    /// system releases it when the process ends, however it ends.
    _lock: File,
}

pub fn file_name(segment: u32) -> String {
    format!("{segment:010}.log")
}

/// Segment held by a file of this name.
pub fn segment(name: &str) -> Option<u32> {
    name.strip_suffix(".log").filter(|digits| digits.len() == 10)?.parse().ok()
}

impl Disk {
    pub fn open(directory: &Path) -> io::Result<Self> {
        std::fs::create_dir_all(directory)?;
        if let Some(parent) = directory.canonicalize()?.parent() {
            sync_directory(parent)?;
        }
        let lock =
            OpenOptions::new().create(true).truncate(false).write(true).open(directory.join("lock"))?;
        lock.try_lock().map_err(|_| io::Error::other("another process uses this directory"))?;
        Ok(Self { directory: directory.into(), files: HashMap::new(), _lock: lock })
    }

    pub fn execute(&mut self, order: DiskOp) -> io::Result<Reading> {
        match order {
            DiskOp::List => {
                let mut segments = Vec::new();
                for entry in std::fs::read_dir(&self.directory)? {
                    let entry = entry?;
                    if let Some(segment) = entry.file_name().to_str().and_then(segment) {
                        let length = u32::try_from(entry.metadata()?.len());
                        segments.push((segment, length.map_err(|_| io::Error::other("segment too long"))?));
                    }
                }
                Ok(Reading::Segments(segments))
            }
            DiskOp::Read { segment, offset, length } => {
                let mut bytes = vec![0; length as usize];
                read_at(self.file(segment)?, &mut bytes, offset as u64)?;
                Ok(Reading::Bytes(bytes))
            }
            DiskOp::Create { segment } => {
                let path = self.directory.join(file_name(segment));
                let file = OpenOptions::new().read(true).write(true).create_new(true).open(path)?;
                self.files.insert(segment, file);
                Ok(Reading::Done)
            }
            DiskOp::Write { segment, offset, bytes } => {
                write_at(self.file(segment)?, &bytes, offset as u64)?;
                Ok(Reading::Done)
            }
            DiskOp::Truncate { segment, length } => {
                self.file(segment)?.set_len(length as u64)?;
                Ok(Reading::Done)
            }
            DiskOp::Sync { segment } => {
                // fdatasync on Linux: the length is saved, the dates are not.
                self.file(segment)?.sync_data()?;
                Ok(Reading::Done)
            }
            DiskOp::SyncNames => {
                sync_directory(&self.directory)?;
                Ok(Reading::Done)
            }
            DiskOp::Remove { segment } => {
                self.files.remove(&segment);
                std::fs::remove_file(self.directory.join(file_name(segment)))?;
                Ok(Reading::Done)
            }
        }
    }

    fn file(&mut self, segment: u32) -> io::Result<&File> {
        if !self.files.contains_key(&segment) {
            let path = self.directory.join(file_name(segment));
            self.files.insert(segment, OpenOptions::new().read(true).write(true).open(path)?);
        }
        Ok(&self.files[&segment])
    }
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

/// Windows offers no such order. NTFS keeps names in its own journal.
#[cfg(not(unix))]
fn sync_directory(_: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn read_at(file: &File, bytes: &mut [u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, bytes, offset)
}

#[cfg(unix)]
fn write_at(file: &File, bytes: &[u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(file, bytes, offset)
}

#[cfg(windows)]
fn read_at(file: &File, mut bytes: &mut [u8], mut offset: u64) -> io::Result<()> {
    while !bytes.is_empty() {
        let read = std::os::windows::fs::FileExt::seek_read(file, bytes, offset)?;
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        bytes = &mut bytes[read..];
        offset += read as u64;
    }
    Ok(())
}

#[cfg(windows)]
fn write_at(file: &File, mut bytes: &[u8], mut offset: u64) -> io::Result<()> {
    while !bytes.is_empty() {
        let written = std::os::windows::fs::FileExt::seek_write(file, bytes, offset)?;
        bytes = &bytes[written..];
        offset += written as u64;
    }
    Ok(())
}
