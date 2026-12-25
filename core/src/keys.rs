//! prod.keys / title.keys (`name = hex`). Keys missing from the file are derived
//! from master keys + sources, the same way hactool does.
use crate::crypto::ecb_dec;
use crate::io::bad;
use std::collections::HashMap;
use std::io;

pub const MAX_GEN: u8 = 0x20;

pub struct Keys {
    raw: HashMap<String, Vec<u8>>,
    titles: HashMap<[u8; 16], [u8; 16]>,
}

impl Keys {
    pub fn parse(prod: &str, title: Option<&str>) -> io::Result<Self> {
        let mut titles = HashMap::new();
        for (line, name, val) in parse_lines(title.unwrap_or(""), "title.keys")? {
            match (hex(&name).map(TryInto::try_into), val.try_into()) {
                (Ok(Ok(rid)), Ok(key)) => titles.insert(rid, key),
                _ => return bad(t!("title.keys:{line}: esperado `rights id = title key`", "title.keys:{line}: expected `rights id = title key`")),
            };
        }
        let raw = parse_lines(prod, "prod.keys")?.into_iter().map(|(_, name, val)| (name, val)).collect();
        Ok(Self { raw, titles })
    }

    fn get<const N: usize>(&self, name: &str) -> Option<[u8; N]> {
        self.raw.get(name)?.as_slice().try_into().ok()
    }

    pub fn header_key(&self) -> Option<[u8; 32]> {
        self.get("header_key").or_else(|| self.derive_header_key())
    }

    /// Errors if these keys cannot open any NCA.
    pub fn validate(&self) -> io::Result<()> {
        match self.header_key() {
            Some(_) => Ok(()),
            None => bad(t!("prod.keys sem header_key", "prod.keys has no header_key")),
        }
    }

    pub fn key_area_key_app(&self, generation: u8) -> Option<[u8; 16]> {
        self.get(&indexed("key_area_key_application", generation))
            .or_else(|| self.derive_key_area_key_app(generation))
    }

    pub fn titlekek(&self, generation: u8) -> Option<[u8; 16]> {
        self.get(&indexed("titlekek", generation)).or_else(|| self.derive_titlekek(generation))
    }

    pub fn title_key(&self, rights_id: &[u8; 16]) -> Option<[u8; 16]> {
        self.titles.get(rights_id).copied()
    }

    /// Adds a key from a ticket inside the NSP; title.keys wins when both have it.
    pub fn add_title_key(&mut self, rights_id: [u8; 16], key: [u8; 16]) {
        self.titles.entry(rights_id).or_insert(key);
    }

    pub fn title_key_count(&self) -> usize {
        self.titles.len()
    }

    fn derive_header_key(&self) -> Option<[u8; 32]> {
        let kek = generate_kek(
            &self.get("header_kek_source")?,
            &self.get(&indexed("master_key", 0))?,
            &self.get("aes_kek_generation_source")?,
            &self.get("aes_key_generation_source")?,
        );
        let src: [u8; 32] = self.get("header_key_source")?;
        let mut out = [0u8; 32];
        out[..16].copy_from_slice(&ecb_dec(&kek, src[..16].try_into().unwrap()));
        out[16..].copy_from_slice(&ecb_dec(&kek, src[16..].try_into().unwrap()));
        Some(out)
    }

    fn derive_key_area_key_app(&self, generation: u8) -> Option<[u8; 16]> {
        Some(generate_kek(
            &self.get("key_area_key_application_source")?,
            &self.get(&indexed("master_key", generation))?,
            &self.get("aes_kek_generation_source")?,
            &self.get("aes_key_generation_source")?,
        ))
    }

    fn derive_titlekek(&self, generation: u8) -> Option<[u8; 16]> {
        Some(ecb_dec(&self.get(&indexed("master_key", generation))?, &self.get("titlekek_source")?))
    }

