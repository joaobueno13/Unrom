//! Orchestrates extraction of a game's ExeFS and RomFS.
use crate::container;
use crate::io::{Storage, SubFile, bad, copy_out, safe_name, u32le};
use crate::keys::Keys;
use crate::nca::{FS_PFS0, FS_ROMFS, Nca, PROGRAM};
use crate::pfs::read_pfs0;
use crate::romfs;
use std::{fs, io, path::Path};

const BUF: usize = 4 << 20;

#[derive(Default, Debug, PartialEq)]
pub struct Stats {
    pub files: u64,
    pub bytes: u64,
}

/// Extracts `out/exefs` and `out/romfs` from the Program NCA of a base NSP/XCI.
pub fn extract_base(rom: &Path, out: &Path, keys: &mut Keys) -> io::Result<Stats> {
    let entries = container::open(&SubFile::open(rom)?)?;
    for t in entries.iter().filter(|e| e.name.ends_with(".tik")) {
        if let Some((rid, key)) = common_ticket(&t.data)? {
            keys.add_title_key(rid, key);
        }
    }
    let mut program = None;
    for e in entries.iter().filter(|e| e.name.ends_with(".nca")) {
        let nca = Nca::open(e.data.clone(), keys)?;
        // Several Program NCAs = multi-program title; the main one has the lowest id.
        if nca.content_type == PROGRAM && program.as_ref().is_none_or(|p: &Nca| nca.program_id < p.program_id) {
            program = Some(nca);
        }
    }
    let Some(nca) = program else {
        return bad("nenhum NCA de programa encontrado");
    };

    let mut buf = vec![0u8; BUF];
    let mut st = Stats::default();
    if let Some(exefs) = nca.section(FS_PFS0)? {
        let dir = out.join("exefs");
        fs::create_dir_all(&dir)?;
        for f in read_pfs0(&exefs)? {
            copy_out(&f.data, 0, f.data.len(), &dir.join(safe_name(&f.name)?), &mut buf)?;
            st.files += 1;
            st.bytes += f.data.len();
        }
    }
    if let Some(r) = nca.section(FS_ROMFS)? {
        romfs::extract(&r, &out.join("romfs"), &mut buf, &mut st)?;
    }
    Ok(st)
}

/// (rights id, title key) from a common RSA-2048 ticket; personalized tickets are skipped.
fn common_ticket(t: &SubFile) -> io::Result<Option<([u8; 16], [u8; 16])>> {
    if t.len() < 0x2B0 {
        return Ok(None);
    }
    let d = t.read_vec(0, 0x2B0)?;
    if u32le(&d, 0) != 0x10004 || d[0x281] != 0 {
        return Ok(None);
    }
    Ok(Some((d[0x2A0..0x2B0].try_into().unwrap(), d[0x180..0x190].try_into().unwrap())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::{ctr_apply, ecb_enc, xts_enc};
    use crate::pfs::tests::build as build_pfs;

    const HK: [u8; 32] = [0x11; 32];
    const KAK: [u8; 16] = [0x22; 16];
    const CK: [u8; 16] = [0x33; 16];

    fn hexs(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    fn keys() -> Keys {
        let prod = format!("header_key = {}\nkey_area_key_application_00 = {}\n", hexs(&HK), hexs(&KAK));
        Keys::parse(&prod, None).unwrap()
    }

    fn pad(v: &[u8]) -> Vec<u8> {
        let mut v = v.to_vec();
        v.resize(v.len().div_ceil(0x200) * 0x200, 0);
        v
    }

    fn build_nca(exefs: &[u8], romfs: &[u8]) -> Vec<u8> {
        let (mut e, mut r) = (pad(exefs), pad(romfs));
        let mut h = vec![0u8; 0xC00];
        h[0x200..0x204].copy_from_slice(b"NCA3");
        h[0x210..0x218].copy_from_slice(&0x0100_0000_0000_1000u64.to_le_bytes());
        h[0x320..0x330].copy_from_slice(&ecb_enc(&KAK, &CK));
        let (s0, s1, s2) = (6u32, 6 + (e.len() / 0x200) as u32, 6 + ((e.len() + r.len()) / 0x200) as u32);
        for (i, (a, b)) in [(s0, s1), (s1, s2)].into_iter().enumerate() {
            h[0x240 + i * 0x10..][..4].copy_from_slice(&a.to_le_bytes());
            h[0x244 + i * 0x10..][..4].copy_from_slice(&b.to_le_bytes());
        }
        let f0 = 0x400;
        h[f0 + 2..f0 + 5].copy_from_slice(&[FS_PFS0, 2, 3]);
        h[f0 + 0x48..f0 + 0x50].copy_from_slice(&(exefs.len() as u64).to_le_bytes());
        h[f0 + 0x140..f0 + 0x148].copy_from_slice(&0x1122u64.to_le_bytes());
        let f1 = 0x600;
        h[f1 + 2..f1 + 5].copy_from_slice(&[FS_ROMFS, 3, 3]);
        h[f1 + 8..f1 + 12].copy_from_slice(b"IVFC");
        h[f1 + 0x98..f1 + 0xA0].copy_from_slice(&(romfs.len() as u64).to_le_bytes());
        h[f1 + 0x140..f1 + 0x148].copy_from_slice(&0x55u64.to_le_bytes());
        ctr_apply(&CK, 0x1122, 0xC00, &mut e);
        ctr_apply(&CK, 0x55, 0xC00 + e.len() as u64, &mut r);
        xts_enc(&HK, &mut h, 0);
        [h, e, r].concat()
    }

    fn run(tag: &str, romfs: &[u8]) -> (io::Result<Stats>, std::path::PathBuf) {
        let exefs = build_pfs(b"PFS0", 0x18, &[("main", b"MAINCODE"), ("main.npdm", b"NPDM")]);
        let nca = build_nca(&exefs, romfs);
        let nsp = build_pfs(b"PFS0", 0x18, &[("p.nca", &nca)]);
        let rom = std::env::temp_dir().join(format!("ersa-nsp-{}-{tag}", std::process::id()));
        fs::write(&rom, nsp).unwrap();
        let out = rom.with_extension("out");
        let _ = fs::remove_dir_all(&out);
        (extract_base(&rom, &out, &mut keys()), out)
    }

    #[test]
    fn extracts_exefs_and_romfs() {
        let (st, out) = run("ok", &romfs::tests::build("a.bin", "sub"));
        assert_eq!(st.unwrap(), Stats { files: 4, bytes: 8 + 4 + 4 + 11 });
        assert_eq!(fs::read(out.join("exefs/main")).unwrap(), b"MAINCODE");
        assert_eq!(fs::read(out.join("exefs/main.npdm")).unwrap(), b"NPDM");
        assert_eq!(fs::read(out.join("romfs/a.bin")).unwrap(), b"AAAA");
        assert_eq!(fs::read(out.join("romfs/sub/b.txt")).unwrap(), b"hello world");
    }

    #[test]
    fn rejects_path_traversal() {
        let (st, _) = run("trav", &romfs::tests::build("a.bin", ".."));
        assert!(st.is_err());
    }

    #[test]
    fn wrong_header_key_is_clear_error() {
        let nca = build_nca(&build_pfs(b"PFS0", 0x18, &[]), &romfs::tests::build("a", "s"));
        let wrong = Keys::parse(&format!("header_key = {}\n", "00".repeat(32)), None).unwrap();
        let err = Nca::open(crate::pfs::tests::temp(&nca), &wrong).err().unwrap();
        assert!(err.to_string().contains("header_key"));
    }
}
