//! NCZ, the compressed NCA of NSZ and XCZ files. Reads give the bytes of the original NCA back,
//! encrypted again, so that everything else works as if the file had never been compressed.
use crate::bktr::for_runs;
use crate::clock::do_not_count_this_thread;
use crate::crypto::ctr_apply;
use crate::io::{Storage, SubFile, bad, check_window, u32le, u64le};
use ruzstd::decoding::{FrameDecoder, StreamingDecoder};
use std::{
    io::{self, BufReader, Read},
    sync::{Arc, Mutex, PoisonError},
    thread,
};

/// The start of the NCA is stored as it was.
const HEADER: u64 = 0x4000;
/// Both tables have a few KB in practice; this only stops corrupt counts from using up the memory.
const MAX_TABLE: u64 = 64 << 20;
/// A whole block has to fit in memory; nsz makes them with 1 MiB unless told otherwise.
const BLOCK_EXPONENTS: std::ops::RangeInclusive<u8> = 14..=26;
/// Threads opening blocks; each one also holds a block's worth of memory.
const MAX_THREADS: usize = 4;

/// The bytes of an NCA, however they are stored.
#[derive(Clone)]
pub enum Raw {
    File(SubFile),
    Ncz(Ncz),
}

impl Raw {
    /// True if reading backwards starts all over again.
    pub fn is_solid(&self) -> bool {
        matches!(self, Self::Ncz(n) if matches!(n.inner.body, Body::Solid { .. }))
    }
}

impl Storage for Raw {
    fn len(&self) -> u64 {
        match self {
            Self::File(f) => f.len(),
            Self::Ncz(n) => n.len(),
        }
    }

    fn slice(&self, offset: u64, len: u64) -> io::Result<Self> {
        Ok(match self {
            Self::File(f) => Self::File(f.slice(offset, len)?),
            Self::Ncz(n) => Self::Ncz(n.slice(offset, len)?),
        })
    }

    fn read_at(&self, pos: u64, buf: &mut [u8]) -> io::Result<()> {
        match self {
            Self::File(f) => f.read_at(pos, buf),
            Self::Ncz(n) => n.read_at(pos, buf),
        }
    }
}

#[derive(Clone)]
pub struct Ncz {
    inner: Arc<Inner>,
    start: u64,
    len: u64,
}

struct Inner {
    file: SubFile,
    runs: Vec<Run>,
    end: u64,
    body: Body,
}

/// From `at` on, the NCA comes from this source.
struct Run {
    at: u64,
    source: Source,
}

enum Source {
    Header,
    /// From `at` in the decompressed data, encrypted with this key and upper counter half.
    Data { at: u64, key: Option<([u8; 16], u64)> },
    /// Between two sections; the file does not say what was there.
    Gap,
}

enum Body {
    Blocks { blocks: Vec<SubFile>, size: usize, end: u64, cache: Mutex<Cache> },
    Solid { data: SubFile, stream: Mutex<Option<Box<Stream>>> },
}

/// The last block opened: small files share blocks, and a read may stop in the middle of one.
#[derive(Default)]
struct Cache {
    block: Option<usize>,
    data: Vec<u8>,
}

/// Solid data being decompressed, with its position.
struct Stream {
    reader: StreamingDecoder<BufReader<Reader>, FrameDecoder>,
    pos: u64,
}

impl Ncz {
    pub fn open(file: SubFile) -> io::Result<Self> {
        let head = file.read_vec(HEADER, 0x10)?;
        if &head[..8] != b"NCZSECTN" {
            return bad(t!("NCZ: magic inválido", "NCZ: invalid magic"));
        }
        let table = table(&file, HEADER + 0x10, u64le(&head, 8), 0x40)?;
        let body_at = HEADER + 0x10 + table.len() as u64;
        let (runs, end, data_len) = runs(&table)?;
        let rest = file.slice(body_at, file.len() - body_at)?;
        let blocks = rest.len() >= 8 && rest.read_vec(0, 8)? == b"NCZBLOCK";
        let body = if blocks { open_blocks(&rest, data_len)? } else { Body::Solid { data: rest, stream: Mutex::default() } };
        Ok(Self { inner: Arc::new(Inner { file, runs, end, body }), start: 0, len: end })
    }
}

