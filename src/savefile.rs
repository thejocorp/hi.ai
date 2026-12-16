//! Files hi.ai keeps, replaced in one step: the bytes go to a temp file beside the file and a rename puts them in
//! place, so a reader, a crash or a full disk leaves the old file or the new one, never half of it.

use serde::{de::DeserializeOwned, Serialize};
use std::{
    fs, io,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

/// writes `bytes` as `path` in one step; its folder is made first
pub fn write(path: &Path, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = path.file_name().ok_or_else(|| io::Error::other(format!("{} is not a file", path.display())))?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    // hidden, and one per process and call, so two writers never share a temp file
    let tmp = path.with_file_name(format!(".{}.{}-{}.tmp", name.to_string_lossy(), std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    fs::write(&tmp, bytes).and_then(|()| fs::rename(&tmp, path)).inspect_err(|_| {
        // the write already failed and says why; a temp file that cannot go either is only clutter
        let _ = fs::remove_file(&tmp);
    })
}

/// a JSON file read as `T`; a missing or broken file gives `T`'s default
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> T {
    fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

/// `value` as indented JSON with a closing newline, written in one step
pub fn save<T: Serialize + ?Sized>(path: &Path, value: &T) -> io::Result<()> {
    let mut body = serde_json::to_vec_pretty(value)?;
    body.push(b'\n');
    write(path, body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::tests::tmp;

    fn names(dir: &Path) -> Vec<String> {
        let mut found: Vec<String> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        found.sort();
        found
    }

    #[test]
    fn save_makes_the_folder_and_load_reads_it_back() {
        let file = tmp("savefile-round").join("deep").join("settings.json");
        save(&file, &vec![1, 2]).unwrap();
        assert_eq!(load::<Vec<u32>>(&file), [1, 2]);
        assert!(fs::read_to_string(&file).unwrap().ends_with("]\n"));
        assert_eq!(names(file.parent().unwrap()), ["settings.json"]);
    }

    #[test]
    fn write_replaces_the_whole_file() {
        let file = tmp("savefile-replace").join("note.md");
        write(&file, "a long first text").unwrap();
        write(&file, "short").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "short");
    }

    #[test]
    fn a_failed_write_keeps_what_was_there_and_leaves_no_temp_file() {
        let dir = tmp("savefile-fail");
        let taken = dir.join("taken");
        fs::create_dir_all(taken.join("inside")).unwrap();
        assert!(write(&taken, "text").is_err());
        assert!(taken.join("inside").is_dir());
        assert_eq!(names(&dir), ["taken"]);
    }

    #[test]
    fn a_missing_or_broken_file_loads_as_the_default() {
        let dir = tmp("savefile-broken");
        assert_eq!(load::<Vec<u32>>(&dir.join("missing.json")), Vec::<u32>::new());
        fs::write(dir.join("half.json"), "[1, 2").unwrap();
        assert_eq!(load::<Vec<u32>>(&dir.join("half.json")), Vec::<u32>::new());
    }
}
