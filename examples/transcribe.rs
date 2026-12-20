//! Transcribes a 16 kHz mono 32-bit float WAV file:
//!
//! ```sh
//! MACOSX_DEPLOYMENT_TARGET=14.0 cargo run --release --features speech --example transcribe -- clip.wav
//! ```

#[cfg(onde_speech)]
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .ok_or("usage: transcribe <clip.wav>")?;
    let samples = float_samples(&std::fs::read(path)?)?;

    let started = std::time::Instant::now();
    let transcriber = onde::speech::SpeechTranscriber::load().await?;
    println!("loaded in {:.1} s", started.elapsed().as_secs_f64());

    let started = std::time::Instant::now();
    let text = transcriber.transcribe(samples).await?;
    println!("{:.2} s: {text}", started.elapsed().as_secs_f64());
    Ok(())
}

/// Reads just enough of the WAV format for this example.
#[cfg(onde_speech)]
fn float_samples(file: &[u8]) -> Result<Vec<f32>, &'static str> {
    let mut chunks = file.get(12..).ok_or("not a WAV file")?;
    while let Some(header) = chunks.get(..8) {
        let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        let body = chunks.get(8..8 + size).ok_or("truncated WAV file")?;
        match &header[..4] {
            b"fmt " if body.get(..8) != Some(&[3, 0, 1, 0, 0x80, 0x3e, 0, 0]) => {
                return Err("expected 16 kHz mono 32-bit float");
            }
            b"data" => {
                return Ok(body
                    .chunks_exact(4)
                    .map(|sample| f32::from_le_bytes([sample[0], sample[1], sample[2], sample[3]]))
                    .collect());
            }
            _ => {
                chunks = chunks
                    .get(8 + size + size % 2..)
                    .ok_or("truncated WAV file")?
            }
        }
    }
    Err("no audio data")
}

#[cfg(not(onde_speech))]
fn main() {
    eprintln!("speech needs Apple Silicon macOS");
}
