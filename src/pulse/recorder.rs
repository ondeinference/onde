//! Counts kept on the device: one bucket per model per five minutes. Nothing
//! here does I/O, so recording costs the inference path a few additions.
//!
//! A bucket holds totals, not events. It is uploaded whole with a sequence
//! number, and the server keeps the highest one it has seen, so a report that
//! arrives twice or late changes nothing.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Seconds one bucket covers.
pub(crate) const BUCKET_SECONDS: i64 = 300;
/// Counts in a histogram: 28 bounds and one for everything above.
pub(crate) const HISTOGRAM_LEN: usize = 29;
/// The server refuses buckets older than this.
pub(crate) const MAX_AGE_SECONDS: i64 = 30 * 86_400;

// The server rejects a whole bucket above these, so stop counting at them.
const MAX_REPLIES: u64 = 3_000;
const MAX_LOADS: u64 = 100;
const MAX_SUM: u64 = 10_000_000;
const MAX_MODEL_LEN: usize = 200;

/// The upper bound, in milliseconds, of histogram slot `index`: `10 * 2^(i/2)`.
/// The server reads percentiles back with the same formula.
pub(crate) fn bound_ms(index: usize) -> u64 {
    let index = index.min(HISTOGRAM_LEN - 2) as i32;
    (10.0 * 2f64.powf(f64::from(index) / 2.0)).floor() as u64
}

fn slot(ms: u64) -> usize {
    (0..HISTOGRAM_LEN - 1)
        .find(|&index| ms <= bound_ms(index))
        .unwrap_or(HISTOGRAM_LEN - 1)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Histogram(pub(crate) [u32; HISTOGRAM_LEN]);

impl Histogram {
    fn add(&mut self, ms: u64) {
        let count = &mut self.0[slot(ms)];
        *count = count.saturating_add(1);
    }

    fn is_empty(&self) -> bool {
        self.0.iter().all(|count| *count == 0)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Replies {
    #[serde(default)]
    pub(crate) success: u64,
    #[serde(default)]
    pub(crate) cancelled: u64,
    #[serde(default)]
    pub(crate) error: u64,
}

impl Replies {
    pub(crate) fn total(&self) -> u64 {
        self.success + self.cancelled + self.error
    }
}

/// One model's totals for one window, as the server reads them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Bucket {
    /// Unix seconds, a multiple of [`BUCKET_SECONDS`].
    pub(crate) start: i64,
    pub(crate) model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) country: Option<String>,
    /// Rises each time the bucket changes.
    pub(crate) seq: u32,
    #[serde(default)]
    pub(crate) replies: Replies,
    #[serde(default, skip_serializing_if = "Histogram::is_empty")]
    pub(crate) ttft_ms: Histogram,
    #[serde(default, skip_serializing_if = "Histogram::is_empty")]
    pub(crate) reply_ms: Histogram,
    #[serde(default)]
    pub(crate) loads: u64,
    #[serde(default, skip_serializing_if = "Histogram::is_empty")]
    pub(crate) load_ms: Histogram,
    #[serde(default)]
    pub(crate) completion_tokens: u64,
    #[serde(default)]
    pub(crate) generation_ms: u64,
}

/// A bucket and how far the server has it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Entry {
    #[serde(flatten)]
    pub(crate) bucket: Bucket,
    /// The last `seq` the server answered for; 0 before the first upload.
    #[serde(default)]
    pub(crate) sent: u32,
}

impl Entry {
    pub(crate) fn unsent(&self) -> bool {
        self.bucket.seq > self.sent
    }
}

/// Names one snapshot of a bucket, to say the server has answered for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ack {
    pub(crate) start: i64,
    pub(crate) model: String,
    pub(crate) seq: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Success,
    Cancelled,
    Error,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Reply {
    pub(crate) status: Status,
    pub(crate) duration_ms: u64,
    pub(crate) ttft_ms: Option<u64>,
    /// Zero when the engine does not report them.
    pub(crate) completion_tokens: u64,
    pub(crate) generation_ms: u64,
}

/// The buckets not yet finished with, oldest first.
#[derive(Debug, Default)]
pub(crate) struct Recorder {
    entries: BTreeMap<(i64, String), Entry>,
}

