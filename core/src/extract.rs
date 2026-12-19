//! Orchestrates extraction of a game's ExeFS and RomFS.
use crate::bktr::Patched;
use crate::container;
use crate::io::{Storage, SubFile, bad, copy_out, safe_name, u32le};
use crate::keys::Keys;
use crate::nca::{FS_PFS0, FS_ROMFS, Nca, PROGRAM, PUBLIC_DATA, Section};
use crate::pfs::{Entry, read_pfs0};
use crate::romfs::RomFs;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const BUF: usize = 4 << 20;

#[derive(Default, Debug, PartialEq)]
pub struct Stats {
    pub files: u64,
    pub bytes: u64,
    /// Files that appeared more than once; the last one was kept.
    pub overwritten: Vec<PathBuf>,
    /// The ROM also holds an update that `Job::update` did not ask for.
    pub bundled_update: bool,
}

/// An opened input; `name` is what error messages call it.
pub struct Input {
    pub name: String,
    pub file: SubFile,
}

impl Input {
    pub fn open(path: &Path) -> io::Result<Self> {
        let name = path.display().to_string();
        let file = in_file(&name, SubFile::open(path))?;
        Ok(Self { name, file })
    }
}

pub struct Job {
    pub rom: Input,
    pub update: Option<Input>,
    pub dlcs: Vec<Input>,
    pub out: PathBuf,
    /// Put every DLC in `out/romfs` instead of `out/dlc/<title id>/romfs`.
    pub merge_dlc: bool,
}

/// Extracts ExeFS and RomFS with the update applied, plus the DLCs.
/// Everything is opened before the first write, so bad inputs leave `out` untouched.
pub fn extract(job: &Job, keys: &mut Keys) -> io::Result<Stats> {
    for sub in ["romfs", "exefs", "dlc"] {
        let p = job.out.join(sub);
        if p.exists() {
            return bad(format!("{} já existe; escolha outra pasta de saída", p.display()));
        }
    }

    let (base, has_update) = in_file(&job.rom.name, base_program(open_ncas(&job.rom, keys)?))?;
    let base_romfs = in_file(&job.rom.name, base.section(FS_ROMFS))?;
    let mut game = Game::default();
    if let Some(p) = &job.update {
        let ncas = open_ncas(p, keys)?;
        game = in_file(&p.name, open_update(ncas, &base, base_romfs.is_some()))?;
    }
    // Whatever the update does not bring comes from the base.
    if game.exefs.is_none() {
        game.exefs = in_file(&job.rom.name, open_exefs(&base))?;
    }
    if game.romfs.is_none() && game.patched.is_none() {
        game.romfs = in_file(&job.rom.name, base_romfs.map(RomFs::open).transpose())?;
    }
    let mut dlcs = Vec::new();
    for p in &job.dlcs {
        dlcs.extend(in_file(&p.name, open_dlcs(open_ncas(p, keys)?, base.program_id))?);
    }

    let mut buf = vec![0u8; BUF];
    let mut st = Stats { bundled_update: has_update && job.update.is_none(), ..Stats::default() };
    let romfs_dir = job.out.join("romfs");
    if let Some(files) = game.exefs {
        let dir = job.out.join("exefs");
        fs::create_dir_all(&dir)?;
        for f in files {
            copy_out(&f.data, 0, f.data.len(), &dir.join(&f.name), &mut buf)?;
            st.files += 1;
            st.bytes += f.data.len();
        }
    }
    if let Some(r) = game.patched {
        r.extract(&romfs_dir, &mut buf, &mut st)?;
    }
    if let Some(r) = game.romfs {
        r.extract(&romfs_dir, &mut buf, &mut st)?;
    }
    for (id, r) in dlcs {
        let dir = match job.merge_dlc {
            true => romfs_dir.clone(),
            false => job.out.join("dlc").join(format!("{id:016x}")).join("romfs"),
        };
        r.extract(&dir, &mut buf, &mut st)?;
    }
    Ok(st)
}

