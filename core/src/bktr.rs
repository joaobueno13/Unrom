//! BKTR tables: an update's RomFS stitched from the base and the update, and the map of a sparse section.
use crate::io::{Storage, bad, check_window, u32le, u64le};
use crate::nca::Section;
use crate::ncz::Raw;
use std::{io, sync::Arc};

/// Size of a table node and of each entry bucket; both start with a 0x10-byte header.
const NODE: usize = 0x4000;
const HEADER: usize = 0x10;
/// Offsets that fit in the root node.
const MAX_BUCKETS: usize = (NODE - HEADER) / 8;

/// From `virt` on, data comes from `phys` in one of two places.
struct Reloc {
    virt: u64,
    phys: u64,
    /// In the update instead of the base; in a sparse section, nowhere: a hole.
    second: bool,
}

fn read_relocs(sec: &Section, info: &[u8]) -> io::Result<(Vec<Reloc>, u64)> {
    let (entries, total) = read_table(sec, info, 0x14)?;
    let relocs: Vec<_> = entries
        .as_chunks::<0x14>().0
        .iter()
        .map(|e| Reloc { virt: u64le(e, 0), phys: u64le(e, 8), second: u32le(e, 0x10) != 0 })
        .collect();
    check_order(&t!("relocação", "relocation"), relocs.iter().map(|r| r.virt), total)?;
    Ok((relocs, total))
}

/// Where the bytes of a sparse section are stored. What an update replaces is left out of the base.
pub(crate) struct Sparse {
    stored: Raw,
    /// Where the section starts, in the virtual offsets of the NCA.
    pub start: u64,
    relocs: Vec<Reloc>,
    end: u64,
}

impl Sparse {
    /// `body` is everything stored for the section, with the table's counter; `info` is the FS
    /// header's SparseInfo (0x148..0x168).
    pub fn new(body: &Section, info: &[u8], start: u64) -> io::Result<Self> {
        // No entries and no table: the whole section is a hole.
        let empty = u32le(info, 0x18) == 0;
        let (relocs, end) = if empty { (vec![], 0) } else { read_relocs(body, info)? };
        Ok(Self { stored: body.raw.slice(body.base, body.len)?, start, relocs, end })
    }

    pub fn has_holes(&self) -> bool {
        self.relocs.is_empty() || self.relocs.iter().any(|r| r.second)
    }

    /// Still encrypted. `pos` counts from the start of the section.
    pub fn read_at(&self, pos: u64, buf: &mut [u8]) -> io::Result<()> {
        if check_window(pos, buf.len() as u64, self.end).is_err() {
            return hole();
        }
        for_runs(&self.relocs, |r| r.virt, self.end, pos, buf, |i, skip, part| match &self.relocs[i] {
            r if r.second => hole(),
            r => self.stored.read_at(add(r.phys, skip)?, part),
        })
    }
}

fn hole() -> io::Result<()> {
    bad(t!("falta um trecho na ROM base que o update não traz", "the base ROM is missing a part that the update does not bring"))
}

fn add(phys: u64, skip: u64) -> io::Result<u64> {
    phys.checked_add(skip).map_or_else(|| bad(t!("BKTR: offset inválido", "BKTR: invalid offset")), Ok)
}

/// From `offset` on, the update section is encrypted with this counter value, or stored plain.
struct Subsection {
    offset: u64,
    ctr: u32,
    encrypted: bool,
}

/// Base + update RomFS section, resolved on each read. Offsets are virtual.
#[derive(Clone)]
pub struct Patched {
    patch: Section,
    base: Option<Section>,
    relocs: Arc<[Reloc]>,
    relocs_end: u64,
    subs: Arc<[Subsection]>,
    /// Update data ends where the indirect table begins.
    data_end: u64,
    start: u64,
    len: u64,
}

