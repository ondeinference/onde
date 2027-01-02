//! The model assigned to an app.
//!
//! An assignment can name one exact file: a Hub, a repository, a commit and a
//! SHA-256. That file is downloaded here, not by the engine, so that nothing
//! is loaded before its hash has been checked, and so that each app can use its
//! own Hub. A file that passed the check is kept under its hash, and the app's
//! last one is remembered for a start without a network.

use {
    serde::{Deserialize, Serialize},
    sha2::{Digest, Sha256},
    std::{
        fs,
        io::Write,
        path::{Component, Path, PathBuf},
        time::Duration,
    },
};

/// The only Hub a Hugging Face token is sent to.
const HUGGING_FACE: &str = "https://huggingface.co";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long the whole question may take. An app waits for the answer before it
/// can load a model. Downloads have no such limit.
const ASK_TIMEOUT: Duration = Duration::from_secs(15);

/// What the server says is assigned.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct Assignment {
    pub hf_repo_id: Option<String>,
    pub gguf_file: Option<String>,
    pub name: Option<String>,
    pub approx_size_bytes: Option<i64>,
    pub hub: Option<String>,
    pub revision: Option<String>,
    pub sha256: Option<String>,
}

impl Assignment {
    /// The exact file, when the assignment names a version.
    pub fn pinned(&self) -> Option<PinnedFile> {
        Some(PinnedFile {
            hub: self.hub.clone().unwrap_or_else(|| HUGGING_FACE.to_string()),
            repo: self.hf_repo_id.clone()?,
            revision: self.revision.clone()?,
            file: self.gguf_file.clone()?,
            sha256: self.sha256.clone()?,
            name: self.name.clone(),
            size_bytes: self.approx_size_bytes,
        })
    }

    pub fn is_on_another_hub(&self) -> bool {
        self.hub.as_deref().is_some_and(|hub| hub != HUGGING_FACE)
    }
}

/// The answer to asking what is assigned.
#[derive(Debug)]
pub(crate) enum Answer {
    Assigned(Box<Assignment>),
    Nothing,
    /// No usable answer: there is no network, or the server is failing.
    Unreachable(String),
    Failed(String),
}

/// Ask the server at `base` what is assigned to the app.
///
/// The secret travels in a header, never in the URL. Without one, only a
/// public model is returned.
pub(crate) async fn ask(base: &str, app_id: &str, app_secret: &str) -> Answer {
    let url = format!("{base}/v1/client/onde_sdk/model_config");
    let client = match client() {
        Ok(client) => client,
        Err(error) => return Answer::Failed(error),
    };
    let mut request = client
        .get(url)
        .timeout(ASK_TIMEOUT)
        .query(&[("app_id", app_id), ("hubs", "1")]);
    if !app_secret.is_empty() {
        request = request.header("Authorization", format!("Bearer {app_id}:{app_secret}"));
    }

    let response = match request.send().await {
        Ok(response) => response,
        Err(error) => {
            return Answer::Unreachable(format!("SDK model_config request failed: {error}"))
        }
    };
    let status = response.status();
    if status.as_u16() == 404 {
        return Answer::Nothing;
    }
    if !status.is_success() {
        let reason = format!("SDK model_config returned HTTP {}", status.as_u16());
        return if status.is_server_error() {
            Answer::Unreachable(reason)
        } else {
            Answer::Failed(reason)
        };
    }
    match response.json().await {
        Ok(assignment) => Answer::Assigned(Box::new(assignment)),
        Err(error) => Answer::Failed(format!("Failed to parse model_config response: {error}")),
    }
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .build()
        .map_err(|error| format!("Could not start an HTTP client: {error}"))
}

/// One exact file of a model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PinnedFile {
    pub hub: String,
    pub repo: String,
    pub revision: String,
    pub file: String,
    pub sha256: String,
    pub name: Option<String>,
    pub size_bytes: Option<i64>,
}

