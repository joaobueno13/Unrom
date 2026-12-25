//! NCA: XTS-encrypted header, content key (key area or title key), AES-CTR sections.
use crate::bktr::{Patched, Sparse};
use crate::compressed::Compressed;
use crate::crypto::{ctr_apply, ecb_dec, xts_dec};
use crate::io::{Storage, bad, check_window, u32le, u64le};
use crate::keys::Keys;
use crate::ncz::Raw;
use std::{io, sync::Arc};

pub const PROGRAM: u8 = 0;
/// DLC contents.
pub const PUBLIC_DATA: u8 = 5;
pub const FS_ROMFS: u8 = 0;
pub const FS_PFS0: u8 = 1;
const AES_CTR: u8 = 3;
const AES_CTR_EX: u8 = 4;

pub struct Nca {
    pub(crate) raw: Raw,
    hdr: Vec<u8>,
    key: Result<[u8; 16], String>,
    pub content_type: u8,
    pub program_id: u64,
    /// Start of the SHA-256 of the whole file, which is also its name; `None` if it has another one.
    pub hash: Option<[u8; 16]>,
}

impl Nca {
    pub fn open(raw: Raw, keys: &Keys) -> io::Result<Self> {
        let Some(hk) = keys.header_key() else {
            return bad(t!("prod.keys sem header_key", "prod.keys has no header_key"));
        };
        if raw.len() < 0xC00 {
            return bad(t!("NCA menor que o header", "NCA is smaller than its header"));
        }
        let mut hdr = raw.read_vec(0, 0xC00)?;
        xts_dec(&hk, &mut hdr[..0x400], 0);
        match &hdr[0x200..0x204] {
            b"NCA3" => xts_dec(&hk, &mut hdr[0x400..], 2),
            // NCA2: each FS header is encrypted on its own as sector 0.
            b"NCA2" => hdr[0x400..].chunks_mut(0x200).for_each(|s| xts_dec(&hk, s, 0)),
            _ => return bad(t!("header de NCA inválido (header_key errada ou arquivo corrompido)", "invalid NCA header (wrong header_key or corrupted file)")),
        }

        let rev = hdr[0x206].max(hdr[0x220]).saturating_sub(1);
        let rights: [u8; 16] = hdr[0x230..0x240].try_into().unwrap();
        let key = if rights == [0; 16] {
            match (hdr[0x207], keys.key_area_key_app(rev)) {
                (0, Some(kak)) => Ok(ecb_dec(&kak, hdr[0x320..0x330].try_into().unwrap())),
                (0, None) => Err(t!("prod.keys sem key_area_key_application_{rev:02x}", "prod.keys has no key_area_key_application_{rev:02x}")),
                (i, _) => Err(t!("key area {i} não suportada", "key area {i} is not supported")),
            }
        } else {
            match (keys.title_key(&rights), keys.titlekek(rev)) {
                (Some(tk), Some(kek)) => Ok(ecb_dec(&kek, &tk)),
                (None, _) => Err(t!("title key ausente para rights id {}", "no title key for rights id {}", hex(&rights))),
                (_, None) => Err(t!("prod.keys sem titlekek_{rev:02x}", "prod.keys has no titlekek_{rev:02x}")),
            }
        };

        Ok(Self {
            content_type: hdr[0x205],
            program_id: u64le(&hdr, 0x210),
            hash: None,
            raw,
            hdr,
            key,
        })
    }

    /// First section of the given FS type, as a decrypted view of its data region
    /// (PFS0 for ExeFS, RomFS level of the IVFC tree for RomFS).
    pub fn section(&self, fs_type: u8) -> io::Result<Option<View>> {
        let Some(s) = self.raw_section(fs_type)? else {
            return Ok(None);
        };
        if s.fsh[4] == AES_CTR_EX {
            return bad(t!("seção de update precisa da ROM base", "an update section needs the base ROM"));
        }
        if s.whole.sparse.as_ref().is_some_and(|m| m.has_holes()) {
            return bad(t!("esta ROM vem sem alguns trechos; é preciso um update que os traga", "this ROM comes without some parts; it needs an update that brings them"));
        }
        s.decompress(View::Section(s.whole.slice(s.off, s.len)?)).map(Some)
    }

    /// Whether there is a section of the given FS type; an error if it cannot be opened.
    pub fn has_section(&self, fs_type: u8) -> io::Result<bool> {
        Ok(self.raw_section(fs_type)?.is_some())
    }

    /// Whether the header lists a section of the given FS type; nothing else is read.
    pub fn lists_section(&self, fs_type: u8) -> bool {
        (0..4).any(|i| {
            u32le(&self.hdr, 0x244 + i * 0x10) > u32le(&self.hdr, 0x240 + i * 0x10)
                && self.hdr[0x402 + i * 0x200] == fs_type
        })
    }

