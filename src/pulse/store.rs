//! The queue on disk, so counts survive restarts and time without a network.
//!
//! Each process writes its own `queue-<writer>.json` and holds an exclusive
//! lock on `queue-<writer>.lock` while it lives. A file whose lock is free has
//! lost its owner, and another process of the same app may upload it. A file is
//! written under a temporary name and renamed, so it is never half written.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::lock;
use super::recorder::Entry;

/// The most the queue of one app may hold.
pub(crate) const MAX_BYTES: u64 = 1024 * 1024;
/// A lock or temporary file with no queue is left alone this long, so a process
/// that is just starting is not disturbed.
const LEFTOVER_AGE: Duration = Duration::from_secs(3_600);
const SCHEMA: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Queue {
    schema: u32,
    pub(crate) writer_id: Uuid,
    /// The publishable key these were recorded under, which they are sent with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) key: Option<String>,
    pub(crate) entries: Vec<Entry>,
}

pub(crate) struct Store {
    dir: PathBuf,
    writer_id: Uuid,
    /// Held from the first write until the process ends.
    lock: Option<File>,
}

/// The queue of a process that has gone, locked while it is being uploaded.
pub(crate) struct Orphan {
    pub(crate) queue: Queue,
    path: PathBuf,
    _lock: File,
}

fn lock_path(queue: &Path) -> PathBuf {
    queue.with_extension("lock")
}

fn open_lock(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
}

/// Write `bytes` beside `path`, then move them into place.
fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, bytes)?;
    fs::rename(&temporary, path)
}

fn remove(path: &Path) {
    if let Err(error) = fs::remove_file(path) {
        if error.kind() != io::ErrorKind::NotFound {
            log::debug!("pulse: could not remove a queue file: {error}");
        }
    }
}

/// Serialize, dropping the oldest entries until the file fits.
fn encode(queue: &mut Queue) -> io::Result<Vec<u8>> {
    loop {
        let bytes = serde_json::to_vec(queue)?;
        if bytes.len() as u64 <= MAX_BYTES || queue.entries.is_empty() {
            return Ok(bytes);
        }
        // Entries are oldest first. Drop a tenth at a time to converge quickly.
        let excess = (queue.entries.len() / 10).max(1);
        queue.entries.drain(..excess);
    }
}

impl Store {
    pub(crate) fn open(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        Ok(Self {
            dir: dir.to_path_buf(),
            writer_id: Uuid::new_v4(),
            lock: None,
        })
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    pub(crate) fn writer_id(&self) -> Uuid {
        self.writer_id
    }

    fn own_path(&self) -> PathBuf {
        self.dir.join(format!("queue-{}.json", self.writer_id))
    }

    /// A random id for this installation, made once and kept in the directory.
    pub(crate) fn install_id(&self) -> io::Result<String> {
        let guard = open_lock(&self.dir.join("install.guard"))?;
        lock::lock(&guard)?;
        let path = self.dir.join("install-id");
        if let Ok(id) = fs::read_to_string(&path) {
            if Uuid::parse_str(id.trim()).is_ok() {
                return Ok(id.trim().to_string());
            }
        }
        let id = Uuid::new_v4().to_string();
        replace(&path, id.as_bytes())?;
        Ok(id)
    }

    /// Write this process's queue. With nothing to keep, the file goes.
    pub(crate) fn save(&mut self, key: Option<&str>, entries: Vec<Entry>) -> io::Result<()> {
        let path = self.own_path();
        if entries.is_empty() {
            remove(&path);
            return Ok(());
        }
        if self.lock.is_none() {
            let lock = open_lock(&lock_path(&path))?;
            lock::lock(&lock)?;
            self.lock = Some(lock);
        }
        let mut queue = Queue {
            schema: SCHEMA,
            writer_id: self.writer_id,
            key: key.map(str::to_string),
            entries,
        };
        replace(&path, &encode(&mut queue)?)
    }

    /// Queue files other than this process's, oldest first.
    fn others(&self) -> Vec<(SystemTime, u64, PathBuf)> {
        let own = self.own_path();
        let mut found: Vec<_> = self
            .files("json")
            .filter(|path| *path != own)
            .filter_map(|path| {
                let metadata = fs::metadata(&path).ok()?;
                Some((metadata.modified().ok()?, metadata.len(), path))
            })
            .collect();
        found.sort();
        found
    }

    fn files(&self, extension: &'static str) -> impl Iterator<Item = PathBuf> {
        fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(move |path| {
                path.extension().is_some_and(|found| found == extension)
                    && path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with("queue-"))
            })
    }

    /// Claim the queues whose owners have gone. Unreadable ones are deleted,
    /// as are the oldest when the directory holds more than [`MAX_BYTES`].
    pub(crate) fn orphans(&self) -> Vec<Orphan> {
        self.sweep();
        let others = self.others();
        let mut total: u64 = others.iter().map(|(_, bytes, _)| bytes).sum();
        let mut orphans = Vec::new();
        for (_, bytes, path) in others {
            let Ok(lock) = open_lock(&lock_path(&path)) else {
                continue;
            };
            if lock::try_lock(&lock).is_err() {
                continue;
            }
            let queue = fs::read(&path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Queue>(&bytes).ok())
                .filter(|queue| queue.schema == SCHEMA);
            match queue {
                Some(queue) if total <= MAX_BYTES => orphans.push(Orphan {
                    queue,
                    path,
                    _lock: lock,
                }),
                _ => {
                    total = total.saturating_sub(bytes);
                    remove(&path);
                    remove(&lock_path(&path));
                }
            }
        }
        orphans
    }