impl PinnedFile {
    /// These fields become a URL and a path on the device, so they are checked
    /// whoever sent them.
    fn url(&self) -> Result<reqwest::Url, String> {
        let hex = |value: &str, length| {
            value.len() == length && value.bytes().all(|b| b.is_ascii_hexdigit())
        };
        let relative = |path: &str| {
            !path.is_empty()
                && !path.contains('\\')
                && Path::new(path)
                    .components()
                    .all(|part| matches!(part, Component::Normal(_)))
        };
        if !hex(&self.sha256, 64) || !hex(&self.revision, 40) {
            return Err("The assigned version has a malformed commit or hash.".to_string());
        }
        if !relative(&self.file) || !relative(&self.repo) {
            return Err("The assigned version has a malformed repository or file.".to_string());
        }
        let hub = crate::hub::normalize(&self.hub).map_err(|error| error.to_string())?;
        let mut url =
            reqwest::Url::parse(&hub).map_err(|error| format!("Bad Hub address: {error}"))?;
        url.path_segments_mut()
            .map_err(|()| "Bad Hub address.".to_string())?
            .pop_if_empty()
            .extend(self.repo.split('/'))
            .extend(["resolve", &self.revision])
            .extend(self.file.split('/'));
        Ok(url)
    }

    /// The token this file's download may carry: `hugging_face` for Hugging
    /// Face, and for another Hub only what the app registered for it.
    fn token_for(&self, hugging_face: Option<&str>) -> Option<String> {
        if self.hub == HUGGING_FACE {
            return hugging_face.map(str::to_string);
        }
        crate::hub::token_for(&self.hub)
    }
}

/// Checked files, and which one each app used last.
pub(crate) struct Store {
    root: PathBuf,
}

impl Store {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// The folder holding a checked file. A file gets its final name only after
    /// its hash matched, so finding it here is enough.
    fn folder(&self, pinned: &PinnedFile) -> PathBuf {
        self.root
            .join("files")
            .join(pinned.sha256.to_ascii_lowercase())
    }

