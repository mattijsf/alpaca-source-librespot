// SPDX-License-Identifier: GPL-3.0-or-later

//! The folder this source keeps things in between runs: who is signed in, and what it
//! fetched of the library. Alpaca names the folder in `ALPACA_SOURCE_DATA`; it is apart
//! from the program's folder, so a newer copy of the program finds it as it was.
//!
//! Everything in it is the listener's alone: on a Unix a folder is made with mode 0700
//! and a file with 0600. A file is written beside its place and then moved there, so a
//! run that is stopped half way leaves the file that was there.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Numbers the files being written, so two writes of the same file at once each write
/// a file of their own before one is moved into place.
static WRITES: AtomicU64 = AtomicU64::new(0);

/// The name in the environment of the folder Alpaca gives a source.
pub const DATA: &str = "ALPACA_SOURCE_DATA";

/// The folder, and the files in it by name.
#[derive(Debug, Clone)]
pub struct Store {
    folder: PathBuf,
}

impl Store {
    /// The folder Alpaca named, or with none `data` beside the program.
    pub fn open() -> Result<Store, String> {
        let named = std::env::var_os(DATA).filter(|folder| !folder.is_empty());
        let folder = match named {
            Some(folder) => PathBuf::from(folder),
            None => {
                let program = std::env::current_exe().map_err(|e| e.to_string())?;
                let beside = program.parent().ok_or("the program is in no folder")?;
                beside.join("data")
            }
        };
        Ok(Store::at(&folder))
    }

    /// The store in `folder`, which is made when something is first kept.
    pub fn at(folder: &Path) -> Store {
        Store {
            folder: folder.to_path_buf(),
        }
    }

    /// The folder itself.
    #[cfg(test)]
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The file kept as `name`: a name, or folders and a name with `/` between.
    pub fn file(&self, name: &str) -> PathBuf {
        self.folder.join(name)
    }

    /// What is kept as `name`, when it is there and is text.
    pub fn read(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.file(name)).ok()
    }

    /// How long ago `name` was kept; `None` when it is not there.
    pub fn age(&self, name: &str) -> Option<Duration> {
        let kept = fs::metadata(self.file(name)).ok()?.modified().ok()?;
        Some(kept.elapsed().unwrap_or_default())
    }

    /// Keeps `bytes` as `name`, for the listener alone.
    pub fn keep(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let file = self.file(name);
        let said = |e: std::io::Error| format!("could not keep {name}: {e}");
        if let Some(folder) = file.parent() {
            make(folder).map_err(said)?;
        }
        let write = WRITES.fetch_add(1, Ordering::Relaxed);
        let mut part = file.clone().into_os_string();
        part.push(format!(".{write}.part"));
        let part = PathBuf::from(part);
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut writing = options.open(&part).map_err(said)?;
        writing.write_all(bytes).map_err(said)?;
        writing.sync_all().map_err(said)?;
        drop(writing);
        fs::rename(&part, &file).map_err(said)
    }

    /// Makes the folder `name` in the store, for the listener alone, for what another
    /// program writes there.
    pub fn make(&self, name: &str) -> Result<(), String> {
        make(&self.file(name)).map_err(|e| format!("could not make {name}: {e}"))
    }

    /// Makes what is kept as `name` the listener's alone, where another program wrote it.
    pub fn restrict(&self, name: &str) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(self.file(name), fs::Permissions::from_mode(0o600));
        }
        #[cfg(not(unix))]
        let _ = name;
    }

    /// Takes away what is kept as `name`: a file, or a folder with all in it.
    pub fn forget(&self, name: &str) {
        let file = self.file(name);
        if file.is_dir() {
            let _ = fs::remove_dir_all(file);
        } else {
            let _ = fs::remove_file(file);
        }
    }
}

/// Makes `folder` and those above it that are not there, for the listener alone.
fn make(folder: &Path) -> std::io::Result<()> {
    if folder.is_dir() {
        return Ok(());
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> Store {
        let folder =
            std::env::temp_dir().join(format!("source-store-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        Store::at(&folder)
    }

    #[test]
    fn what_is_kept_is_read_back_and_forgotten() {
        let store = scratch("kept");
        assert_eq!(store.read("who.txt"), None);
        store.keep("who.txt", b"A Listener").unwrap();
        store
            .keep("library/tracks.txt", b"track\tx\tA Song\n")
            .unwrap();
        assert_eq!(store.read("who.txt").as_deref(), Some("A Listener"));
        assert_eq!(
            store.read("library/tracks.txt").as_deref(),
            Some("track\tx\tA Song\n")
        );
        assert!(store.age("who.txt").unwrap() < Duration::from_secs(60));
        // kept again, it is what was kept last, and nothing half written stays
        store.keep("who.txt", b"Another").unwrap();
        assert_eq!(store.read("who.txt").as_deref(), Some("Another"));
        let left = std::fs::read_dir(store.folder()).unwrap();
        let names: Vec<String> = left
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.iter().all(|name| !name.ends_with(".part")),
            "{names:?}"
        );
        store.forget("library");
        assert_eq!(store.read("library/tracks.txt"), None);
        store.forget("who.txt");
        assert_eq!(store.read("who.txt"), None);
        assert_eq!(store.age("who.txt"), None);
    }

    #[test]
    fn writes_of_one_file_at_once_each_leave_it_whole() {
        let store = scratch("at-once");
        let writers: Vec<_> = (0..8u8)
            .map(|n| {
                let store = store.clone();
                std::thread::spawn(move || {
                    let text = vec![b'a' + n; 64 * 1024];
                    store.keep("library/known.txt", &text)
                })
            })
            .collect();
        for writer in writers {
            writer.join().unwrap().unwrap();
        }
        let kept = store.read("library/known.txt").unwrap();
        assert_eq!(kept.len(), 64 * 1024);
        assert!(kept.bytes().all(|byte| byte == kept.as_bytes()[0]));
    }

    #[cfg(unix)]
    #[test]
    fn what_is_kept_is_the_listeners_alone() {
        use std::os::unix::fs::PermissionsExt;
        let store = scratch("alone");
        store.keep("account/credentials.json", b"{}").unwrap();
        let mode = |file: &Path| fs::metadata(file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&store.file("account/credentials.json")), 0o600);
        assert_eq!(mode(&store.file("account")), 0o700);
        assert_eq!(mode(store.folder()), 0o700);
        // a folder for another program to write in, and a file one wrote, as librespot
        // does its credential
        store.make("other").unwrap();
        assert_eq!(mode(&store.file("other")), 0o700);
        let loose = store.file("account/loose.json");
        fs::write(&loose, b"{}").unwrap();
        fs::set_permissions(&loose, fs::Permissions::from_mode(0o644)).unwrap();
        store.restrict("account/loose.json");
        assert_eq!(mode(&loose), 0o600);
    }
}
