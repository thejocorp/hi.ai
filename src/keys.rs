//! API keys (S64). A key lives in the system keyring (Secret Service, Keychain or Credential Manager) under the
//! service "hi.ai". Where there is none, hi.ai says so and writes a file readable by this user alone only after the
//! person's yes; never silently. agents.json and the pages hold only where a key is: `keyring:<name>` or a file path.

use std::{fs, path::PathBuf};

#[cfg(not(test))]
const SERVICE: &str = "hi.ai";

const NO_KEYRING: &str = if cfg!(target_os = "linux") {
    "This computer has no system keyring hi.ai can reach (on Linux that is a Secret Service: GNOME Keyring, or KWallet with its Secret Service switched on)."
} else {
    "This computer has no system keyring hi.ai can reach."
};

/// where a key went
pub enum Kept {
    Keyring(String),
    File(PathBuf),
}

impl Kept {
    /// what agents.json holds after `--key-in`
    pub fn at(&self) -> String {
        match self {
            Kept::Keyring(n) => format!("keyring:{n}"),
            Kept::File(f) => f.display().to_string(),
        }
    }

    pub fn note(&self) -> String {
        match self {
            Kept::Keyring(_) => "The key is in the system keyring.".into(),
            Kept::File(f) => format!("The key is in {}, readable only by you.", f.display()),
        }
    }
}

pub enum Fail {
    /// no keyring here, and the person has not said yes to a file: the reason, for the page to ask
    NoKeyring(String),
    Other(String),
}

/// keeps a key: in the keyring, read back to be sure; in a file only with `file_ok`
pub fn keep(name: &str, key: &str, file_ok: bool) -> Result<Kept, Fail> {
    match ring_set(name, key) {
        Ok(()) => Ok(Kept::Keyring(name.into())),
        Err(_) if file_ok => keep_file(name, key).map(Kept::File).map_err(Fail::Other),
        Err(why) => Err(Fail::NoKeyring(why)),
    }
}

/// a key by where it is: `keyring:<name>` or a file
pub fn read(at: &str) -> Result<String, String> {
    let key = match at.strip_prefix("keyring:") {
        Some(name) => ring_get(name)?,
        None => fs::read_to_string(crate::projects::expand(at)).map_err(|e| format!("cannot read the key file {at}: {e}"))?,
    };
    Some(key.trim().to_string()).filter(|k| !k.is_empty()).ok_or_else(|| format!("the key at {at} is empty"))
}

fn keep_file(name: &str, key: &str) -> Result<PathBuf, String> {
    let dir = crate::budget::home_dir().join(".config/api-keys");
    let file = dir.join(format!("hi-ai-{name}"));
    fs::create_dir_all(&dir)
        .and_then(|_| crate::owner_only_file(&file))
        .and_then(|mut f| std::io::Write::write_all(&mut f, format!("{key}\n").as_bytes()))
        .map_err(|e| format!("cannot keep the key: {e}"))?;
    Ok(file)
}

/// the keyring's Secret Service store blocks on its own async runtime, which panics inside tokio's (hi.ai's handlers
/// and its start): every keyring call runs on a thread of its own
#[cfg(not(test))]
fn off_runtime<T: Send>(f: impl FnOnce() -> Result<T, String> + Send) -> Result<T, String> {
    std::thread::scope(|s| s.spawn(f).join().unwrap_or_else(|_| Err("The system keyring failed.".into())))
}

#[cfg(not(test))]
fn ring_set(name: &str, key: &str) -> Result<(), String> {
    off_runtime(|| {
        // the library's own words ("No default store has been set") mean nothing to the person
        let e = keyring::Entry::new(SERVICE, name).map_err(|_| NO_KEYRING.to_string())?;
        e.set_password(key).map_err(|e| format!("The system keyring did not take the key ({e})."))?;
        // a store that accepts but cannot give back is no store
        match e.get_password() {
            Ok(k) if k == key => Ok(()),
            _ => Err("The system keyring took the key but does not give it back.".into()),
        }
    })
}

#[cfg(not(test))]
fn ring_get(name: &str) -> Result<String, String> {
    off_runtime(|| keyring::Entry::new(SERVICE, name).and_then(|e| e.get_password()).map_err(|e| format!("cannot read the key {name} from the system keyring: {e}")))
}

// unit tests never reach the person's real keyring (it could ask to be unlocked on their screen): none here
#[cfg(test)]
fn ring_set(_: &str, _: &str) -> Result<(), String> {
    Err(NO_KEYRING.into())
}

#[cfg(test)]
fn ring_get(name: &str) -> Result<String, String> {
    Err(format!("cannot read the key {name} from the system keyring: none in tests"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_keyring_a_key_goes_to_a_file_only_after_a_yes() {
        let home = crate::budget::home_dir();
        assert!(matches!(keep("hiai-keys-test", "k", false), Err(Fail::NoKeyring(w)) if w.contains("no system keyring hi.ai can reach")));
        assert!(!home.join(".config/api-keys/hi-ai-hiai-keys-test").exists());
        assert!(read("keyring:nothing").unwrap_err().contains("system keyring"));
        let d = crate::agent::tests::tmp("keys");
        let f = d.join("k");
        fs::write(&f, "  sk-test\n").unwrap();
        assert_eq!(read(&f.display().to_string()).unwrap(), "sk-test");
        fs::write(&f, "\n").unwrap();
        assert!(read(&f.display().to_string()).unwrap_err().contains("empty"));
        assert_eq!(Kept::Keyring("openrouter".into()).at(), "keyring:openrouter");
        let _ = fs::remove_dir_all(&d);
    }
}