    /// The folder to load `pinned` from, downloading it first if needed.
    pub async fn fetch(&self, pinned: &PinnedFile, token: Option<&str>) -> Result<PathBuf, String> {
        let url = pinned.url()?;
        let folder = self.folder(pinned);
        let target = folder.join(&pinned.file);
        if target.is_file() {
            return Ok(folder);
        }

        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("Could not create a folder: {error}"))?;
        }
        let partial = folder.join(format!("{}.part", uuid::Uuid::new_v4()));
        if self.take_from_cache(pinned, &partial).await {
            fs::rename(&partial, &target)
                .map_err(|error| format!("Could not keep the file: {error}"))?;
            return Ok(folder);
        }
        let result = self.download(pinned, url, token, &partial).await;
        if let Err(error) = result {
            let _ = fs::remove_file(&partial);
            return Err(error);
        }
        fs::rename(&partial, &target)
            .map_err(|error| format!("Could not keep the file: {error}"))?;
        Ok(folder)
    }

    /// Put a copy the Hugging Face cache already holds at `partial`, so that
    /// pinning the version a device already has downloads nothing. The cache
    /// names a large file after its SHA-256, and the content is checked like a
    /// download's. A hard link costs no space.
    async fn take_from_cache(&self, pinned: &PinnedFile, partial: &Path) -> bool {
        let Some(cache) = self.root.parent() else {
            return false;
        };
        let expected = pinned.sha256.to_ascii_lowercase();
        // Only a hash may become part of the path.
        if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
            return false;
        }
        let blob = cache
            .join(format!("models--{}", pinned.repo.replace('/', "--")))
            .join("blobs")
            .join(&expected);
        let partial = partial.to_path_buf();
        // Hashing gigabytes must not hold up the async runtime.
        tokio::task::spawn_blocking(move || {
            let Ok(blob) = fs::canonicalize(blob) else {
                return false;
            };
            if fs::hard_link(&blob, &partial).is_err() && fs::copy(&blob, &partial).is_err() {
                let _ = fs::remove_file(&partial);
                return false;
            }
            let matches = hash_file(&partial).is_ok_and(|found| found == expected);
            if !matches {
                let _ = fs::remove_file(&partial);
            }
            matches
        })
        .await
        .unwrap_or(false)
    }

    async fn download(
        &self,
        pinned: &PinnedFile,
        url: reqwest::Url,
        token: Option<&str>,
        partial: &Path,
    ) -> Result<(), String> {
        // reqwest drops the header when a redirect leaves this host.
        let mut request = client()?.get(url);
        if let Some(token) = pinned.token_for(token) {
            request = request.bearer_auth(token);
        }
        let mut response = request
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| format!("Model download failed: {error}"))?;

        let expected = pinned.size_bytes.and_then(|size| u64::try_from(size).ok());
        let mut file =
            fs::File::create(partial).map_err(|error| format!("Could not write: {error}"))?;
        let mut hash = Sha256::new();
        let mut received = 0u64;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| format!("Model download failed: {error}"))?
        {
            received += chunk.len() as u64;
            if expected.is_some_and(|expected| received > expected) {
                return Err("The downloaded file is larger than the assigned version.".to_string());
            }
            hash.update(&chunk);
            file.write_all(&chunk)
                .map_err(|error| format!("Could not write: {error}"))?;
        }

        let found = hex(&hash.finalize());
        if !found.eq_ignore_ascii_case(&pinned.sha256) {
            return Err(format!(
                "SHA-256 mismatch: the assigned version is {}, the download is {found}.",
                pinned.sha256
            ));
        }
        Ok(())
    }

    fn record(&self, app_id: &str) -> Option<PathBuf> {
        // The id becomes a file name.
        let safe = !app_id.is_empty()
            && app_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-');
        safe.then(|| self.root.join("apps").join(format!("{app_id}.json")))
    }

    /// Keep `pinned` as the app's last checked version, and drop the file it
    /// replaces.
    pub fn remember(&self, app_id: &str, pinned: &PinnedFile) {
        let Some(record) = self.record(app_id) else {
            return;
        };
        let replaced = read_record(&record);
        let written = record
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| Ok(serde_json::to_vec(pinned)?))
            .and_then(|json: Vec<u8>| fs::write(&record, json));
        match written {
            Ok(()) => replaced.into_iter().for_each(|old| self.release(&old)),
            Err(error) => log::warn!("Could not remember the assigned model: {error}"),
        }
    }

    /// The app's last checked version, if its file is still there.
    pub fn recall(&self, app_id: &str) -> Option<PinnedFile> {
        let pinned = read_record(&self.record(app_id)?)?;
        pinned.url().ok()?;
        self.folder(&pinned)
            .join(&pinned.file)
            .is_file()
            .then_some(pinned)
    }

    /// The folder to load a recalled version from.
    pub fn folder_of(&self, pinned: &PinnedFile) -> PathBuf {
        self.folder(pinned)
    }

    pub fn forget(&self, app_id: &str) {
        let Some(record) = self.record(app_id) else {
            return;
        };
        let old = read_record(&record);
        if fs::remove_file(record).is_ok() {
            old.into_iter().for_each(|old| self.release(&old));
        }
    }

    /// Delete a file no app's record names any more. Only a file an app has
    /// just stopped using is considered, so a download in progress is safe.
    fn release(&self, old: &PinnedFile) {
        let folder = self.folder(old);
        let in_use = fs::read_dir(self.root.join("apps"))
            .into_iter()
            .flatten()
            .filter_map(|entry| read_record(&entry.ok()?.path()))
            .any(|pinned| self.folder(&pinned) == folder);
        // A record that fails the check must not choose what gets deleted.
        if !in_use && old.url().is_ok() {
            let _ = fs::remove_dir_all(folder);
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hash_file(path: &Path) -> std::io::Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(hex(&hash.finalize()))
}

fn read_record(path: &Path) -> Option<PinnedFile> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        std::{
            io::Read,
            net::TcpListener,
            sync::mpsc::{channel, Receiver},
        },
    };

    const BYTES: &[u8] = b"not really a model";

    fn sha256(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// Answer one request with `status` and `body`, and hand back what was sent.
    fn serve(status: &'static str, body: &'static [u8]) -> (String, Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (sent, received) = channel();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            while !request.windows(4).any(|end| end == b"\r\n\r\n") {
                let read = stream.read(&mut buffer).unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
            }
            sent.send(String::from_utf8_lossy(&request).to_ascii_lowercase())
                .unwrap();
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(body).unwrap();
        });
        (base, received)
    }

    fn pinned(hub: &str, sha256: String) -> PinnedFile {
        PinnedFile {
            hub: hub.to_string(),
            repo: "org/model".to_string(),
            revision: "a".repeat(40),
            file: "weights/model.gguf".to_string(),
            sha256,
            name: Some("Model".to_string()),
            size_bytes: Some(BYTES.len() as i64),
        }
    }

    fn store() -> Store {
        // Its own parent, which stands for the Hugging Face cache.
        let cache = std::env::temp_dir().join(format!("onde-cache-{}", uuid::Uuid::new_v4()));
        Store::new(cache.join("onde-assigned"))
    }

    /// What the Hugging Face cache would hold for `file`, with this content.
    fn cache_blob(store: &Store, file: &PinnedFile, content: &[u8]) {
        let blobs = store
            .root
            .parent()
            .unwrap()
            .join("models--org--model")
            .join("blobs");
        fs::create_dir_all(&blobs).unwrap();
        fs::write(blobs.join(&file.sha256), content).unwrap();
    }

    #[tokio::test]
    async fn a_file_the_cache_already_holds_is_not_downloaded() {
        // Nothing listens here, so a download would fail.
        let file = pinned("http://127.0.0.1:9", sha256(BYTES));
        let store = store();
        cache_blob(&store, &file, BYTES);

        let folder = store.fetch(&file, None).await.unwrap();

        assert_eq!(fs::read(folder.join(&file.file)).unwrap(), BYTES);
    }

    #[tokio::test]
    async fn a_damaged_cache_copy_is_downloaded_instead() {
        let (hub, sent) = serve("200 OK", BYTES);
        let file = pinned(&hub, sha256(BYTES));
        let store = store();
        cache_blob(&store, &file, b"damaged");

        let folder = store.fetch(&file, None).await.unwrap();

        assert_eq!(fs::read(folder.join(&file.file)).unwrap(), BYTES);
        assert!(sent.recv().is_ok());
    }

    #[tokio::test]
    async fn a_matching_file_is_kept_and_no_token_leaves_for_another_hub() {
        let (hub, sent) = serve("200 OK", BYTES);
        let store = store();
        let file = pinned(&hub, sha256(BYTES));

        let folder = store.fetch(&file, Some("hf_secret")).await.unwrap();

        assert_eq!(fs::read(folder.join(&file.file)).unwrap(), BYTES);
        let request = sent.recv().unwrap();
        let path = format!(
            "get /org/model/resolve/{}/weights/model.gguf ",
            file.revision
        );
        assert!(request.starts_with(&path), "{request}");
        assert!(!request.contains("authorization"), "{request}");
        // The second time there is nothing to download.
        assert_eq!(store.fetch(&file, None).await.unwrap(), folder);
    }

    #[tokio::test]
    async fn a_file_with_another_hash_is_refused_and_not_kept() {
        let (hub, _sent) = serve("200 OK", BYTES);
        let store = store();
        let file = pinned(&hub, sha256(b"something else"));

        let error = store.fetch(&file, None).await.unwrap_err();

        assert!(error.contains("SHA-256 mismatch"), "{error}");
        let left: Vec<_> = fs::read_dir(store.folder(&file))
            .unwrap()
            .flatten()
            .filter(|entry| entry.path().is_file())
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[tokio::test]
    async fn a_registered_token_goes_to_its_own_hub_only() {
        let (hub, sent) = serve("200 OK", BYTES);
        let (other, other_sent) = serve("200 OK", BYTES);
        crate::hub::set_hub_token(&format!("{hub}/"), "private-token").unwrap();

        // Separate stores, so that neither request is answered from a kept file.
        for hub in [&hub, &other] {
            store()
                .fetch(&pinned(hub, sha256(BYTES)), Some("hf_secret"))
                .await
                .unwrap();
        }

        let sent = sent.recv().unwrap();
        assert!(
            sent.contains("authorization: bearer private-token"),
            "{sent}"
        );
        assert!(!sent.contains("hf_secret"), "{sent}");
        let other_sent = other_sent.recv().unwrap();
        assert!(!other_sent.contains("authorization"), "{other_sent}");

        crate::hub::set_hub_token(&hub, "").unwrap();
        assert_eq!(pinned(&hub, sha256(BYTES)).token_for(None), None);
    }

    #[test]
    fn a_token_goes_to_hugging_face_only() {
        let token = Some("hf_secret");
        assert_eq!(
            pinned(HUGGING_FACE, sha256(BYTES)).token_for(token),
            token.map(str::to_string)
        );
        for hub in [
            "https://sigit.si",
            "https://huggingface.co.example.com",
            "http://localhost:3000",
        ] {
            assert_eq!(pinned(hub, sha256(BYTES)).token_for(token), None, "{hub}");
        }
    }

    #[test]
    fn a_path_that_leaves_its_folder_is_refused() {
        for (repo, file) in [
            ("org/model", "../model.gguf"),
            ("org/model", "/etc/model.gguf"),
            ("../..", "model.gguf"),
            ("org/model", ""),
        ] {
            let mut pinned = pinned(HUGGING_FACE, sha256(BYTES));
            pinned.repo = repo.to_string();
            pinned.file = file.to_string();
            assert!(pinned.url().is_err(), "{repo} {file}");
        }
    }

    #[tokio::test]
    async fn the_last_checked_version_is_recalled_and_older_files_go() {
        let store = store();
        let (hub, _sent) = serve("200 OK", BYTES);
        let first = pinned(&hub, sha256(BYTES));
        store.fetch(&first, None).await.unwrap();
        store.remember("app-1", &first);
        assert_eq!(store.recall("app-1"), Some(first.clone()));

        let (hub, _sent) = serve("200 OK", b"the next one");
        let mut second = pinned(&hub, sha256(b"the next one"));
        second.size_bytes = None;
        store.fetch(&second, None).await.unwrap();
        store.remember("app-1", &second);

        assert_eq!(store.recall("app-1"), Some(second.clone()));
        assert!(!store.folder(&first).exists());

        // A file another app still uses stays.
        store.remember("app-2", &second);
        store.forget("app-2");
        assert!(store.folder(&second).exists());

        store.forget("app-1");
        assert_eq!(store.recall("app-1"), None);
        assert!(!store.folder(&second).exists());
    }

    #[tokio::test]
    async fn the_secret_is_sent_in_a_header_and_not_in_the_address() {
        let (base, sent) = serve("404 Not Found", b"");

        let answer = ask(&base, "app-1", "s3cr3t").await;

        assert!(matches!(answer, Answer::Nothing), "{answer:?}");
        let request = sent.recv().unwrap();
        let line = request.lines().next().unwrap();
        assert_eq!(
            line,
            "get /v1/client/onde_sdk/model_config?app_id=app-1&hubs=1 http/1.1"
        );
        assert!(
            request.contains("authorization: bearer app-1:s3cr3t"),
            "{request}"
        );
    }

    #[tokio::test]
    async fn without_a_secret_no_header_is_sent_and_a_refusal_is_not_offline() {
        let (base, sent) = serve("401 Unauthorized", b"");

        let answer = ask(&base, "app-1", "").await;

        assert!(matches!(answer, Answer::Failed(_)), "{answer:?}");
        assert!(!sent.recv().unwrap().contains("authorization"));

        let (base, _sent) = serve("503 Service Unavailable", b"");
        assert!(matches!(
            ask(&base, "app-1", "").await,
            Answer::Unreachable(_)
        ));
    }
}
