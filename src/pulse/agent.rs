//! The queue of this process and the thread that writes and sends it.
//!
//! Recording takes one lock and a few additions. The thread does the rest: it
//! writes the queue soon after anything is recorded, sends it a few seconds
//! later, and sends what earlier processes of the same app left behind.

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use uuid::Uuid;

use super::recorder::{Entry, Recorder};
use super::store::Store;
use super::uploader::{self, Answer};
use super::wire::{self, Source};
use super::{paths, settings};

/// How long after something is recorded it is sent.
const SEND_DELAY: Duration = Duration::from_secs(10);
/// Buckets held when there is nowhere to write them.
const MAX_ENTRIES: usize = 10_000;
const DEFAULT_URL: &str = "https://cloud.ondeinference.com";

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

/// Held while files change. Taken before [`Memory`], never after.
#[derive(Default)]
struct Disk {
    store: Option<Store>,
    /// Whether the directory has been looked for.
    opened: bool,
}

#[derive(Default)]
struct Memory {
    recorder: Recorder,
    key: Option<String>,
    /// Recorded since the queue was last written.
    dirty: bool,
    send_at: Option<Instant>,
    failures: u32,
    started: bool,
    /// The queue has been deleted since sending was switched off.
    wiped: bool,
}

pub(crate) struct Agent {
    disk: Mutex<Disk>,
    memory: Mutex<Memory>,
    wake: Condvar,
    url: String,
    /// Stands in for the queue's own ids when there is no directory.
    install_id: String,
    writer_id: Uuid,
    /// Tests send by hand, without the thread.
    threaded: bool,
}

/// The agent of this process.
pub(crate) fn global() -> &'static Arc<Agent> {
    static AGENT: OnceLock<Arc<Agent>> = OnceLock::new();
    AGENT.get_or_init(|| {
        // The crate's own tests must not reach the network or a real queue.
        if cfg!(test) {
            return Arc::new(Agent::new("", None, false));
        }
        let base = std::env::var("ONDE_PULSE_URL")
            .ok()
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| DEFAULT_URL.to_string());
        let url = format!("{}/pulse/v1/reports", base.trim_end_matches('/'));
        let mut agent = Agent::new(&url, None, true);
        lock(&agent.memory).key = settings::publishable(std::env::var("ONDE_PULSE_KEY").ok());
        // Left unopened, so the default directory is made only when used.
        agent.disk = Mutex::new(Disk::default());
        Arc::new(agent)
    })
}

impl Agent {
    /// An agent writing to `dir`, or keeping everything in memory.
    fn new(url: &str, dir: Option<PathBuf>, threaded: bool) -> Self {
        Self {
            disk: Mutex::new(Disk {
                store: dir.and_then(|dir| open(&dir)),
                opened: true,
            }),
            memory: Mutex::default(),
            wake: Condvar::new(),
            url: url.to_string(),
            install_id: Uuid::new_v4().to_string(),
            writer_id: Uuid::new_v4(),
            threaded,
        }
    }

