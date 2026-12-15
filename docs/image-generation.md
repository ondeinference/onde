# Image generation (feature `diffusion`)

Off by default, so LLM-only hosts never see image models. FLUX.1 Schnell is a desktop-class model: the download is about 24 GB, and it wants a machine with plenty of unified or GPU memory. It is not for phones. Enable it with `onde = { version = "1.4", features = ["diffusion"] }`. The feature adds FLUX.1 Schnell to the model catalogue (`list_supported_hf_models`) and teaches `hf_cache::download_model` to fetch it with progress callbacks. Generation itself is plain mistral.rs, re-exported as `onde::mistralrs`; Onde adds no engine or wrapper type on top.

```rust
use onde::mistralrs::{
    DiffusionGenerationParams, DiffusionLoaderType, DiffusionModelBuilder,
    ImageGenerationResponseFormat,
};
use std::path::PathBuf;

let model = DiffusionModelBuilder::new(
    "black-forest-labs/FLUX.1-schnell",
    DiffusionLoaderType::FluxOffloaded,
)
.build()
.await?;

let image = model
    .generate_image(
        "a lighthouse at dusk, oil painting",
        ImageGenerationResponseFormat::Url,
        DiffusionGenerationParams { width: 1024, height: 1024 },
        Some(PathBuf::from("lighthouse.png")),
    )
    .await?;
```