    /// Remove lock and temporary files that no queue needs any more.
    fn sweep(&self) {
        let old = |path: &Path| {
            fs::metadata(path)
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| modified.elapsed().ok())
                .is_some_and(|age| age > LEFTOVER_AGE)
        };
        for path in self.files("tmp").filter(|path| old(path)) {
            remove(&path);
        }
        for path in self.files("lock") {
            if path.with_extension("json").exists() || !old(&path) {
                continue;
            }
            if open_lock(&path).is_ok_and(|lock| lock::try_lock(&lock).is_ok()) {
                remove(&path);
            }
        }
    }

    /// Delete everything queued, by any process of this app.
    pub(crate) fn clear(&self) {
        for extension in ["json", "tmp"] {
            for path in self.files(extension) {
                remove(&path);
            }
        }
    }
}

impl Orphan {
    /// Keep what is still to be sent; with nothing left, the files go.
    pub(crate) fn save(&mut self, entries: Vec<Entry>) -> io::Result<()> {
        if entries.is_empty() {
            remove(&self.path);
            remove(&lock_path(&self.path));
            self.queue.entries.clear();
            return Ok(());
        }
        self.queue.entries = entries;
        replace(&self.path, &encode(&mut self.queue)?)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::pulse::recorder::{Bucket, Entry};

    /// A directory removed when the test ends.
    pub(crate) struct TempDir(pub(crate) PathBuf);

    impl TempDir {
        pub(crate) fn new() -> Self {
            Self(std::env::temp_dir().join(format!("onde-pulse-{}", Uuid::new_v4())))
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn entry(start: i64) -> Entry {
        Entry {
            bucket: Bucket {
                start,
                model: "owner/name".to_string(),
                seq: 1,
                loads: 1,
                ..Bucket::default()
            },
            sent: 0,
        }
    }

    #[test]
    fn a_queue_is_claimed_only_after_its_owner_has_gone() {
        let dir = TempDir::new();
        let mut writer = Store::open(&dir.0).unwrap();
        writer.save(Some("onde_pk_test"), vec![entry(300)]).unwrap();
        let reader = Store::open(&dir.0).unwrap();
        assert!(reader.orphans().is_empty(), "the writer is still alive");

        drop(writer);
        let orphans = reader.orphans();
        assert_eq!(orphans.len(), 1);
        assert_eq!(orphans[0].queue.key.as_deref(), Some("onde_pk_test"));
        assert_eq!(orphans[0].queue.entries, vec![entry(300)]);
        assert!(reader.orphans().is_empty(), "already claimed");
    }

    #[test]
    fn an_orphan_keeps_what_is_left_and_goes_when_empty() {
        let dir = TempDir::new();
        let mut writer = Store::open(&dir.0).unwrap();
        writer.save(None, vec![entry(300), entry(600)]).unwrap();
        drop(writer);
        let reader = Store::open(&dir.0).unwrap();

        reader.orphans()[0].save(vec![entry(600)]).unwrap();
        assert_eq!(reader.orphans()[0].queue.entries, vec![entry(600)]);

        reader.orphans()[0].save(Vec::new()).unwrap();
        assert!(reader.orphans().is_empty());
        assert_eq!(reader.files("lock").count(), 0);
    }

    #[test]
    fn a_crash_before_the_rename_leaves_the_last_queue_whole() {
        let dir = TempDir::new();
        let mut writer = Store::open(&dir.0).unwrap();
        writer.save(None, vec![entry(300)]).unwrap();
        fs::write(writer.own_path().with_extension("tmp"), b"{\"schema\":1,").unwrap();
        drop(writer);

        let orphans = Store::open(&dir.0).unwrap().orphans();
        assert_eq!(orphans[0].queue.entries, vec![entry(300)]);
    }

    #[test]
    fn an_unreadable_queue_is_deleted() {
        let dir = TempDir::new();
        let store = Store::open(&dir.0).unwrap();
        fs::write(dir.0.join("queue-broken.json"), b"not json").unwrap();
        assert!(store.orphans().is_empty());
        assert_eq!(store.files("json").count(), 0);
    }

    #[test]
    fn the_queue_never_outgrows_the_cap() {
        let dir = TempDir::new();
        let mut writer = Store::open(&dir.0).unwrap();
        let entries: Vec<_> = (0..12_000).map(|i| entry(i * 300)).collect();
        writer.save(None, entries).unwrap();
        assert!(fs::metadata(writer.own_path()).unwrap().len() <= MAX_BYTES);
        drop(writer);

        let orphans = Store::open(&dir.0).unwrap().orphans();
        let kept = &orphans[0].queue.entries;
        assert_eq!(kept.last().unwrap().bucket.start, 11_999 * 300);
        assert!(kept[0].bucket.start > 0, "the oldest were dropped");
    }

    #[test]
    fn clearing_leaves_no_queue() {
        let dir = TempDir::new();
        let mut gone = Store::open(&dir.0).unwrap();
        gone.save(None, vec![entry(300)]).unwrap();
        drop(gone);
        let mut live = Store::open(&dir.0).unwrap();
        live.save(None, vec![entry(600)]).unwrap();

        live.clear();
        assert_eq!(live.files("json").count(), 0);
    }

    #[test]
    fn the_install_id_is_made_once() {
        let dir = TempDir::new();
        let first = Store::open(&dir.0).unwrap().install_id().unwrap();
        assert_eq!(Store::open(&dir.0).unwrap().install_id().unwrap(), first);
        assert!(Uuid::parse_str(&first).is_ok());
    }
}