/// Prefixes an error with the input file it came from.
fn in_file<T>(name: &str, r: io::Result<T>) -> io::Result<T> {
    r.map_err(|e| io::Error::new(e.kind(), format!("{name}: {e}")))
}

/// Every NCA in an NSP/XCI; title keys from its tickets are added to `keys`.
fn open_ncas(input: &Input, keys: &mut Keys) -> io::Result<Vec<Nca>> {
    let mut open = || {
        let entries = container::open(&input.file)?;
        for t in entries.iter().filter(|e| e.name.ends_with(".tik")) {
            if let Some((rid, key)) = common_ticket(&t.data)? {
                keys.add_title_key(rid, key);
            }
        }
        entries.into_iter().filter(|e| e.name.ends_with(".nca")).map(|e| Nca::open(e.data, keys)).collect()
    };
    in_file(&input.name, open())
}

/// The base program, and whether an update for it came along.
/// Several base programs = multi-program title; the main one has the lowest id.
fn base_program(ncas: Vec<Nca>) -> io::Result<(Nca, bool)> {
    let (patches, bases): (Vec<_>, Vec<_>) =
        ncas.into_iter().filter(|n| n.content_type == PROGRAM).partition(Nca::is_patch);
    let Some(base) = bases.into_iter().min_by_key(|n| n.program_id) else {
        return bad("nenhum programa base encontrado (é um update ou uma DLC?)");
    };
    let has_update = patches.iter().any(|n| n.program_id == base.program_id);
    Ok((base, has_update))
}

/// What to write for the game itself; at most one of `romfs` and `patched` is set.
#[derive(Default)]
struct Game {
    exefs: Option<Vec<Entry<Section>>>,
    romfs: Option<RomFs<Section>>,
    patched: Option<RomFs<Patched>>,
}

fn open_exefs(nca: &Nca) -> io::Result<Option<Vec<Entry<Section>>>> {
    let Some(s) = nca.section(FS_PFS0)? else {
        return Ok(None);
    };
    let files = read_pfs0(&s)?;
    for f in &files {
        safe_name(&f.name)?;
    }
    Ok(Some(files))
}

fn open_update(ncas: Vec<Nca>, base: &Nca, base_has_romfs: bool) -> io::Result<Game> {
    let id = base.program_id;
    let programs = ncas.into_iter().filter(|n| n.content_type == PROGRAM && n.program_id == id);
    let Some(u) = programs.max_by_key(Nca::is_patch) else {
        return bad(format!("update é de outro jogo (esperado {id:016x})"));
    };
    let patched = u.patched_romfs(base)?.map(RomFs::open).transpose()?;
    let romfs = match patched {
        Some(_) => None,
        None => u.section(FS_ROMFS)?.map(RomFs::open).transpose()?,
    };
    // An update patches the base's RomFS; a full one means the base was passed again.
    if romfs.is_some() && base_has_romfs {
        return bad("não é um update (parece a ROM base)");
    }
    Ok(Game { exefs: open_exefs(&u)?, romfs, patched })
}

