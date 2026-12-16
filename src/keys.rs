//! API keys (S64). A key lives in the system keyring (Secret Service, Keychain or Credential Manager) under the
//! service "hi.ai". Where there is none, hi.ai says so and writes a file readable by this user alone only after the
//! person's yes; never silently. agents.json and the pages hold only where a key is: `keyring:<name>` or a file path.

use crate::App;
use axum::{extract::State, response::IntoResponse, response::Response, Json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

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

// ---------- what pages see (v0.1.3 contract, docs/contracts.md): where a key lives, never the key ----------

/// GET /keys.json: every kept key's place, read from the stored `at` strings without reading a key
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Places {
    pub keys: Vec<Place>,
}

/// GET /keys.json: each saved agent's key (its `--key-in` or `--key-file` in agents.json) and the speech to text cloud key;
/// only the stored place is read, never a key
pub fn places(config: &Path) -> Places {
    let agents = crate::agent::Config::load(config).map(|c| c.agents).unwrap_or_default();
    let mut keys: Vec<Place> = agents.iter().filter_map(|a| crate::setup::key_arg(&a.command).map(|(_, at)| place(&a.name, &at))).collect();
    keys.extend(crate::voice::cloud_key_at().map(|at| place("voice-cloud", &at)));
    Places { keys }
}

pub async fn get(State(app): State<Arc<App>>) -> Response {
    let config = app.files.config.clone();
    match tokio::task::spawn_blocking(move || places(&config)).await {
        Ok(p) => Json(p).into_response(),
        Err(_) => (axum::http::StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error": "The key places did not load."}))).into_response(),
    }
}

/// one key's place, shown under its field
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Place {
    /// the name it is kept under: voice-cloud, a model server's name, a forge's host
    pub name: String,
    pub place: Where,
    /// Kept::note: "The key is in the system keyring." or "The key is in ~/..., readable only by you."
    pub note: String,
}

/// In the system keyring, In a file only you can read
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Where {
    Keyring,
    File,
}

/// the place of a key from what a config holds for it (`keyring:<name>` or a file path)
pub fn place(name: &str, at: &str) -> Place {
    let kept = match at.strip_prefix("keyring:") {
        Some(n) => Kept::Keyring(n.into()),
        None => Kept::File(crate::projects::expand(at)),
    };
    let place = if matches!(kept, Kept::Keyring(_)) { Where::Keyring } else { Where::File };
    Place { name: name.into(), place, note: kept.note() }
}

/// What a key field sends inside its form. A form with an empty key keeps the key it has. `file_ok` is the person's
/// yes to a file and is sent only after an Ask.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[allow(dead_code, reason = "until GET /keys.json and the shared forms use it")]
pub struct KeyIn {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub file_ok: bool,
}

/// The answer (200) when there is no keyring and no yes yet: the page shows `ask` with Yes and No, and on Yes sends
/// the same form again with file_ok. Nothing was saved.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[allow(dead_code, reason = "until GET /keys.json and the shared forms use it")]
pub struct Ask {
    pub ask: String,
    /// always true; the page tells this answer apart by it
    pub no_keyring: bool,
}

#[allow(dead_code, reason = "until GET /keys.json and the shared forms use it")]
impl Ask {
    pub fn new(why: &str) -> Ask {
        Ask { ask: format!("{why} Keep the key in a file only you can read instead?"), no_keyring: true }
    }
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

/// removes what hi.ai kept at `at` (`keyring:<name>` or its own file); a file of the person's is never touched.
/// Best effort: a leftover entry is not worth failing a removal for.
pub fn forget(at: &str) {
    match at.strip_prefix("keyring:") {
        Some(_) if no_ring_in_tests() => {}
        Some(name) => {
            let _ = off_runtime(|| keyring::Entry::new(SERVICE, name).and_then(|e| e.delete_credential()).map_err(|e| e.to_string()));
        }
        None => {
            let file = crate::projects::expand(at);
            if file.parent() == own_file("x").parent() && file.file_name().is_some_and(|n| n.to_string_lossy().starts_with("hi-ai-")) {
                let _ = fs::remove_file(file);
            }
        }
    }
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

/// this module's routes; main.rs merges them into the listener, behind its doors
pub(crate) fn routes() -> axum::Router<std::sync::Arc<crate::App>> {
    use axum::routing::get;
    axum::Router::new().route("/keys.json", get(self::get))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forget_removes_only_hi_ais_own_file() {
        let own = keep_file("provider-z-headers", "X-A: 1").unwrap();
        assert!(own.exists());
        forget(&own.display().to_string());
        assert!(!own.exists());
        let theirs = own.with_file_name("other-program-key");
        fs::write(&theirs, "k").unwrap();
        forget(&theirs.display().to_string());
        assert!(theirs.exists(), "a file of the person's stays");
        let _ = fs::remove_file(theirs);
    }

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

    #[test]
    fn the_places_answer_never_holds_a_key_value() {
        let d = crate::agent::tests::tmp("keys-places");
        let secret = "sk-test-secret-value";
        let file = d.join("k");
        fs::write(&file, format!("{secret}\n")).unwrap();
        let config = d.join("agents.json");
        let cfg = serde_json::json!({"agents": [
            {"name": "provider-a", "command": ["hi-ai", "ask", "--key-file", file.display().to_string()]},
            {"name": "keyed", "command": ["hi-ai", "ask", "--key-in", "keyring:provider-b"]},
            {"name": "no-key", "command": ["hi-ai", "ask"]}
        ]});
        fs::write(&config, cfg.to_string()).unwrap();
        let p = places(&config);
        assert!(!serde_json::to_string(&p).unwrap().contains(secret), "no key value in the answer");
        let named: Vec<(&str, Where)> = p.keys.iter().map(|k| (k.name.as_str(), k.place)).collect();
        assert!(named.contains(&("provider-a", Where::File)) && named.contains(&("keyed", Where::Keyring)));
        assert!(!named.iter().any(|(n, _)| *n == "no-key"), "an agent without a key has no place");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn pages_see_the_place_never_the_key() {
        let p: Places = crate::fixture::round_trip("contracts/keys.json");
        assert!(p.keys.iter().all(|k| !k.note.contains("sk-")), "a fixture holds no key");
        assert_eq!(place("voice-cloud", "keyring:voice-cloud"), Place { name: "voice-cloud".into(), place: Where::Keyring, note: "The key is in the system keyring.".into() });
        let home = crate::budget::home_dir().join(".config/api-keys/hi-ai-forge");
        let f = place("forge", &home.display().to_string());
        assert_eq!((f.place, f.note.as_str()), (Where::File, "The key is in ~/.config/api-keys/hi-ai-forge, readable only by you."));
        // the ask the model server and voice forms send today, so the shared type changes no page
        assert_eq!(serde_json::to_value(Ask::new("No keyring.")).unwrap(), serde_json::json!({"ask": "No keyring. Keep the key in a file only you can read instead?", "no_keyring": true}));
        let k: KeyIn = serde_json::from_str("{}").unwrap();
        assert_eq!(k, KeyIn::default(), "both fields may be left out");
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
