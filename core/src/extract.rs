//! Orchestrates extraction of a game's ExeFS and RomFS.
use crate::clock::{self, CREATE, Times, timed};
use crate::container;
use crate::io::{Storage, SubFile, bad, safe_name, u32le};
use crate::keys::{Keys, hex};
use crate::nca::{FS_PFS0, FS_ROMFS, Nca, PROGRAM, PUBLIC_DATA, View};
use crate::ncz::{Ncz, Raw};
use crate::pfs::{Entry, read_pfs0};
use crate::pump::pump;
use crate::romfs::RomFs;
use crate::scan::{metas, version};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    time::Instant,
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
    pub times: Times,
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
    pub parts: Parts,
    /// Check every NCA against its hash first.
    pub verify: bool,
    /// Space at a path; `None` skips the check.
    pub free_space: Option<fn(&Path) -> io::Result<Space>>,
}

/// What to extract.
pub struct Parts {
    pub exefs: bool,
    /// Of the game and of the DLCs.
    pub romfs: bool,
    /// First-level folders of the RomFS, `romfs::ROOT` for the files outside them; empty means all.
    pub folders: Vec<String>,
}

impl Default for Parts {
    fn default() -> Self {
        Self { exefs: true, romfs: true, folders: vec![] }
    }
}

pub struct Space {
    pub free: u64,
    /// Smallest amount a file can take; 128 KiB or more on large SD cards.
    pub block: u64,
}

/// Everything is written here, inside `out`, and only moved to its final name when complete.
pub const PARTIAL: &str = "unrom-partial";

const OUTPUTS: [&str; 3] = ["exefs", "romfs", "dlc"];

/// True for the error `extract` returns when `progress` asked it to stop.
pub fn is_cancelled(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::Interrupted
}

/// Extracts ExeFS and RomFS with the update applied, plus the DLCs.
/// Everything is opened before the first write, so bad inputs leave `out` untouched. The exception
/// is a solid NCZ, which has to be decompressed to a file before it can be opened.
pub fn extract(job: &Job, keys: &mut Keys, progress: &mut dyn FnMut(u64, u64) -> bool) -> io::Result<Stats> {
    for sub in OUTPUTS {
        let p = job.out.join(sub);
        if p.exists() {
            return bad(t!("{} já existe; escolha outra pasta de saída", "{} already exists; choose another output folder", p.display()));
        }
    }
    let mut partial = Partial { dir: job.out.join(PARTIAL), ours: false, new_out: false };
    // Every file it opened is closed when it returns, so that the folder can be deleted.
    let mut e = match run(job, keys, progress, &mut partial) {
        Ok(stats) => return Ok(stats),
        Err(e) => e,
    };
    if partial.ours
        && let Err(r) = fs::remove_dir_all(&partial.dir)
        && r.kind() != io::ErrorKind::NotFound
    {
        // Not a plain cancellation any more: the user has to know what is taking up space.
        e = io::Error::other(t!("{e}; sobrou {} ({r})", "{e}; left behind: {} ({r})", partial.dir.display()));
    }
    if partial.new_out {
        let _ = fs::remove_dir(&job.out); // only works if it is empty
    }
    Err(e)
}

/// First-level folders of the RomFS this job would write, and the bytes in each.
pub fn folders(job: &Job, keys: &mut Keys) -> io::Result<BTreeMap<String, u64>> {
    let mut inputs = Inputs::open(job, keys)?;
    if inputs.ncas(job).iter().any(|(_, nca)| nca.raw.is_solid()) {
        return bad(t!("este arquivo comprimido (NSZ solid) só mostra as pastas depois de extraído", "this compressed file (solid NSZ) only shows its folders after it is extracted"));
    }
    let (game, dlcs) = inputs.contents(job)?;
    let mut all = BTreeMap::new();
    for (name, size) in game.romfs.iter().chain(dlcs.iter().map(|d| &d.1)).flat_map(RomFs::folders) {
        *all.entry(name).or_default() += size;
    }
    Ok(all)
}

/// The NCAs a job uses.
struct Inputs<'a> {
    base: Nca,
    /// An update for the base came in the same file.
    has_update: bool,
    update: Option<(&'a str, Nca)>,
    dlcs: Vec<(&'a str, Dlc)>,
}

type Contents = (Game, Vec<(u64, RomFs<View>)>);

impl<'a> Inputs<'a> {
    /// Only headers are read here.
    fn open(job: &'a Job, keys: &mut Keys) -> io::Result<Self> {
        let (base, has_update) = in_file(&job.rom.name, base_program(open_ncas(&job.rom, keys)?))?;
        let mut update = None;
        if let Some(p) = &job.update {
            let ncas = open_ncas(p, keys)?;
            update = Some((p.name.as_str(), in_file(&p.name, update_program(ncas, base.program_id))?));
        }
        let mut dlcs = Vec::new();
        for p in &job.dlcs {
            let ncas = open_ncas(p, keys)?;
            dlcs.extend(in_file(&p.name, dlc_ncas(ncas, base.program_id))?.into_iter().map(|d| (p.name.as_str(), d)));
        }
        // Checked even when they are not used, but then nothing else is done with them.
        dlcs.retain(|_| job.parts.romfs);
        Ok(Self { base, has_update, update, dlcs: newest(dlcs) })
    }

    /// All of them, with the name of the file each one came in.
    fn ncas(&mut self, job: &'a Job) -> Vec<(&'a str, &mut Nca)> {
        [(job.rom.name.as_str(), &mut self.base)]
            .into_iter()
            .chain(self.update.as_mut().map(|(name, nca)| (*name, nca)))
            .chain(self.dlcs.iter_mut().map(|(name, d)| (*name, &mut d.nca)))
            .collect()
    }

    fn contents(&self, job: &Job) -> io::Result<Contents> {
        let rom = job.rom.name.as_str();
        let Self { base, update, dlcs, .. } = self;
        let Parts { exefs, romfs, folders } = &job.parts;
        let mut game = Game::default();
        if let Some((name, nca)) = update {
            if *romfs {
                in_file(rom, base.has_section(FS_ROMFS))?; // so that its errors are not the update's
            }
            game = in_file(name, open_update(nca, base, &job.parts))?;
        }
        // Whatever the update does not bring comes from the base.
        if *exefs && game.exefs.is_none() {
            game.exefs = in_file(rom, open_exefs(base))?;
        }
        if *romfs && game.romfs.is_none() {
            game.romfs = in_file(rom, open_romfs(base))?;
        }
        let mut all = Vec::new();
        for (name, d) in dlcs {
            all.extend(in_file(name, open_romfs(&d.nca))?.map(|r| (d.nca.program_id, r)));
        }
        if !folders.is_empty() {
            game.romfs.iter_mut().chain(all.iter_mut().map(|d| &mut d.1)).for_each(|r| r.keep(folders));
            game.romfs = game.romfs.filter(|r| r.dirs() > 0);
            all.retain(|d| d.1.dirs() > 0);
        }
        if game.exefs.is_none() && game.romfs.is_none() && all.is_empty() {
            return bad(t!("não há nada para extrair com essas opções", "there is nothing to extract with these options"));
        }
        Ok((game, all))
    }
}

fn run(
    job: &Job,
    keys: &mut Keys,
    progress: &mut dyn FnMut(u64, u64) -> bool,
    partial: &mut Partial,
) -> io::Result<Stats> {
    let started = Instant::now();
    let mut inputs = Inputs::open(job, keys)?;
    let mut bufs = [vec![0; BUF], vec![0; BUF]];
    let mut ncas = inputs.ncas(job);
    let sum = |ncas: &[(&str, &mut Nca)]| ncas.iter().map(|(_, nca)| nca.raw.len()).fold(0, u64::saturating_add);
    // Work done before extracting counts as progress too. What comes out is not known yet; it tends
    // to have about the same size as what goes in.
    let inputs_size = sum(&ncas);
    let checked = if job.verify { inputs_size } else { 0 };
    let solid: Vec<_> = ncas.iter_mut().filter(|(_, nca)| nca.raw.is_solid()).map(|(name, nca)| (*name, &mut **nca)).collect();
    let unpacked = sum(&solid);
    let before = unpacked.saturating_add(checked);
    let early: &mut dyn FnMut(u64) -> bool = &mut |done| progress(done, before.saturating_add(inputs_size));
    if !solid.is_empty() {
        unpack(job, solid, unpacked, partial, &mut bufs, early)?;
    }
    if job.verify {
        verify(&ncas, &mut bufs, &mut |done| early(unpacked + done))?;
    }
    let progress: &mut dyn FnMut(u64, u64) -> bool = &mut |done, total| progress(before + done, before.saturating_add(total));

    let (game, dlcs) = inputs.contents(job)?;
    let total = size(&game, &dlcs, 1);
    partial.prepare(&mut || progress(0, total))?;
    check_space(job, |block| size(&game, &dlcs, block).saturating_add(dirs(&game, &dlcs).saturating_mul(block)))?;

    let stats = Stats { bundled_update: inputs.has_update && job.update.is_none(), ..Stats::default() };
    let mut w = Writer { root: partial.dir.clone(), bufs, total, progress, stats };
    partial.ours = true;
    clock::reset();
    let prepare = started.elapsed();
    write_all(&mut w, &game, &dlcs, job.merge_dlc)?;
    let stats = Stats { times: Times { prepare, ..clock::times() }, ..w.stats };
    drop((game, dlcs, inputs)); // closes the decompressed files, about to be deleted
    publish(&partial.dir, &job.out)?;
    Ok(stats)
}

/// Compares each NCA with the hash it is named after.
fn verify(ncas: &[(&str, &mut Nca)], bufs: &mut [Vec<u8>; 2], progress: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
    let mut done = 0;
    for (name, nca) in ncas {
        let Some(want) = nca.hash else {
            return in_file(name, bad(t!("o arquivo não traz o hash para conferir; desligue a conferência para extrair assim mesmo", "the file has no hash to check against; turn off checking to extract it anyway")));
        };
        let mut sha = Sha256::new();
        let step = &mut |n: u64| {
            done += n;
            if progress(done) { Ok(()) } else { Err(cancelled()) }
        };
        match pump(&nca.raw, 0, nca.raw.len(), &mut Hasher(&mut sha), bufs, step) {
            Err(e) if is_cancelled(&e) => return Err(e),
            r => in_file(name, r)?,
        }
        if sha.finalize()[..16] != want {
            return in_file(
                name,
                bad(t!("o conteúdo não bate com o hash: o dump tem defeito ou foi modificado; desligue a conferência para extrair assim mesmo", "the contents do not match the hash: the dump is damaged or was modified; turn off checking to extract it anyway")),
            );
        }
    }
    Ok(())
}

struct Hasher<'a>(&'a mut Sha256);

