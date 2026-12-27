//! An unfinished download must never be repaired into a finished model.
//!
//! One test only: it sets `HF_HOME` for the whole process.
#![cfg(not(target_arch = "wasm32"))]

use onde::hf_cache::{ensure_snapshot_entries, repair_hf_cache_symlinks};
use std::fs;

#[test]
fn partial_downloads_are_not_linked_as_models() {
    let root = std::env::temp_dir().join(format!("onde-partial-{}", std::process::id()));
    std::env::remove_var("HUGGINGFACE_HUB_CACHE");
    std::env::set_var("HF_HOME", &root);

    for suffix in ["sync.part", "part", "incomplete", "lock"] {
        let model = format!("org/model-{}", suffix.replace('.', "-"));
        let dir = root
            .join("hub")
            .join(format!("models--{}", model.replace('/', "--")));
        let snapshot = dir.join("snapshots/abc");
        fs::create_dir_all(dir.join("blobs")).unwrap();
        fs::create_dir_all(dir.join("refs")).unwrap();
        fs::create_dir_all(&snapshot).unwrap();
        fs::write(dir.join("refs/main"), "abc").unwrap();
        fs::write(dir.join("blobs").join(format!("hash.{suffix}")), "half").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("../../blobs/hash", snapshot.join("broken.gguf")).unwrap();

        ensure_snapshot_entries(&model, &["model.gguf"]);
        repair_hf_cache_symlinks(&model);
        assert!(!snapshot.join("model.gguf").exists(), "{suffix}");
        assert!(!snapshot.join("broken.gguf").exists(), "{suffix}");

        fs::write(dir.join("blobs/hash"), "whole").unwrap();
        ensure_snapshot_entries(&model, &["model.gguf"]);
        assert_eq!(
            fs::read_to_string(snapshot.join("model.gguf")).unwrap(),
            "whole",
            "{suffix}"
        );
    }
    fs::remove_dir_all(&root).unwrap();
}
