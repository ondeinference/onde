//! The body of `POST /pulse/v1/reports`.

use serde::Serialize;
use uuid::Uuid;

use super::recorder::{Ack, Bucket, Entry};

const SCHEMA: u32 = 1;
/// The server takes 100 buckets and 64 KB a report; stay under both.
const MAX_BUCKETS: usize = 100;
const MAX_BYTES: usize = 60 * 1024;

/// Who a report is from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Source<'a> {
    pub(crate) install_id: &'a str,
    pub(crate) writer_id: Uuid,
}

#[derive(Serialize)]
struct Report<'a> {
    schema: u32,
    install_id: &'a str,
    writer_id: Uuid,
    sdk: &'a str,
    os: &'a str,
    buckets: &'a [&'a Bucket],
}

/// One request: its body, and what a successful answer settles.
pub(crate) struct Batch {
    pub(crate) body: Vec<u8>,
    pub(crate) acks: Vec<Ack>,
}

fn encode(source: Source<'_>, sdk: &str, os: &str, buckets: &[&Bucket]) -> Vec<u8> {
    let report = Report {
        schema: SCHEMA,
        install_id: source.install_id,
        writer_id: source.writer_id,
        sdk,
        os,
        buckets,
    };
    // Strings and integers only, which always serialize.
    serde_json::to_vec(&report).unwrap_or_default()
}

fn batch(source: Source<'_>, buckets: &[&Bucket]) -> Batch {
    Batch {
        body: encode(
            source,
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            buckets,
        ),
        acks: buckets
            .iter()
            .map(|bucket| Ack {
                start: bucket.start,
                model: bucket.model.clone(),
                seq: bucket.seq,
            })
            .collect(),
    }
}

/// The unsent entries, split into requests the server accepts.
pub(crate) fn batches<'a>(
    source: Source<'_>,
    entries: impl IntoIterator<Item = &'a Entry>,
) -> Vec<Batch> {
    let mut batches = Vec::new();
    let mut pending: Vec<&Bucket> = Vec::new();
    let mut size = 0;
    for entry in entries.into_iter().filter(|entry| entry.unsent()) {
        let bytes = serde_json::to_vec(&entry.bucket).map_or(0, |json| json.len() + 1);
        if !pending.is_empty() && (pending.len() == MAX_BUCKETS || size + bytes > MAX_BYTES) {
            batches.push(batch(source, &pending));
            pending.clear();
            size = 0;
        }
        pending.push(&entry.bucket);
        size += bytes;
    }
    if !pending.is_empty() {
        batches.push(batch(source, &pending));
    }
    batches
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pulse::recorder::{Histogram, Replies, HISTOGRAM_LEN};
    use serde_json::Value;

    fn histogram(counts: &[(usize, u32)]) -> Histogram {
        let mut slots = [0; HISTOGRAM_LEN];
        for (slot, count) in counts {
            slots[*slot] = *count;
        }
        Histogram(slots)
    }

    fn source() -> Source<'static> {
        Source {
            install_id: "3f1c2a9e-0000-4000-8000-000000000001",
            writer_id: Uuid::parse_str("9b2d6c1a-0000-4000-8000-000000000002").unwrap(),
        }
    }

    /// The fixture is a copy of onde-cloud's, which its parser is tested on.
    #[test]
    fn a_report_is_what_the_server_reads() {
        let bucket = Bucket {
            start: 1_788_525_300,
            model: "bartowski/Qwen2.5-1.5B-Instruct-GGUF".to_string(),
            country: Some("SE".to_string()),
            seq: 3,
            replies: Replies {
                success: 4,
                cancelled: 0,
                error: 1,
            },
            ttft_ms: histogram(&[(8, 4)]),
            reply_ms: histogram(&[(14, 4), (18, 1)]),
            loads: 1,
            load_ms: histogram(&[(16, 1)]),
            completion_tokens: 812,
            generation_ms: 9_300,
        };
        let sent: Value =
            serde_json::from_slice(&encode(source(), "1.8.0", "ios", &[&bucket])).unwrap();
        let fixture: Value = serde_json::from_str(include_str!("fixtures/report.json")).unwrap();
        assert_eq!(sent, fixture);
    }

    #[test]
    fn only_unsent_buckets_go_in_reports_the_server_accepts() {
        let entries: Vec<Entry> = (0..450)
            .map(|i| Entry {
                bucket: Bucket {
                    start: i * 300,
                    model: "owner/name".to_string(),
                    seq: 1,
                    reply_ms: histogram(&[(3, 1)]),
                    ttft_ms: histogram(&[(3, 1)]),
                    load_ms: histogram(&[(3, 1)]),
                    ..Bucket::default()
                },
                sent: u32::from(i < 50),
            })
            .collect();

        let batches = batches(source(), &entries);
        assert!(batches.len() >= 4);
        assert!(batches.iter().all(|batch| batch.acks.len() <= MAX_BUCKETS));
        assert!(batches.iter().all(|batch| batch.body.len() <= 64 * 1024));
        assert_eq!(
            batches.iter().map(|batch| batch.acks.len()).sum::<usize>(),
            400
        );
    }
}