    /// Cross-checks derivation against keys the file already has: (checked, mismatched names).
    pub fn verify_derivation(&self) -> (usize, Vec<String>) {
        let mut checked = 0;
        let mut bad = Vec::new();
        let mut check = |name: String, file: Option<Vec<u8>>, derived: Option<Vec<u8>>| {
            if let (Some(f), Some(d)) = (file, derived) {
                checked += 1;
                if f != d {
                    bad.push(name);
                }
            }
        };
        check(
            "header_key".into(),
            self.raw.get("header_key").cloned(),
            self.derive_header_key().map(Vec::from),
        );
        for g in 0..MAX_GEN {
            let kak = indexed("key_area_key_application", g);
            check(kak.clone(), self.raw.get(&kak).cloned(), self.derive_key_area_key_app(g).map(Vec::from));
            let tk = indexed("titlekek", g);
            check(tk.clone(), self.raw.get(&tk).cloned(), self.derive_titlekek(g).map(Vec::from));
        }
        (checked, bad)
    }
}

fn indexed(name: &str, i: u8) -> String {
    format!("{name}_{i:02x}")
}

fn parse_lines(text: &str, file: &str) -> io::Result<Vec<(usize, String, Vec<u8>)>> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with([';', '#']) {
            continue;
        }
        let Some((name, val)) = line.split_once('=') else {
            return bad(t!("{file}:{}: esperado `nome = hex`", "{file}:{}: expected `name = hex`", n + 1));
        };
        let val = hex(val.trim()).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidData, t!("{file}:{}: hex inválido", "{file}:{}: invalid hex", n + 1))
        })?;
        out.push((n + 1, name.trim().to_ascii_lowercase(), val));
    }
    Ok(out)
}

pub(crate) fn hex(s: &str) -> io::Result<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return bad(t!("hex inválido", "invalid hex"));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).or_else(|_| bad(t!("hex inválido", "invalid hex"))))
        .collect()
}

fn generate_kek(src: &[u8; 16], master: &[u8; 16], kek_seed: &[u8; 16], key_seed: &[u8; 16]) -> [u8; 16] {
    let kek = ecb_dec(master, kek_seed);
    let src_kek = ecb_dec(&kek, src);
    ecb_dec(&src_kek, key_seed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_looks_up() {
        let prod = "; comment\n\nHEADER_KEY = 00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff\n\
                    key_area_key_application_0a = 000102030405060708090a0b0c0d0e0f\n";
        let title = "0100000000010000000000000000000a = ffeeddccbbaa99887766554433221100\n";
        let k = Keys::parse(prod, Some(title)).unwrap();
        assert_eq!(k.header_key().unwrap()[1], 0x11);
        assert_eq!(k.key_area_key_app(0x0a).unwrap()[15], 0x0f);
        assert!(k.key_area_key_app(0).is_none());
        let mut rid = [0u8; 16];
        rid[0] = 1;
        rid[5] = 1;
        rid[15] = 0x0a;
        assert_eq!(k.title_key(&rid).unwrap()[0], 0xff);
        assert_eq!(k.title_key_count(), 1);
    }

    #[test]
    fn prod_without_header_key_is_error() {
        let title_keys = format!("{} = {}\n", "01".repeat(16), "02".repeat(16));
        let e = Keys::parse(&title_keys, None).unwrap().validate().unwrap_err();
        assert!(e.to_string().contains("header_key"));
        let prod = format!("header_key = {}\n", "11".repeat(32));
        assert!(Keys::parse(&prod, None).unwrap().validate().is_ok());
    }

    #[test]
    fn rejects_garbage() {
        assert!(Keys::parse("master_key_00 = zz", None).is_err());
        assert!(Keys::parse("no equals sign", None).is_err());
        assert!(Keys::parse("", Some("abcd = 00")).is_err());
    }

    #[test]
    fn derivation_matches_file_copy() {
        // Derive a titlekek from synthetic sources, write it back as if the file had it, verify.
        let base = "master_key_00 = 000102030405060708090a0b0c0d0e0f\n\
                    titlekek_source = 0f0e0d0c0b0a09080706050403020100\n";
        let derived = Keys::parse(base, None).unwrap().titlekek(0).unwrap();
        let hexed: String = derived.iter().map(|b| format!("{b:02x}")).collect();
        let k = Keys::parse(&format!("{base}titlekek_00 = {hexed}\n"), None).unwrap();
        assert_eq!(k.verify_derivation(), (1, vec![]));
        let wrong = Keys::parse(&format!("{base}titlekek_00 = {}\n", "00".repeat(16)), None).unwrap();
        assert_eq!(wrong.verify_derivation(), (1, vec!["titlekek_00".to_string()]));
    }
}
