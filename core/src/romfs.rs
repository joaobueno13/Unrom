//! RomFS: walks the directory/file metadata tables and streams each file to disk.
use crate::extract::{Writer, add_blocks};
use crate::io::{Storage, bad, check_window, safe_name, u32le, u64le};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

const NONE: u32 = u32::MAX;
/// Millions of entries; only stops corrupt sizes from using up the memory.
const MAX_TABLE: u64 = 256 << 20;
/// Longest path Android accepts; also bounds the memory a crafted tree can take.
const MAX_PATH: usize = 4096;

/// A parsed RomFS: every path and range is already validated, nothing is written yet.
pub struct RomFs<S> {
    data: S,
    dirs: Vec<PathBuf>,
    files: Vec<(PathBuf, u64, u64)>,
}

impl<S: Storage> RomFs<S> {
    pub fn open(r: S) -> io::Result<Self> {
        if r.len() < 0x50 {
            return bad(t!("RomFS menor que o header", "RomFS is smaller than its header"));
        }
        let h = r.read_vec(0, 0x50)?;
        let table = |o: usize| {
            let len = u64le(&h, o + 8);
            if len > r.len().min(MAX_TABLE) {
                return bad(t!("RomFS: tabela maior que a seção ou grande demais", "RomFS: table larger than the section or too big"));
            }
            r.read_vec(u64le(&h, o), len as usize)
        };
        let dir_table = table(0x18)?;
        let file_table = table(0x38)?;
        let data = u64le(&h, 0x48);
        // Every entry is visited at most once in a valid image; more means a cycle.
        let mut budget = dir_table.len() / 0x18 + file_table.len() / 0x20 + 1;
        let mut tick = || {
            budget = budget.checked_sub(1).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, t!("RomFS corrompida (ciclo)", "corrupted RomFS (loop)")))?;
            io::Result::Ok(())
        };

        let (mut dirs, mut files) = (Vec::new(), Vec::new());
        let mut stack = vec![(0u32, PathBuf::new())];
        while let Some((d, path)) = stack.pop() {
            if path.as_os_str().len() > MAX_PATH {
                return bad(t!("RomFS: caminho longo demais", "RomFS: path is too long"));
            }
            let (de, _) = entry(&dir_table, d, 0x18)?;
            let mut f = u32le(de, 0xC);
            while f != NONE {
                tick()?;
                let (fe, name) = entry(&file_table, f, 0x20)?;
                let Some(start) = data.checked_add(u64le(fe, 8)) else {
                    return bad(t!("RomFS: offset inválido", "RomFS: invalid offset"));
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
        // In the order they are stored: the next one is then often already read, or decompressed.
        files.sort_by_key(|f| f.1);
        Ok(Self { data: r, dirs, files })
    }

    /// Folders at the first level and the bytes in each; `ROOT` stands for the files outside them.
    pub fn folders(&self) -> BTreeMap<String, u64> {
        let mut folders = BTreeMap::new();
        for (path, _, size) in &self.files {
            *folders.entry(folder(path).to_owned()).or_default() += size;
        }
        folders
    }

    /// Leaves out what is not in one of these `folders`.
    pub fn keep(&mut self, folders: &[String]) {
        let wanted = |path: &Path| folders.iter().any(|f| f == folder(path));
        self.files.retain(|f| wanted(&f.0));
        // `x` makes it the folder of a file inside `d`.
        self.dirs.retain(|d| d.as_os_str().is_empty() || wanted(&d.join("x")));
        if self.files.is_empty() {
            self.dirs.clear();
        }
    }

    /// Bytes in all files, each one rounded up to `block`.
    pub fn size(&self, block: u64) -> u64 {
        self.files.iter().fold(0, |sum, f| add_blocks(sum, f.2, block))
    }

    pub fn dirs(&self) -> u64 {
        self.dirs.len() as u64
    }

    /// Paths of all files.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.iter().filter_map(|f| f.0.to_str())
    }

    /// Contents of one file; `None` if it is not there, has more than `max` bytes or fails.
    pub fn read(&self, name: &str, max: u64) -> Option<Vec<u8>> {
        let (_, start, size) = self.files.iter().find(|f| f.0 == Path::new(name) && f.2 <= max)?;
        self.data.read_vec(*start, *size as usize).ok()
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

/// Not a valid name for a folder, so it cannot be confused with one.
pub const ROOT: &str = ".";

/// First-level folder of a file.
fn folder(file: &Path) -> &str {
    let mut parts = file.iter();
    match (parts.next().and_then(|f| f.to_str()), parts.next()) {
        (Some(folder), Some(_)) => folder,
        _ => ROOT,
    }
}

/// Fixed part + name of the entry at `off`; the name length is the last u32 of the fixed part.
fn entry(t: &[u8], off: u32, fixed: usize) -> io::Result<(&[u8], &str)> {
    let o = off as usize;
    let e = t.get(o..o + fixed).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, t!("RomFS: entrada fora da tabela", "RomFS: entry outside the table")))?;
    let n = u32le(e, fixed - 4) as usize;
    let name = t
        .get(o + fixed..)
        .and_then(|s| s.get(..n))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, t!("RomFS: nome fora da tabela", "RomFS: name outside the table")))?;
    let name = std::str::from_utf8(name).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, t!("RomFS: nome não é UTF-8", "RomFS: name is not UTF-8")))?;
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
        let files: Vec<_> = sizes.iter().enumerate().map(|(i, &n)| (format!("f{i:05}.bin"), vec![i as u8; n])).collect();
        build_files(&files.iter().map(|(name, data)| (name.as_str(), data.as_slice())).collect::<Vec<_>>())
    }

    /// These files, all at the root.
    pub fn build_files(list: &[(&str, &[u8])]) -> Vec<u8> {
        let mut dirs = Vec::new();
        put(&mut dirs, &[0, NONE, NONE, 0, NONE, 0], "");
        let (mut files, mut data) = (Vec::new(), Vec::<u8>::new());
        for (i, (name, contents)) in list.iter().enumerate() {
            let after = (files.len() + 0x20 + name.len()).next_multiple_of(4) as u32;
            let next = if i + 1 < list.len() { after } else { NONE };
            put(&mut files, &[0, next, data.len() as u32, 0, contents.len() as u32, 0, NONE, name.len() as u32], name);
            data.extend(*contents);
        }
        let start = 0x50 + dirs.len() + files.len();
        let fields = [0x50, 0x50, 0, 0x50, dirs.len(), 0, 0, 0x50 + dirs.len(), files.len(), start];
        let mut h: Vec<u8> = fields.iter().flat_map(|&f| (f as u64).to_le_bytes()).collect();
        h.extend(dirs);
        h.extend(files);
        h.extend(data);
        h
    }

    #[test]
    fn endless_nesting_is_error() {
        let name = "d".repeat(200);
        let mut dirs = Vec::new();
        put(&mut dirs, &[0, NONE, 0x18, NONE, NONE, 0], "");
        for i in 1..=30u32 {
            let child = if i == 30 { NONE } else { 0x18 + i * (0x18 + 200) };
            put(&mut dirs, &[0, NONE, child, NONE, NONE, 200], &name);
        }
        let mut image = Vec::new();
        let fields = [0x50, 0x50, 0, 0x50, dirs.len(), 0x50, 0, 0x50, 0, 0x50 + dirs.len()];
        fields.iter().for_each(|&f| image.extend((f as u64).to_le_bytes()));
        image.extend(dirs);
        let e = RomFs::open(crate::pfs::tests::temp(&image)).err().expect("accepted").to_string();
        assert!(e.contains("caminho"), "{e}");
    }
}