impl Recorder {
    pub(crate) fn reply(&mut self, now: i64, model: &str, country: Option<&str>, reply: Reply) {
        let bucket = self.bucket(now, model, country);
        if bucket.replies.total() >= MAX_REPLIES {
            return;
        }
        match reply.status {
            Status::Success => bucket.replies.success += 1,
            Status::Cancelled => bucket.replies.cancelled += 1,
            Status::Error => bucket.replies.error += 1,
        }
        bucket.reply_ms.add(reply.duration_ms);
        if let Some(ttft) = reply.ttft_ms {
            bucket.ttft_ms.add(ttft);
        }
        bucket.completion_tokens = bucket
            .completion_tokens
            .saturating_add(reply.completion_tokens)
            .min(MAX_SUM);
        bucket.generation_ms = bucket
            .generation_ms
            .saturating_add(reply.generation_ms)
            .min(MAX_SUM);
        bucket.seq += 1;
    }

    pub(crate) fn load(&mut self, now: i64, model: &str, country: Option<&str>, load_ms: u64) {
        let bucket = self.bucket(now, model, country);
        if bucket.loads >= MAX_LOADS {
            return;
        }
        bucket.loads += 1;
        bucket.load_ms.add(load_ms);
        bucket.seq += 1;
    }

    fn bucket(&mut self, now: i64, model: &str, country: Option<&str>) -> &mut Bucket {
        let start = now - now.rem_euclid(BUCKET_SECONDS);
        let model = model_id(model);
        let entry = self
            .entries
            .entry((start, model.clone()))
            .or_insert_with(|| Entry {
                bucket: Bucket {
                    start,
                    model,
                    ..Bucket::default()
                },
                sent: 0,
            });
        entry.bucket.country = country.map(str::to_string);
        &mut entry.bucket
    }

    /// Put back entries read from a queue file.
    pub(crate) fn restore(&mut self, entries: impl IntoIterator<Item = Entry>) {
        for entry in entries {
            let key = (entry.bucket.start, entry.bucket.model.clone());
            self.entries.insert(key, entry);
        }
    }

    pub(crate) fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.values()
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }

    /// Drop buckets the server would refuse, and those it has in full whose
    /// window has closed.
    pub(crate) fn prune(&mut self, now: i64) {
        self.entries.retain(|(start, _), entry| {
            *start >= now - MAX_AGE_SECONDS + BUCKET_SECONDS
                && (entry.unsent() || start + BUCKET_SECONDS > now)
        });
    }

    /// Drop the oldest bucket. `false` when there is none.
    pub(crate) fn drop_oldest(&mut self) -> bool {
        self.entries.pop_first().is_some()
    }

    /// The server will never take these, so stop holding them.
    pub(crate) fn remove(&mut self, acks: &[Ack]) {
        for ack in acks {
            self.entries.remove(&(ack.start, ack.model.clone()));
        }
    }

    /// The server has answered for these snapshots. A bucket whose window has
    /// closed can no longer change, so it is done with.
    pub(crate) fn acknowledge(&mut self, acks: &[Ack], now: i64) {
        for ack in acks {
            let key = (ack.start, ack.model.clone());
            let Some(entry) = self.entries.get_mut(&key) else {
                continue;
            };
            entry.sent = entry.sent.max(ack.seq);
            if ack.start + BUCKET_SECONDS <= now && !entry.unsent() {
                self.entries.remove(&key);
            }
        }
    }
}

