//! Speech to text for dictated notes: Parakeet TDT v3 (int8) through
//! sherpa-onnx, run on the whole recording once the user lets go.

use std::path::Path;

use anyhow::{Context, Result, bail};
use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineTransducerModelConfig};

use crate::models::{self, PARAKEET_V3};

/// Longest dictation accepted, in seconds. Notes are thoughts, not lectures,
/// and this keeps one transcription to a few seconds of work.
pub const MAX_SECONDS: f32 = 120.0;

/// Turns recorded speech into text.
pub trait Transcriber: Send {
    fn transcribe(&self, sample_rate: u32, samples: &[f32]) -> Result<String>;
}

/// Total download size of the dictation model, in bytes.
pub fn download_size() -> u64 {
    PARAKEET_V3.iter().map(|a| a.size).sum()
}

pub fn is_installed(models_dir: &Path) -> bool {
    PARAKEET_V3
        .iter()
        .all(|a| models::is_installed(models_dir, a))
}

/// Downloads and verifies the dictation model. `progress(done, total)`
/// counts all four files together.
pub fn install(models_dir: &Path, progress: &mut dyn FnMut(u64, u64)) -> Result<()> {
    let total = download_size();
    let mut before = 0;
    for asset in &PARAKEET_V3 {
        models::install(models_dir, asset, &mut |done, _| {
            progress(before + done, total)
        })?;
        before += asset.size;
        progress(before, total);
    }
    Ok(())
}

/// Parakeet v3 recognizer. Loading takes a second or two; keep it around.
pub struct Parakeet {
    recognizer: OfflineRecognizer,
}

impl Parakeet {
    pub fn load(models_dir: &Path) -> Result<Self> {
        if !is_installed(models_dir) {
            bail!("The dictation model isn't downloaded yet");
        }
        let file = |i: usize| {
            Some(
                models::installed_file(models_dir, &PARAKEET_V3[i])
                    .display()
                    .to_string(),
            )
        };
        let mut config = OfflineRecognizerConfig::default();
        config.model_config.transducer = OfflineTransducerModelConfig {
            encoder: file(0),
            decoder: file(1),
            joiner: file(2),
        };
        config.model_config.tokens = file(3);
        config.model_config.model_type = Some("nemo_transducer".into());
        config.model_config.num_threads = threads();
        let recognizer =
            OfflineRecognizer::create(&config).context("loading the dictation model failed")?;
        Ok(Self { recognizer })
    }
}

impl Transcriber for Parakeet {
    fn transcribe(&self, sample_rate: u32, samples: &[f32]) -> Result<String> {
        if samples.is_empty() {
            return Ok(String::new());
        }
        let stream = self.recognizer.create_stream();
        // sherpa-onnx resamples to the model's 16 kHz itself.
        stream.accept_waveform(sample_rate as i32, samples);
        self.recognizer.decode(&stream);
        let result = stream.get_result().context("no transcription result")?;
        Ok(tidy(&result.text))
    }
}

fn threads() -> i32 {
    std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 4) as i32)
        .unwrap_or(2)
}

/// Collapses whitespace and capitalises the first letter.
pub fn tidy(text: &str) -> String {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = joined.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Averages interleaved channels into one.
pub fn to_mono(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    interleaved
        .chunks(channels)
        .map(|frame| frame.iter().sum::<f32>() / frame.len() as f32)
        .collect()
}

/// True when the recording is (nearly) silent, so there is nothing to
/// transcribe. `peak` is the loudest absolute sample.
pub fn is_silent(samples: &[f32]) -> bool {
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    peak < 0.01
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidies_transcripts() {
        assert_eq!(
            tidy("  the residual   block\nhelps "),
            "The residual block helps"
        );
        assert_eq!(tidy(""), "");
        assert_eq!(tidy("über alles"), "Über alles");
    }

    #[test]
    fn mixes_down_to_mono() {
        assert_eq!(to_mono(&[1.0, 0.0, 0.5, 0.5], 2), vec![0.5, 0.5]);
        assert_eq!(to_mono(&[0.25, 0.75], 1), vec![0.25, 0.75]);
    }

    #[test]
    fn detects_silence() {
        assert!(is_silent(&[0.0, 0.001, -0.002]));
        assert!(!is_silent(&[0.0, 0.2, -0.3]));
        assert!(is_silent(&[]));
    }

    #[test]
    fn download_size_matches_catalog() {
        assert_eq!(download_size(), 670_576_784);
    }
}
