//! Finds games in a folder: which file is the base, the update and the DLCs, plus name and icon.
use crate::lang;
use crate::extract::{Input, open_ncas, open_romfs};
use crate::io::{Storage, bad, u32le, u64le};
use crate::keys::Keys;
use crate::nca::{FS_PFS0, Nca, PROGRAM, PUBLIC_DATA, View};
use crate::pfs::read_pfs0;
use crate::romfs::RomFs;
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

const META: u8 = 1;
const CONTROL: u8 = 2;
/// Kinds of title in a CNMT.
const APPLICATION: u8 = 0x80;
const PATCH: u8 = 0x81;
/// The console's own limit is half of this.
const MAX_ICON: u64 = 256 << 10;
/// Languages to show, best first when the app is in Portuguese: icon name and position in control.nacp.
const LANGUAGES: [(&str, usize); 4] =
    [("BrazilianPortuguese", 15), ("Portuguese", 10), ("AmericanEnglish", 0), ("BritishEnglish", 1)];

#[derive(Default, Debug)]
pub struct Game {
    pub id: u64,
    pub name: Option<String>,
    /// A JPEG, as it came in the file: not checked.
    pub icon: Option<Vec<u8>>,
    pub rom: Option<PathBuf>,
    /// The newest one found; may be the same file as `rom`.
    pub update: Option<PathBuf>,
    pub update_version: u32,
    pub dlcs: Vec<PathBuf>,
}

#[derive(Default, Debug)]
pub struct Scan {
    pub games: Vec<Game>,
    /// Why some files were left out, each one starting with the file's name.
    pub failed: Vec<String>,
}

/// Looks at `path`, or at the NSPs, XCIs, NSZs and XCZs in it and in its direct subfolders if it is a folder.
/// Files that cannot be opened are reported and do not stop the search.
pub fn scan(path: &Path, keys: &mut Keys) -> io::Result<Scan> {
    let mut found = Scan::default();
    let mut games = BTreeMap::<u64, Game>::new();
    // By game and DLC id: the newest version and its file.
    let mut dlcs = BTreeMap::<(u64, u64), (u32, PathBuf)>::new();
    for file in files(path)? {
        let parts = match open(&file, keys) {
            Ok(ncas) => parts(&ncas),
            Err(e) => {
                found.failed.push(e.to_string());
                continue;
            }
        };
        for part in parts {
            let game = games.entry(part.game).or_insert_with(|| Game { id: part.game, ..Game::default() });
            match part.role {
                Role::Base => _ = game.rom.get_or_insert_with(|| file.clone()),
                Role::Update if game.update.is_none() || part.version > game.update_version => {
                    game.update = Some(file.clone());
                    game.update_version = part.version;
                }
                Role::Update => {}
                Role::Dlc(id) => {
                    let best = dlcs.entry((part.game, id)).or_insert_with(|| (part.version, file.clone()));
                    if part.version > best.0 {
                        *best = (part.version, file.clone());
                    }
                }
            }
        }
    }
    for ((game, _), (_, file)) in dlcs {
        let list = &mut games.get_mut(&game).expect("added with its part").dlcs;
        if !list.contains(&file) {
            list.push(file);
        }
    }
    found.games = games.into_values().collect();
    for game in &mut found.games {
        // The update's name and icon are the current ones.
        for file in [&game.update, &game.rom].into_iter().flatten() {
            let (name, icon) = open(file, keys).map(|ncas| title(&ncas, game.id)).unwrap_or_default();
            game.name = game.name.take().or(name);
            game.icon = game.icon.take().or(icon);
            if game.name.is_some() && game.icon.is_some() {
                break;
            }
        }
    }
    Ok(found)
}

fn files(path: &Path) -> io::Result<Vec<PathBuf>> {
    if !path.is_dir() {
        return Ok(vec![path.into()]);
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?.path();
        if entry.is_dir() {
            // One that cannot be read is like one with no games.
            files.extend(fs::read_dir(entry).into_iter().flatten().flatten().map(|e| e.path()));
        } else {
            files.push(entry);
        }
    }
    files.retain(|f| {
        let is = |kind: &str| f.extension().is_some_and(|e| e.eq_ignore_ascii_case(kind));
        ["nsp", "xci", "nsz", "xcz"].into_iter().any(is) && f.is_file()
    });
    files.sort_by_cached_key(|f| f.to_string_lossy().to_lowercase());
    Ok(files)
}

fn open(file: &Path, keys: &mut Keys) -> io::Result<Vec<Nca>> {
    // Only the last part: these messages are shown, and folders say nothing about the problem.
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut input = match Input::open(file) {
        Ok(input) => input,
        Err(e) => return bad(t!("{name}: não foi possível abrir ({:?})", "{name}: could not be opened ({:?})", e.kind())),
    };
    input.name = name;
    open_ncas(&input, keys)
}