impl io::Write for Hasher<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.update(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Where decompressed NCAs wait, inside `PARTIAL`.
const UNPACKED: &str = "nca";

/// Decompresses solid NCZs to files and makes the NCAs read from them.
fn unpack(
    job: &Job,
    solid: Vec<(&str, &mut Nca)>,
    total: u64,
    partial: &mut Partial,
    bufs: &mut [Vec<u8>; 2],
    progress: &mut dyn FnMut(u64) -> bool,
) -> io::Result<()> {
    partial.prepare(&mut || progress(0))?;
    check_space(job, |block| total.saturating_add(block.saturating_mul(solid.len() as u64 + 2)))?;
    let dir = partial.dir.join(UNPACKED);
    partial.ours = true;
    in_file(&dir.display().to_string(), fs::create_dir_all(&dir))?;
    let mut done = 0;
    for (i, (name, nca)) in solid.into_iter().enumerate() {
        let path = dir.join(format!("{i}.nca"));
        let step = &mut |n: u64| {
            done += n;
            if progress(done) { Ok(()) } else { Err(cancelled()) }
        };
        let mut write = || {
            let mut out = File::create_new(&path)?;
            pump(&nca.raw, 0, nca.raw.len(), &mut out, bufs, step)?;
            close(out)
        };
        match write() {
            Err(e) if is_cancelled(&e) => return Err(e),
            r => in_file(name, r)?,
        }
        nca.raw = Raw::File(in_file(name, SubFile::open(&path))?);
    }
    Ok(())
}

/// In errors, which are copied into bug reports, instead of the user's folder.
fn out_name() -> String {
    t!("pasta de saída", "output folder")
}

/// The folder everything is written to.
struct Partial {
    dir: PathBuf,
    /// Set from the first write on: from then on a failure deletes it.
    ours: bool,
    /// The output folder did not exist before.
    new_out: bool,
}

impl Partial {
    /// Deletes what a killed run left, which also frees the space it was using, and creates the
    /// output folder. Deleting thousands of files can take minutes on a phone, so it stops when
    /// `go_on` says so. Does nothing once something was written.
    fn prepare(&mut self, go_on: &mut dyn FnMut() -> bool) -> io::Result<()> {
        if self.ours {
            return Ok(());
        }
        let name = self.dir.display().to_string();
        if let Ok(found) = fs::symlink_metadata(&self.dir) {
            if !found.is_dir() {
                // A link here leads to files that are not ours to delete.
                return bad(t!("{name} não é uma pasta criada pelo Unrom; mova ou renomeie", "{name} is not a folder created by Unrom; move or rename it"));
            }
            match remove_tree(&self.dir, &mut || if go_on() { Ok(()) } else { Err(cancelled()) }) {
                Err(e) if !is_cancelled(&e) => return in_file(&name, Err(e)),
                r => r?,
            }
        }
        let out = self.dir.parent().unwrap_or(&self.dir);
        self.new_out = !out.exists();
        in_file(&out_name(), fs::create_dir_all(out))
    }
}

/// `needed` is given the size of a block.
fn check_space(job: &Job, needed: impl Fn(u64) -> u64) -> io::Result<()> {
    let Some(free_space) = job.free_space else {
        return Ok(());
    };
    let Space { free, block } = in_file(&out_name(), free_space(&job.out))?;
    let needed = needed(block.max(1));
    match free < needed {
        true => bad(t!("sem espaço: precisa de {needed} bytes, há {free} livres", "not enough space: {needed} bytes needed, {free} free")),
        false => Ok(()),
    }
}

/// Bytes in all files, each one rounded up to `block`.
// shortcut: when merging, files and folders shared by DLCs count more than once, so a nearly full
// card may be refused; count unique paths if that happens to someone.
fn size(game: &Game, dlcs: &[(u64, RomFs<View>)], block: u64) -> u64 {
    let exefs = game.exefs.iter().flatten().fold(0, |sum, f| add_blocks(sum, f.data.len(), block));
    let romfs = game.romfs.iter().chain(dlcs.iter().map(|d| &d.1));
    romfs.map(|r| r.size(block)).fold(exefs, u64::saturating_add)
}

pub(crate) fn add_blocks(sum: u64, len: u64, block: u64) -> u64 {
    sum.saturating_add(len.div_ceil(block).saturating_mul(block))
}

fn dirs(game: &Game, dlcs: &[(u64, RomFs<View>)]) -> u64 {
    game.exefs.is_some() as u64
        + game.romfs.as_ref().map_or(0, RomFs::dirs)
        + dlcs.iter().map(|d| d.1.dirs()).sum::<u64>()
}

fn write_all(w: &mut Writer, game: &Game, dlcs: &[(u64, RomFs<View>)], merge_dlc: bool) -> io::Result<()> {
    w.report()?;
    w.create_dir(Path::new(""))?;
    let romfs = Path::new("romfs");
    if let Some(files) = &game.exefs {
        let dir = Path::new("exefs");
        w.create_dir(dir)?;
        for f in files {
            w.copy(&f.data, 0, f.data.len(), &dir.join(&f.name))?;
        }
    }
    if let Some(r) = &game.romfs {
        r.extract(romfs, w)?;
    }
    for (id, r) in dlcs {
        match merge_dlc {
            true => r.extract(romfs, w)?,
            false => r.extract(&Path::new("dlc").join(format!("{id:016x}")).join("romfs"), w)?,
        }
    }
    Ok(())
}

/// Moves the finished folders to `out`: all of them or none.
fn publish(partial: &Path, out: &Path) -> io::Result<()> {
    let done: Vec<_> = OUTPUTS.into_iter().filter(|sub| partial.join(sub).exists()).collect();
    for sub in &done {
        let to = out.join(sub);
        if to.exists() {
            return bad(t!("{} já existe; foi criado durante a extração", "{} already exists; it was created during the extraction", to.display()));
        }
    }
    for (i, sub) in done.iter().enumerate() {
        let to = out.join(sub);
        if let Err(mut e) = in_file(&to.display().to_string(), fs::rename(partial.join(sub), &to)) {
            for moved in &done[..i] {
                if let Err(undo) = fs::rename(out.join(moved), partial.join(moved)) {
                    e = io::Error::new(e.kind(), t!("{e}; sobrou {} ({undo})", "{e}; left behind: {} ({undo})", out.join(moved).display()));
                }
            }
            return Err(e);
        }
    }
    // The result is already complete, so failing here would only mislead. If decompressed files are
    // left, the next run deletes them.
    let _ = fs::remove_dir_all(partial);
    Ok(())
}

/// Writes files under `root`, counting them and reporting progress. Paths are relative to `root`.
pub(crate) struct Writer<'a> {
    root: PathBuf,
    /// Two chunks, so that one can be written while the next is read.
    bufs: [Vec<u8>; 2],
    total: u64,
    progress: &'a mut dyn FnMut(u64, u64) -> bool,
    stats: Stats,
}

