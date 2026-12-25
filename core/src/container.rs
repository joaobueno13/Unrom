//! Opens an NSP or XCI and returns the files that hold the NCAs.
use crate::io::{Storage, SubFile, bad, u64le};
use crate::pfs::{Entry, read_hfs0, read_pfs0};
use std::io;

pub fn open(f: &SubFile) -> io::Result<Vec<Entry<SubFile>>> {
    if f.len() >= 4 && f.read_vec(0, 4)? == b"PFS0" {
        return read_pfs0(f);
    }
    // XCI: "HEAD" at 0x100, or at 0x1100 when the dump keeps the 0x1000-byte key area in front.
    for base in [0u64, 0x1000] {
        if f.len() >= base + 0x200 && f.read_vec(base + 0x100, 4)? == b"HEAD" {
            let root_off = base + u64le(&f.read_vec(base + 0x130, 8)?, 0);
            let Some(root_len) = f.len().checked_sub(root_off) else {
                return bad(t!("XCI: partição raiz além do fim", "XCI: root partition past the end"));
            };
            let secure = read_hfs0(&f.slice(root_off, root_len)?)?
                .into_iter()
                .find(|e| e.name == "secure");
            return match secure {
                Some(s) => read_hfs0(&s.data),
                None => bad(t!("XCI sem partição secure", "XCI without a secure partition")),
            };
        }
    }
    bad(t!("não é um NSP nem XCI", "not an NSP or XCI"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pfs::tests::{build, temp};

    fn xci(prefix: usize) -> Vec<u8> {
        let secure = build(b"HFS0", 0x40, &[("x.nca", b"NCA!"), ("y.cnmt.nca", b"meta")]);
        let root = build(b"HFS0", 0x40, &[("update", b"u"), ("secure", &secure)]);
        let mut img = vec![0u8; prefix + 0x200];
        img[prefix + 0x100..prefix + 0x104].copy_from_slice(b"HEAD");
        img[prefix + 0x130..prefix + 0x138].copy_from_slice(&0x200u64.to_le_bytes());
        img.extend(root);
        img
    }

    #[test]
    fn xci_secure_partition() {
        for prefix in [0, 0x1000] {
            let es = open(&temp(&xci(prefix))).unwrap();
            let names: Vec<_> = es.iter().map(|e| e.name.as_str()).collect();
            assert_eq!(names, ["x.nca", "y.cnmt.nca"]);
            assert_eq!(es[0].data.read_vec(0, 4).unwrap(), b"NCA!");
        }
    }

    #[test]
    fn nsp_and_garbage() {
        let nsp = build(b"PFS0", 0x18, &[("a.nca", b"z")]);
        assert_eq!(open(&temp(&nsp)).unwrap()[0].name, "a.nca");
        assert!(open(&temp(&[0u8; 0x300])).is_err());
    }
}