fn open_dlcs(ncas: Vec<Nca>, base_id: u64) -> io::Result<Vec<(u64, RomFs<Section>)>> {
    let mut out = Vec::new();
    for n in ncas.iter().filter(|n| n.content_type == PUBLIC_DATA) {
        // DLC ids are the game's id + 0x1000 + DLC number.
        if n.program_id.wrapping_sub(0x1000) & !0xFFF != base_id & !0xFFF {
            return bad(format!("DLC {:016x} é de outro jogo", n.program_id));
        }
        if let Some(s) = n.section(FS_ROMFS)? {
            out.push((n.program_id, RomFs::open(s)?));
        }
    }
    if out.is_empty() {
        return bad("nenhuma DLC encontrada");
    }
    Ok(out)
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
    use crate::{bktr, romfs};
    use crate::crypto::{ctr_apply, ecb_enc, xts_enc};
    use crate::pfs::tests::{build as build_pfs, temp};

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

    const BASE_ID: u64 = 0x0100_0000_0000_1000;

    /// Plaintext section plus how to encrypt it: `ctrs` = (start, upper counter half) runs.
    /// The last run's counter is also the one stored in the FS header.
    struct Sec {
        fs: u8,
        enc: u8,
        off: u64,
        len: u64,
        body: Vec<u8>,
        ctrs: Vec<(usize, u64)>,
        extra: Vec<(usize, Vec<u8>)>,
    }

    fn exefs_sec(main: &[u8]) -> Sec {
        let body = build_pfs(b"PFS0", 0x18, &[("main", main), ("main.npdm", b"NPDM")]);
        Sec { fs: FS_PFS0, enc: 3, off: 0, len: body.len() as u64, body, ctrs: vec![(0, 0x1122)], extra: vec![] }
    }

    /// RomFS data sits 0x200 into the section, after the (fake) hash levels.
    fn romfs_sec(romfs: &[u8]) -> Sec {
        let body = [&[0xEE; 0x200], romfs].concat();
        Sec { fs: FS_ROMFS, enc: 3, off: 0x200, len: romfs.len() as u64, body, ctrs: vec![(0, 0x55)], extra: vec![] }
    }

    fn build_nca(content: u8, id: u64, secs: Vec<Sec>) -> Vec<u8> {
        let mut h = vec![0u8; 0xC00];
        h[0x200..0x204].copy_from_slice(b"NCA3");
        h[0x205] = content;
        h[0x210..0x218].copy_from_slice(&id.to_le_bytes());
        h[0x320..0x330].copy_from_slice(&ecb_enc(&KAK, &CK));
        let mut data = Vec::new();
        for (i, s) in secs.into_iter().enumerate() {
            let start = 0xC00 + data.len();
            let mut body = pad(&s.body);
            for (n, &(from, ctr)) in s.ctrs.iter().enumerate() {
                let to = s.ctrs.get(n + 1).map_or(body.len(), |c| c.0);
                ctr_apply(&CK, ctr, (start + from) as u64, &mut body[from..to]);
            }
            data.extend(body);
            let mut put = |at: usize, v: &[u8]| h[at..at + v.len()].copy_from_slice(v);
            put(0x240 + i * 0x10, &((start / 0x200) as u32).to_le_bytes());
            put(0x244 + i * 0x10, &(((0xC00 + data.len()) / 0x200) as u32).to_le_bytes());
            let f = 0x400 + i * 0x200;
            let (hash, at) = if s.fs == FS_PFS0 { (2, 0x40) } else { (3, 0x90) };
            put(f + 2, &[s.fs, hash, s.enc]);
            if s.fs == FS_ROMFS {
                put(f + 8, b"IVFC");
            }
            put(f + at, &s.off.to_le_bytes());
            put(f + at + 8, &s.len.to_le_bytes());
            put(f + 0x140, &s.ctrs.last().unwrap().1.to_le_bytes());
            for (at, v) in &s.extra {
                put(f + at, v);
            }
        }
        xts_enc(&HK, &mut h, 0);
        [h, data].concat()
    }

    /// Fresh folder for one test; `nsp` writes inputs there and `job` outputs to `out`.
    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ersa-extract-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn nsp(dir: &Path, name: &str, ncas: &[Vec<u8>]) -> Input {
        let names: Vec<_> = (0..ncas.len()).map(|i| format!("{i}.nca")).collect();
        let files: Vec<_> = names.iter().map(String::as_str).zip(ncas.iter().map(Vec::as_slice)).collect();
        let path = dir.join(name);
        fs::write(&path, build_pfs(b"PFS0", 0x18, &files)).unwrap();
        Input::open(&path).unwrap()
    }

    fn base_nca(romfs: &[u8]) -> Vec<u8> {
        build_nca(PROGRAM, BASE_ID, vec![exefs_sec(b"MAINCODE"), romfs_sec(romfs)])
    }

    fn base_romfs() -> Vec<u8> {
        romfs::tests::build("a.bin", "sub")
    }

    fn job(dir: &Path, base: &[u8]) -> Job {
        Job { rom: nsp(dir, "base.nsp", &[base.to_vec()]), update: None, dlcs: vec![], out: dir.join("out"), merge_dlc: false }
    }

    fn find(hay: &[u8], needle: &[u8]) -> usize {
        hay.windows(needle.len()).position(|w| w == needle).unwrap()
    }

    /// Update whose RomFS is the base's with a.bin changed from AAAA to BBBB.
    fn update_nca(id: u64) -> Vec<u8> {
        let romfs = base_romfs();
        let at = 0x200 + find(&romfs, b"AAAA") as u64;
        let len = romfs.len() as u64;
        let relocs = [(0, 0, 0), (at, 0, 1), (at + 4, at + 4, 0)];
        let img = bktr::tests::image(b"BBBB............", &[&relocs], &[&[(0, 7)]], 0x200 + len);
        let romfs = Sec {
            fs: FS_ROMFS,
            enc: 4,
            off: 0x200,
            len,
            body: img.body,
            ctrs: img.ctrs,
            extra: vec![(0x100, img.info)],
        };
        build_nca(PROGRAM, id, vec![exefs_sec(b"NEWCODE!"), romfs])
    }

    /// DLC with `file` plus a sub/b.txt that clashes with the base's.
    fn dlc_nca(id: u64, file: &str) -> Vec<u8> {
        let mut romfs = romfs::tests::build(file, "sub");
        let at = find(&romfs, b"hello world");
        romfs[at..at + 11].copy_from_slice(b"HELLO WORLD");
        build_nca(PUBLIC_DATA, id, vec![romfs_sec(&romfs)])
    }

    fn read(dir: &Path, path: &str) -> Vec<u8> {
        fs::read(dir.join("out").join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    fn error(job: &Job) -> String {
        extract(job, &mut keys()).expect_err("job accepted").to_string()
    }

    fn romfs_error(extra: (usize, Vec<u8>)) -> String {
        let mut sec = romfs_sec(&romfs::tests::build("a", "s"));
        sec.extra.push(extra);
        let nca = Nca::open(temp(&build_nca(PROGRAM, BASE_ID, vec![sec])), &keys()).unwrap();
        nca.section(FS_ROMFS).err().expect("section accepted").to_string()
    }

    #[test]
    fn sparse_section_is_error() {
        assert!(romfs_error((0x170, vec![1, 0])).contains("esparsa"));
    }

    #[test]
    fn compressed_section_is_error() {
        assert!(romfs_error((0x180, vec![1, 0, 0, 0, 0, 0, 0, 0])).contains("comprimida"));
    }

    #[test]
    fn extracts_exefs_and_romfs() {
        let d = dir("base");
        let st = extract(&job(&d, &base_nca(&base_romfs())), &mut keys()).unwrap();
        assert_eq!(st, Stats { files: 4, bytes: 8 + 4 + 4 + 11, ..Stats::default() });
        assert_eq!(read(&d, "exefs/main"), b"MAINCODE");
        assert_eq!(read(&d, "exefs/main.npdm"), b"NPDM");
        assert_eq!(read(&d, "romfs/a.bin"), b"AAAA");
        assert_eq!(read(&d, "romfs/sub/b.txt"), b"hello world");
        assert!(!d.join("out/dlc").exists());
    }

    #[test]
    fn rejects_path_traversal() {
        let d = dir("traversal");
        assert!(error(&job(&d, &base_nca(&romfs::tests::build("a.bin", "..")))).contains("nome de arquivo"));
        assert!(!d.join("out").exists());
    }

    #[test]
    fn update_is_applied() {
        let d = dir("update");
        let update = Some(nsp(&d, "up.nsp", &[update_nca(BASE_ID)]));
        extract(&Job { update, ..job(&d, &base_nca(&base_romfs())) }, &mut keys()).unwrap();
        assert_eq!(read(&d, "exefs/main"), b"NEWCODE!");
        assert_eq!(read(&d, "romfs/a.bin"), b"BBBB");
        assert_eq!(read(&d, "romfs/sub/b.txt"), b"hello world");
    }

    #[test]
    fn update_for_other_game_is_error() {
        let d = dir("other");
        let update = Some(nsp(&d, "up.nsp", &[update_nca(BASE_ID + 0x10000)]));
        assert!(error(&Job { update, ..job(&d, &base_nca(&base_romfs())) }).contains("outro jogo"));
        assert!(!d.join("out").exists());
    }

    #[test]
    fn update_without_romfs_keeps_base() {
        let d = dir("exefs-only");
        let nca = build_nca(PROGRAM, BASE_ID, vec![exefs_sec(b"NEWCODE!")]);
        let update = Some(nsp(&d, "up.nsp", &[nca]));
        extract(&Job { update, ..job(&d, &base_nca(&base_romfs())) }, &mut keys()).unwrap();
        assert_eq!(read(&d, "exefs/main"), b"NEWCODE!");
        assert_eq!(read(&d, "romfs/a.bin"), b"AAAA");
    }

    #[test]
    fn base_skips_patch_nca() {
        let d = dir("both");
        let both = nsp(&d, "both.nsp", &[update_nca(BASE_ID), base_nca(&base_romfs())]);
        extract(&Job { rom: both, ..job(&d, b"") }, &mut keys()).unwrap();
        assert_eq!(read(&d, "romfs/a.bin"), b"AAAA");
        assert_eq!(read(&d, "exefs/main"), b"MAINCODE");
    }

    #[test]
    fn dlc_goes_to_own_folder() {
        let d = dir("dlc");
        let pack = [dlc_nca(BASE_ID + 0x1001, "one.bin"), dlc_nca(BASE_ID + 0x1002, "two.bin")];
        let dlcs = vec![nsp(&d, "dlc.nsp", &pack)];
        let st = extract(&Job { dlcs, ..job(&d, &base_nca(&base_romfs())) }, &mut keys()).unwrap();
        assert_eq!(read(&d, "dlc/0100000000002001/romfs/one.bin"), b"AAAA");
        assert_eq!(read(&d, "dlc/0100000000002002/romfs/two.bin"), b"AAAA");
        assert_eq!(read(&d, "romfs/sub/b.txt"), b"hello world");
        assert!(st.overwritten.is_empty());
    }

    #[test]
    fn merged_dlc_last_wins_and_reports() {
        let d = dir("merge");
        let dlcs = vec![nsp(&d, "dlc.nsp", &[dlc_nca(BASE_ID + 0x1001, "one.bin")])];
        let job = Job { dlcs, merge_dlc: true, ..job(&d, &base_nca(&base_romfs())) };
        let st = extract(&job, &mut keys()).unwrap();
        assert_eq!(read(&d, "romfs/a.bin"), b"AAAA");
        assert_eq!(read(&d, "romfs/one.bin"), b"AAAA");
        assert_eq!(read(&d, "romfs/sub/b.txt"), b"HELLO WORLD");
        assert_eq!(st.overwritten, [d.join("out").join("romfs").join("sub").join("b.txt")]);
        assert!(!d.join("out/dlc").exists());
    }

    #[test]
    fn dlc_without_public_data_is_error() {
        let d = dir("not-dlc");
        let dlcs = vec![nsp(&d, "up.nsp", &[update_nca(BASE_ID)])];
        assert!(error(&Job { dlcs, ..job(&d, &base_nca(&base_romfs())) }).contains("up.nsp"));
        assert!(!d.join("out").exists());
    }

    #[test]
    fn base_passed_as_update_is_error() {
        let d = dir("base-as-update");
        let update = Some(nsp(&d, "up.nsp", &[base_nca(&base_romfs())]));
        let e = error(&Job { update, ..job(&d, &base_nca(&base_romfs())) });
        assert!(e.contains("up.nsp") && e.contains("não é um update"), "{e}");
    }

    #[test]
    fn unreadable_inputs_are_named_and_write_nothing() {
        let d = dir("garbage");
        let garbage = || romfs_sec(&[0xFF; 0x100]);
        let dlcs = vec![nsp(&d, "dlc.nsp", &[build_nca(PUBLIC_DATA, BASE_ID + 0x1001, vec![garbage()])])];
        let e = error(&Job { dlcs, ..job(&d, &base_nca(&base_romfs())) });
        assert!(e.contains("dlc.nsp"), "{e}");

        let mut packed = garbage();
        packed.extra.push((0x180, vec![1]));
        let nca = build_nca(PROGRAM, BASE_ID, vec![exefs_sec(b"NEWCODE!"), packed]);
        let update = Some(nsp(&d, "up.nsp", &[nca]));
        let e = error(&Job { update, ..job(&d, &base_nca(&base_romfs())) });
        assert!(e.contains("up.nsp") && e.contains("comprimida"), "{e}");
        assert!(!d.join("out").exists());
    }

    #[test]
    fn dlc_for_other_game_is_error() {
        let d = dir("other-dlc");
        let dlcs = vec![nsp(&d, "dlc.nsp", &[dlc_nca(0x0100_7777_0000_1001, "one.bin")])];
        let e = error(&Job { dlcs, merge_dlc: true, ..job(&d, &base_nca(&base_romfs())) });
        assert!(e.contains("dlc.nsp") && e.contains("outro jogo"), "{e}");
        assert!(!d.join("out").exists());
    }

    #[test]
    fn bundled_update_is_reported() {
        let d = dir("bundled");
        let both = || nsp(&d, "both.nsp", &[update_nca(BASE_ID), base_nca(&base_romfs())]);
        let run = |job: Job| {
            let _ = fs::remove_dir_all(&job.out);
            extract(&job, &mut keys()).unwrap().bundled_update
        };
        assert!(run(Job { rom: both(), ..job(&d, b"") }));
        assert!(!run(Job { rom: both(), update: Some(both()), ..job(&d, b"") }));
        assert!(!run(job(&d, &base_nca(&base_romfs()))));
    }

    #[test]
    fn errors_use_the_input_name() {
        let d = dir("name");
        let rom = Input { name: "Meu Jogo.nsp".into(), file: temp(&[0; 0x300]) };
        assert!(error(&Job { rom, ..job(&d, b"") }).starts_with("Meu Jogo.nsp: "));
    }

    #[test]
    fn existing_output_is_error() {
        for sub in ["romfs", "exefs", "dlc"] {
            let d = dir(&format!("existing-{sub}"));
            let mine = d.join("out").join(sub).join("mine.txt");
            fs::create_dir_all(mine.parent().unwrap()).unwrap();
            fs::write(&mine, "keep").unwrap();
            assert!(error(&job(&d, &base_nca(&base_romfs()))).contains("já existe"));
            assert_eq!(fs::read(&mine).unwrap(), b"keep");
            assert_eq!(fs::read_dir(d.join("out")).unwrap().count(), 1);
        }
    }

    #[test]
    fn wrong_header_key_is_clear_error() {
        let nca = build_nca(PROGRAM, BASE_ID, vec![exefs_sec(b"")]);
        let wrong = Keys::parse(&format!("header_key = {}\n", "00".repeat(32)), None).unwrap();
        let err = Nca::open(temp(&nca), &wrong).err().unwrap();
        assert!(err.to_string().contains("header_key"));
    }
}
