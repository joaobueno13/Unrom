//! Compressed RomFS: the data level of the section cut into blocks, each stored raw, as zeros or as LZ4.
use crate::bktr::{check_order, for_runs, read_table};
use crate::io::{Storage, bad, check_window, u32le, u64le};
use crate::nca::View;
use std::{
    io,
    sync::{Arc, Mutex, PoisonError},
};

const ENTRY: usize = 0x18;
/// Real blocks have 64 KiB; this only stops a crafted file from using up the memory.
const MAX_BLOCK: u64 = 16 << 20;

const RAW: u8 = 0;
const ZEROS: u8 = 1;
const LZ4: u8 = 3;

/// From `virt` on, data comes from the `len` bytes stored at `phys`.
struct Block {
    virt: u64,
    phys: u64,
    kind: u8,
    len: u32,
}

/// The last block opened: small files share blocks, and a read may stop in the middle of one.
#[derive(Default)]
struct Cache {
    block: Option<usize>,
    data: Vec<u8>,
    packed: Vec<u8>,
}

/// Decompressed view. Offsets are the ones after decompression.
#[derive(Clone)]
pub struct Compressed {
    data: Arc<View>,
    blocks: Arc<[Block]>,
    blocks_end: u64,
    cache: Arc<Mutex<Cache>>,
    start: u64,
    len: u64,
}

impl Compressed {
    /// `level` is the whole data level; `info` is the FS header's CompressionInfo (0x20 bytes).
    pub fn new(level: View, info: &[u8]) -> io::Result<Self> {
        let (entries, total) = read_table(&level, info, ENTRY)?;
        let blocks: Arc<[Block]> = entries
            .as_chunks::<ENTRY>().0
            .iter()
            .map(|e| Block { virt: u64le(e, 0), phys: u64le(e, 8), kind: e[0x10], len: u32le(e, 0x14) })
            .collect();
        check_order(&t!("compressão", "compression"), blocks.iter().map(|b| b.virt), total)?;
        // The table comes after the blocks.
        let data = level.slice(0, u64le(info, 0))?;
        let ends = blocks.iter().skip(1).map(|b| b.virt).chain([total]);
        for (b, end) in blocks.iter().zip(ends) {
            match b.kind {
                RAW => check_window(b.phys, end - b.virt, data.len())?,
                ZEROS => {}
                LZ4 if end - b.virt <= MAX_BLOCK && b.len as u64 <= MAX_BLOCK => {
                    check_window(b.phys, b.len as u64, data.len())?
                }
                LZ4 => return bad(t!("bloco comprimido grande demais", "compressed block is too big")),
                k => return bad(t!("compressão {k} não suportada", "compression {k} is not supported")),
            }
        }
        Ok(Self { data: Arc::new(data), blocks, blocks_end: total, cache: Arc::default(), start: 0, len: total })
    }

    fn size(&self, i: usize) -> usize {
        (self.blocks.get(i + 1).map_or(self.blocks_end, |b| b.virt) - self.blocks[i].virt) as usize
    }

    fn unpack(&self, b: &Block, packed: &mut Vec<u8>, out: &mut [u8]) -> io::Result<()> {
        packed.resize(b.len as usize, 0);
        self.data.read_at(b.phys, packed)?;
        match lz4_flex::block::decompress_into(packed, out) {
            Ok(n) if n == out.len() => Ok(()),
            _ => bad(t!("bloco comprimido corrompido em {:#x}", "corrupted compressed block at {:#x}", b.virt)),
        }
    }
}

impl Storage for Compressed {
    fn len(&self) -> u64 {
        self.len
    }

    fn slice(&self, offset: u64, len: u64) -> io::Result<Self> {
        check_window(offset, len, self.len)?;
        Ok(Self { start: self.start + offset, len, ..self.clone() })
    }

