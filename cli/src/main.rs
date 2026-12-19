use ersa_core::{container, extract, io::Storage, io::SubFile, keys::Keys};
use std::{process::ExitCode, time::Instant};

const USAGE: &str = "uso:\n  ersa-cli list <arquivo.nsp|xci>\n  ersa-cli keys <prod.keys> [title.keys]\n  \
                     ersa-cli extract <rom.nsp|xci> <saida> <prod.keys> [title.keys]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["list", path] => list(path),
        ["extract", rom, out, prod] => run_extract(rom, out, prod, None),
        ["extract", rom, out, prod, title] => run_extract(rom, out, prod, Some(title)),
        ["keys", prod] => keys(prod, None),
        ["keys", prod, title] => keys(prod, Some(title)),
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

fn load_keys(prod: &str, title: Option<&str>) -> std::io::Result<Keys> {
    let title = title.map(std::fs::read_to_string).transpose()?;
    Keys::parse(&std::fs::read_to_string(prod)?, title.as_deref())
}

fn run_extract(rom: &str, out: &str, prod: &str, title: Option<&str>) -> std::io::Result<()> {
    let mut k = load_keys(prod, title)?;
    let t = Instant::now();
    let job = extract::Job { rom: rom.into(), update: None, dlcs: vec![], out: out.into(), merge_dlc: false };
    let st = extract::extract(&job, &mut k)?;
    let secs = t.elapsed().as_secs_f64();
    let mb = st.bytes as f64 / 1048576.0;
    println!("{} arquivos, {mb:.1} MiB em {secs:.1}s ({:.0} MiB/s)", st.files, mb / secs.max(0.001));
    Ok(())
}

fn keys(prod: &str, title: Option<&str>) -> std::io::Result<()> {
    let k = load_keys(prod, title)?;
    println!("header_key: {}", if k.header_key().is_some() { "ok" } else { "FALTANDO" });
    let gens: Vec<String> = (0..ersa_core::keys::MAX_GEN)
        .filter(|&g| k.key_area_key_app(g).is_some() && k.titlekek(g).is_some())
        .map(|g| format!("{g:02x}"))
        .collect();
    println!("gerações com key_area_key + titlekek: {}", gens.join(" "));
    let (checked, mismatched) = k.verify_derivation();
    println!("derivação conferida contra o arquivo: {checked} chaves, {} divergentes {mismatched:?}", mismatched.len());
    println!("title keys: {}", k.title_key_count());
    Ok(())
}
