//! PFS0 (NSP, ExeFS) and HFS0 (XCI partitions): same layout, different entry size.
use crate::io::{Storage, bad, u32le, u64le};
use std::io;

pub struct Entry<S> {
    pub name: String,
    pub data: S,
}

pub fn read_pfs0<S: Storage>(f: &S) -> io::Result<Vec<Entry<S>>> {
    read_partition(f, b"PFS0", 0x18)
}

pub fn read_hfs0<S: Storage>(f: &S) -> io::Result<Vec<Entry<S>>> {
    read_partition(f, b"HFS0", 0x40)
}

/// Real tables have at most a few KB; this only stops corrupt sizes from using up the memory.
const MAX_TABLE: usize = 16 << 20;

fn read_partition<S: Storage>(f: &S, magic: &[u8; 4], entry_size: usize) -> io::Result<Vec<Entry<S>>> {
    let kind = String::from_utf8_lossy(magic);
    if f.len() < 0x10 {
        return bad(t!("{kind}: arquivo menor que o header", "{kind}: file is smaller than its header"));
    }
    let hdr = f.read_vec(0, 0x10)?;
    if &hdr[0..4] != magic {
        return bad(t!("{kind}: magic inválido", "{kind}: invalid magic"));
    }
    let n = u32le(&hdr, 4) as usize;
    let str_size = u32le(&hdr, 8) as usize;
    let table_len = n
        .checked_mul(entry_size)
        .and_then(|t| t.checked_add(str_size))
        .filter(|&t| t <= MAX_TABLE && 0x10 + t as u64 <= f.len())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, t!("{kind}: tabela além do fim ou grande demais", "{kind}: table past the end or too big")))?;
    let table = f.read_vec(0x10, table_len)?;
    let strings = &table[n * entry_size..];
    let data_start = 0x10 + table_len as u64;

    (0..n)
        .map(|i| {
            let e = &table[i * entry_size..];
            let name_bytes = strings
                .get(u32le(e, 16) as usize..)
                .and_then(|s| s.split(|&b| b == 0).next())
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, t!("{kind}: nome fora da tabela", "{kind}: name outside the table")))?;
            let off = data_start
                .checked_add(u64le(e, 0))
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, t!("{kind}: offset inválido", "{kind}: invalid offset")))?;
            Ok(Entry {
                name: String::from_utf8_lossy(name_bytes).into_owned(),
                data: f.slice(off, u64le(e, 8))?,
            })
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::io::SubFile;

    /// Builds a PFS0/HFS0 image from (name, contents) pairs.
    pub fn build(magic: &[u8; 4], entry_size: usize, files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut strings = Vec::new();
        let mut table = Vec::new();
        let mut data: Vec<u8> = Vec::new();
        for (name, body) in files {
            let mut e = vec![0u8; entry_size];
            e[0..8].copy_from_slice(&(data.len() as u64).to_le_bytes());
            e[8..16].copy_from_slice(&(body.len() as u64).to_le_bytes());
            e[16..20].copy_from_slice(&(strings.len() as u32).to_le_bytes());
            table.extend(e);
            strings.extend(name.as_bytes());
            strings.push(0);
            data.extend(*body);
        }
        let mut out = magic.to_vec();
        out.extend((files.len() as u32).to_le_bytes());
        out.extend((strings.len() as u32).to_le_bytes());
        out.extend([0; 4]);
        out.extend(table);
        out.extend(strings);
        out.extend(data);
        out
    }

    pub fn temp(bytes: &[u8]) -> SubFile {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!(
            "unrom-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&p, bytes).unwrap();
        SubFile::open(&p).unwrap()
    }

    #[test]
    fn pfs0_roundtrip() {
        let img = build(b"PFS0", 0x18, &[("a.nca", b"hello"), ("b.tik", b"xyz")]);
        let es = read_pfs0(&temp(&img)).unwrap();
        assert_eq!(es.len(), 2);
        assert_eq!(es[0].name, "a.nca");
        assert_eq!(es[1].name, "b.tik");
        assert_eq!(es[0].data.read_vec(0, 5).unwrap(), b"hello");
        assert_eq!(es[1].data.read_vec(0, 3).unwrap(), b"xyz");
    }

    #[test]
    fn truncated_is_error_not_panic() {
        let img = build(b"PFS0", 0x18, &[("a.nca", b"hello")]);
        assert!(read_pfs0(&temp(&img[..0x20])).is_err());
        assert!(read_pfs0(&temp(b"PFS0")).is_err());
        assert!(read_hfs0(&temp(&img)).is_err());
    }

    #[test]
    fn absurd_table_is_error() {
        let mut img = b"PFS0".to_vec();
        img.extend(0u32.to_le_bytes());
        img.extend((20u32 << 20).to_le_bytes());
        img.resize(21 << 20, 0);
        assert!(read_pfs0(&temp(&img)).is_err());
    }
}
