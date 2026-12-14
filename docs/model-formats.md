# Model formats

Onde can load GGUF models and UQFF models through the same chat engine. UQFF is mistral.rs' native pre-quantized format. Point `model_id` at the UQFF export (the repository or local directory holding the shards, `residual.safetensors`, `config.json` and the tokenizer) and name the first shard (or a shorthand such as `q4k`) in `files`. Use the UQFF repository, not the original unquantized one; the export is self-contained and everything is resolved relative to it.

```rust
use onde::inference::{ChatEngine, UqffModelConfig};

let engine = ChatEngine::new();
engine
    .load_uqff_model(
        UqffModelConfig {
            model_id: "mistralrs-community/gemma-4-E4B-it-UQFF".into(),
            files: vec!["q4k-0.uqff".into()],
            display_name: "Gemma 4 E4B (UQFF Q4K)".into(),
            approx_memory: "~2.5 GB (UQFF Q4K)".into(),
            chat_template: None,
        },
        None,
        None,
    )
    .await?;
```

For sharded UQFFs, passing the first shard is enough; mistral.rs discovers sibling shards with the same prefix.
