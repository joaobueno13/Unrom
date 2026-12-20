use unromfs_core::{container, extract::{self, Input, Job, Parts}, io::Storage, io::SubFile, keys::Keys, scan};
use std::{path::{Path, PathBuf}, process::ExitCode, time::Instant};

const USAGE: &str = "uso:
  unromfs-cli list <arquivo.nsp|xci|nsz|xcz>
  unromfs-cli keys <prod.keys> [title.keys]
  unromfs-cli scan <pasta|arquivo> --keys <prod.keys> [--title-keys <title.keys>]
  unromfs-cli extract <rom.nsp|xci|nsz|xcz> <saida> --keys <prod.keys> [--title-keys <title.keys>]
           [--update <update.nsp>] [--dlc <dlc.nsp>]... [--merge-dlc]
           [--no-exefs] [--no-romfs] [--folder <pasta do romfs, ou . para os arquivos soltos>]... [--verify]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["list", path] => list(path),
        ["extract", ..] => match parse_extract(&args[1..]) {
            Ok(a) => run_extract(a),
            Err(e) => {
                eprintln!("erro: {e}\n{USAGE}");
                return ExitCode::from(2);
            }
        },
        ["scan", path, "--keys", prod] => run_scan(path.as_ref(), prod.as_ref(), None),
        ["scan", path, "--keys", prod, "--title-keys", title] => run_scan(path.as_ref(), prod.as_ref(), Some(title.as_ref())),
        ["keys", prod] => keys(prod.as_ref(), None),
        ["keys", prod, title] => keys(prod.as_ref(), Some(title.as_ref())),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("erro: {e}");
            ExitCode::FAILURE
        }
    }
}

fn list(path: &str) -> std::io::Result<()> {
    let entries = container::open(&SubFile::open(path)?)?;
    for e in &entries {
        println!("{:>14}  {}", e.data.len(), e.name);
    }
    println!("{} arquivos", entries.len());
    Ok(())
}

fn run_scan(path: &Path, prod: &Path, title: Option<&Path>) -> std::io::Result<()> {
    let found = scan::scan(path, &mut load_keys(prod, title)?)?;
    for g in &found.games {
        println!("{:016x}  {}", g.id, g.name.as_deref().unwrap_or("(sem nome)"));
        let file = |p: &Option<PathBuf>| p.as_ref().map_or("não encontrado".into(), |p| p.display().to_string());
        println!("  base:   {}", file(&g.rom));
        println!("  update: {} (v{})", file(&g.update), g.update_version);
        for dlc in &g.dlcs {
            println!("  dlc:    {}", dlc.display());
        }
    }
    for e in &found.failed {
        eprintln!("aviso: {e}");
    }
    println!("{} jogos", found.games.len());
    Ok(())
}

fn load_keys(prod: &Path, title: Option<&Path>) -> std::io::Result<Keys> {
    let title = title.map(std::fs::read_to_string).transpose()?;
    Keys::parse(&std::fs::read_to_string(prod)?, title.as_deref())
}

fn run_extract(a: ExtractArgs) -> std::io::Result<()> {
    let mut k = load_keys(&a.prod, a.title.as_deref())?;
    let job = Job {
        rom: Input::open(&a.rom)?,
        update: a.update.as_deref().map(Input::open).transpose()?,
        dlcs: a.dlcs.iter().map(|p| Input::open(p)).collect::<Result<_, _>>()?,
        out: a.out,
        merge_dlc: a.merge_dlc,
        parts: a.parts,
        verify: a.verify,
        free_space: None,
    };
    let t = Instant::now();
    let st = extract::extract(&job, &mut k, &mut |_, _| true)?;
    if st.bundled_update {
        eprintln!("aviso: a ROM já traz um update; para aplicá-lo, passe o mesmo arquivo em --update");
    }
    for p in &st.overwritten {
        eprintln!("aviso: havia mais de um {}; ficou o último", p.display());
    }
    let secs = t.elapsed().as_secs_f64();
    let mb = st.bytes as f64 / 1048576.0;
    println!("{} arquivos, {mb:.1} MiB em {secs:.1}s ({:.0} MiB/s)", st.files, mb / secs.max(0.001));
    let t = st.times;
    println!("preparar {:.1?}, ler {:.1?}, decifrar {:.1?}, gravar {:.1?}, criar arquivos {:.1?}", t.prepare, t.read, t.decode, t.write, t.create);
    Ok(())
}

