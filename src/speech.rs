//! On-device speech-to-text with Parakeet TDT 0.6B v3 (25 languages, including
//! English and Swedish). Apple Silicon macOS only, behind the `speech` feature.
//!
//! Batch only: record the whole utterance, then call
//! [`SpeechTranscriber::transcribe`]. Capturing the microphone is the app's job.
//!
//! The model runs on Core ML through [FluidAudio](https://github.com/FluidInference/FluidAudio),
//! which downloads it on first use (about 460 MB) into
//! `~/Library/Application Support/FluidAudio/Models`, not the Hugging Face cache.
//!
//! ## Linking
//!
//! Building needs Xcode. A binary that links this module must either set
//! `MACOSX_DEPLOYMENT_TARGET` to 14.0 or later, or add the Swift runtime rpath
//! from its own `build.rs`:
//!
//! ```text
//! println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
//! ```
//!
//! Without one of them it aborts at launch looking for `libswift_Concurrency.dylib`.

use std::ffi::{c_char, c_void, CStr};
use std::ptr::{self, NonNull};
use std::sync::Arc;

/// The sample rate [`SpeechTranscriber::transcribe`] expects.
pub const SAMPLE_RATE_HZ: u32 = 16_000;

extern "C" {
    fn onde_speech_load(error: *mut *mut c_char) -> *mut c_void;
    fn onde_speech_transcribe(
        handle: *mut c_void,
        samples: *const f32,
        count: isize,
        error: *mut *mut c_char,
    ) -> *mut c_char;
    fn onde_speech_unload(handle: *mut c_void);
    fn onde_speech_string_free(string: *mut c_char);
}

/// Why loading or transcribing failed.
#[derive(Debug, thiserror::Error)]
pub enum SpeechError {
    #[error("could not load the speech model: {0}")]
    Load(String),
    #[error("could not transcribe: {0}")]
    Transcribe(String),
    #[error("the speech task did not finish: {0}")]
    Task(#[from] tokio::task::JoinError),
}

struct Engine(NonNull<c_void>);

// SAFETY: the handle is a retained, immutable Swift object whose only state is
// a FluidAudio actor, which serialises access itself.
unsafe impl Send for Engine {}
unsafe impl Sync for Engine {}

impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: the handle came from `onde_speech_load` and is released once.
        unsafe { onde_speech_unload(self.0.as_ptr()) }
    }
}

/// A loaded speech model. Cloning is cheap and shares the model, which is
/// unloaded when the last clone is dropped.
#[derive(Clone)]
pub struct SpeechTranscriber {
    engine: Arc<Engine>,
}

impl SpeechTranscriber {
    /// Loads the model, downloading it first if it is not on disk. The first
    /// load can take tens of seconds, so do it before the user starts talking.
    pub async fn load() -> Result<Self, SpeechError> {
        tokio::task::spawn_blocking(|| {
            let mut error = ptr::null_mut();
            // SAFETY: `error` is a valid out-pointer.
            let handle = unsafe { onde_speech_load(&mut error) };
            match NonNull::new(handle) {
                Some(handle) => Ok(Self {
                    engine: Arc::new(Engine(handle)),
                }),
                None => Err(SpeechError::Load(take_string(error))),
            }
        })
        .await?
    }

    /// Transcribes mono `f32` samples at [`SAMPLE_RATE_HZ`], in the range -1 to 1.
    /// The language is detected from the audio. No samples give an empty string.
    pub async fn transcribe(&self, mut samples: Vec<f32>) -> Result<String, SpeechError> {
        if samples.is_empty() {
            return Ok(String::new());
        }
        // The model rejects clips shorter than it can window, and a quick
        // "yes" is shorter than a second.
        samples.resize(samples.len().max(SAMPLE_RATE_HZ as usize), 0.0);

        let engine = Arc::clone(&self.engine);
        tokio::task::spawn_blocking(move || {
            let mut error = ptr::null_mut();
            // SAFETY: the handle is live while `engine` is held, `samples`
            // outlives the call, and `error` is a valid out-pointer.
            let text = unsafe {
                onde_speech_transcribe(
                    engine.0.as_ptr(),
                    samples.as_ptr(),
                    samples.len() as isize,
                    &mut error,
                )
            };
            if text.is_null() {
                Err(SpeechError::Transcribe(take_string(error)))
            } else {
                Ok(take_string(text))
            }
        })
        .await?
    }
}

fn take_string(string: *mut c_char) -> String {
    if string.is_null() {
        return String::new();
    }
    // SAFETY: a non-null string from the bridge is NUL-terminated and ours to free.
    unsafe {
        let owned = CStr::from_ptr(string).to_string_lossy().into_owned();
        onde_speech_string_free(string);
        owned
    }
}