/// `count` entries at `at`.
fn table(file: &SubFile, at: u64, count: u64, entry: u64) -> io::Result<Vec<u8>> {
    match count.checked_mul(entry) {
        Some(len) if len <= MAX_TABLE.min(file.len()) => file.read_vec(at, len as usize),
        _ => bad(t!("NCZ: tabela além do fim ou grande demais", "NCZ: table past the end or too big")),
    }
}

/// Where each part of the NCA comes from, the NCA's size and how much data the sections take.
fn runs(table: &[u8]) -> io::Result<(Vec<Run>, u64, u64)> {
    let mut runs = vec![Run { at: 0, source: Source::Header }];
    let (mut end, mut data, mut first) = (0, 0, true);
    for (i, s) in table.as_chunks::<0x40>().0.iter().enumerate() {
        let (at, size) = (u64le(s, 0), u64le(s, 8));
        let Some(to) = at.checked_add(size).filter(|_| at >= end) else {
            return bad(t!("NCZ: seção {i} fora de ordem", "NCZ: section {i} out of order"));
        };
        let key = match u64le(s, 0x10) {
            0 | 1 => None,
            3 | 4 => Some((s[0x20..0x30].try_into().unwrap(), u64::from_be_bytes(s[0x30..0x38].try_into().unwrap()))),
            c => return bad(t!("NCZ: criptografia {c} não suportada", "NCZ: encryption {c} is not supported")),
        };
        if size == 0 {
            continue;
        }
        // What was before the first section is stored too, with no encryption.
        if first && at > HEADER {
            runs.push(Run { at: HEADER, source: Source::Data { at: 0, key: None } });
            data = at - HEADER;
        } else if !first && at > end.max(HEADER) {
            runs.push(Run { at: end.max(HEADER), source: Source::Gap });
        }
        // Of the first section, only what comes after the header; of the others, everything.
        let from = if first { at.max(HEADER).min(to) } else { at };
        if to > HEADER {
            let skip = at.max(HEADER) - from;
            runs.push(Run { at: at.max(HEADER), source: Source::Data { at: data + skip, key } });
        }
        data = match data.checked_add(to - from) {
            Some(data) => data,
            None => return bad(t!("NCZ: seções grandes demais", "NCZ: sections are too big")),
        };
        (end, first) = (to, false);
    }
    if end <= HEADER {
        return bad(t!("NCZ: sem dados", "NCZ: no data"));
    }
    Ok((runs, end, data))
}

fn open_blocks(rest: &SubFile, data_len: u64) -> io::Result<Body> {
    let h = rest.read_vec(8, 0x10)?;
    if !BLOCK_EXPONENTS.contains(&h[3]) {
        return bad(t!("NCZ: bloco de 2^{} bytes não suportado", "NCZ: block of 2^{} bytes is not supported", h[3]));
    }
    let (size, count, end) = (1u64 << h[3], u32le(&h, 4) as u64, u64le(&h, 8));
    // nsz does not count what the second section has before the header's end, when the first is tiny.
    let end = end.max(data_len);
    if count != end.div_ceil(size) {
        return bad(t!("NCZ: quantidade de blocos não bate", "NCZ: wrong number of blocks"));
    }
    let sizes = table(rest, 0x18, count, 4)?;
    let mut at = 0x18 + sizes.len() as u64;
    let mut blocks = Vec::with_capacity(count as usize);
    for (i, packed) in sizes.as_chunks::<4>().0.iter().enumerate() {
        // Stored as it was when compressing did not make it smaller.
        let len = (u32::from_le_bytes(*packed) as u64).min(size).min(end - i as u64 * size);
        blocks.push(rest.slice(at, len)?);
        at += u32::from_le_bytes(*packed) as u64;
    }
    Ok(Body::Blocks { blocks, size: size as usize, end, cache: Mutex::default() })
}

impl Storage for Ncz {
    fn len(&self) -> u64 {
        self.len
    }

    fn slice(&self, offset: u64, len: u64) -> io::Result<Self> {
        check_window(offset, len, self.len)?;
        Ok(Self { inner: self.inner.clone(), start: self.start + offset, len })
    }