impl Writer<'_> {
    pub fn create_dir(&self, dir: &Path) -> io::Result<()> {
        in_file(&dir.display().to_string(), timed(&CREATE, || fs::create_dir_all(self.root.join(dir))))
    }

    pub fn copy<S: Storage>(&mut self, src: &S, start: u64, len: u64, path: &Path) -> io::Result<()> {
        let file = self.root.join(path);
        let name = path.display().to_string();
        // One call that also tells if the file was already there; a stat first would be one more
        // round trip per file on storage that goes through a daemon.
        let created = match timed(&CREATE, || OpenOptions::new().write(true).create_new(true).open(&file)) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                self.stats.overwritten.push(path.into());
                File::create(&file)
            }
            created => created,
        };
        let mut out = in_file(&name, created)?;
        let Self { bufs, stats, progress, total, .. } = self;
        let step = &mut |n: u64| {
            stats.bytes += n;
            report(progress, stats.bytes, *total)
        };
        match pump(src, start, len, &mut out, bufs, step) {
            Err(e) if is_cancelled(&e) => return Err(e),
            copied => in_file(&name, copied)?,
        }
        in_file(&name, timed(&CREATE, || close(out)))?;
        self.stats.files += 1;
        Ok(())
    }

    fn report(&mut self) -> io::Result<()> {
        report(self.progress, self.stats.bytes, self.total)
    }
}

fn report(progress: &mut dyn FnMut(u64, u64) -> bool, done: u64, total: u64) -> io::Result<()> {
    match progress(done, total) {
        true => Ok(()),
        false => Err(cancelled()),
    }
}

/// Dropping a `File` hides errors, and a full disk may only show up when a file is closed.
#[cfg(unix)]
fn close(file: File) -> io::Result<()> {
    use std::os::fd::IntoRawFd;
    // SAFETY: `into_raw_fd` gave up ownership, so this is the only close.
    match unsafe { libc::close(file.into_raw_fd()) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(not(unix))]
fn close(_file: File) -> io::Result<()> {
    Ok(())
}

fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, t!("cancelado", "cancelled"))
}

/// `fs::remove_dir_all` that calls `check` before each entry.
fn remove_tree(dir: &Path, check: &mut dyn FnMut() -> io::Result<()>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        check()?;
        let entry = entry?;
        match entry.file_type()?.is_dir() {
            true => remove_tree(&entry.path(), check)?,
            false => fs::remove_file(entry.path())?,
        }
    }
    fs::remove_dir(dir)
}

/// Prefixes an error with the input file it came from.
fn in_file<T>(name: &str, r: io::Result<T>) -> io::Result<T> {
    r.map_err(|e| io::Error::new(e.kind(), format!("{name}: {e}")))
}

/// Every NCA in an NSP/XCI; title keys from its tickets are added to `keys`.
pub(crate) fn open_ncas(input: &Input, keys: &mut Keys) -> io::Result<Vec<Nca>> {
    let mut open = || {
        let entries = container::open(&input.file)?;
        for t in entries.iter().filter(|e| e.name.ends_with(".tik")) {
            if let Some((rid, key)) = common_ticket(&t.data)? {
                keys.add_title_key(rid, key);
            }
        }
        let mut ncas = Vec::new();
        for e in entries {
            let raw = match e.name.get(e.name.len().saturating_sub(4)..) {
                Some(".nca") => Raw::File(e.data),
                Some(".ncz") => Raw::Ncz(Ncz::open(e.data)?),
                _ => continue,
            };
            let mut nca = Nca::open(raw, keys)?;
            nca.hash = e.name.split('.').next().and_then(|name| hex(name).ok()?.try_into().ok());
            ncas.push(nca);
        }
        Ok(ncas)
    };
    in_file(&input.name, open())
}

/// The base program, and whether an update for it came along.
/// Several base programs = multi-program title; the main one has the lowest id.
fn base_program(ncas: Vec<Nca>) -> io::Result<(Nca, bool)> {
    let (patches, bases): (Vec<_>, Vec<_>) =
        ncas.into_iter().filter(|n| n.content_type == PROGRAM).partition(Nca::is_patch);
    let ids: Vec<u64> = bases.iter().map(|n| n.program_id).collect();
    // An update that only brings code looks like a second base, but has no RomFS.
    let Some(base) = bases.into_iter().min_by_key(|n| (n.program_id, !n.lists_section(FS_ROMFS))) else {
        return bad(t!("nenhum programa base encontrado (é um update ou uma DLC?)", "no base program found (is it an update or a DLC?)"));
    };
    let id = base.program_id;
    let has_update = patches.iter().any(|n| n.program_id == id) || ids.iter().filter(|&&i| i == id).count() > 1;
    Ok((base, has_update))
}

/// What to write for the game itself.
#[derive(Default)]
struct Game {
    exefs: Option<Vec<Entry<View>>>,
    romfs: Option<RomFs<View>>,
}

fn open_exefs(nca: &Nca) -> io::Result<Option<Vec<Entry<View>>>> {
    let Some(s) = nca.section(FS_PFS0)? else {
        return Ok(None);
    };
    let files = read_pfs0(&s)?;
    for f in &files {
        safe_name(&f.name)?;
    }
    Ok(Some(files))
}

pub(crate) fn open_romfs(nca: &Nca) -> io::Result<Option<RomFs<View>>> {
    nca.section(FS_ROMFS)?.map(RomFs::open).transpose()
}

fn update_program(ncas: Vec<Nca>, id: u64) -> io::Result<Nca> {
    let programs = ncas.into_iter().filter(|n| n.content_type == PROGRAM && n.program_id == id);
    match programs.max_by_key(|n| (n.is_patch(), !n.lists_section(FS_ROMFS))) {
        Some(update) => Ok(update),
        None => bad(t!("update é de outro jogo (esperado {id:016x})", "the update is for another game (expected {id:016x})")),
    }
}