    fn read_at(&self, pos: u64, buf: &mut [u8]) -> io::Result<()> {
        check_window(pos, buf.len() as u64, self.len)?;
        for_runs(&self.blocks, |b| b.virt, self.blocks_end, self.start + pos, buf, |i, skip, part| {
            let b = &self.blocks[i];
            match b.kind {
                RAW => return self.data.read_at(b.phys + skip, part),
                ZEROS => {
                    part.fill(0);
                    return Ok(());
                }
                _ => {}
            }
            let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            let Cache { block, data, packed } = &mut *cache;
            let size = self.size(i);
            if part.len() == size && *block != Some(i) {
                return self.unpack(b, packed, part); // straight to its place, with no copy
            }
            if *block != Some(i) {
                *block = None; // in case this fails halfway
                data.resize(size, 0);
                self.unpack(b, packed, data)?;
                *block = Some(i);
            }
            let skip = skip as usize;
            part.copy_from_slice(&data[skip..skip + part.len()]);
            Ok(())
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{bktr::tests::table, nca::Section, ncz::Raw, pfs::tests::temp};

    /// Data level holding `data` in blocks of `size` (raw, LZ4 or zeros), and its CompressionInfo.
    pub fn pack(data: &[u8], size: usize) -> (Vec<u8>, Vec<u8>) {
        let (mut body, mut entries) = (Vec::new(), Vec::new());
        for (i, block) in data.chunks(size).enumerate() {
            let (kind, stored) = match i % 3 {
                _ if block.iter().all(|&b| b == 0) => (ZEROS, vec![]),
                0 => (RAW, block.to_vec()),
                _ => (LZ4, lz4_flex::block::compress(block)),
            };
            let words = [(i * size) as u64, body.len() as u64, (stored.len() as u64) << 32 | kind as u64];
            entries.push(words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>());
            body.extend(stored);
            body.resize(body.len().next_multiple_of(16), 0);
        }
        let per_bucket = (0x4000 - 0x10) / ENTRY;
        let buckets: Vec<_> = entries
            .chunks(per_bucket)
            .enumerate()
            .map(|(i, es)| ((i * per_bucket * size) as u64, es.to_vec()))
            .collect();
        let table = table(&buckets, data.len() as u64);
        let info = [&(body.len() as u64).to_le_bytes()[..], &(table.len() as u64).to_le_bytes(), b"BKTR", &[0; 12]].concat();
        body.extend(table);
        (body, info)
    }

    fn open(body: &[u8], info: &[u8]) -> io::Result<Compressed> {
        let len = body.len() as u64;
        Compressed::new(View::Section(Section { raw: Raw::File(temp(body)), base: 0, len, key: None, ctr_upper: 0, sparse: None }), info)
    }

    /// Compressible, with a run of zeros that covers whole blocks.
    fn sample() -> Vec<u8> {
        let mut v: Vec<u8> = (0..1000u32).map(|i| (i / 40) as u8 ^ 0x5A).collect();
        v[256..384].fill(0);
        v
    }

    #[test]
    fn any_window_matches_the_original() {
        let want = sample();
        let (body, info) = pack(&want, 64);
        let c = open(&body, &info).unwrap();
        assert_eq!(c.len(), 1000);
        for n in [1, 37, 64, 200, 1000] {
            for at in 0..=1000 - n {
                assert_eq!(c.read_vec(at as u64, n).unwrap(), want[at..at + n], "{n} at {at}");
            }
        }
        let s = c.slice(100, 300).unwrap();
        assert_eq!(s.slice(10, 200).unwrap().read_vec(0, 200).unwrap(), want[110..310]);
        assert!(c.read_vec(990, 11).is_err() && s.read_vec(290, 11).is_err());
    }

    #[test]
    fn malformed_blocks_are_errors() {
        let want = sample();
        let (body, info) = pack(&want, 64);
        let entries = u64le(&info, 0) as usize + 0x4010;
        let lz4 = entries + ENTRY; // the second block
        let cases: [(&str, usize, &[u8]); 5] = [
            ("unknown kind", lz4 + 0x10, &[2]),
            ("stored past the end", lz4 + 8, &[0xFF; 8]),
            ("stored size too big", lz4 + 0x14, &[0xFF; 4]),
            ("raw past the end", entries + 8, &[0xFF, 0xFF]),
            ("out of order", lz4, &[0]),
        ];
        for (what, at, bytes) in cases {
            let mut body = body.clone();
            body[at..at + bytes.len()].copy_from_slice(bytes);
            assert!(open(&body, &info).is_err(), "{what}");
        }
    }

    #[test]
    fn corrupt_block_is_error_every_time_and_spares_the_others() {
        let (mut body, info) = pack(&sample(), 64);
        let entry = u64le(&info, 0) as usize + 0x4010 + ENTRY;
        body[entry + 0x14] -= 1; // one byte short
        let c = open(&body, &info).unwrap();
        assert_eq!(c.read_vec(130, 10).unwrap(), sample()[130..140]);
        for n in [10, 64, 10] {
            assert!(c.read_vec(64, n).unwrap_err().to_string().contains("corrompido"));
        }
        assert_eq!(c.read_vec(130, 10).unwrap(), sample()[130..140]);
    }

    #[test]
    fn block_too_big_for_memory_is_error() {
        let (mut body, info) = pack(&[7; 128], 64);
        let root = u64le(&info, 0) as usize;
        body[root + 8..root + 16].copy_from_slice(&(1u64 << 50).to_le_bytes()); // end of the last block
        assert!(open(&body, &info).err().expect("accepted").to_string().contains("grande demais"));
    }
}
