//! Audio output: streaming WAV writing, pauses, chapter marks and M4A export.

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

/// Pause after each sentence and before each new chapter, in seconds.
pub const SENTENCE_PAUSE: f32 = 0.25;
pub const CHAPTER_PAUSE: f32 = 0.9;

pub fn silence(seconds: f32, sample_rate: u32) -> Vec<f32> {
    vec![0.0; (seconds.max(0.0) * sample_rate as f32) as usize]
}

/// Converts float samples to 16-bit PCM with clipping.
pub fn to_i16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16
}

/// Mono 16-bit WAV writer that streams to disk.
pub struct WavOut {
    writer: hound::WavWriter<BufWriter<File>>,
    sample_rate: u32,
    samples: u64,
}

impl WavOut {
    pub fn create(path: &Path, sample_rate: u32) -> Result<Self> {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let writer = hound::WavWriter::create(path, spec)
            .with_context(|| format!("creating {}", path.display()))?;
        Ok(Self {
            writer,
            sample_rate,
            samples: 0,
        })
    }

    pub fn write(&mut self, samples: &[f32]) -> Result<()> {
        for &s in samples {
            self.writer.write_sample(to_i16(s))?;
        }
        self.samples += samples.len() as u64;
        Ok(())
    }

    /// Seconds written so far.
    pub fn position(&self) -> f64 {
        self.samples as f64 / self.sample_rate as f64
    }

    pub fn finish(self) -> Result<()> {
        self.writer.finalize()?;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChapterMark {
    pub start_seconds: f64,
    pub title: String,
}

pub fn format_timestamp(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    format!(
        "{:02}:{:02}:{:02}",
        total / 3600,
        (total / 60) % 60,
        total % 60
    )
}

/// Plain-text chapter list ("00:01:23 Methods"), one per line — the format
/// YouTube and many podcast tools accept.
pub fn chapters_text(marks: &[ChapterMark]) -> String {
    marks
        .iter()
        .map(|m| format!("{} {}\n", format_timestamp(m.start_seconds), m.title))
        .collect()
}

/// Encodes WAV → AAC M4A using macOS's built-in `afconvert`.
pub fn encode_m4a(wav: &Path, m4a: &Path) -> Result<()> {
    if !cfg!(target_os = "macos") {
        bail!("M4A export currently uses macOS's afconvert; use a .wav output on this system");
    }
    let status = Command::new("/usr/bin/afconvert")
        .args(["-f", "m4af", "-d", "aac", "-b", "64000"])
        .arg(wav)
        .arg(m4a)
        .status()
        .context("running afconvert")?;
    if !status.success() {
        bail!("afconvert failed with {status}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_and_clips_samples() {
        assert_eq!(to_i16(0.0), 0);
        assert_eq!(to_i16(1.0), i16::MAX);
        assert_eq!(to_i16(2.0), i16::MAX);
        assert_eq!(to_i16(-2.0), -i16::MAX);
    }

    #[test]
    fn writes_a_valid_wav() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.wav");
        let mut out = WavOut::create(&path, 24_000).unwrap();
        out.write(&[0.0, 0.5, -0.5]).unwrap();
        out.write(&silence(0.5, 24_000)).unwrap();
        assert!((out.position() - (3.0 + 12_000.0) / 24_000.0).abs() < 1e-9);
        out.finish().unwrap();
        let reader = hound::WavReader::open(&path).unwrap();
        assert_eq!(reader.spec().sample_rate, 24_000);
        assert_eq!(reader.spec().channels, 1);
        assert_eq!(reader.len(), 12_003);
    }

    #[test]
    fn formats_chapter_marks() {
        let marks = vec![
            ChapterMark {
                start_seconds: 0.0,
                title: "Title".into(),
            },
            ChapterMark {
                start_seconds: 3725.4,
                title: "Methods".into(),
            },
        ];
        assert_eq!(chapters_text(&marks), "00:00:00 Title\n01:02:05 Methods\n");
    }
}