fn open_update(update: &Nca, base: &Nca, parts: &Parts) -> io::Result<Game> {
    let mut game = Game::default();
    if parts.romfs {
        game.romfs = match update.patched_romfs(base)? {
            Some(patched) => Some(RomFs::open(patched)?),
            None => open_romfs(update)?,
        };
    }
    // An update patches the base's RomFS; a full one means the base was passed again.
    if !update.is_patch() && update.lists_section(FS_ROMFS) && base.lists_section(FS_ROMFS) {
        return bad(t!("não é um update (parece a ROM base)", "not an update (it looks like the base ROM)"));
    }
    if parts.exefs {
        game.exefs = open_exefs(update)?;
    }
    Ok(game)
}

struct Dlc {
    nca: Nca,
    version: u32,
}

/// The DLCs of this game; a file may hold several games.
fn dlc_ncas(ncas: Vec<Nca>, base_id: u64) -> io::Result<Vec<Dlc>> {
    let metas = metas(&ncas);
    let (mut out, mut other) = (Vec::new(), None);
    for nca in ncas.into_iter().filter(|n| n.content_type == PUBLIC_DATA) {
        // DLC ids are the game's id + 0x1000 + DLC number.
        if nca.program_id.wrapping_sub(0x1000) & !0xFFF != base_id & !0xFFF {
            other = Some(nca.program_id);
        } else if nca.lists_section(FS_ROMFS) {
            out.push(Dlc { version: version(&metas, nca.program_id), nca });
        }
    }
    match other {
        _ if !out.is_empty() => Ok(out),
        Some(id) => bad(t!("DLC {id:016x} é de outro jogo", "DLC {id:016x} is for another game")),
        None => bad(t!("nenhuma DLC encontrada", "no DLC found")),
    }
}

