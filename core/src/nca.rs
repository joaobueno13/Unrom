//! NCA: XTS-encrypted header, content key (key area or title key), AES-CTR sections.
use crate::bktr::Patched;
use crate::crypto::{ctr_apply, ecb_dec, xts_dec};
use crate::io::{Storage, SubFile, bad, check_window, u32le, u64le};
use crate::keys::Keys;
use std::io;

pub const PROGRAM: u8 = 0;
/// DLC contents.
pub const PUBLIC_DATA: u8 = 5;
pub const FS_ROMFS: u8 = 0;
pub const FS_PFS0: u8 = 1;
const AES_CTR: u8 = 3;
const AES_CTR_EX: u8 = 4;

pub struct Nca {
    raw: SubFile,
    hdr: Vec<u8>,
    key: Result<[u8; 16], String>,
    pub content_type: u8,
    pub program_id: u64,
}

impl Nca {
    pub fn open(raw: SubFile, keys: &Keys) -> io::Result<Self> {
        let Some(hk) = keys.header_key() else {
            return bad("prod.keys sem header_key");
        };
        if raw.len() < 0xC00 {
            return bad("NCA menor que o header");
        }
        let mut hdr = raw.read_vec(0, 0xC00)?;
        xts_dec(&hk, &mut hdr[..0x400], 0);
        match &hdr[0x200..0x204] {
            b"NCA3" => xts_dec(&hk, &mut hdr[0x400..], 2),
            // NCA2: each FS header is encrypted on its own as sector 0.
            b"NCA2" => hdr[0x400..].chunks_mut(0x200).for_each(|s| xts_dec(&hk, s, 0)),
            _ => return bad("header de NCA inválido (header_key errada ou arquivo corrompido)"),
        }

        let rev = hdr[0x206].max(hdr[0x220]).saturating_sub(1);
        let rights: [u8; 16] = hdr[0x230..0x240].try_into().unwrap();
        let key = if rights == [0; 16] {
            match (hdr[0x207], keys.key_area_key_app(rev)) {
                (0, Some(kak)) => Ok(ecb_dec(&kak, hdr[0x320..0x330].try_into().unwrap())),
                (0, None) => Err(format!("prod.keys sem key_area_key_application_{rev:02x}")),
                (i, _) => Err(format!("key area {i} não suportada")),
            }
        } else {
            match (keys.title_key(&rights), keys.titlekek(rev)) {
                (Some(tk), Some(kek)) => Ok(ecb_dec(&kek, &tk)),
                (None, _) => Err(format!("title key ausente para rights id {}", hex(&rights))),
                (_, None) => Err(format!("prod.keys sem titlekek_{rev:02x}")),
            }
        };

        Ok(Self {
            content_type: hdr[0x205],
            program_id: u64le(&hdr, 0x210),
            raw,
            hdr,
            key,
        })
    }

    /// First section of the given FS type, as a decrypted view of its data region
    /// (PFS0 for ExeFS, RomFS level of the IVFC tree for RomFS).
    pub fn section(&self, fs_type: u8) -> io::Result<Option<Section>> {
        match self.raw_section(fs_type)? {
            Some(s) if s.fsh[4] == AES_CTR_EX => bad("seção de update precisa da ROM base"),
            Some(s) => s.whole.slice(s.off, s.len).map(Some),
            None => Ok(None),
        }
    }

    /// True for an update NCA, whose RomFS only makes sense on top of a base.
    pub fn is_patch(&self) -> bool {
        (0..4).any(|i| {
            u32le(&self.hdr, 0x244 + i * 0x10) > u32le(&self.hdr, 0x240 + i * 0x10)
                && self.hdr[0x404 + i * 0x200] == AES_CTR_EX
        })
    }

    /// This update's RomFS applied over `base`; `None` if the update does not patch it.
    pub fn patched_romfs(&self, base: &Nca) -> io::Result<Option<Patched>> {
        let Some(s) = self.raw_section(FS_ROMFS)?.filter(|s| s.fsh[4] == AES_CTR_EX) else {
            return Ok(None);
        };
        let base = base.raw_section(FS_ROMFS)?.map(|b| b.whole);
        Patched::new(s.whole, base, &s.fsh[0x100..0x140])?.slice(s.off, s.len).map(Some)
    }

    fn raw_section(&self, fs_type: u8) -> io::Result<Option<RawSection<'_>>> {
        for i in 0..4 {
            let start = u32le(&self.hdr, 0x240 + i * 0x10) as u64 * 0x200;
            let end = u32le(&self.hdr, 0x244 + i * 0x10) as u64 * 0x200;
            let fsh = &self.hdr[0x400 + i * 0x200..][..0x200];
            if end <= start || fsh[2] != fs_type {
                continue;
            }
            let (off, len) = match (fs_type, fsh[3]) {
                (FS_PFS0, 2) => (u64le(fsh, 0x40), u64le(fsh, 0x48)),
                (FS_ROMFS, 3) if &fsh[8..12] == b"IVFC" => (u64le(fsh, 0x90), u64le(fsh, 0x98)),
                (_, h) => return bad(format!("seção {i}: hash type {h} não suportado")),
            };
            if fsh[0x170..0x172] != [0, 0] {
                return bad(format!("seção {i}: RomFS/ExeFS esparsa não suportada"));
            }
            if u64le(fsh, 0x180) != 0 {
                return bad(format!("seção {i}: RomFS/ExeFS comprimida não suportada"));
            }
            let key = match fsh[4] {
                1 => None,
                AES_CTR | AES_CTR_EX => Some(self.key.clone().or_else(bad)?),
                e => return bad(format!("seção {i}: criptografia {e} não suportada")),
            };
            check_window(start, end - start, self.raw.len())?;
            let whole = Section {
                raw: self.raw.clone(),
                base: start,
                len: end - start,
                key,
                ctr_upper: u64le(fsh, 0x140),
            };
            return Ok(Some(RawSection { whole, off, len, fsh }));
        }
        Ok(None)
    }
}

/// A whole section; `off`/`len` locate its data region (virtual offsets in an update).
struct RawSection<'a> {
    whole: Section,
    off: u64,
    len: u64,
    fsh: &'a [u8],
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Decrypted window of an NCA. `base` is relative to the NCA start, which is what CTR counts from.
#[derive(Clone)]
pub struct Section {
    pub(crate) raw: SubFile,
    pub(crate) base: u64,
    pub(crate) len: u64,
    pub(crate) key: Option<[u8; 16]>,
    pub(crate) ctr_upper: u64,
}

impl Section {
    /// The same window, read without decryption.
    pub(crate) fn plain(&self) -> Self {
        Self { key: None, ..self.clone() }
    }

    /// Same window with another low counter half (update subsections each have their own).
    pub(crate) fn with_ctr_low(&self, low: u32) -> Self {
        Self { ctr_upper: self.ctr_upper >> 32 << 32 | low as u64, ..self.clone() }
    }
}

impl Storage for Section {
    fn len(&self) -> u64 {
        self.len
    }

    fn slice(&self, offset: u64, len: u64) -> io::Result<Self> {
        check_window(offset, len, self.len)?;
        Ok(Self { base: self.base + offset, len, ..self.clone() })
    }

    fn read_at(&self, pos: u64, buf: &mut [u8]) -> io::Result<()> {
        check_window(pos, buf.len() as u64, self.len)?;
        let abs = self.base + pos;
        self.raw.read_at(abs, buf)?;
        if let Some(k) = &self.key {
            ctr_apply(k, self.ctr_upper, abs, buf);
        }
        Ok(())
    }
}