    /// True for an update NCA, whose RomFS only makes sense on top of a base.
    pub fn is_patch(&self) -> bool {
        (0..4).any(|i| {
            u32le(&self.hdr, 0x244 + i * 0x10) > u32le(&self.hdr, 0x240 + i * 0x10)
                && self.hdr[0x404 + i * 0x200] == AES_CTR_EX
        })
    }

    /// This update's RomFS applied over `base`; `None` if the update does not patch it.
    pub fn patched_romfs(&self, base: &Nca) -> io::Result<Option<View>> {
        let Some(s) = self.raw_section(FS_ROMFS)?.filter(|s| s.fsh[4] == AES_CTR_EX) else {
            return Ok(None);
        };
        let base = base.raw_section(FS_ROMFS)?.map(|b| b.whole);
        let patched = Patched::new(s.whole.clone(), base, &s.fsh[0x100..0x140])?;
        s.decompress(View::Patched(patched.slice(s.off, s.len)?)).map(Some)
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
                (_, h) => return bad(t!("seção {i}: hash type {h} não suportado", "section {i}: hash type {h} is not supported")),
            };
            let key = match fsh[4] {
                1 => None,
                AES_CTR | AES_CTR_EX => Some(self.key.clone().or_else(bad)?),
                e => return bad(t!("seção {i}: criptografia {e} não suportada", "section {i}: encryption {e} is not supported")),
            };
            let section = |base, len, ctr_upper, sparse| Section { raw: self.raw.clone(), base, len, key, ctr_upper, sparse };
            let ctr_upper = u64le(fsh, 0x140);
            let sparse = match u16::from_le_bytes([fsh[0x170], fsh[0x171]]) {
                0 => {
                    check_window(start, end - start, self.raw.len())?;
                    None
                }
                // `start` and `end` are virtual here; what is stored ends with the table.
                generation => {
                    let (at, stored) = (u64le(fsh, 0x168), u64le(fsh, 0x148).saturating_add(u64le(fsh, 0x150)));
                    check_window(at, stored, self.raw.len())?;
                    let body = section(at, stored, ctr_upper >> 32 << 32 | (generation as u64) << 16, None);
                    Some(Arc::new(Sparse::new(&body, &fsh[0x148..0x168], start)?))
                }
            };
            let whole = section(start, end - start, ctr_upper, sparse);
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

impl RawSection<'_> {
    /// `level` is this section's data region; compression, if any, is the layer on top of it.
    fn decompress(&self, level: View) -> io::Result<View> {
        match u64le(self.fsh, 0x180) {
            0 => Ok(level),
            _ => Ok(View::Compressed(Compressed::new(level, &self.fsh[0x178..0x198])?)),
        }
    }
}

/// What the files of a section are read from.
#[derive(Clone)]
pub enum View {
    Section(Section),
    Patched(Patched),
    Compressed(Compressed),
}

impl Storage for View {
    fn len(&self) -> u64 {
        match self {
            Self::Section(s) => s.len(),
            Self::Patched(s) => s.len(),
            Self::Compressed(s) => s.len(),
        }
    }

    fn slice(&self, offset: u64, len: u64) -> io::Result<Self> {
        Ok(match self {
            Self::Section(s) => Self::Section(s.slice(offset, len)?),
            Self::Patched(s) => Self::Patched(s.slice(offset, len)?),
            Self::Compressed(s) => Self::Compressed(s.slice(offset, len)?),
        })
    }

    fn read_at(&self, pos: u64, buf: &mut [u8]) -> io::Result<()> {
        match self {
            Self::Section(s) => s.read_at(pos, buf),
            Self::Patched(s) => s.read_at(pos, buf),
            Self::Compressed(s) => s.read_at(pos, buf),
        }
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Decrypted window of an NCA. `base` is relative to the NCA start, which is what CTR counts from.
#[derive(Clone)]
pub struct Section {
    pub(crate) raw: Raw,
    pub(crate) base: u64,
    pub(crate) len: u64,
    pub(crate) key: Option<[u8; 16]>,
    pub(crate) ctr_upper: u64,
    /// Set when the bytes are not stored where the offsets say.
    pub(crate) sparse: Option<Arc<Sparse>>,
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
        match &self.sparse {
            None => self.raw.read_at(abs, buf)?,
            Some(map) => map.read_at(abs - map.start, buf)?,
        }
        if let Some(k) = &self.key {
            ctr_apply(k, self.ctr_upper, abs, buf);
        }
        Ok(())
    }
}