enum Role {
    Base,
    Update,
    Dlc(u64),
}

/// One thing a file can be used for.
struct Part {
    game: u64,
    role: Role,
    version: u32,
}

/// Every id of a game without its last digits, which tell its programs, update and DLCs apart.
fn game_id(id: u64) -> u64 {
    id & !0xFFF
}

pub(crate) fn metas(ncas: &[Nca]) -> Vec<Meta> {
    ncas.iter().filter(|n| n.content_type == META).filter_map(meta).collect()
}

/// 0 if the file does not say.
pub(crate) fn version(metas: &[Meta], id: u64) -> u32 {
    metas.iter().find(|m| m.id == id).map_or(0, |m| m.version)
}

fn parts(ncas: &[Nca]) -> Vec<Part> {
    let metas = metas(ncas);
    let version = |id| version(&metas, id);
    let mut parts = Vec::new();
    let mut bases = Vec::new();
    for n in ncas {
        let game = game_id(n.program_id);
        match n.content_type {
            PROGRAM => {
                let is = |kind| metas.iter().any(|m| m.kind == kind && game_id(m.id) == game);
                // An update that only brings code has nothing to patch, and looks like a base.
                if n.is_patch() || is(PATCH) && !is(APPLICATION) {
                    parts.push(Part { game, role: Role::Update, version: version(game | 0x800) });
                } else {
                    bases.push(n.program_id);
                }
            }
            PUBLIC_DATA => {
                let game = game_id(n.program_id.wrapping_sub(0x1000));
                parts.push(Part { game, role: Role::Dlc(n.program_id), version: version(n.program_id) });
            }
            _ => {}
        }
    }
    // Extraction takes the lowest one, so the others cannot be offered.
    if let Some(&id) = bases.iter().min() {
        let game = game_id(id);
        parts.push(Part { game, role: Role::Base, version: 0 });
        // Twice the same program: the base and an update that only brings code.
        if bases.iter().filter(|&&b| b == id).count() > 1 {
            parts.push(Part { game, role: Role::Update, version: version(game | 0x800) });
        }
    }
    parts
}

pub(crate) struct Meta {
    id: u64,
    version: u32,
    kind: u8,
}

/// From the CNMT; `None` if it cannot be read, as it only refines what the NCAs already tell.
fn meta(nca: &Nca) -> Option<Meta> {
    let files = read_pfs0(&nca.section(FS_PFS0).ok()??).ok()?;
    let cnmt = files.iter().find(|f| f.name.ends_with(".cnmt"))?.data.read_vec(0, 0x10).ok()?;
    Some(Meta { id: u64le(&cnmt, 0), version: u32le(&cnmt, 8), kind: cnmt[0xC] })
}

/// Name and icon; either may be missing, since they are only for show.
fn title(ncas: &[Nca], game: u64) -> (Option<String>, Option<Vec<u8>>) {
    let control = ncas.iter().find(|n| n.content_type == CONTROL && game_id(n.program_id) == game);
    let Some(files) = control.and_then(|n| open_romfs(n).ok().flatten()) else {
        return (None, None);
    };
    (name(&files), icon(&files))
}