    fn read_at(&self, pos: u64, buf: &mut [u8]) -> io::Result<()> {
        check_window(pos, buf.len() as u64, self.len)?;
        let Inner { file, runs, end, body } = &*self.inner;
        for_runs(runs, |r| r.at, *end, self.start + pos, buf, |i, skip, part| match &runs[i].source {
            Source::Header => file.read_at(skip, part),
            Source::Gap => bad(t!("NCZ: falta um trecho entre as seções", "NCZ: a part is missing between the sections")),
            Source::Data { at, key } => {
                body.read_at(at + skip, part)?;
                if let Some((key, ctr)) = key {
                    ctr_apply(key, *ctr, runs[i].at + skip, part);
                }
                Ok(())
            }
        })
    }
}

impl Body {
    /// Decompressed data, still without the encryption.
    fn read_at(&self, pos: u64, buf: &mut [u8]) -> io::Result<()> {
        match self {
            Self::Blocks { blocks, size, end, cache } => {
                check_window(pos, buf.len() as u64, *end)?;
                read_blocks(blocks, *size, *end, cache, pos, buf)
            }
            Self::Solid { data, stream } => {
                let mut stream = stream.lock().unwrap_or_else(PoisonError::into_inner);
                // Taken out, so that one that failed is not used again.
                let mut s = match stream.take() {
                    Some(s) if s.pos <= pos => s,
                    _ => Box::new(Stream::start(data)?),
                };
                let skip = pos - s.pos;
                if io::copy(&mut (&mut s.reader).take(skip), &mut io::sink()).map_err(corrupt)? < skip {
                    return Err(corrupt(io::ErrorKind::UnexpectedEof.into()));
                }
                s.reader.read_exact(buf).map_err(corrupt)?;
                s.pos = pos + buf.len() as u64;
                *stream = Some(s);
                Ok(())
            }
        }
    }
}

impl Stream {
    fn start(data: &SubFile) -> io::Result<Self> {
        let reader = BufReader::with_capacity(1 << 20, Reader { data: data.clone(), pos: 0 });
        match StreamingDecoder::new(reader) {
            Ok(reader) => Ok(Self { reader, pos: 0 }),
            Err(e) => Err(corrupt(io::Error::other(e))),
        }
    }
}

fn corrupt(e: io::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, t!("dados comprimidos corrompidos ({e})", "corrupted compressed data ({e})"))
}

fn read_blocks(blocks: &[SubFile], size: usize, end: u64, cache: &Mutex<Cache>, pos: u64, buf: &mut [u8]) -> io::Result<()> {
    let len = |i: usize| (end - (i * size) as u64).min(size as u64) as usize;
    let (mut i, mut skip, mut rest) = ((pos / size as u64) as usize, (pos % size as u64) as usize, buf);
    let mut cache = cache.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut whole, mut partial) = (Vec::new(), Vec::new());
    while !rest.is_empty() {
        let n = (len(i) - skip).min(rest.len());
        let (part, next) = rest.split_at_mut(n);
        if cache.block == Some(i) {
            part.copy_from_slice(&cache.data[skip..skip + n]);
        } else if n == len(i) {
            whole.push((&blocks[i], part)); // straight to its place, with no copy
        } else {
            partial.push((i, skip, part, vec![0; len(i)]));
        }
        (i, skip, rest) = (i + 1, 0, next);
    }
    whole.extend(partial.iter_mut().map(|(i, _, _, data)| (&blocks[*i], data.as_mut_slice())));
    unpack_all(&mut whole)?;
    for (i, skip, part, data) in partial {
        part.copy_from_slice(&data[skip..skip + part.len()]);
        *cache = Cache { block: Some(i), data };
    }
    Ok(())
}

fn unpack_all(blocks: &mut [(&SubFile, &mut [u8])]) -> io::Result<()> {
    if let [] | [_] = blocks {
        // Most reads: asking for the number of threads would cost more than the rest.
        return blocks.iter_mut().try_for_each(|(block, out)| unpack(block, out));
    }
    let threads = thread::available_parallelism().map_or(1, |n| n.get().min(MAX_THREADS));
    let share = blocks.len().div_ceil(threads).max(1);
    let open = |part: &mut [(&SubFile, &mut [u8])]| part.iter_mut().try_for_each(|(block, out)| unpack(block, out));
    thread::scope(|scope| {
        let mut shares = blocks.chunks_mut(share);
        let first = shares.next();
        let others: Vec<_> = shares
            .map(|part| {
                thread::Builder::new().spawn_scoped(scope, move || {
                    do_not_count_this_thread();
                    open(part)
                })
            })
            .collect();
        let mut result = first.map_or(Ok(()), open);
        for other in others {
            result = result.and(other?.join().unwrap_or_else(|_| Err(io::Error::other(t!("erro interno", "internal error")))));
        }
        result
    })
}