fn keys(prod: &Path, title: Option<&Path>) -> std::io::Result<()> {
    let k = load_keys(prod, title)?;
    println!("header_key: {}", if k.header_key().is_some() { "ok" } else { "FALTANDO" });
    let gens: Vec<String> = (0..unromfs_core::keys::MAX_GEN)
        .filter(|&g| k.key_area_key_app(g).is_some() && k.titlekek(g).is_some())
        .map(|g| format!("{g:02x}"))
        .collect();
    println!("gerações com key_area_key + titlekek: {}", gens.join(" "));
    let (checked, mismatched) = k.verify_derivation();
    println!("derivação conferida contra o arquivo: {checked} chaves, {} divergentes {mismatched:?}", mismatched.len());
    println!("title keys: {}", k.title_key_count());
    Ok(())
}

struct ExtractArgs {
    rom: PathBuf,
    update: Option<PathBuf>,
    dlcs: Vec<PathBuf>,
    out: PathBuf,
    merge_dlc: bool,
    parts: Parts,
    verify: bool,
    prod: PathBuf,
    title: Option<PathBuf>,
}

fn parse_extract(args: &[String]) -> Result<ExtractArgs, String> {
    let (mut prod, mut title, mut update) = (None, None, None);
    let (mut dlcs, mut paths, mut merge_dlc, mut verify) = (Vec::new(), Vec::new(), false, false);
    let mut parts = Parts::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let slot = match arg.as_str() {
            "--merge-dlc" | "--verify" | "--no-exefs" | "--no-romfs" => {
                match arg.as_str() {
                    "--merge-dlc" => merge_dlc = true,
                    "--verify" => verify = true,
                    "--no-exefs" => parts.exefs = false,
                    _ => parts.romfs = false,
                }
                continue;
            }
            "--keys" => Some(&mut prod),
            "--title-keys" => Some(&mut title),
            "--update" => Some(&mut update),
            "--dlc" | "--folder" => None,
            a if a.starts_with("--") => return Err(format!("opção desconhecida: {a}")),
            _ => {
                paths.push(PathBuf::from(arg));
                continue;
            }
        };
        let value = it.next().filter(|v| !v.starts_with("--")).ok_or_else(|| format!("{arg} precisa de um valor"))?;
        match slot {
            Some(s) if s.is_some() => return Err(format!("{arg} repetido")),
            Some(s) => *s = Some(PathBuf::from(value)),
            None if arg == "--folder" => parts.folders.push(value.clone()),
            None => dlcs.push(PathBuf::from(value)),
        }
    }
    let mut paths = paths.into_iter();
    let (Some(rom), Some(out)) = (paths.next(), paths.next()) else {
        return Err("faltou <rom> ou <saida>".into());
    };
    if let Some(extra) = paths.next() {
        return Err(format!("argumento a mais: {}", extra.display()));
    }
    let prod = prod.ok_or("faltou --keys prod.keys")?;
    Ok(ExtractArgs { rom, update, dlcs, out, merge_dlc, parts, verify, prod, title })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Result<ExtractArgs, String> {
        parse_extract(&line.split(' ').map(String::from).collect::<Vec<_>>())
    }

    fn error(line: &str) -> String {
        parse(line).err().expect("accepted")
    }

    #[test]
    fn parses_all_flags() {
        let a = parse("g.nsp out --keys p.keys --title-keys t.keys --update u.nsp --dlc b.nsp --dlc a.nsp --merge-dlc --no-exefs --folder Model --folder . --verify").unwrap();
        assert_eq!((a.rom, a.out), ("g.nsp".into(), "out".into()));
        assert_eq!((a.prod, a.title), ("p.keys".into(), Some("t.keys".into())));
        assert_eq!(a.update, Some("u.nsp".into()));
        assert_eq!(a.dlcs, [PathBuf::from("b.nsp"), "a.nsp".into()]);
        assert!(a.merge_dlc && a.verify && !a.parts.exefs && a.parts.romfs);
        assert_eq!(a.parts.folders, ["Model", "."]);

        let a = parse("--keys p.keys g.xci out").unwrap();
        assert!(a.title.is_none() && a.update.is_none() && a.dlcs.is_empty() && !a.merge_dlc);
    }

    #[test]
    fn keys_flag_is_required() {
        assert!(error("g.nsp out").contains("--keys"));
    }

    #[test]
    fn unknown_flag_and_missing_value_are_errors() {
        assert!(error("g.nsp out --keys p.keys --dcl a.nsp").contains("--dcl"));
        assert!(error("g.nsp out --keys").contains("--keys"));
        assert!(error("g.nsp out --keys p.keys --update --merge-dlc").contains("--update"));
        assert!(error("g.nsp out --keys p.keys --update a --update b").contains("--update"));
        assert!(error("g.nsp --keys p.keys").contains("saida"));
        assert!(error("g.nsp out extra --keys p.keys").contains("extra"));
    }
}
