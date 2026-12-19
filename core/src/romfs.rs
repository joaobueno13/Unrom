//! RomFS: walks the directory/file metadata tables and streams each file to disk.
use crate::extract::Stats;
use crate::io::{Storage, bad, check_window, copy_out, safe_name, u32le, u64le};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const NONE: u32 = u32::MAX;

/// A parsed RomFS: every path and range is already validated, nothing is written yet.
pub struct RomFs<S> {
    data: S,
    dirs: Vec<PathBuf>,
    files: Vec<(PathBuf, u64, u64)>,
}

impl<S: Storage> RomFs<S> {
    pub fn open(r: S) -> io::Result<Self> {
        if r.len() < 0x50 {
            return bad("RomFS menor que o header");
        }
        let h = r.read_vec(0, 0x50)?;
        let table = |o: usize| {
            let len = u64le(&h, o + 8);
            // Entries are addressed by u32, so a larger table cannot be valid.
            if len > r.len().min(NONE as u64) {
                return bad("RomFS: tabela maior que a seção");
            }
            r.read_vec(u64le(&h, o), len as usize)
        };
        let dir_table = table(0x18)?;
        let file_table = table(0x38)?;
        let data = u64le(&h, 0x48);
        // Every entry is visited at most once in a valid image; more means a cycle.
        let mut budget = dir_table.len() / 0x18 + file_table.len() / 0x20 + 1;
        let mut tick = || {
            budget = budget.checked_sub(1).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "RomFS corrompida (ciclo)"))?;
            io::Result::Ok(())
        };

        let (mut dirs, mut files) = (Vec::new(), Vec::new());
        let mut stack = vec![(0u32, PathBuf::new())];
        while let Some((d, path)) = stack.pop() {
            let (de, _) = entry(&dir_table, d, 0x18)?;
            let mut f = u32le(de, 0xC);
            while f != NONE {
                tick()?;
                let (fe, name) = entry(&file_table, f, 0x20)?;
                let Some(start) = data.checked_add(u64le(fe, 8)) else {
                    return bad("RomFS: offset inválido");
                };
                let size = u64le(fe, 0x10);
                check_window(start, size, r.len())?;
                files.push((path.join(safe_name(name)?), start, size));
                f = u32le(fe, 4);
            }
            let mut c = u32le(de, 8);
            while c != NONE {
                tick()?;
                let (ce, name) = entry(&dir_table, c, 0x18)?;
                stack.push((c, path.join(safe_name(name)?)));
                c = u32le(ce, 4);
            }
            dirs.push(path);
        }
        Ok(Self { data: r, dirs, files })
    }

    pub fn extract(&self, out: &Path, buf: &mut [u8], st: &mut Stats) -> io::Result<()> {
        for d in &self.dirs {
            fs::create_dir_all(out.join(d))?;
        }
        for (path, start, size) in &self.files {
            let file = out.join(path);
            let replaced = file.exists();
            copy_out(&self.data, *start, *size, &file, buf)?;
            if replaced {
                st.overwritten.push(file);
            }
            st.files += 1;
            st.bytes += size;
        }
        Ok(())
    }
}

/// Fixed part + name of the entry at `off`; the name length is the last u32 of the fixed part.
fn entry(t: &[u8], off: u32, fixed: usize) -> io::Result<(&[u8], &str)> {
    let o = off as usize;
    let e = t.get(o..o + fixed).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "RomFS: entrada fora da tabela"))?;
    let n = u32le(e, fixed - 4) as usize;
    let name = t
        .get(o + fixed..)
        .and_then(|s| s.get(..n))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "RomFS: nome fora da tabela"))?;
    let name = std::str::from_utf8(name).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "RomFS: nome não é UTF-8"))?;
    Ok((e, name))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn put(v: &mut Vec<u8>, words: &[u32], name: &str) {
        words.iter().for_each(|w| v.extend(w.to_le_bytes()));
        v.extend(name.as_bytes());
        while !v.len().is_multiple_of(4) {
            v.push(0);
        }
    }

    /// root/{a_name = "AAAA", sub_name/b.txt = "hello world"}
    pub fn build(a_name: &str, sub_name: &str) -> Vec<u8> {
        let mut dirs = Vec::new();
        put(&mut dirs, &[0, NONE, 0x18, 0, NONE, 0], "");
        let a_len = (0x20 + a_name.len()).div_ceil(4) * 4;
        put(&mut dirs, &[0, NONE, NONE, a_len as u32, NONE, sub_name.len() as u32], sub_name);
        let mut files = Vec::new();
        put(&mut files, &[0, NONE, 0, 0, 4, 0, NONE, a_name.len() as u32], a_name);
        put(&mut files, &[0x18, NONE, 16, 0, 11, 0, NONE, 5], "b.txt");

        let meta = 0x50 + dirs.len() + files.len();
        let data = meta.div_ceil(16) * 16;
        let mut h = Vec::new();
        let fields = [0x50, 0x50, 0, 0x50, dirs.len(), meta - files.len(), 0, meta - files.len(), files.len(), data];
        fields.iter().for_each(|&f| h.extend((f as u64).to_le_bytes()));
        h.extend(dirs);
        h.extend(files);
        h.resize(data, 0);
        h.extend(b"AAAA");
        h.resize(data + 16, 0);
        h.extend(b"hello world");
        h
    }
}
