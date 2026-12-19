use std::{fs::File, io, io::Write, path::Path, sync::Arc};

pub fn bad<T>(msg: impl Into<String>) -> io::Result<T> {
    Err(io::Error::new(io::ErrorKind::InvalidData, msg.into()))
}

pub fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

pub fn u64le(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

/// Errors unless `[pos, pos+len)` fits inside `total`.
pub fn check_window(pos: u64, len: u64, total: u64) -> io::Result<()> {
    match pos.checked_add(len) {
        Some(end) if end <= total => Ok(()),
        _ => bad(format!("trecho {pos:#x}+{len:#x} além do fim {total:#x} (arquivo incompleto?)")),
    }
}

/// Random-access byte source: a raw file window or a decrypted NCA section.
#[allow(clippy::len_without_is_empty)] // a window size, not a collection
pub trait Storage: Clone {
    fn len(&self) -> u64;
    fn read_at(&self, pos: u64, buf: &mut [u8]) -> io::Result<()>;
    fn slice(&self, offset: u64, len: u64) -> io::Result<Self>;

    fn read_vec(&self, pos: u64, n: usize) -> io::Result<Vec<u8>> {
        // `n` may come from a malformed file: fail instead of aborting on a huge allocation.
        let mut v = Vec::new();
        v.try_reserve_exact(n)?;
        v.resize(n, 0);
        self.read_at(pos, &mut v)?;
        Ok(v)
    }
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
}

impl Storage for SubFile {
    fn len(&self) -> u64 {
        self.len
    }

    fn slice(&self, offset: u64, len: u64) -> io::Result<Self> {
        check_window(offset, len, self.len)?;
        Ok(Self { file: self.file.clone(), offset: self.offset + offset, len })
    }

    fn read_at(&self, pos: u64, buf: &mut [u8]) -> io::Result<()> {
        check_window(pos, buf.len() as u64, self.len)?;
        read_exact_at(&self.file, self.offset + pos, buf)
    }
}

/// Rejects names that could escape the output folder (crafted RomFS/PFS0).
pub fn safe_name(name: &str) -> io::Result<&str> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '\0', ':']) {
        return bad(format!("nome de arquivo inválido: {name:?}"));
    }
    Ok(name)
}

/// Streams `src[start..start+len]` into a new file at `path`, `buf.len()` bytes at a time.
pub fn copy_out<S: Storage>(src: &S, start: u64, len: u64, path: &Path, buf: &mut [u8]) -> io::Result<()> {
    check_window(start, len, src.len())?;
    let mut out = File::create(path)?;
    let mut done = 0;
    while done < len {
        let n = (len - done).min(buf.len() as u64) as usize;
        src.read_at(start + done, &mut buf[..n])?;
        out.write_all(&buf[..n])?;
        done += n as u64;
    }
    Ok(())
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