/// Leaves out a DLC when another file has a newer version of it.
fn newest(mut dlcs: Vec<(&str, Dlc)>) -> Vec<(&str, Dlc)> {
    let versions: Vec<_> = dlcs.iter().map(|(_, d)| (d.nca.program_id, d.version)).collect();
    dlcs.retain(|(_, d)| !versions.iter().any(|v| v.0 == d.nca.program_id && v.1 > d.version));
    dlcs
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
pub(crate) mod tests {
    use super::*;
    use crate::{bktr, compressed, romfs};
    use crate::crypto::{ctr_apply, ecb_enc, xts_enc};
    use crate::pfs::tests::{build as build_pfs, temp};

    const HK: [u8; 32] = [0x11; 32];
    const KAK: [u8; 16] = [0x22; 16];
    const CK: [u8; 16] = [0x33; 16];

    fn hexs(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    fn prod_keys() -> String {
        format!("header_key = {}\nkey_area_key_application_00 = {}\n", hexs(&HK), hexs(&KAK))
    }

    pub fn keys() -> Keys {
        Keys::parse(&prod_keys(), None).unwrap()
    }

    fn pad(v: &[u8]) -> Vec<u8> {
        let mut v = v.to_vec();
        v.resize(v.len().div_ceil(0x200) * 0x200, 0);
        v
    }

    pub const BASE_ID: u64 = 0x0100_0000_0000_1000;

    /// Plaintext section plus how to encrypt it: `ctrs` = (start, upper counter half) runs.
    /// The last run's counter is also the one stored in the FS header.
    pub struct Sec {
        fs: u8,
        enc: u8,
        off: u64,
        len: u64,
        body: Vec<u8>,
        ctrs: Vec<(usize, u64)>,
        extra: Vec<(usize, Vec<u8>)>,
        /// Left out of the file, as in a sparse base; multiples of 0x10.
        hole: Option<(usize, usize)>,
    }

    pub fn exefs_sec(main: &[u8]) -> Sec {
        pfs_sec(&[("main", main), ("main.npdm", b"NPDM")])
    }

    pub fn pfs_sec(files: &[(&str, &[u8])]) -> Sec {
        let body = build_pfs(b"PFS0", 0x18, files);
        Sec { fs: FS_PFS0, enc: 3, off: 0, len: body.len() as u64, body, ctrs: vec![(0, 0x1122)], extra: vec![], hole: None }
    }

    /// RomFS data sits 0x200 into the section, after the (fake) hash levels.
    pub fn romfs_sec(romfs: &[u8]) -> Sec {
        let body = [&[0xEE; 0x200], romfs].concat();
        Sec { fs: FS_ROMFS, enc: 3, off: 0x200, len: romfs.len() as u64, body, ctrs: vec![(0, 0x55)], extra: vec![], hole: None }
    }

    pub fn build_nca(content: u8, id: u64, secs: Vec<Sec>) -> Vec<u8> {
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
            let mut put = |at: usize, v: &[u8]| h[at..at + v.len()].copy_from_slice(v);
            put(0x240 + i * 0x10, &((start / 0x200) as u32).to_le_bytes());
            put(0x244 + i * 0x10, &(((start + body.len()) / 0x200) as u32).to_le_bytes());
            let f = 0x400 + i * 0x200;
            if let Some((from, to)) = s.hole {
                let entry = |virt: usize, phys: usize, hole: u32| {
                    [&(virt as u64).to_le_bytes()[..], &(phys as u64).to_le_bytes(), &hole.to_le_bytes()].concat()
                };
                let entries = vec![entry(0, 0, 0), entry(from, 0, 1), entry(to, from, 0)];
                let mut table = bktr::tests::table(&[(0, entries)], body.len() as u64);
                body.drain(from..to);
                let ctr = s.ctrs.last().unwrap().1 >> 32 << 32 | 3 << 16;
                ctr_apply(&CK, ctr, (start + body.len()) as u64, &mut table);
                put(f + 0x148, &(body.len() as u64).to_le_bytes());
                put(f + 0x150, &(table.len() as u64).to_le_bytes());
                put(f + 0x158, b"BKTR\x01\0\0\0\x03");
                put(f + 0x168, &(start as u64).to_le_bytes());
                put(f + 0x170, &[3, 0]);
                body.extend(table);
                body = pad(&body);
            }
            data.extend(body);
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
    pub fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("unrom-extract-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    pub fn nsp(dir: &Path, name: &str, ncas: &[Vec<u8>]) -> Input {
        let kind = |n: &[u8]| if n.get(0x4000..0x4008) == Some(b"NCZSECTN") { "ncz" } else { "nca" };
        let names: Vec<_> = ncas.iter().enumerate().map(|(i, n)| format!("{i}.{}", kind(n))).collect();
        let files: Vec<_> = names.iter().map(String::as_str).zip(ncas.iter().map(Vec::as_slice)).collect();
        let path = dir.join(name);
        fs::write(&path, build_pfs(b"PFS0", 0x18, &files)).unwrap();
        Input::open(&path).unwrap()
    }

    pub fn base_nca(romfs: &[u8]) -> Vec<u8> {
        build_nca(PROGRAM, BASE_ID, vec![exefs_sec(b"MAINCODE"), romfs_sec(romfs)])
    }

    /// `nca` as nsz would store it. Update sections keep their encryption, which nsz also allows.
    pub fn ncz(nca: &[u8], block: Option<u8>) -> Vec<u8> {
        let mut h = nca[..0xC00].to_vec();
        crate::crypto::xts_dec(&HK, &mut h, 0);
        let sections: Vec<_> = (0..4)
            .map(|i| (u32le(&h, 0x240 + i * 0x10) as u64 * 0x200, u32le(&h, 0x244 + i * 0x10) as u64 * 0x200, &h[0x400 + i * 0x200..]))
            .filter(|s| s.1 > s.0)
            .map(|(from, to, f)| (from, to - from, (f[4] == 3).then(|| crate::io::u64le(f, 0x140))))
            .collect();
        crate::ncz::tests::pack(nca, &CK, &sections, block)
    }

    /// `base_nca`, but big enough for nsz to compress it.
    pub fn big_base() -> Vec<u8> {
        build_nca(PROGRAM, BASE_ID, vec![exefs_sec(&[9; 0x9000]), romfs_sec(&base_romfs())])
    }

    pub fn base_romfs() -> Vec<u8> {
        romfs::tests::build("a.bin", "sub")
    }

    fn job(dir: &Path, base: &[u8]) -> Job {
        Job { rom: nsp(dir, "base.nsp", &[base.to_vec()]), update: None, dlcs: vec![], out: dir.join("out"), merge_dlc: false, parts: Parts::default(), verify: false, free_space: None }
    }

    fn find(hay: &[u8], needle: &[u8]) -> usize {
        hay.windows(needle.len()).position(|w| w == needle).unwrap()
    }

    /// Update whose RomFS is the base's with a.bin changed from AAAA to BBBB.
    pub fn update_nca(id: u64) -> Vec<u8> {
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
            hole: None,
        };
        build_nca(PROGRAM, id, vec![exefs_sec(b"NEWCODE!"), romfs])
    }

    /// DLC with `file` plus a sub/b.txt that clashes with the base's.
    pub fn dlc_nca(id: u64, file: &str) -> Vec<u8> {
        let mut romfs = romfs::tests::build(file, "sub");
        let at = find(&romfs, b"hello world");
        romfs[at..at + 11].copy_from_slice(b"HELLO WORLD");
        build_nca(PUBLIC_DATA, id, vec![romfs_sec(&romfs)])
    }

    fn read(dir: &Path, path: &str) -> Vec<u8> {
        fs::read(dir.join("out").join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    fn error(job: &Job) -> String {
        extract(job, &mut keys(), &mut |_, _| true).expect_err("job accepted").to_string()
    }

    /// The base without the 16 bytes that hold a.bin, which is what `update_nca` replaces.
    fn sparse_base(hole: (usize, usize)) -> Vec<u8> {
        let mut romfs = romfs_sec(&base_romfs());
        // A secure value, so that the table's counter differs from the data's in both halves.
        romfs.ctrs = vec![(0, 0xAB_0000_0055)];
        romfs.hole = Some(hole);
        build_nca(PROGRAM, BASE_ID, vec![exefs_sec(b"MAINCODE"), romfs])
    }

    fn a_bin() -> (usize, usize) {
        let at = 0x200 + find(&base_romfs(), b"AAAA");
        (at, at + 0x10)
    }

    /// `update_nca`, but bringing all 16 bytes of a.bin's block: a sparse base has none of them.
    fn update_for_sparse() -> Vec<u8> {
        let len = base_romfs().len() as u64;
        let at = a_bin().0 as u64;
        let relocs = [(0, 0, 0), (at, 0, 1), (at + 16, at + 16, 0)];
        let img = bktr::tests::image(b"BBBB............", &[&relocs], &[&[(0, 7)]], 0x200 + len);
        let extra = vec![(0x100, img.info)];
        let romfs = Sec { fs: FS_ROMFS, enc: 4, off: 0x200, len, body: img.body, ctrs: img.ctrs, extra, hole: None };
        build_nca(PROGRAM, BASE_ID, vec![exefs_sec(b"NEWCODE!"), romfs])
    }

    #[test]
    fn sparse_base_is_completed_by_the_update() {
        let d = dir("sparse");
        let update = Some(nsp(&d, "up.nsp", &[update_for_sparse()]));
        extract(&Job { update, ..job(&d, &sparse_base(a_bin())) }, &mut keys(), &mut |_, _| true).unwrap();
        assert_eq!(read(&d, "romfs/a.bin"), b"BBBB");
        assert_eq!(read(&d, "romfs/sub/b.txt"), b"hello world");
    }

    #[test]
    fn sparse_base_alone_asks_for_the_update() {
        let d = dir("sparse-alone");
        let e = error(&job(&d, &sparse_base(a_bin())));
        assert!(e.contains("base.nsp") && e.contains("é preciso um update"), "{e}");
        assert!(!d.join("out").exists());
    }

    #[test]
    fn hole_that_the_update_does_not_fill_is_error() {
        let d = dir("sparse-hole");
        let b_txt = 0x200 + find(&base_romfs(), b"hello world");
        let update = Some(nsp(&d, "up.nsp", &[update_for_sparse()]));
        let e = error(&Job { update, ..job(&d, &sparse_base((b_txt, b_txt + 0x10))) });
        assert!(e.contains("b.txt") && e.contains("ROM base"), "{e}");
        assert!(!d.join("out").exists());
    }

    /// A RomFS section whose data level is compressed.
    fn compressed_sec(romfs: &[u8]) -> Sec {
        let (body, info) = compressed::tests::pack(romfs, 0x40);
        let mut sec = romfs_sec(&body);
        sec.extra.push((0x178, info));
        sec
    }

    #[test]
    fn compressed_romfs_is_extracted() {
        let d = dir("compressed");
        let sizes = [5000, 3, 0, 70_000];
        let nca = build_nca(PROGRAM, BASE_ID, vec![exefs_sec(b"MAINCODE"), compressed_sec(&romfs::tests::build_flat(&sizes))]);
        extract(&job(&d, &nca), &mut keys(), &mut |_, _| true).unwrap();
        for (i, &size) in sizes.iter().enumerate() {
            assert_eq!(read(&d, &format!("romfs/f{i:05}.bin")), vec![i as u8; size]);
        }
    }

    #[test]
    fn compressed_update_is_applied_over_a_compressed_base() {
        let d = dir("compressed-update");
        let base = build_nca(PROGRAM, BASE_ID, vec![exefs_sec(b"MAINCODE"), compressed_sec(&base_romfs())]);
        let mut new = base_romfs();
        let at = find(&new, b"AAAA");
        new[at..at + 4].copy_from_slice(b"CCCC");
        let sec = compressed_sec(&new);
        let body = pad(&sec.body);
        let total = body.len() as u64;
        // The first 0x100 bytes come from the base and the rest from the update.
        let img = bktr::tests::image(&body[0x100..], &[&[(0, 0, 0), (0x100, 0, 1)]], &[&[(0, 7)]], total);
        let extra = [sec.extra, vec![(0x100, img.info)]].concat();
        let sec = Sec { enc: 4, body: img.body, ctrs: img.ctrs, extra, ..sec };
        let update = Some(nsp(&d, "up.nsp", &[build_nca(PROGRAM, BASE_ID, vec![sec])]));
        extract(&Job { update, ..job(&d, &base) }, &mut keys(), &mut |_, _| true).unwrap();
        assert_eq!(read(&d, "romfs/a.bin"), b"CCCC");
        assert_eq!(read(&d, "romfs/sub/b.txt"), b"hello world");
        assert_eq!(read(&d, "exefs/main"), b"MAINCODE");
    }

    #[test]
    fn extracts_exefs_and_romfs() {
        let d = dir("base");
        let st = extract(&job(&d, &base_nca(&base_romfs())), &mut keys(), &mut |_, _| true).unwrap();
        assert_eq!(st, Stats { files: 4, bytes: 8 + 4 + 4 + 11, times: st.times, ..Stats::default() });
        assert!(st.times.write > std::time::Duration::ZERO);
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
        extract(&Job { update, ..job(&d, &base_nca(&base_romfs())) }, &mut keys(), &mut |_, _| true).unwrap();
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
        extract(&Job { update, ..job(&d, &base_nca(&base_romfs())) }, &mut keys(), &mut |_, _| true).unwrap();
        assert_eq!(read(&d, "exefs/main"), b"NEWCODE!");
        assert_eq!(read(&d, "romfs/a.bin"), b"AAAA");
    }

    #[test]
    fn base_skips_patch_nca() {
        let d = dir("both");
        let both = nsp(&d, "both.nsp", &[update_nca(BASE_ID), base_nca(&base_romfs())]);
        extract(&Job { rom: both, ..job(&d, b"") }, &mut keys(), &mut |_, _| true).unwrap();
        assert_eq!(read(&d, "romfs/a.bin"), b"AAAA");
        assert_eq!(read(&d, "exefs/main"), b"MAINCODE");
    }

    #[test]
    fn dlc_goes_to_own_folder() {
        let d = dir("dlc");
        let pack = [dlc_nca(BASE_ID + 0x1001, "one.bin"), dlc_nca(BASE_ID + 0x1002, "two.bin")];
        let dlcs = vec![nsp(&d, "dlc.nsp", &pack)];
        let st = extract(&Job { dlcs, ..job(&d, &base_nca(&base_romfs())) }, &mut keys(), &mut |_, _| true).unwrap();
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
        let st = extract(&job, &mut keys(), &mut |_, _| true).unwrap();
        assert_eq!(read(&d, "romfs/a.bin"), b"AAAA");
        assert_eq!(read(&d, "romfs/one.bin"), b"AAAA");
        assert_eq!(read(&d, "romfs/sub/b.txt"), b"HELLO WORLD");
        assert_eq!(st.overwritten, [Path::new("romfs").join("sub").join("b.txt")]);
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
        packed.extra.push((0x180, vec![1])); // says it is compressed, but there is no table
        let nca = build_nca(PROGRAM, BASE_ID, vec![exefs_sec(b"NEWCODE!"), packed]);
        let update = Some(nsp(&d, "up.nsp", &[nca]));
        let e = error(&Job { update, ..job(&d, &base_nca(&base_romfs())) });
        assert!(e.contains("up.nsp") && e.contains("BKTR"), "{e}");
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
            extract(&job, &mut keys(), &mut |_, _| true).unwrap().bundled_update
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

    /// Base, update and DLC, all compressed.
    fn ncz_job(d: &Path, block: Option<u8>) -> Job {
        let dlc = build_nca(PUBLIC_DATA, BASE_ID + 0x1001, vec![romfs_sec(&romfs::tests::build_flat(&[0x9000, 5]))]);
        Job {
            rom: nsp(d, "base.nsz", &[ncz(&big_base(), block)]),
            update: Some(nsp(d, "up.nsz", &[ncz(&update_nca(BASE_ID), block)])),
            dlcs: vec![nsp(d, "dlc.nsz", &[ncz(&dlc, block)])],
            ..job_with_mine(d, &base_romfs())
        }
    }

    #[test]
    fn compressed_files_give_the_same_result() {
        for (tag, block) in [("ncz-blocks", Some(14)), ("ncz-solid", None)] {
            let d = dir(tag);
            let mut calls = Vec::new();
            let st = extract(&ncz_job(&d, block), &mut keys(), &mut |done, total| {
                calls.push((done, total));
                true
            });
            assert_eq!(st.unwrap().files, 6);
            assert_eq!(read(&d, "exefs/main"), b"NEWCODE!");
            assert_eq!(read(&d, "romfs/a.bin"), b"BBBB");
            assert_eq!(read(&d, "romfs/sub/b.txt"), b"hello world");
            assert_eq!(read(&d, "dlc/0100000000002001/romfs/f00000.bin"), [0; 0x9000]);
            assert_eq!(read(&d, "dlc/0100000000002001/romfs/f00001.bin"), [1; 5]);
            assert_eq!(names_in_out(&d), ["dlc", "exefs", "mine.txt", "romfs"]);
            let &(done, total) = calls.last().unwrap();
            assert!(done == total && calls.is_sorted_by_key(|c| c.0) && calls.iter().all(|c| c.0 <= c.1), "{calls:?}");
        }
    }

    #[test]
    fn progress_does_not_fall_back_when_only_the_dlc_is_solid() {
        let d = dir("ncz-mixed");
        let solid = ncz_job(&d, None);
        let rom = nsp(&d, "blocks.nsz", &[ncz(&big_base(), Some(14))]);
        let mut last = 0.0;
        let job = Job { rom, update: None, ..solid };
        extract(&job, &mut keys(), &mut |done, total| {
            let now = done as f64 / total as f64;
            assert!(now > last - 0.05, "{last} -> {now}");
            last = now;
            true
        })
        .unwrap();
    }

    #[test]
    fn solid_run_that_stops_leaves_nothing() {
        let d = dir("solid-stop");
        let first = big_base().len() as u64;
        let mut end = 0;
        extract(&ncz_job(&d, None), &mut keys(), &mut |done, _| {
            end = done;
            true
        })
        .unwrap();
        ["dlc", "exefs", "romfs"].iter().for_each(|sub| fs::remove_dir_all(d.join("out").join(sub)).unwrap());
        // Before anything, while decompressing the second file, and while extracting.
        for limit in [0, first + 1, end - 1] {
            let e = extract(&ncz_job(&d, None), &mut keys(), &mut |done, _| done < limit).unwrap_err();
            assert!(is_cancelled(&e), "{limit}: {e}");
            assert_eq!(names_in_out(&d), ["mine.txt"], "{limit}");
        }
        let job = ncz_job(&d, None);
        let mut bytes = fs::read(d.join("up.nsz")).unwrap();
        bytes.truncate(bytes.len() - 40);
        let len = bytes.len() as u64 - 0x2E; // what is left after the PFS0 header
        bytes[0x18..0x20].copy_from_slice(&len.to_le_bytes());
        fs::write(d.join("cut.nsz"), bytes).unwrap();
        let e = error(&Job { update: Some(Input::open(&d.join("cut.nsz")).unwrap()), ..job });
        assert!(e.contains("cut.nsz") && e.contains("corrompidos"), "{e}");
        assert_eq!(names_in_out(&d), ["mine.txt"]);
    }

    #[test]
    fn solid_needs_space_before_anything_is_written() {
        let d = dir("solid-space");
        let e = error(&Job { free_space: Some(|_| Ok(Space { free: 0x9000, block: 1 })), ..ncz_job(&d, None) });
        assert!(e.contains("sem espaço"), "{e}");
        assert_eq!(names_in_out(&d), ["mine.txt"]);
    }

    fn parts(exefs: bool, romfs: bool, folders: &[&str]) -> Parts {
        Parts { exefs, romfs, folders: folders.iter().map(|f| f.to_string()).collect() }
    }

    /// Base with a.bin and sub/b.txt, update, and a DLC with one.bin and sub/b.txt.
    fn full_job(d: &Path, parts: Parts) -> Job {
        Job {
            update: Some(nsp(d, "up.nsp", &[update_nca(BASE_ID)])),
            dlcs: vec![nsp(d, "dlc.nsp", &[dlc_nca(BASE_ID + 0x1001, "one.bin")])],
            parts,
            ..job(d, &base_nca(&base_romfs()))
        }
    }

    #[test]
    fn only_the_chosen_parts_are_extracted() {
        let cases: [(&str, Parts, &[&str]); 5] = [
            ("parts-exefs", parts(true, false, &[]), &["exefs/main", "exefs/main.npdm"]),
            ("parts-romfs", parts(false, true, &[]), &["dlc/0100000000002001/romfs/one.bin", "dlc/0100000000002001/romfs/sub/b.txt", "romfs/a.bin", "romfs/sub/b.txt"]),
            ("parts-folder", parts(false, true, &["sub"]), &["dlc/0100000000002001/romfs/sub/b.txt", "romfs/sub/b.txt"]),
            ("parts-root", parts(false, true, &["."]), &["dlc/0100000000002001/romfs/one.bin", "romfs/a.bin"]),
            ("parts-both", parts(true, true, &["nada"]), &["exefs/main", "exefs/main.npdm"]),
        ];
        for (tag, parts, want) in cases {
            let d = dir(tag);
            let job = full_job(&d, parts);
            let mut total = 0;
            let st = extract(&job, &mut keys(), &mut |_, t| {
                total = t;
                true
            })
            .unwrap();
            let mut files = Vec::new();
            let mut left = vec![job.out.clone()];
            while let Some(dir) = left.pop() {
                for e in fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
                    if e.is_dir() { left.push(e) } else { files.push(e.strip_prefix(&job.out).unwrap().to_str().unwrap().replace('\\', "/")) }
                }
            }
            files.sort();
            assert_eq!(files, want, "{tag}");
            assert_eq!((st.files, st.bytes), (want.len() as u64, total), "{tag}");
        }
    }

    #[test]
    fn exefs_alone_does_not_touch_what_only_brings_romfs() {
        let d = dir("exefs-alone");
        let (base, dlc) = (big_base(), dlc_nca(BASE_ID + 0x1001, "one.bin"));
        // The DLC's hash is wrong, and it is never looked at.
        let job = Job {
            dlcs: vec![hashed(&d, "dlc.nsp", &dlc, None, false)],
            verify: true,
            parts: parts(true, false, &[]),
            ..job(&d, &[])
        };
        let job = Job { rom: hashed(&d, "base.nsp", &base, None, true), ..job };
        assert_eq!(extract(&job, &mut keys(), &mut |_, _| true).unwrap().files, 2);
        fs::remove_dir_all(&job.out).unwrap();

        // Neither is the update's RomFS.
        let mut sec = romfs_sec(&base_romfs());
        (sec.enc, sec.extra) = (4, vec![(0x100, vec![0xFF; 0x40])]);
        let update = build_nca(PROGRAM, BASE_ID, vec![exefs_sec(b"NEWCODE!"), sec]);
        let job = Job { update: Some(nsp(&d, "up.nsp", &[update])), dlcs: vec![], verify: false, ..job };
        extract(&job, &mut keys(), &mut |_, _| true).unwrap();
        assert_eq!(read(&d, "exefs/main"), b"NEWCODE!");
        fs::remove_dir_all(&job.out).unwrap();

        let twice = Job { update: Some(nsp(&d, "up.nsp", &[big_base()])), ..job };
        assert!(error(&twice).contains("não é um update"));
    }

    #[test]
    fn failing_does_not_leave_an_empty_output_folder() {
        let d = dir("empty-out");
        let full = Job { free_space: Some(|_| Ok(Space { free: 1, block: 1 })), ..job(&d, &base_nca(&base_romfs())) };
        assert!(error(&full).contains("sem espaço"));
        assert!(!full.out.exists());
        assert!(is_cancelled(&extract(&job(&d, &base_nca(&base_romfs())), &mut keys(), &mut |done, _| done < 12).unwrap_err()));
        assert!(!full.out.exists());
    }

    #[test]
    fn nothing_chosen_is_error() {
        let d = dir("parts-none");
        for p in [parts(false, false, &[]), parts(false, true, &["nada"])] {
            assert!(error(&full_job(&d, p)).contains("nada para extrair"));
        }
        assert!(!d.join("out").exists());
    }

    #[test]
    fn folders_of_game_and_dlcs_are_listed_together() {
        let d = dir("folders");
        let list = folders(&full_job(&d, Parts::default()), &mut keys()).unwrap();
        assert_eq!(list, BTreeMap::from([(".".into(), 8), ("sub".into(), 22)]));
        assert!(folders(&ncz_job(&d, None), &mut keys()).unwrap_err().to_string().contains("solid"));
    }

    /// An NSP whose NCA is named after its hash, or after another one.
    fn hashed(d: &Path, name: &str, nca: &[u8], stored: Option<Vec<u8>>, right: bool) -> Input {
        let mut hash = hexs(&Sha256::digest(nca)[..16]);
        if !right {
            hash.replace_range(..2, if hash.starts_with("00") { "11" } else { "00" });
        }
        let file = format!("{hash}.{}", if stored.is_some() { "ncz" } else { "nca" });
        fs::write(d.join(name), build_pfs(b"PFS0", 0x18, &[(&file, stored.as_deref().unwrap_or(nca))])).unwrap();
        Input::open(&d.join(name)).unwrap()
    }

    #[test]
    fn verify_accepts_good_files_and_names_the_bad_one() {
        let d = dir("verify");
        let (base, update) = (big_base(), update_nca(BASE_ID));
        let job = |update_is_right| Job {
            rom: hashed(&d, "base.nsz", &base, Some(ncz(&base, None)), true),
            update: Some(hashed(&d, "up.nsp", &update, None, update_is_right)),
            verify: true,
            ..job_with_mine(&d, &base_romfs())
        };
        let e = error(&job(false));
        assert!(e.contains("up.nsp") && e.contains("não bate"), "{e}");
        assert_eq!(names_in_out(&d), ["mine.txt"]);
        let mut last = (0, 0);
        extract(&job(true), &mut keys(), &mut |done, total| {
            assert!(done >= last.0 && done <= total, "{last:?} -> {done}/{total}");
            last = (done, total);
            true
        })
        .unwrap();
        assert_eq!(last.0, last.1);
        assert_eq!(read(&d, "romfs/a.bin"), b"BBBB");
    }

    #[test]
    fn verify_can_be_cancelled_and_needs_a_hash() {
        let d = dir("verify-stop");
        let base = big_base();
        let hashed = Job { rom: hashed(&d, "hashed.nsp", &base, None, true), verify: true, ..job_with_mine(&d, &base_romfs()) };
        assert!(is_cancelled(&extract(&hashed, &mut keys(), &mut |done, _| done == 0).unwrap_err()));
        assert!(error(&Job { verify: true, ..job(&d, &base) }).contains("não traz o hash"));
        assert_eq!(names_in_out(&d), ["mine.txt"]);
    }

    fn names_in_out(d: &Path) -> Vec<String> {
        let mut names: Vec<_> =
            fs::read_dir(d.join("out")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    /// A job whose output folder already holds a file of the user's.
    fn job_with_mine(d: &Path, romfs: &[u8]) -> Job {
        fs::create_dir_all(d.join("out")).unwrap();
        fs::write(d.join("out/mine.txt"), "keep").unwrap();
        job(d, &base_nca(romfs))
    }

    #[test]
    fn progress_is_monotonic_and_reaches_total() {
        let d = dir("progress");
        let mut calls = Vec::new();
        let st = extract(&job(&d, &base_nca(&base_romfs())), &mut keys(), &mut |done, total| {
            calls.push((done, total));
            true
        });
        assert_eq!(st.unwrap().bytes, 27);
        assert_eq!((calls[0], *calls.last().unwrap()), ((0, 27), (27, 27)));
        assert!(calls.is_sorted() && calls.iter().all(|c| c.1 == 27), "{calls:?}");
    }

    #[test]
    fn cancel_before_first_write() {
        let d = dir("cancel-first");
        let e = extract(&job_with_mine(&d, &base_romfs()), &mut keys(), &mut |_, _| false).unwrap_err();
        assert!(is_cancelled(&e));
        assert_eq!(names_in_out(&d), ["mine.txt"]);
    }

    #[test]
    fn cancel_midway_leaves_nothing() {
        let d = dir("cancel-mid");
        let e = extract(&job_with_mine(&d, &base_romfs()), &mut keys(), &mut |done, _| done < 12).unwrap_err();
        assert!(is_cancelled(&e));
        assert_eq!(names_in_out(&d), ["mine.txt"]);
    }

    #[test]
    fn write_error_leaves_nothing() {
        let d = dir("write-error");
        let job = job_with_mine(&d, &romfs::tests::build("same", "same"));
        let e = extract(&job, &mut keys(), &mut |_, _| true).unwrap_err();
        assert!(!is_cancelled(&e) && e.to_string().contains("same"), "{e}");
        assert_eq!(names_in_out(&d), ["mine.txt"]);
    }

    #[test]
    fn files_larger_than_a_chunk_are_copied_whole() {
        let d = dir("big-file");
        let sizes = [BUF * 2 + 12_345, 1, BUF, 0];
        let st = extract(&job(&d, &base_nca(&romfs::tests::build_flat(&sizes))), &mut keys(), &mut |_, _| true).unwrap();
        assert_eq!(st.files, sizes.len() as u64 + 2); // plus the two ExeFS files
        for (i, &size) in sizes.iter().enumerate() {
            let got = read(&d, &format!("romfs/f{i:05}.bin"));
            assert!(got.len() == size && got.iter().all(|&b| b == i as u8), "f{i:05}.bin: {} bytes", got.len());
        }
    }

    #[test]
    fn cancel_inside_a_big_file_leaves_nothing() {
        let d = dir("cancel-big");
        let job = job_with_mine(&d, &romfs::tests::build_flat(&[BUF * 3]));
        let e = extract(&job, &mut keys(), &mut |done, _| done < BUF as u64).unwrap_err();
        assert!(is_cancelled(&e), "{e}");
        assert_eq!(e.to_string(), "cancelado"); // no file name: it is not a failure of that file
        assert_eq!(names_in_out(&d), ["mine.txt"]);
    }

    #[test]
    fn not_enough_space_writes_nothing() {
        let d = dir("space");
        let with = |free_space| Job { free_space: Some(free_space), ..job_with_mine(&d, &base_romfs()) };
        // 27 bytes in 4 files, plus 3 folders.
        let e = error(&with(|_| Ok(Space { free: 29, block: 1 })));
        assert!(e.contains("30") && e.contains("29"), "{e}");
        assert_eq!(names_in_out(&d), ["mine.txt"]);
        assert!(extract(&with(|_| Ok(Space { free: 30, block: 0 })), &mut keys(), &mut |_, _| true).is_ok());
    }

    #[test]
    fn small_files_count_whole_blocks() {
        let d = dir("blocks");
        let with = |free_space| Job { free_space: Some(free_space), ..job_with_mine(&d, &base_romfs()) };
        assert!(error(&with(|_| Ok(Space { free: 111, block: 16 }))).contains("112"));
        assert!(error(&with(|_| Ok(Space { free: u64::MAX - 1, block: u64::MAX / 2 }))).contains("sem espaço"));
        assert!(extract(&with(|_| Ok(Space { free: 112, block: 16 })), &mut keys(), &mut |_, _| true).is_ok());
    }

    #[test]
    fn leftover_partial_is_removed() {
        let d = dir("leftover");
        let job = job_with_mine(&d, &base_romfs());
        fs::create_dir_all(d.join("out").join(PARTIAL).join("romfs")).unwrap();
        fs::write(d.join("out").join(PARTIAL).join("romfs/lixo.bin"), "x").unwrap();
        extract(&job, &mut keys(), &mut |_, _| true).unwrap();
        assert_eq!(names_in_out(&d), ["exefs", "mine.txt", "romfs"]);
        assert!(!d.join("out/romfs/lixo.bin").exists());
    }

    #[test]
    fn linked_leftover_is_not_followed() {
        let d = dir("link");
        let photos = d.join("photos");
        fs::create_dir_all(&photos).unwrap();
        fs::write(photos.join("a.jpg"), "keep").unwrap();
        fs::create_dir_all(d.join("out")).unwrap();
        let link = d.join("out").join(PARTIAL);
        #[cfg(unix)]
        std::os::unix::fs::symlink(&photos, &link).unwrap();
        #[cfg(windows)] // a junction needs no privilege, unlike a symlink
        assert!(std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).args([&link, &photos]).output().unwrap().status.success());
        assert!(error(&job(&d, &base_nca(&base_romfs()))).contains(PARTIAL));
        assert_eq!(fs::read(photos.join("a.jpg")).unwrap(), b"keep");
    }

    /// Only Windows lets a test hold a file so that it cannot be deleted.
    #[cfg(windows)]
    #[test]
    fn cancel_that_leaves_files_behind_is_a_failure() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = dir("stuck");
        let job = job(&d, &base_nca(&base_romfs()));
        let mut held = None;
        let e = extract(&job, &mut keys(), &mut |done, _| {
            if done > 0 && held.is_none() {
                let file = job.out.join(PARTIAL).join("held");
                held = Some(fs::OpenOptions::new().write(true).create_new(true).share_mode(0).open(file).unwrap());
            }
            held.is_none()
        })
        .unwrap_err();
        assert!(!is_cancelled(&e) && e.to_string().contains("cancelado; sobrou"), "{e}");
    }

    #[test]
    fn output_errors_name_the_folder() {
        let d = dir("bad-out");
        fs::write(d.join("file"), "").unwrap();
        let job = Job { out: d.join("file").join("sub"), ..job(&d, &base_nca(&base_romfs())) };
        // Not by its path: errors are copied into bug reports.
        assert!(error(&job).starts_with("pasta de saída: "), "{}", error(&job));
    }

    #[test]
    fn removing_a_leftover_can_be_cancelled() {
        let d = dir("leftover-cancel");
        let job = job_with_mine(&d, &base_romfs());
        let old = d.join("out").join(PARTIAL).join("romfs/sub");
        fs::create_dir_all(&old).unwrap();
        (0..10).for_each(|i| fs::write(old.join(i.to_string()), "x").unwrap());
        let mut calls = 0;
        let e = extract(&job, &mut keys(), &mut |_, _| {
            calls += 1;
            calls < 5 // two folders, then files
        });
        assert!(is_cancelled(&e.unwrap_err()));
        let left = fs::read_dir(&old).unwrap().count();
        assert!((1..10).contains(&left), "{left}");
        extract(&job, &mut keys(), &mut |_, _| true).unwrap();
        assert_eq!(names_in_out(&d), ["exefs", "mine.txt", "romfs"]);
    }

    #[test]
    fn output_created_meanwhile_is_untouched() {
        let d = dir("meanwhile");
        let theirs = d.join("out/romfs/theirs.txt");
        let e = extract(&job(&d, &base_nca(&base_romfs())), &mut keys(), &mut |_, _| {
            fs::create_dir_all(theirs.parent().unwrap()).unwrap();
            fs::write(&theirs, "keep").unwrap();
            true
        });
        assert!(e.unwrap_err().to_string().contains("já existe"));
        assert_eq!(names_in_out(&d), ["romfs"]);
        assert_eq!(fs::read_dir(d.join("out/romfs")).unwrap().count(), 1);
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
        let err = Nca::open(Raw::File(temp(&nca)), &wrong).err().unwrap();
        assert!(err.to_string().contains("header_key"));
    }

    /// Synthetic inputs for the Android tests: `cargo test -p unrom-core fixtures -- --ignored`
    #[test]
    #[ignore = "writes into android/"]
    fn write_android_fixtures() {
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../android/app/src/androidTest/assets");
        fs::create_dir_all(&assets).unwrap();
        nsp(&assets, "base.bin", &[base_nca(&base_romfs())]);
        nsp(&assets, "update.bin", &[update_nca(BASE_ID)]);
        nsp(&assets, "dlc.bin", &[dlc_nca(BASE_ID + 0x1001, "one.bin")]);
        nsp(&assets, "packed.bin", &[ncz(&big_base(), None)]);
        fs::write(assets.join("keys.txt"), prod_keys()).unwrap();
    }

    /// Many small files plus big ones, for timing: set UNROM_BIG to the file to write and run
    /// `cargo test --release -p unrom-core big_rom -- --ignored`
    #[test]
    #[ignore = "writes hundreds of MB"]
    fn write_big_rom() {
        let path = PathBuf::from(std::env::var_os("UNROM_BIG").expect("UNROM_BIG"));
        let count = |name: &str, default: usize| std::env::var(name).map_or(default, |v| v.parse().expect(name));
        let sizes: Vec<usize> = std::iter::repeat_n(5000, count("UNROM_BIG_SMALL", 40_000))
            .chain(std::iter::repeat_n(250 << 20, count("UNROM_BIG_LARGE", 2)))
            .collect();
        let nca = base_nca(&romfs::tests::build_flat(&sizes));
        fs::write(path, build_pfs(b"PFS0", 0x18, &[("0.nca", &nca)])).unwrap();
    }
}