/// A Hugging Face repository id, `owner/name`. Anything else, such as a path on
/// someone's disk, is reported as `local`.
pub(crate) fn model_id(raw: &str) -> String {
    let part = |part: &str| {
        !part.is_empty()
            && !part.starts_with('.')
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    match raw.split_once('/') {
        Some((owner, name)) if raw.len() <= MAX_MODEL_LEN && part(owner) && part(name) => {
            raw.to_string()
        }
        _ => "local".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_788_525_600;
    const MODEL: &str = "bartowski/Qwen2.5-1.5B-Instruct-GGUF";

    fn reply(duration_ms: u64) -> Reply {
        Reply {
            status: Status::Success,
            duration_ms,
            ttft_ms: None,
            completion_tokens: 10,
            generation_ms: 100,
        }
    }

    fn only(recorder: &Recorder) -> &Entry {
        let mut entries = recorder.entries();
        let entry = entries.next().expect("one bucket");
        assert!(entries.next().is_none());
        entry
    }

    #[test]
    fn slots_match_the_servers_bounds() {
        assert_eq!(bound_ms(0), 10);
        assert_eq!(bound_ms(1), 14);
        assert_eq!(bound_ms(2), 20);
        assert_eq!(slot(0), 0);
        assert_eq!(slot(10), 0);
        assert_eq!(slot(11), 1);
        assert_eq!(slot(bound_ms(27)), 27);
        assert_eq!(slot(bound_ms(27) + 1), 28);
        assert_eq!(slot(u64::MAX), 28);
    }

    #[test]
    fn replies_and_loads_of_one_window_add_up() {
        let mut recorder = Recorder::default();
        recorder.load(NOW + 1, MODEL, Some("SE"), 1_200);
        recorder.reply(NOW + 2, MODEL, Some("SE"), reply(800));
        recorder.reply(
            NOW + 299,
            MODEL,
            Some("SE"),
            Reply {
                status: Status::Error,
                ttft_ms: Some(90),
                ..reply(900)
            },
        );

        let bucket = &only(&recorder).bucket;
        assert_eq!(bucket.start, NOW);
        assert_eq!(bucket.seq, 3);
        assert_eq!((bucket.replies.success, bucket.replies.error), (1, 1));
        assert_eq!(bucket.loads, 1);
        assert_eq!(bucket.completion_tokens, 20);
        assert_eq!(bucket.reply_ms.0.iter().sum::<u32>(), 2);
        assert_eq!(bucket.ttft_ms.0.iter().sum::<u32>(), 1);
        assert_eq!(bucket.country.as_deref(), Some("SE"));
    }

    #[test]
    fn a_new_window_or_model_is_a_new_bucket() {
        let mut recorder = Recorder::default();
        recorder.reply(NOW, MODEL, None, reply(1));
        recorder.reply(NOW + 300, MODEL, None, reply(1));
        recorder.reply(NOW, "owner/other", None, reply(1));
        assert_eq!(recorder.entries().count(), 3);
    }

    #[test]
    fn a_bucket_never_exceeds_what_the_server_takes() {
        let mut recorder = Recorder::default();
        for _ in 0..MAX_REPLIES + 5 {
            recorder.reply(NOW, MODEL, None, reply(1));
        }
        for _ in 0..MAX_LOADS + 5 {
            recorder.load(NOW, MODEL, None, 1);
        }
        let bucket = &only(&recorder).bucket;
        assert_eq!(bucket.replies.total(), MAX_REPLIES);
        assert_eq!(bucket.loads, MAX_LOADS);
    }

    #[test]
    fn a_path_is_not_sent_as_a_model_name() {
        assert_eq!(model_id(MODEL), MODEL);
        assert_eq!(model_id("/Users/someone/model.gguf"), "local");
        assert_eq!(model_id("../secret/model"), "local");
        assert_eq!(model_id("model.gguf"), "local");
        assert_eq!(model_id(&format!("owner/{}", "a".repeat(200))), "local");
    }

    #[test]
    fn a_bucket_is_done_with_once_sent_after_its_window() {
        let mut recorder = Recorder::default();
        recorder.reply(NOW, MODEL, None, reply(1));
        let ack = |seq| Ack {
            start: NOW,
            model: MODEL.to_string(),
            seq,
        };

        // Sent while the window is open: kept, and not sent again as it is.
        recorder.acknowledge(&[ack(1)], NOW + 10);
        assert!(!only(&recorder).unsent());

        // A later reply makes it unsent; an answer for the older snapshot
        // must not drop it.
        recorder.reply(NOW + 20, MODEL, None, reply(1));
        recorder.acknowledge(&[ack(1)], NOW + 301);
        assert!(only(&recorder).unsent());

        recorder.acknowledge(&[ack(2)], NOW + 301);
        assert!(recorder.is_empty());
    }

    #[test]
    fn old_buckets_are_dropped() {
        let mut recorder = Recorder::default();
        recorder.reply(NOW, MODEL, None, reply(1));
        recorder.prune(NOW + MAX_AGE_SECONDS - BUCKET_SECONDS);
        assert_eq!(recorder.entries().count(), 1);
        recorder.prune(NOW + MAX_AGE_SECONDS);
        assert!(recorder.is_empty());
    }
}
