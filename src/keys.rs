//! API keys (S64). A key lives in the system keyring (Secret Service, Keychain or Credential Manager) under the
//! service "hi.ai". Where there is none, hi.ai says so and writes a file readable by this user alone only after the
//! person's yes; never silently. agents.json and the pages hold only where a key is: `keyring:<name>` or a file path.

use std::{fs, path::PathBuf};

/// unit tests that reach a real keyring (HIAI_KEYRING_TEST=1) use their own service, never the person's entries
const SERVICE: &str = if cfg!(test) { "hi.ai-test" } else { "hi.ai" };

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
            Kept::File(f) => format!("The key is in {}, readable only by you.", crate::setup::tilde(f)),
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

/// hi.ai's own key file for a name; the only key file hi.ai ever removes
pub fn own_file(name: &str) -> PathBuf {
    crate::budget::home_dir().join(".config/api-keys").join(format!("hi-ai-{name}"))
}

fn keep_file(name: &str, key: &str) -> Result<PathBuf, String> {
    let file = own_file(name);
    let dir = file.parent().unwrap_or(&file).to_path_buf();
    private_dir(&dir)
        .and_then(|_| crate::owner_only_file(&file))
        .and_then(|mut f| std::io::Write::write_all(&mut f, format!("{key}\n").as_bytes()))
        .map_err(|e| format!("cannot keep the key: {e}"))?;
    Ok(file)
}

/// a key folder hi.ai makes is the owner's alone (700 on Unix); one that exists already keeps its mode
pub(crate) fn private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)
}

/// unit tests never reach the person's real keyring (it could ask to be unlocked on their screen); only the keyring
/// test does, with HIAI_KEYRING_TEST=1 (CI on macOS and Windows)
fn no_ring_in_tests() -> bool {
    cfg!(test) && std::env::var_os("HIAI_KEYRING_TEST").is_none()
}

/// the keyring's Secret Service store blocks on its own async runtime, which panics inside tokio's (hi.ai's handlers
/// and its start): every keyring call runs on a thread of its own
fn off_runtime<T: Send>(f: impl FnOnce() -> Result<T, String> + Send) -> Result<T, String> {
    std::thread::scope(|s| s.spawn(f).join().unwrap_or_else(|_| Err("The system keyring failed.".into())))
}

fn ring_set(name: &str, key: &str) -> Result<(), String> {
    if no_ring_in_tests() {
        return Err(NO_KEYRING.into());
    }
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

fn ring_get(name: &str) -> Result<String, String> {
    if no_ring_in_tests() {
        return Err(format!("cannot read the key {name} from the system keyring: none in tests"));
    }
    off_runtime(|| keyring::Entry::new(SERVICE, name).and_then(|e| e.get_password()).map_err(|e| format!("cannot read the key {name} from the system keyring: {e}")))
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
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &std::path::Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            private_dir(&d.join("a/api-keys")).unwrap();
            assert_eq!((mode(&d.join("a")), mode(&d.join("a/api-keys"))), (0o700, 0o700), "made by hi.ai: the owner's alone");
            fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
            private_dir(&d).unwrap();
            assert_eq!(mode(&d), 0o755, "a folder that was there keeps its mode");
        }
        let _ = fs::remove_dir_all(&d);
    }

    /// the real keyring of this computer, under the service "hi.ai-test": CI runs it on macOS and Windows with
    /// HIAI_KEYRING_TEST=1 cargo test real_keyring -- --ignored; on Linux it needs a Secret Service
    #[test]
    #[ignore]
    fn real_keyring_keeps_a_key_and_gives_it_back() {
        assert!(std::env::var_os("HIAI_KEYRING_TEST").is_some(), "set HIAI_KEYRING_TEST=1");
        let key = format!("hiai-test-{}", std::process::id());
        assert!(matches!(keep("roundtrip", &key, false), Ok(Kept::Keyring(_))), "the keyring took the key");
        assert_eq!(read("keyring:roundtrip").unwrap(), key);
        off_runtime(|| keyring::Entry::new(SERVICE, "roundtrip").and_then(|e| e.delete_credential()).map_err(|e| e.to_string())).unwrap();
        assert!(read("keyring:roundtrip").is_err(), "gone again");
    }
}
