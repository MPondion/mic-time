//! This PC's identity and its paired phones, kept in the user's AppData folder.
//! The secret key is encrypted with Windows DPAPI: only this user on this PC
//! can read it. The phone list holds public keys only.

use std::path::PathBuf;

use mic_link::Identity;

use crate::Result;

fn read_optional(name: &str) -> Result<Option<String>> {
    match std::fs::read_to_string(folder()?.join(name)) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn folder() -> Result<PathBuf> {
    let base = std::env::var_os("MIC_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("PhoneMic")))
        .ok_or("cannot find the AppData folder")?;
    std::fs::create_dir_all(&base)?;
    Ok(base)
}

/// One of the program's own settings files, if it exists.
pub fn text(name: &str) -> Result<Option<String>> {
    read_optional(name)
}

pub fn save_text(name: &str, text: &str) -> Result<()> {
    Ok(std::fs::write(folder()?.join(name), text)?)
}

/// Adds a line to `connection.log`, which stays on this PC. When it is full,
/// the old one is kept once and a new one begins.
pub fn log_connection(line: &str) -> Result<()> {
    use std::io::Write;
    let folder = folder()?;
    let path = folder.join("connection.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 200_000) {
        std::fs::rename(&path, folder.join("connection.old.log"))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    Ok(writeln!(file, "{line}")?)
}

/// The effect settings saved by the last connect, as typed words.
pub fn effects() -> Result<Option<String>> {
    read_optional("effects.txt")
}

pub fn save_effects(words: &str) -> Result<()> {
    Ok(std::fs::write(folder()?.join("effects.txt"), words)?)
}

/// The output device the person chose, by its Windows id.
pub fn output() -> Result<Option<String>> {
    Ok(read_optional("output.txt")?
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty()))
}

pub fn save_output(device_id: &str) -> Result<()> {
    Ok(std::fs::write(folder()?.join("output.txt"), device_id)?)
}

/// The sound quality the person chose: low, balanced or high.
pub fn quality() -> Result<Option<String>> {
    Ok(read_optional("quality.txt")?
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty()))
}

pub fn save_quality(name: &str) -> Result<()> {
    Ok(std::fs::write(folder()?.join("quality.txt"), name)?)
}

/// Loads this PC's identity, creating it on first use.
pub fn identity() -> Result<Identity> {
    let path = folder()?.join("identity.bin");
    if let Ok(sealed) = std::fs::read(&path) {
        let bytes = mic_win::unprotect(&sealed)
            .map_err(|e| format!("cannot unlock this PC's key ({e}). Delete {} to start over; phones will need pairing again", path.display()))?;
        let bytes: [u8; 64] = bytes
            .try_into()
            .map_err(|_| format!("{} is damaged", path.display()))?;
        return Ok(Identity::from_bytes(&bytes));
    }
    let id = Identity::generate();
    std::fs::write(&path, mic_win::protect(&id.to_bytes())?)?;
    Ok(id)
}

#[derive(Clone, Debug)]
pub struct Phone {
    pub key: [u8; 32],
    pub name: String,
}

fn hex(key: &[u8; 32]) -> String {
    key.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 {
        return None;
    }
    let mut key = [0; 32];
    for (i, k) in key.iter_mut().enumerate() {
        *k = u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(key)
}

/// Paired phones. Lines that do not make sense are skipped.
pub fn phones() -> Result<Vec<Phone>> {
    let text = std::fs::read_to_string(folder()?.join("phones.txt")).unwrap_or_default();
    Ok(text
        .lines()
        .filter_map(|line| {
            let (key, name) = line.split_once(' ')?;
            Some(Phone {
                key: unhex(key)?,
                name: name.trim().into(),
            })
        })
        .collect())
}

fn write(phones: &[Phone]) -> Result<()> {
    let text: String = phones
        .iter()
        .map(|p| format!("{} {}\n", hex(&p.key), p.name.replace(['\r', '\n'], " ")))
        .collect();
    std::fs::write(folder()?.join("phones.txt"), text)?;
    Ok(())
}

pub fn save(key: [u8; 32], name: &str) -> Result<()> {
    let mut all = phones()?;
    all.retain(|p| p.key != key);
    all.push(Phone {
        key,
        name: name.into(),
    });
    write(&all)
}

/// Forgets every phone whose name or fingerprint matches. Returns how many.
pub fn forget(which: &str) -> Result<usize> {
    let mut all = phones()?;
    let before = all.len();
    let which = which.to_lowercase();
    all.retain(|p| {
        p.name.to_lowercase() != which && mic_link::fingerprint(&p.key).to_lowercase() != which
    });
    write(&all)?;
    Ok(before - all.len())
}