/// [`LANGUAGES`] with the one in use first.
fn languages() -> [(&'static str, usize); 4] {
    let mut all = LANGUAGES;
    if lang::english() {
        all.rotate_left(2);
    }
    all
}

fn name(files: &RomFs<View>) -> Option<String> {
    let nacp = files.read("control.nacp", 1 << 20)?;
    let name = |i: usize| {
        let raw = nacp.get(i * 0x300..)?.get(..0x200)?;
        let text = std::str::from_utf8(raw.split(|&b| b == 0).next()?).ok()?;
        let text = text.replace(char::is_control, " ").trim().to_owned();
        (!text.is_empty()).then_some(text)
    };
    languages().into_iter().map(|l| l.1).chain(0..16).find_map(name)
}

fn icon(files: &RomFs<View>) -> Option<Vec<u8>> {
    let best = languages().iter().find_map(|l| files.read(&format!("icon_{}.dat", l.0), MAX_ICON));
    best.or_else(|| files.paths().filter(|n| n.starts_with("icon_")).find_map(|n| files.read(n, MAX_ICON)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::{Job, extract};
    use crate::extract::tests::{BASE_ID, base_nca, base_romfs, big_base, build_nca, dir, dlc_nca, exefs_sec, keys, ncz, nsp, pfs_sec, romfs_sec, update_nca};
    use crate::romfs::tests::build_files;

    fn meta_nca(id: u64, version: u32, kind: u8) -> Vec<u8> {
        let cnmt = [&id.to_le_bytes()[..], &version.to_le_bytes(), &[kind, 0, 0, 0]].concat();
        build_nca(META, id, vec![pfs_sec(&[("Title.cnmt", &cnmt)])])
    }

    fn control_nca(names: &[(usize, &str)], icons: &[(&str, &[u8])]) -> Vec<u8> {
        let mut nacp = vec![0; 0x4000];
        names.iter().for_each(|(i, n)| nacp[i * 0x300..][..n.len()].copy_from_slice(n.as_bytes()));
        let files = [&[("control.nacp", &nacp[..])], icons].concat();
        build_nca(CONTROL, BASE_ID, vec![romfs_sec(&build_files(&files))])
    }

    fn base() -> Vec<u8> {
        base_nca(&base_romfs())
    }

    fn file(p: &Option<PathBuf>) -> String {
        p.as_deref().map_or_else(|| "-".into(), name_of)
    }

    fn name_of(p: &Path) -> String {
        p.file_name().unwrap().to_str().unwrap().into()
    }

    #[test]
    fn sorts_out_a_folder() {
        let d = dir("scan");
        let sub = d.join("updates");
        fs::create_dir_all(sub.join("deep")).unwrap();
        let patch = BASE_ID | 0x800;
        nsp(&d, "jogo.NSZ", &[ncz(&big_base(), None)]);
        nsp(&sub, "a.nsp", &[update_nca(BASE_ID), meta_nca(patch, 0x20000, PATCH)]);
        nsp(&sub, "b.nsp", &[update_nca(BASE_ID), meta_nca(patch, 0x10000, PATCH)]);
        nsp(&sub.join("deep"), "c.nsp", &[update_nca(BASE_ID), meta_nca(patch, 0x90000, PATCH)]);
        let dlc = |n: u64, v| [dlc_nca(BASE_ID + 0x1000 + n, "x"), meta_nca(BASE_ID + 0x1000 + n, v, 0x82)];
        nsp(&d, "dlc1-old.nsp", &dlc(1, 0));
        nsp(&d, "dlc1.nsp", &dlc(1, 0x10000));
        nsp(&d, "pack.nsp", &[dlc(2, 0), dlc(3, 0)].concat());
        nsp(&d, "other.nsp", &[update_nca(BASE_ID + 0x10000)]);
        fs::write(d.join("ruim.xci"), "lixo").unwrap();
        fs::write(d.join("leia.txt"), "lixo").unwrap();

        let s = scan(&d, &mut keys()).unwrap();
        let [game, other] = &s.games[..] else { panic!("{s:?}") };
        assert_eq!((game.id, file(&game.rom), file(&game.update), game.update_version), (BASE_ID, "jogo.NSZ".into(), "a.nsp".into(), 0x20000));
        assert_eq!(game.dlcs.iter().map(|p| name_of(p)).collect::<Vec<_>>(), ["dlc1.nsp", "pack.nsp"]);
        assert_eq!((file(&other.rom), file(&other.update)), ("-".into(), "other.nsp".into()));
        assert!(s.failed.len() == 1 && s.failed[0].starts_with("ruim.xci: "), "{:?}", s.failed);
    }

    #[test]
    fn one_file_can_hold_everything() {
        let d = dir("scan-all");
        let all = nsp(&d, "tudo.nsp", &[update_nca(BASE_ID), dlc_nca(BASE_ID + 0x1001, "x"), base()]);
        drop(all);
        let path = d.join("tudo.nsp");
        let s = scan(&path, &mut keys()).unwrap();
        let game = &s.games[0];
        assert_eq!((&game.rom, &game.update, &game.dlcs), (&Some(path.clone()), &Some(path.clone()), &vec![path]));
        assert_eq!((s.games.len(), &game.name, &game.icon), (1, &None, &None));
    }

    #[test]
    fn update_with_only_code_is_not_a_base() {
        let d = dir("scan-code");
        let code = || build_nca(PROGRAM, BASE_ID, vec![exefs_sec(b"NEWCODE!")]);
        nsp(&d, "a-update.nsp", &[code(), meta_nca(BASE_ID | 0x800, 0x10000, PATCH)]);
        nsp(&d, "b-jogo.nsp", &[base(), meta_nca(BASE_ID, 0, APPLICATION)]);
        let s = scan(&d, &mut keys()).unwrap();
        assert_eq!((file(&s.games[0].rom), file(&s.games[0].update)), ("b-jogo.nsp".into(), "a-update.nsp".into()));
    }

    /// DLC that says which version it is in `file`'s name, so that a test can see which one won.
    fn dlc(n: u64, version: u32, file: &str) -> [Vec<u8>; 2] {
        let id = BASE_ID + 0x1000 + n;
        [dlc_nca(id, file), meta_nca(id, version, 0x82)]
    }

    fn run(d: &Path, update: bool, dlcs: &[&str], rom: &str) -> crate::extract::Stats {
        let input = |name: &str| Input::open(&d.join(name)).unwrap();
        let job = Job {
            rom: input(rom),
            update: update.then(|| input(rom)),
            dlcs: dlcs.iter().map(|n| input(n)).collect(),
            out: d.join("out"),
            merge_dlc: false,
            parts: Default::default(),
            verify: false,
            free_space: None,
        };
        extract(&job, &mut keys(), &mut |_, _| true).unwrap()
    }

    #[test]
    fn old_dlc_in_a_pack_does_not_replace_the_new_one() {
        let d = dir("scan-old-dlc");
        nsp(&d, "base.nsp", &[base()]);
        nsp(&d, "dlc1.nsp", &dlc(1, 0x10000, "new.bin"));
        nsp(&d, "pack.nsp", &[dlc(1, 0, "old.bin"), dlc(2, 0, "two.bin")].concat());
        let stats = run(&d, false, &["dlc1.nsp", "pack.nsp"], "base.nsp");
        assert!(d.join("out/dlc/0100000000002001/romfs/new.bin").exists());
        assert!(!d.join("out/dlc/0100000000002001/romfs/old.bin").exists());
        assert!(d.join("out/dlc/0100000000002002/romfs/two.bin").exists());
        assert!(stats.overwritten.is_empty());
    }

    #[test]
    fn code_only_update_next_to_the_base() {
        let d = dir("scan-code-all");
        let code = build_nca(PROGRAM, BASE_ID, vec![exefs_sec(b"NEWCODE!")]);
        for (name, ncas) in [("a.nsp", [code.clone(), base()]), ("b.nsp", [base(), code])] {
            nsp(&d, name, &ncas);
            let game = scan(&d.join(name), &mut keys()).unwrap().games.remove(0);
            assert_eq!((file(&game.rom), file(&game.update)), (name.into(), name.into()));
            for (update, main) in [(false, b"MAINCODE"), (true, b"NEWCODE!")] {
                let _ = fs::remove_dir_all(d.join("out"));
                assert_eq!(run(&d, update, &[], name).bundled_update, !update);
                assert_eq!(fs::read(d.join("out/exefs/main")).unwrap(), main);
                assert!(d.join("out/romfs/a.bin").exists());
            }
        }
    }

    #[test]
    fn dlcs_of_other_games_in_a_collection_are_skipped() {
        let d = dir("scan-collection");
        nsp(&d, "all.nsp", &[base(), dlc_nca(BASE_ID + 0x1001, "x"), dlc_nca(BASE_ID + 0x21001, "y")]);
        run(&d, false, &["all.nsp"], "all.nsp");
        assert_eq!(fs::read_dir(d.join("out/dlc")).unwrap().count(), 1);
    }

    #[test]
    fn name_and_icon_prefer_portuguese_and_the_update() {
        let d = dir("scan-title");
        let old = control_nca(&[(0, "Old"), (15, "Velho")], &[("icon_AmericanEnglish.dat", b"en"), ("icon_BrazilianPortuguese.dat", b"pt")]);
        nsp(&d, "base.nsp", &[base(), old]);
        let get = |d: &Path| scan(d, &mut keys()).unwrap().games.remove(0);
        let game = get(&d);
        assert_eq!((game.name.as_deref(), game.icon.as_deref()), (Some("Velho"), Some(&b"pt"[..])));

        let new = control_nca(&[(2, " Novo\nNome ")], &[("icon_Japanese.dat", b"ja")]);
        nsp(&d, "up.nsp", &[update_nca(BASE_ID), new]);
        let game = get(&d);
        assert_eq!((game.name.as_deref(), game.icon.as_deref()), (Some("Novo Nome"), Some(&b"ja"[..])));
    }

    #[test]
    fn odd_control_data_is_only_left_out() {
        let d = dir("scan-odd");
        let big = vec![1; MAX_ICON as usize + 1];
        nsp(&d, "base.nsp", &[base(), control_nca(&[], &[("icon_AmericanEnglish.dat", &big)])]);
        let game = scan(&d, &mut keys()).unwrap().games.remove(0);
        assert_eq!((game.name, game.icon, file(&game.rom)), (None, None, "base.nsp".into()));
    }

    #[test]
    fn empty_and_missing_folders() {
        let d = dir("scan-empty");
        assert!(scan(&d, &mut keys()).unwrap().games.is_empty());
        let s = scan(&d.join("nada"), &mut keys()).unwrap();
        assert!(s.games.is_empty() && s.failed[0].starts_with("nada: "), "{s:?}");
        assert!(!s.failed[0].contains(d.to_str().unwrap()));
    }
}
