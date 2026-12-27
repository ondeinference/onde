//! Replies recorded with no network reach the server once, from a later run.
//! Each run is a process of its own: this test binary started again.

#![cfg(not(target_arch = "wasm32"))]
#![allow(deprecated)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use onde::pulse::{self, PulseClient};
use smbcloud_gresiq_sdk::Environment;

const RUN: &str = "ONDE_TEST_PULSE_RUN";
const DIR: &str = "ONDE_TEST_PULSE_DIR";

fn record(replies: u64) {
    let client =
        PulseClient::new(Environment::Dev, String::new(), None, None).expect("switched on");
    for _ in 0..replies {
        client.record_inference(
            "owner/name".to_string(),
            String::new(),
            40,
            Some(7),
            "success".to_string(),
        );
    }
}

/// What the child processes do. Does nothing when run as an ordinary test.
#[test]
fn child() {
    let Ok(run) = std::env::var(RUN) else {
        return;
    };
    pulse::set_sending(true);
    pulse::set_data_dir(std::env::var(DIR).unwrap());
    if run == "offline" {
        record(3);
        pulse::flush();
    } else {
        record(1);
        // Stay until the parent has what it expects and closes the pipe.
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
    }
}

fn spawn(run: &str, dir: &Path, url: &str) -> std::process::Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["child", "--exact", "--nocapture"])
        .env(RUN, run)
        .env(DIR, dir)
        .env("ONDE_PULSE_URL", url)
        .env_remove("ONDE_PULSE_KEY")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap()
}

/// Answer 200 to every report and pass on its body.
fn serve() -> (String, mpsc::Receiver<serde_json::Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
            let _ = send.send(serde_json::from_slice(&body).unwrap());
        }
    });
    (url, receive)
}

#[test]
fn replies_recorded_offline_arrive_from_a_later_run() {
    let dir = std::env::temp_dir().join(format!("onde-pulse-offline-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    // Nothing listens on this port.
    let status = spawn("offline", &dir, "http://127.0.0.1:9").wait().unwrap();
    assert!(status.success());

    let (url, reports) = serve();
    let mut online = spawn("online", &dir, &url);
    // One bucket per writer, and the highest `seq` of each is what counts.
    let mut buckets = std::collections::HashMap::new();
    let total = |buckets: &std::collections::HashMap<String, u64>| buckets.values().sum::<u64>();
    let deadline = Instant::now() + Duration::from_secs(40);
    while total(&buckets) < 4 && Instant::now() < deadline {
        let Ok(report) = reports.recv_timeout(Duration::from_secs(1)) else {
            continue;
        };
        for bucket in report["buckets"].as_array().unwrap() {
            let key = format!("{} {}", report["writer_id"], bucket["start"]);
            buckets.insert(key, bucket["replies"]["success"].as_u64().unwrap());
        }
    }
    drop(online.stdin.take());
    assert!(online.wait().unwrap().success());
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(total(&buckets), 4);
}
