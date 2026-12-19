//! RomFS: walks the directory/file metadata tables and streams each file to disk.
use crate::extract::Writer;
use crate::io::{Storage, bad, check_window, safe_name, u32le, u64le};
use std::{
    io,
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

    pub fn size(&self) -> u64 {
        self.files.iter().fold(0, |sum, f| sum.saturating_add(f.2))
    }

    /// Writes the tree under `dir`, relative to the writer's root.
    pub(crate) fn extract(&self, dir: &Path, w: &mut Writer) -> io::Result<()> {
        for d in &self.dirs {
            w.create_dir(&dir.join(d))?;
        }
        for (path, start, size) in &self.files {
            w.copy(&self.data, *start, *size, &dir.join(path))?;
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

    /// Files f00000.bin, f00001.bin... of these sizes, each filled with its index.
    pub fn build_flat(sizes: &[usize]) -> Vec<u8> {
        let mut dirs = Vec::new();
        put(&mut dirs, &[0, NONE, NONE, 0, NONE, 0], "");
        let (mut files, mut data) = (Vec::new(), Vec::new());
        for (i, &size) in sizes.iter().enumerate() {
            let next = if i + 1 < sizes.len() { (i as u32 + 1) * 0x2C } else { NONE };
            put(&mut files, &[0, next, data.len() as u32, 0, size as u32, 0, NONE, 10], &format!("f{i:05}.bin"));
            data.resize(data.len() + size, i as u8);
        }
        let start = 0x50 + dirs.len() + files.len();
        let fields = [0x50, 0x50, 0, 0x50, dirs.len(), 0, 0, 0x50 + dirs.len(), files.len(), start];
        let mut h: Vec<u8> = fields.iter().flat_map(|&f| (f as u64).to_le_bytes()).collect();
        h.extend(dirs);
        h.extend(files);
        h.extend(data);
        h
    }
}