impl Patched {
    /// `patch` and `base` are whole sections; `info` is the FS header's PatchInfo (0x40 bytes).
    pub fn new(patch: Section, base: Option<Section>, info: &[u8]) -> io::Result<Self> {
        let (relocs, total) = read_relocs(&patch, &info[..0x20])?;

        let (entries, tree_end) = read_table(&patch, &info[0x20..], 0x10)?;
        let subs: Arc<[Subsection]> = entries
            .as_chunks::<0x10>().0
            .iter()
            // Byte 8 is 0 for encrypted; the console decrypts only then, whatever other value it holds.
            .map(|e| Subsection { offset: u64le(e, 0), ctr: u32le(e, 0xC), encrypted: e[8] == 0 })
            .collect();
        // The tree's end is only a limit for its entries. Real updates do not make it equal to the
        // table offset (hactool asks for that, Atmosphere does not), so it must not be required.
        check_order(&t!("criptografia", "encryption"), subs.iter().map(|s| s.offset), tree_end.max(u64le(info, 0x20)))?;

        let data_end = u64le(info, 0);
        Ok(Self { patch, base, relocs: relocs.into(), relocs_end: total, subs, data_end, start: 0, len: total })
    }

    fn read_patch(&self, pos: u64, buf: &mut [u8]) -> io::Result<()> {
        check_window(pos, buf.len() as u64, self.data_end)?;
        for_runs(&self.subs, |s| s.offset, self.data_end, pos, buf, |i, skip, part| {
            let sub = &self.subs[i];
            let section = if sub.encrypted { self.patch.with_ctr_low(sub.ctr) } else { self.patch.plain() };
            section.read_at(sub.offset + skip, part)
        })
    }
}

impl Storage for Patched {
    fn len(&self) -> u64 {
        self.len
    }

    fn slice(&self, offset: u64, len: u64) -> io::Result<Self> {
        check_window(offset, len, self.len)?;
        Ok(Self { start: self.start + offset, len, ..self.clone() })
    }

    fn read_at(&self, pos: u64, buf: &mut [u8]) -> io::Result<()> {
        check_window(pos, buf.len() as u64, self.len)?;
        for_runs(&self.relocs, |r| r.virt, self.relocs_end, self.start + pos, buf, |i, skip, part| {
            let r = &self.relocs[i];
            let phys = add(r.phys, skip)?;
            match &self.base {
                _ if r.second => self.read_patch(phys, part),
                Some(base) => base.read_at(phys, part),
                None => bad(t!("update usa dados da base, mas a base não tem RomFS", "the update uses data from the base, but the base has no RomFS")),
            }
        })
    }
}

/// Splits a read at `pos` into the `entries` it crosses; `read(i, skip, part)` fills `part` from
/// `skip` bytes into entry `i`. The offsets `at` gives must have passed `check_order`, and the read
/// must end by `end`; entries from `end` on are ignored.
pub(crate) fn for_runs<T>(
    entries: &[T],
    at: impl Fn(&T) -> u64,
    end: u64,
    mut pos: u64,
    mut buf: &mut [u8],
    mut read: impl FnMut(usize, u64, &mut [u8]) -> io::Result<()>,
) -> io::Result<()> {
    // The first entry is at 0, so there is always one at or before `pos`.
    let mut i = entries.partition_point(|e| at(e) <= pos);
    while !buf.is_empty() {
        let next = entries.get(i).map_or(end, |e| at(e).min(end));
        let n = (next - pos).min(buf.len() as u64) as usize;
        let (part, rest) = buf.split_at_mut(n);
        read(i - 1, pos - at(&entries[i - 1]), part)?;
        pos += n as u64;
        buf = rest;
        i += 1;
    }
    Ok(())
}

/// Reads a bucket table; returns its entries, concatenated, and the end offset it covers.
pub(crate) fn read_table<S: Storage>(sec: &S, info: &[u8], entry_size: usize) -> io::Result<(Vec<u8>, u64)> {
    if &info[0x10..0x14] != b"BKTR" {
        return bad(t!("BKTR: magic inválido", "BKTR: invalid magic"));
    }
    let table = sec.slice(u64le(info, 0), u64le(info, 8))?;
    let root = table.read_vec(0, NODE)?;
    let buckets = u32le(&root, 4) as usize;
    if buckets == 0 || buckets > MAX_BUCKETS {
        return bad(format!("BKTR: {buckets} buckets"));
    }
    let mut entries = Vec::new();
    for i in 1..=buckets {
        let bucket = table.read_vec((i * NODE) as u64, NODE)?;
        let n = u32le(&bucket, 4) as usize;
        if n == 0 || n > (NODE - HEADER) / entry_size {
            return bad(t!("BKTR: bucket com {n} entradas", "BKTR: bucket with {n} entries"));
        }
        entries.extend_from_slice(&bucket[HEADER..HEADER + n * entry_size]);
    }
    Ok((entries, u64le(&root, 8)))
}

