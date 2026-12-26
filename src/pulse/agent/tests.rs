use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use super::*;
use crate::pulse::recorder::{Reply, Status};
use crate::pulse::store::tests::TempDir;

const MODEL: &str = "owner/name";

/// The key a report came with, and its body.
type Received = (Option<String>, serde_json::Value);

/// A server that gives `answer` to every report and keeps what it was sent.
struct Server {
    url: String,
    answer: Arc<Mutex<String>>,
    seen: Arc<Mutex<Vec<Received>>>,
}

impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let answer = Arc::new(Mutex::new("200 OK".to_string()));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (answers, reports) = (answer.clone(), seen.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let (mut length, mut key) = (0, None);
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    let Some((name, value)) = line.trim().split_once(": ") else {
                        if line.trim().is_empty() {
                            break;
                        }
                        continue;
                    };
                    match name.to_ascii_lowercase().as_str() {
                        "content-length" => length = value.parse().unwrap(),
                        "authorization" => key = Some(value.replace("Bearer ", "")),
                        _ => {}
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                reports
                    .lock()
                    .unwrap()
                    .push((key, serde_json::from_slice(&body).unwrap()));
                let status = answers.lock().unwrap().clone();
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                );
            }
        });
        Self { url, answer, seen }
    }

    fn answer(&self, status: &str) {
        *self.answer.lock().unwrap() = status.to_string();
    }

    fn reports(&self) -> Vec<Received> {
        self.seen.lock().unwrap().clone()
    }
}

fn agent(url: &str, dir: &TempDir) -> Arc<Agent> {
    Arc::new(Agent::new(url, Some(dir.0.clone()), false))
}

fn record(agent: &Arc<Agent>) {
    agent.record(|recorder, now| {
        recorder.reply(
            now,
            MODEL,
            Some("SE"),
            Reply {
                status: Status::Success,
                duration_ms: 40,
                ttft_ms: None,
                completion_tokens: 5,
                generation_ms: 20,
            },
        )
    });
    agent.persist();
}

fn replies(report: &serde_json::Value) -> u64 {
    report["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|bucket| bucket["replies"]["success"].as_u64().unwrap())
        .sum()
}

/// Nothing listens on this port.
const OFFLINE: &str = "http://127.0.0.1:9";

async fn quiet() -> tokio::sync::MutexGuard<'static, ()> {
    let guard = crate::pulse::SETTINGS_TEST_LOCK.lock().await;
    crate::pulse::reset_settings();
    crate::pulse::set_sending(true);
    guard
}

#[tokio::test]
async fn what_is_recorded_offline_is_sent_once_by_the_next_process() {
    let _guard = quiet().await;
    let dir = TempDir::new();
    let first = agent(OFFLINE, &dir);
    record(&first);
    record(&first);
    assert!(first.send().await.is_some(), "tried again later");
    drop(first);

    let server = Server::start();
    let second = agent(&server.url, &dir);
    assert_eq!(second.send().await, None);
    let reports = server.reports();
    assert_eq!(reports.len(), 1);
    assert_eq!(replies(&reports[0].1), 2);
    assert_eq!(reports[0].0, None, "anonymous");

    assert_eq!(second.send().await, None);
    assert_eq!(server.reports().len(), 1, "not sent twice");
    crate::pulse::reset_settings();
}

#[tokio::test]
async fn each_answer_is_handled() {
    let _guard = quiet().await;
    let server = Server::start();
    let dir = TempDir::new();
    let agent = agent(&server.url, &dir);
    record(&agent);

    server.answer("429 Too Many Requests\r\nretry-after: 77");
    assert_eq!(agent.send().await, Some(Duration::from_secs(77)));

    server.answer("401 Unauthorized");
    assert_eq!(agent.send().await, Some(uploader::MAX_DELAY));

    server.answer("503 Service Unavailable");
    assert!(agent.send().await.unwrap() < Duration::from_secs(80));

    // Still queued through all of that.
    assert_eq!(replies(&server.reports().last().unwrap().1), 1);

    server.answer("400 Bad Request");
    assert_eq!(agent.send().await, None);
    let sent = server.reports().len();
    server.answer("200 OK");
    assert_eq!(agent.send().await, None);
    assert_eq!(server.reports().len(), sent, "dropped");
    crate::pulse::reset_settings();
}

#[tokio::test]
async fn what_is_queued_keeps_its_key() {
    let _guard = quiet().await;
    let server = Server::start();
    let dir = TempDir::new();
    let agent = agent(&server.url, &dir);
    record(&agent);
    agent.set_key(Some("onde_pk_one".to_string()));
    record(&agent);

    assert_eq!(agent.send().await, None);
    let reports = server.reports();
    let mut keys: Vec<_> = reports.iter().map(|(key, _)| key.clone()).collect();
    keys.sort();
    assert_eq!(keys, [None, Some("onde_pk_one".to_string())]);
    assert_eq!(reports[0].1["install_id"], reports[1].1["install_id"]);
    assert_ne!(reports[0].1["writer_id"], reports[1].1["writer_id"]);
    crate::pulse::reset_settings();
}

#[tokio::test]
async fn switching_off_deletes_the_queue_and_records_nothing() {
    let _guard = quiet().await;
    let server = Server::start();
    let dir = TempDir::new();
    let earlier = agent(OFFLINE, &dir);
    record(&earlier);
    drop(earlier);

    crate::pulse::set_sending(false);
    let agent = agent(&server.url, &dir);
    record(&agent);
    assert_eq!(agent.send().await, None);
    crate::pulse::set_sending(true);
    assert_eq!(agent.send().await, None);
    assert!(server.reports().is_empty());
    crate::pulse::reset_settings();
}

#[tokio::test]
async fn without_a_directory_the_thread_still_sleeps() {
    let _guard = quiet().await;
    let agent = Arc::new(Agent::new(OFFLINE, None, false));
    agent.record(|recorder, now| recorder.load(now, MODEL, None, 1));
    assert_eq!(agent.wait(), (true, false));
    agent.persist();
    assert!(!lock(&agent.memory).dirty);
    crate::pulse::reset_settings();
}
