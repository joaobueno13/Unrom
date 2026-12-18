use std::{fs::File, io, path::Path, sync::Arc};

pub fn bad<T>(msg: impl Into<String>) -> io::Result<T> {
    Err(io::Error::new(io::ErrorKind::InvalidData, msg.into()))
}

pub fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

pub fn u64le(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

/// A window `[offset, offset+len)` of a shared file, read with positional reads
/// so NCAs inside an NSP/XCI are never copied out.
#[derive(Clone)]
pub struct SubFile {
    file: Arc<File>,
    offset: u64,
    len: u64,
}

impl SubFile {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        Self::from_file(File::open(path)?)
    }

    pub fn from_file(file: File) -> io::Result<Self> {
        let len = file.metadata()?.len();
        Ok(Self { file: Arc::new(file), offset: 0, len })
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn slice(&self, offset: u64, len: u64) -> io::Result<Self> {
        match offset.checked_add(len) {
            Some(end) if end <= self.len => {
                Ok(Self { file: self.file.clone(), offset: self.offset + offset, len })
            }
            _ => bad(format!("slice {offset:#x}+{len:#x} past end {:#x}", self.len)),
        }
    }

    pub fn read_at(&self, pos: u64, buf: &mut [u8]) -> io::Result<()> {
        match pos.checked_add(buf.len() as u64) {
            Some(end) if end <= self.len => read_exact_at(&self.file, self.offset + pos, buf),
            _ => bad(format!("read {pos:#x}+{:#x} past end {:#x}", buf.len(), self.len)),
        }
    }

    pub fn read_vec(&self, pos: u64, n: usize) -> io::Result<Vec<u8>> {
        let mut v = vec![0; n];
        self.read_at(pos, &mut v)?;
        Ok(v)
    }
}

#[cfg(unix)]
fn read_exact_at(f: &File, pos: u64, buf: &mut [u8]) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    f.read_exact_at(buf, pos)
}

#[cfg(windows)]
fn read_exact_at(f: &File, mut pos: u64, mut buf: &mut [u8]) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        match f.seek_read(buf, pos) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => {
                buf = &mut buf[n..];
                pos += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
