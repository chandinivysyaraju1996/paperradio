//! Rendering a whole script to an audio file, with chapter marks.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Result, bail};

use crate::audio::{self, CHAPTER_PAUSE, ChapterMark, SENTENCE_PAUSE, WavOut};
use crate::script::Script;
use crate::tts::Speaker;

/// Progress reported after each sentence.
#[derive(Clone, Debug, serde::Serialize)]
pub struct RenderProgress {
    pub done: usize,
    pub total: usize,
    pub chapter: String,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct RenderReport {
    pub output: PathBuf,
    pub chapters_file: PathBuf,
    /// Length of the audio, in seconds.
    pub seconds: f64,
    /// Time taken to generate it, in seconds.
    pub elapsed: f64,
    /// Sentences that could not be spoken: (sentence id, error).
    pub skipped: Vec<(usize, String)>,
    pub chapters: Vec<ChapterMark>,
}

/// The output kinds `export` can write, chosen by file extension.
pub fn output_is_m4a(out: &Path) -> Result<bool> {
    let ext = out
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_lowercase);
    match ext.as_deref() {
        Some("wav") => Ok(false),
        Some("m4a") => Ok(true),
        _ => bail!("the output file must end in .wav or .m4a"),
    }
}

/// Speaks every sentence of `script` into `out` (.wav, or .m4a on macOS) and
/// writes `<out>.chapters.txt`. `progress` is called after each sentence;
/// returning `false` cancels, removing the partial file.
pub fn export(
    speaker: &dyn Speaker,
    script: &Script,
    speed: f32,
    out: &Path,
    progress: &mut dyn FnMut(&RenderProgress) -> bool,
) -> Result<RenderReport> {
    let wants_m4a = output_is_m4a(out)?;
    let wav_path = if wants_m4a {
        out.with_extension("tmp.wav")
    } else {
        out.to_path_buf()
    };
    let start = Instant::now();
    let result = write_wav(speaker, script, speed, &wav_path, progress);
    let (seconds, skipped, chapters) = match result {
        Ok(r) => r,
        Err(e) => {
            let _ = std::fs::remove_file(&wav_path);
            return Err(e);
        }
    };
    if wants_m4a {
        let encoded = audio::encode_m4a(&wav_path, out);
        let _ = std::fs::remove_file(&wav_path);
        encoded?;
    }
    let chapters_file = out.with_extension("chapters.txt");
    std::fs::write(&chapters_file, audio::chapters_text(&chapters))?;
    Ok(RenderReport {
        output: out.to_path_buf(),
        chapters_file,
        seconds,
        elapsed: start.elapsed().as_secs_f64(),
        skipped,
        chapters,
    })
}

type WavResult = (f64, Vec<(usize, String)>, Vec<ChapterMark>);

fn write_wav(
    speaker: &dyn Speaker,
    script: &Script,
    speed: f32,
    wav_path: &Path,
    progress: &mut dyn FnMut(&RenderProgress) -> bool,
) -> Result<WavResult> {
    let rate = speaker.sample_rate();
    let mut wav = WavOut::create(wav_path, rate)?;
    let total = script.sentence_count();
    let mut done = 0;
    let mut marks = Vec::new();
    let mut skipped = Vec::new();
    for (i, chapter) in script.chapters.iter().enumerate() {
        if i > 0 {
            wav.write(&audio::silence(CHAPTER_PAUSE, rate))?;
        }
        marks.push(ChapterMark {
            start_seconds: wav.position(),
            title: chapter.title.clone(),
        });
        for sentence in &chapter.sentences {
            match speaker.speak(&sentence.text, speed) {
                Ok(samples) => {
                    wav.write(&samples)?;
                    wav.write(&audio::silence(SENTENCE_PAUSE / speed, rate))?;
                }
                Err(e) => skipped.push((sentence.id, e.to_string())),
            }
            done += 1;
            let keep_going = progress(&RenderProgress {
                done,
                total,
                chapter: chapter.title.clone(),
            });
            if !keep_going {
                bail!("export cancelled");
            }
        }
    }
    let seconds = wav.position();
    wav.finish()?;
    Ok((seconds, skipped, marks))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::script::{Chapter, Sentence};
    use crate::structure::SectionKind;

    /// One sample per character; "fail" can't be spoken.
    pub struct FakeSpeaker;

    impl Speaker for FakeSpeaker {
        fn sample_rate(&self) -> u32 {
            100
        }
        fn speak(&self, text: &str, _speed: f32) -> Result<Vec<f32>> {
            if text == "fail" {
                bail!("cannot say that");
            }
            Ok(vec![0.1; text.len()])
        }
    }

    pub fn script(chapters: &[(&str, &[&str])]) -> Script {
        let mut id = 0;
        Script {
            title: "T".into(),
            acronyms: Default::default(),
            chapters: chapters
                .iter()
                .map(|(title, sentences)| Chapter {
                    title: title.to_string(),
                    kind: SectionKind::Other,
                    sentences: sentences
                        .iter()
                        .map(|t| {
                            id += 1;
                            Sentence {
                                id: id - 1,
                                page: 0,
                                text: t.to_string(),
                                role: Default::default(),
                                starts_paragraph: false,
                            }
                        })
                        .collect(),
                })
                .collect(),
        }
    }

    #[test]
    fn exports_wav_with_chapters_and_skips_failures() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("p.wav");
        let s = script(&[("Intro", &["hello", "fail"]), ("Methods", &["abc"])]);
        let mut seen = vec![];
        let report = export(&FakeSpeaker, &s, 1.0, &out, &mut |p| {
            seen.push(p.done);
            true
        })
        .unwrap();
        assert_eq!(seen, [1, 2, 3]);
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(report.chapters.len(), 2);
        // hello + pause (25) + chapter pause (90) + abc + pause (25)
        assert!((report.seconds - (5.0 + 25.0 + 90.0 + 3.0 + 25.0) / 100.0).abs() < 1e-9);
        assert!((report.chapters[1].start_seconds - 1.2).abs() < 1e-9);
        let text = std::fs::read_to_string(dir.path().join("p.chapters.txt")).unwrap();
        assert_eq!(text, "00:00:00 Intro\n00:00:01 Methods\n");
    }

    #[test]
    fn cancelling_removes_the_partial_file() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("p.wav");
        let s = script(&[("Intro", &["one", "two"])]);
        let err = export(&FakeSpeaker, &s, 1.0, &out, &mut |_| false).unwrap_err();
        assert!(err.to_string().contains("cancelled"));
        assert!(!out.exists());
    }

    #[test]
    fn rejects_unknown_extensions() {
        assert!(output_is_m4a(Path::new("a.mp3")).is_err());
        assert!(output_is_m4a(Path::new("a.M4A")).unwrap());
    }
}