/// Offsets must start at 0, strictly grow and stay below `end`, or lookups would misbehave.
pub(crate) fn check_order(what: &str, offsets: impl Iterator<Item = u64> + Clone, end: u64) -> io::Result<()> {
    let first = offsets.clone().next();
    if first != Some(0) {
        return bad(t!("BKTR: tabela de {what}: a primeira entrada começa em {first:#x?}, não em 0", "BKTR: {what} table: the first entry starts at {first:#x?}, not at 0"));
    }
    let nexts = offsets.clone().skip(1).chain([end]);
    match offsets.zip(nexts).enumerate().find(|(_, (a, b))| a >= b) {
        Some((i, (a, b))) => bad(t!("BKTR: tabela de {what}: entrada {i} em {a:#x} não vem antes de {b:#x}", "BKTR: {what} table: entry {i} at {a:#x} does not come before {b:#x}")),
        None => Ok(()),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::crypto::ctr_apply;
    use crate::pfs::tests::temp;

    const KEY: [u8; 16] = [0x44; 16];
    const SECURE: u64 = 0xAABB << 32;
    const GENERATION: u64 = 0x99;
    /// Where the section starts inside the fake NCA; CTR counts from the NCA start.
    const AT: usize = 0x200;

    pub type Reloc = (u64, u64, u32);

    /// Plaintext update section, its encryption runs, and the PatchInfo (fsh 0x100..0x140).
    pub struct Image {
        pub body: Vec<u8>,
        pub ctrs: Vec<(usize, u64)>,
        pub info: Vec<u8>,
    }

    pub fn table(buckets: &[(u64, Vec<Vec<u8>>)], end: u64) -> Vec<u8> {
        let mut out = [0u32.to_le_bytes(), (buckets.len() as u32).to_le_bytes()].concat();
        out.extend(end.to_le_bytes());
        buckets.iter().for_each(|b| out.extend(b.0.to_le_bytes()));
        out.resize(0x4000, 0);
        for (i, (_, entries)) in buckets.iter().enumerate() {
            out.extend((i as u32).to_le_bytes());
            out.extend((entries.len() as u32).to_le_bytes());
            out.extend(buckets.get(i + 1).map_or(end, |b| b.0).to_le_bytes());
            out.extend(entries.concat());
            out.resize(0x4000 * (i + 2), 0);
        }
        out
    }

    /// `data` must be 16-byte aligned. Each inner slice is one table bucket.
    pub fn image(data: &[u8], relocs: &[&[Reloc]], subs: &[&[(u64, u32)]], total: u64) -> Image {
        let reloc_buckets: Vec<_> = relocs
            .iter()
            .map(|b| {
                let es = b.iter().map(|&(v, p, f)| [&v.to_le_bytes()[..], &p.to_le_bytes(), &f.to_le_bytes()].concat());
                (b[0].0, es.collect())
            })
            .collect();
        let sub_buckets: Vec<_> = subs
            .iter()
            .map(|b| {
                let es = b.iter().map(|&(o, c)| [&o.to_le_bytes()[..], &[0; 4], &c.to_le_bytes()].concat());
                (b[0].0, es.collect())
            })
            .collect();
        let rt = table(&reloc_buckets, total);
        let rt_at = data.len() as u64;
        let st_at = rt_at + rt.len() as u64;
        let st = table(&sub_buckets, st_at);
        let mut info = Vec::new();
        for (at, len) in [(rt_at, rt.len() as u64), (st_at, st.len() as u64)] {
            info.extend(at.to_le_bytes());
            info.extend(len.to_le_bytes());
            info.extend(b"BKTR");
            info.extend([0; 12]);
        }
        let mut ctrs: Vec<_> = subs.concat().iter().map(|&(o, c)| (o as usize, SECURE | c as u64)).collect();
        ctrs.push((data.len(), SECURE | GENERATION));
        Image { body: [data, &rt, &st].concat(), ctrs, info }
    }

    fn patch_section(img: &Image) -> Section {
        patch_section_plain(img, &[])
    }

    /// Like `patch_section`, but the runs listed in `plain` are left unencrypted.
    fn patch_section_plain(img: &Image, plain: &[usize]) -> Section {
        let mut file = vec![0; AT];
        file.extend(&img.body);
        for (n, &(from, ctr)) in img.ctrs.iter().enumerate().filter(|(n, _)| !plain.contains(n)) {
            let to = img.ctrs.get(n + 1).map_or(img.body.len(), |c| c.0);
            ctr_apply(&KEY, ctr, (AT + from) as u64, &mut file[AT + from..AT + to]);
        }
        let len = img.body.len() as u64;
        Section { raw: Raw::File(temp(&file)), base: AT as u64, len, key: Some(KEY), ctr_upper: SECURE | GENERATION, sparse: None }
    }

    fn base_section(bytes: &[u8]) -> Section {
        Section { raw: Raw::File(temp(bytes)), base: 0, len: bytes.len() as u64, key: None, ctr_upper: 0, sparse: None }
    }

    fn base_bytes() -> Vec<u8> {
        (0..0x140u32).map(|i| i as u8 ^ 0x5A).collect()
    }

    fn patch_bytes() -> Vec<u8> {
        (0..0x80u32).map(|i| (i * 3) as u8).collect()
    }

    fn sample() -> Image {
        image(
            &patch_bytes(),
            &[&[(0, 0x20, 0), (0x30, 0, 1)], &[(0x55, 0x100, 0), (0x80, 0x30, 1)]],
            &[&[(0, 7), (0x20, 8)], &[(0x40, 9), (0x60, 10)]],
            0xC0,
        )
    }

    fn expected() -> Vec<u8> {
        let (b, p) = (base_bytes(), patch_bytes());
        [&b[0x20..0x50], &p[..0x25], &b[0x100..0x12B], &p[0x30..0x70]].concat()
    }

    fn open(img: &Image) -> io::Result<Patched> {
        Patched::new(patch_section(img), Some(base_section(&base_bytes())), &img.info)
    }

    #[test]
    fn reads_across_base_and_patch() {
        let (p, want) = (open(&sample()).unwrap(), expected());
        assert_eq!(p.len(), 0xC0);
        assert_eq!(p.read_vec(0, 0xC0).unwrap(), want);
        for i in 0..0xC0 - 37 {
            assert_eq!(p.read_vec(i as u64, 37).unwrap(), want[i..i + 37], "window at {i:#x}");
        }
        assert!(p.read_vec(0xB0, 0x11).is_err());
    }

    #[test]
    fn slice_matches_full_view() {
        let s = open(&sample()).unwrap().slice(0x28, 0x70).unwrap();
        assert_eq!(s.len(), 0x70);
        assert_eq!(s.slice(8, 0x60).unwrap().read_vec(0, 0x60).unwrap(), expected()[0x30..0x90]);
        assert!(s.read_vec(0x60, 0x11).is_err());
        assert!(s.slice(0x60, 0x11).is_err());
    }

    #[test]
    fn malformed_tables_are_errors() {
        let (rt, st) = (0x80, 0x80 + 0x4000 * 3);
        let max = u32::MAX.to_le_bytes();
        let cases: [(&str, usize, &[u8]); 11] = [
            ("reloc: no buckets", rt + 4, &[0; 4]),
            ("reloc: too many buckets", rt + 4, &max),
            ("reloc: empty bucket", rt + 0x4004, &[0; 4]),
            ("reloc: too many entries", rt + 0x4004, &max),
            ("reloc: first not zero", rt + 0x4010, &[1]),
            ("reloc: out of order", rt + 0x4010 + 0x14, &[0x60]),
            ("reloc: entry past end", rt + 8, &[0x70]),
            ("sub: no buckets", st + 4, &[0; 4]),
            ("sub: too many entries", st + 0x4004, &max),
            ("sub: out of order", st + 0x4010 + 0x10, &[0x50]),
            ("sub: entry past end", st + 0x8010 + 0x10, &[0x90, 0xC0]),
        ];
        for (what, at, bytes) in cases {
            let mut img = sample();
            img.body[at..at + bytes.len()].copy_from_slice(bytes);
            assert!(open(&img).is_err(), "{what}");
        }
        for at in [0x10, 0x30] {
            let mut img = sample();
            img.info[at] = b'X';
            assert!(open(&img).is_err(), "magic at {at:#x}");
        }
    }

    #[test]
    fn subsections_may_cover_the_indirect_table() {
        let relocs: &[&[Reloc]] = &[&[(0, 0x20, 0), (0x30, 0, 1)]];
        let img = image(&patch_bytes(), relocs, &[&[(0, 7), (0x80, GENERATION as u32)]], 0x40);
        assert_eq!(open(&img).unwrap().read_vec(0x30, 0x10).unwrap(), patch_bytes()[..0x10]);

        let unchanged = image(&[], &[&[(0, 0x20, 0)]], &[&[(0, 7)]], 0x40);
        assert_eq!(open(&unchanged).unwrap().read_vec(0, 0x40).unwrap(), base_bytes()[0x20..0x60]);
    }

    #[test]
    fn subsection_end_is_only_a_limit_not_the_table_offset() {
        // Real updates do not make it equal to where the table starts; Atmosphere does not ask for it.
        let st = 0x80 + 0x4000 * 3;
        for end in [0x70u64, 0x80, st as u64 + 8, st as u64 + 0x4000] {
            let mut img = sample();
            img.body[st + 8..st + 16].copy_from_slice(&end.to_le_bytes());
            assert_eq!(open(&img).unwrap().read_vec(0, 0xC0).unwrap(), expected(), "end {end:#x}");
        }
    }

    #[test]
    fn subsections_marked_plain_are_not_decrypted() {
        let mut img = sample();
        img.body[0x80 + 0x4000 * 3 + 0x4000 + 0x10 + 0x10 + 8] = 1; // entry 1 of the first bucket
        let p = Patched::new(patch_section_plain(&img, &[1]), Some(base_section(&base_bytes())), &img.info).unwrap();
        assert_eq!(p.read_vec(0, 0xC0).unwrap(), expected());
    }

    #[test]
    fn patch_reads_stop_where_the_indirect_table_starts() {
        let img = image(&patch_bytes(), &[&[(0, 0x78, 1)]], &[&[(0, 7)]], 0x10);
        let p = open(&img).unwrap();
        assert_eq!(p.read_vec(0, 8).unwrap(), patch_bytes()[0x78..]);
        assert!(p.read_vec(0, 9).is_err());
    }

    #[test]
    fn order_errors_name_the_table_and_the_entry() {
        let mut img = sample();
        let at = 0x80 + 0x4010 + 0x14; // second entry of the first relocation bucket
        img.body[at] = 0x60;
        let e = open(&img).err().expect("accepted").to_string();
        assert!(e.contains("relocação") && e.contains("entrada 1") && e.contains("0x60"), "{e}");
    }

    #[test]
    fn huge_romfs_table_is_error_not_abort() {
        let mut romfs = vec![0; 0x50];
        romfs[0x20..0x28].copy_from_slice(&(1u64 << 59).to_le_bytes());
        let img = image(&romfs, &[&[(0, 0, 1)]], &[&[(0, 7)]], 1 << 60);
        assert!(crate::romfs::RomFs::open(open(&img).unwrap()).is_err());
    }

    #[test]
    fn base_out_of_range_is_error() {
        let edge = image(&patch_bytes(), &[&[(0, 0x138, 0)]], &[&[(0, 7)]], 0x10);
        assert_eq!(open(&edge).unwrap().read_vec(0, 8).unwrap(), base_bytes()[0x138..]);
        for phys in [0x138, u64::MAX - 4] {
            let img = image(&patch_bytes(), &[&[(0, phys, 0)]], &[&[(0, 7)]], 0x10);
            assert!(open(&img).unwrap().read_vec(8, 8).is_err(), "{phys:#x}");
        }
    }

    #[test]
    fn missing_base_is_error() {
        let img = sample();
        let p = Patched::new(patch_section(&img), None, &img.info).unwrap();
        assert!(p.read_vec(0, 4).unwrap_err().to_string().contains("base"));
        assert_eq!(p.read_vec(0x30, 0x25).unwrap(), patch_bytes()[..0x25]);
    }
}