    fn disk(&self) -> MutexGuard<'_, Disk> {
        let mut disk = lock(&self.disk);
        if !disk.opened {
            disk.opened = true;
            disk.store = paths::default_dir().and_then(|dir| open(&dir));
        }
        disk
    }

    /// Count something that just happened, unless sending is switched off.
    pub(crate) fn record(self: &Arc<Self>, add: impl FnOnce(&mut Recorder, i64)) {
        if super::switched_off() {
            if !std::mem::replace(&mut lock(&self.memory).wiped, true) {
                self.clear();
            }
            return;
        }
        let mut memory = lock(&self.memory);
        memory.wiped = false;
        add(&mut memory.recorder, now());
        while memory.recorder.len() > MAX_ENTRIES {
            memory.recorder.drop_oldest();
        }
        memory.dirty = true;
        memory
            .send_at
            .get_or_insert_with(|| Instant::now() + SEND_DELAY);
        if self.threaded && !memory.started {
            let agent = self.clone();
            memory.started = std::thread::Builder::new()
                .name("onde-pulse".to_string())
                .spawn(move || agent.run())
                .is_ok();
        }
        drop(memory);
        self.wake.notify_one();
    }

    /// Write the queue. The network is not touched.
    pub(crate) fn persist(&self) {
        if super::switched_off() {
            return;
        }
        let mut disk = self.disk();
        self.write(&mut disk);
    }

    fn write(&self, disk: &mut Disk) {
        let Some(store) = disk.store.as_mut() else {
            return;
        };
        let (key, entries) = {
            let memory = lock(&self.memory);
            let entries = memory.recorder.entries().cloned().collect();
            (memory.key.clone(), entries)
        };
        if let Err(error) = store.save(key.as_deref(), entries) {
            log::debug!("pulse: could not write the queue: {error}");
        }
    }

    /// Delete everything queued, in memory and on disk.
    pub(crate) fn clear(&self) {
        let disk = self.disk();
        let mut memory = lock(&self.memory);
        memory.recorder.clear();
        memory.dirty = false;
        memory.send_at = None;
        if let Some(store) = disk.store.as_ref() {
            store.clear();
        }
    }

    /// Keep the queue in `dir` from now on.
    pub(crate) fn set_dir(&self, dir: PathBuf) {
        {
            let mut disk = lock(&self.disk);
            // What this process wrote elsewhere is written again in `dir`.
            if let Some(store) = disk.store.as_mut() {
                let _ = store.save(None, Vec::new());
            }
            disk.opened = true;
            disk.store = open(&dir);
        }
        if super::switched_off() {
            self.clear();
        } else {
            self.persist();
        }
    }

    /// Report what comes next under `key`. What is already queued stays with
    /// the key it was recorded under.
    pub(crate) fn set_key(&self, key: Option<String>) {
        let mut disk = self.disk();
        if lock(&self.memory).key == key {
            return;
        }
        self.write(&mut disk);
        // Leave the written file to be sent like that of a finished process,
        // and start another. Without a directory the entries stay in memory.
        let rotated = disk.store.as_ref().and_then(|store| open(store.dir()));
        let mut memory = lock(&self.memory);
        if let Some(store) = rotated {
            disk.store = Some(store);
            memory.recorder.clear();
        }
        memory.key = key;
        memory.failures = 0;
        if memory.send_at.is_some() {
            memory.send_at = Some(Instant::now() + SEND_DELAY);
        }
        drop(memory);
        self.wake.notify_one();
    }

    #[cfg(all(test, onde_native))]
    pub(crate) fn bucket(&self, model: &str) -> Option<super::recorder::Bucket> {
        lock(&self.memory)
            .recorder
            .entries()
            .filter(|entry| entry.bucket.model == model)
            .last()
            .map(|entry| entry.bucket.clone())
    }

    fn run(self: Arc<Self>) {
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            log::debug!("pulse: no runtime, so nothing is sent");
            return;
        };
        loop {
            let (write, send) = self.wait();
            if write {
                self.persist();
            }
            if send {
                let again = runtime.block_on(self.send());
                if let Some(wait) = again {
                    lock(&self.memory).send_at = Some(Instant::now() + wait);
                }
            }
        }
    }

    /// Sleep until there is something to write or to send.
    fn wait(&self) -> (bool, bool) {
        let mut memory = lock(&self.memory);
        loop {
            let now = Instant::now();
            let send = memory.send_at.is_some_and(|at| at <= now);
            if send {
                memory.send_at = None;
            }
            // Taken here, so that work with nothing to write to is not found
            // again and again.
            let write = std::mem::take(&mut memory.dirty);
            if write || send {
                return (write, send);
            }
            memory = match memory.send_at {
                Some(at) => {
                    self.wake
                        .wait_timeout(memory, at - now)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
                None => self
                    .wake
                    .wait(memory)
                    .unwrap_or_else(PoisonError::into_inner),
            };
        }
    }

    /// Send what is queued. Returns how long to wait before trying again, or
    /// `None` when nothing is left to do.
    async fn send(&self) -> Option<Duration> {
        if super::switched_off() || self.url.is_empty() {
            return None;
        }
        let client = uploader::client()?;
        let mut refused = false;

        // This process's queue.
        let (install_id, writer_id) = {
            let disk = self.disk();
            let store = disk.store.as_ref();
            let install_id = settings::edge_id()
                .or_else(|| store.and_then(|store| store.install_id().ok()))
                .unwrap_or_else(|| self.install_id.clone());
            (install_id, store.map_or(self.writer_id, Store::writer_id))
        };
        let (key, batches) = {
            let mut memory = lock(&self.memory);
            memory.recorder.prune(now());
            let source = Source {
                install_id: &install_id,
                writer_id,
            };
            (
                memory.key.clone(),
                wire::batches(source, memory.recorder.entries()),
            )
        };
        for batch in batches {
            if super::switched_off() {
                return None;
            }
            match uploader::post(&client, &self.url, key.as_deref(), batch.body).await {
                Answer::Accepted => {
                    let mut memory = lock(&self.memory);
                    memory.failures = 0;
                    memory.recorder.acknowledge(&batch.acks, now());
                }
                Answer::Refused => lock(&self.memory).recorder.remove(&batch.acks),
                Answer::UnknownKey => {
                    refused = true;
                    break;
                }
                Answer::Busy(wait) => return Some(wait),
                Answer::Failed => return Some(self.failed()),
            }
        }
        self.persist();

        // What finished processes left.
        let orphans = self.disk().store.as_ref().map(Store::orphans);
        for mut orphan in orphans.unwrap_or_default() {
            let mut rest = Recorder::default();
            rest.restore(orphan.queue.entries.clone());
            rest.prune(now());
            let source = Source {
                install_id: &install_id,
                writer_id: orphan.queue.writer_id,
            };
            let batches = wire::batches(source, rest.entries());
            let key = orphan.queue.key.clone();
            let mut wait = None;
            for batch in batches {
                if super::switched_off() {
                    return None;
                }
                match uploader::post(&client, &self.url, key.as_deref(), batch.body).await {
                    Answer::Accepted => rest.acknowledge(&batch.acks, now()),
                    Answer::Refused => rest.remove(&batch.acks),
                    Answer::UnknownKey => {
                        refused = true;
                        break;
                    }
                    Answer::Busy(after) => {
                        wait = Some(after);
                        break;
                    }
                    Answer::Failed => {
                        wait = Some(self.failed());
                        break;
                    }
                }
            }
            {
                // Not after `set_sending(false)` has deleted the files.
                let _disk = self.disk();
                if super::switched_off() {
                    return None;
                }
                let entries: Vec<Entry> = rest.entries().cloned().collect();
                if let Err(error) = orphan.save(entries) {
                    log::debug!("pulse: could not write a queue: {error}");
                }
            }
            if wait.is_some() {
                return wait;
            }
        }

        if refused {
            static WARNED: std::sync::Once = std::sync::Once::new();
            WARNED.call_once(|| {
                log::warn!("pulse: the publishable key was refused; reports are kept for later")
            });
            return Some(uploader::MAX_DELAY);
        }
        None
    }

    fn failed(&self) -> Duration {
        let mut memory = lock(&self.memory);
        memory.failures = memory.failures.saturating_add(1);
        uploader::backoff(memory.failures, Uuid::new_v4().as_bytes()[0])
    }
}

fn open(dir: &std::path::Path) -> Option<Store> {
    Store::open(dir)
        .map_err(|error| log::debug!("pulse: no queue directory: {error}"))
        .ok()
}

#[cfg(test)]
mod tests;