fn unpack(block: &SubFile, out: &mut [u8]) -> io::Result<()> {
    if block.len() == out.len() as u64 {
        return block.read_at(0, out);
    }
    let packed = block.read_vec(0, block.len() as usize)?;
    match FrameDecoder::new().decode_all(&packed, out) {
        Ok(n) if n == out.len() => Ok(()),
        Ok(_) => Err(corrupt(io::ErrorKind::UnexpectedEof.into())),
        Err(e) => Err(corrupt(io::Error::other(e))),
    }
}

/// `SubFile` as a stream.
struct Reader {
    data: SubFile,
    pos: u64,
}

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = (self.data.len() - self.pos).min(buf.len() as u64) as usize;
        self.data.read_at(self.pos, &mut buf[..n])?;
        self.pos += n as u64;
        Ok(n)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::pfs::tests::temp;
    use ruzstd::encoding::{CompressionLevel, compress_to_vec};

    const KEY: [u8; 16] = [0x77; 16];
    /// (offset, size, upper counter half; `None` is not encrypted)
    pub type Section = (u64, u64, Option<u64>);

    fn zstd(data: &[u8]) -> Vec<u8> {
        compress_to_vec(data, CompressionLevel::Fastest)
    }

    /// What nsz makes of `nca`: blocks of 2^`block` bytes, or solid.
    pub fn pack(nca: &[u8], key: &[u8; 16], sections: &[Section], block: Option<u8>) -> Vec<u8> {
        let mut out = nca[..HEADER as usize].to_vec();
        out.extend(b"NCZSECTN");
        out.extend((sections.len() as u64).to_le_bytes());
        let mut data = nca[HEADER as usize..(sections[0].0 as usize).max(HEADER as usize)].to_vec();
        for (i, &(at, size, ctr)) in sections.iter().enumerate() {
            let kind = if ctr.is_some() { 3u64 } else { 1 };
            [at, size, kind, 0].iter().for_each(|v| out.extend(v.to_le_bytes()));
            out.extend(key);
            out.extend(ctr.unwrap_or(0).to_be_bytes());
            out.extend([0; 8]);
            let mut plain = nca[at as usize..(at + size) as usize].to_vec();
            if let Some(ctr) = ctr {
                ctr_apply(key, ctr, at, &mut plain);
            }
            let first = sections.iter().position(|s| s.1 > 0) == Some(i);
            let skip = if first { HEADER.saturating_sub(at).min(size) } else { 0 };
            data.extend(&plain[skip as usize..]);
        }
        let Some(exponent) = block else {
            out.extend(zstd(&data));
            return out;
        };
        let blocks: Vec<_> = data
            .chunks(1 << exponent)
            .map(|b| Some(zstd(b)).filter(|z| z.len() < b.len()).unwrap_or_else(|| b.to_vec()))
            .collect();
        out.extend(b"NCZBLOCK\x02\x01\0");
        out.push(exponent);
        out.extend((blocks.len() as u32).to_le_bytes());
        // nsz writes this even when the data is longer: see the second and third of `layouts`.
        out.extend((nca.len() as u64 - HEADER).min(data.len() as u64).to_le_bytes());
        blocks.iter().for_each(|b| out.extend((b.len() as u32).to_le_bytes()));
        out.extend(blocks.concat());
        out
    }

    /// An NCA with these sections, encrypted. Inside there are runs of equal bytes, then noise that
    /// does not compress, so that both kinds of block exist.
    fn nca(sections: &[Section]) -> Vec<u8> {
        let mut x = 1u32;
        let mut nca: Vec<u8> = (0..0x50000)
            .map(|i| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                if i % 0x10000 < 0x9000 { (i >> 10) as u8 } else { (x >> 24) as u8 }
            })
            .collect();
        for &(at, size, ctr) in sections {
            if let Some(ctr) = ctr {
                ctr_apply(&KEY, ctr, at, &mut nca[at as usize..(at + size) as usize]);
            }
        }
        nca
    }

    fn layouts() -> [Vec<Section>; 5] {
        [
            vec![(0xC00, 0x20000, Some(7)), (0x20C00, 0x2F400, Some(1 << 40))], // crosses the header
            vec![(0xC00, 0x1000, Some(7)), (0x1C00, 0x4E400, Some(9))],         // ends before it
            vec![(0xC00, 0x1000, Some(7)), (0x1C00, 0x1000, None), (0x2C00, 0x4D400, Some(9))],
            vec![(0xC00, 0, None), (0xC00, 0x20000, Some(7)), (0x20C00, 0, Some(3)), (0x20C00, 0x2F400, Some(8))],
            vec![(0x8000, 0x10010, None), (0x18010, 0x37FF0, Some(5))], // starts after it
        ]
    }

    fn open(file: &[u8]) -> io::Result<Ncz> {
        Ncz::open(temp(file))
    }

    #[test]
    fn any_window_matches_the_original() {
        for (l, sections) in layouts().iter().enumerate() {
            let want = nca(sections);
            for block in [Some(14), Some(16), Some(20), None] {
                let n = open(&pack(&want, &KEY, sections, block)).unwrap();
                assert_eq!(n.len(), 0x50000);
                assert!(n.read_vec(0, 0x50000).unwrap() == want, "layout {l}, {block:?}");
                for (at, len) in [(0x3FF0, 0x40), (0x4000, 1), (0x13FFF, 0x8002), (0x2345, 0x30000), (0x4FFFF, 1), (0x1C01, 77)] {
                    let got = n.slice(0x10, 0x4FFF0).unwrap().read_vec(at - 0x10, len).unwrap();
                    assert!(got == want[at as usize..][..len], "layout {l}, {block:?}: {len:#x} at {at:#x}");
                }
                assert!(n.read_vec(0x4FFFF, 2).is_err());
            }
        }
    }

    #[test]
    fn gap_between_sections_is_error_only_when_read() {
        let sections = [(0xC00, 0xF400, Some(7)), (0x20000, 0x30000, Some(8))];
        let want = nca(&sections);
        let n = open(&pack(&want, &KEY, &sections, Some(16))).unwrap();
        assert!(n.read_vec(0xFFFF, 2).is_err());
        assert!(n.read_vec(0x1FFFF, 1).is_err());
        assert!(n.read_vec(0x20000, 0x30000).unwrap() == want[0x20000..]);
    }

    #[test]
    fn malformed_headers_are_errors() {
        let good = pack(&nca(&layouts()[0]), &KEY, &layouts()[0], Some(16));
        let block = 0x4010 + 2 * 0x40;
        let cases: [(&str, usize, &[u8]); 10] = [
            ("magic", 0x4000, b"X"),
            ("too many sections", 0x4008, &[0xFF; 8]),
            ("no sections", 0x4008, &[0; 8]),
            ("sections overlap", 0x4050, &0x20000u64.to_le_bytes()),
            ("section past the end", 0x4058, &[0xFF; 8]),
            ("unknown encryption", 0x4020, &[2]),
            ("tiny blocks", block + 11, &[13]),
            ("huge blocks", block + 11, &[27]),
            ("too many blocks", block + 12, &[0xFF; 4]),
            ("block past the end", block + 24, &[0xFF; 4]),
        ];
        for (what, at, bytes) in cases {
            let mut file = good.clone();
            file[at..at + bytes.len()].copy_from_slice(bytes);
            assert!(open(&file).is_err(), "{what}");
        }
        assert!(open(&good[..0x4008]).is_err() && open(&good[..0x100]).is_err());
    }

    #[test]
    fn corrupt_data_is_error_every_time() {
        let pack = |block| pack(&nca(&layouts()[0]), &KEY, &layouts()[0], block);
        let mut blocks = pack(Some(14));
        let second = blocks.windows(4).enumerate().filter(|(_, w)| w == b"\x28\xB5\x2F\xFD").nth(1).unwrap().0;
        blocks[second] = 0; // the block's magic
        let mut solid = pack(None);
        solid.truncate(solid.len() - 0x100);
        for (file, what) in [(blocks, "blocks"), (solid, "solid")] {
            let n = open(&file).unwrap();
            for _ in 0..2 {
                assert!(n.read_vec(0, 0x50000).is_err(), "{what}");
                assert!(n.read_vec(0x4000, 0x100).is_ok(), "{what}");
            }
        }
    }
}
