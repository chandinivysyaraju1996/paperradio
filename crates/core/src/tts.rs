//! Speech synthesis with sherpa-onnx (Kokoro or Piper voices).
//!
//! With the default `espeak` feature, text is turned into phonemes by
//! espeak-ng (via piper-phonemize), so any word — including scientific jargon
//! — gets a pronunciation. That links GPL-3.0 code. Without the feature, the
//! Kokoro voice uses the word lexicon shipped with the model instead, and
//! words missing from it may be skipped.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use sherpa_onnx::{
    GenerationConfig, OfflineTts, OfflineTtsConfig, OfflineTtsKokoroModelConfig,
    OfflineTtsModelConfig, OfflineTtsVitsModelConfig,
};

/// English Kokoro v1.0 voices, in speaker-id order (ids 0–27).
pub const KOKORO_VOICES: [&str; 28] = [
    "af_alloy",
    "af_aoede",
    "af_bella",
    "af_heart",
    "af_jessica",
    "af_kore",
    "af_nicole",
    "af_nova",
    "af_river",
    "af_sarah",
    "af_sky",
    "am_adam",
    "am_echo",
    "am_eric",
    "am_fenrir",
    "am_liam",
    "am_michael",
    "am_onyx",
    "am_puck",
    "am_santa",
    "bf_alice",
    "bf_emma",
    "bf_isabella",
    "bf_lily",
    "bm_daniel",
    "bm_fable",
    "bm_george",
    "bm_lewis",
];

pub const DEFAULT_KOKORO_VOICE: &str = "af_heart";

/// True when this build pronounces text with espeak-ng (the `espeak` feature).
pub const USES_ESPEAK: bool = cfg!(feature = "espeak");

/// Speaker id for a Kokoro voice name (or a plain number).
pub fn kokoro_speaker_id(voice: &str) -> Result<i32> {
    if let Ok(n) = voice.parse::<i32>()
        && (0..KOKORO_VOICES.len() as i32).contains(&n)
    {
        return Ok(n);
    }
    KOKORO_VOICES
        .iter()
        .position(|v| v.eq_ignore_ascii_case(voice))
        .map(|i| i as i32)
        .ok_or_else(|| anyhow!("unknown voice '{voice}'; run `paperradio voices` to list them"))
}

/// Phonemizer language for a Kokoro voice: British voices start with 'b'.
pub fn voice_language(voice: &str) -> &'static str {
    if voice.starts_with('b') {
        "en-gb"
    } else {
        "en-us"
    }
}

/// Anything that turns text into mono samples. `Voice` is the real one;
/// tests use a fake so the player can be checked without a model.
pub trait Speaker: Send {
    fn sample_rate(&self) -> u32;
    fn speak(&self, text: &str, speed: f32) -> Result<Vec<f32>>;
}

impl Speaker for Voice {
    fn sample_rate(&self) -> u32 {
        Voice::sample_rate(self)
    }

    fn speak(&self, text: &str, speed: f32) -> Result<Vec<f32>> {
        Voice::speak(self, text, speed)
    }
}

/// A voice choice as the app and settings describe it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    Kokoro,
    Piper,
}

/// Where a voice's files live once installed.
pub fn voice_model(models_dir: &Path, engine: &Engine, voice: &str) -> VoiceModel {
    match engine {
        Engine::Kokoro => VoiceModel::Kokoro {
            dir: crate::models::install_dir(models_dir, &crate::models::KOKORO),
            voice: voice.to_string(),
        },
        Engine::Piper => VoiceModel::Piper {
            dir: crate::models::install_dir(models_dir, &crate::models::PIPER_LESSAC),
        },
    }
}

/// The model download an engine needs.
pub fn engine_asset(engine: &Engine) -> crate::models::Asset {
    match engine {
        Engine::Kokoro => crate::models::KOKORO,
        Engine::Piper => crate::models::PIPER_LESSAC,
    }
}

/// Human description of a Kokoro voice id, e.g. "af_heart" → ("Heart", "American", "female").
pub fn describe_voice(voice: &str) -> (String, &'static str, &'static str) {
    let (prefix, name) = voice.split_once('_').unwrap_or(("", voice));
    let accent = if prefix.starts_with('b') {
        "British"
    } else {
        "American"
    };
    let gender = if prefix.ends_with('m') {
        "male"
    } else {
        "female"
    };
    let mut chars = name.chars();
    let pretty = chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default();
    (pretty, accent, gender)
}

#[derive(Clone, Debug)]
pub enum VoiceModel {
    Kokoro { dir: PathBuf, voice: String },
    Piper { dir: PathBuf },
}

pub struct Voice {
    tts: OfflineTts,
    sid: i32,
    lang: &'static str,
}

fn find_file(dir: &Path, pred: impl Fn(&str) -> bool) -> Result<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && p.file_name().and_then(|n| n.to_str()).is_some_and(&pred))
        .collect();
    found.sort();
    found
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("model file missing in {}", dir.display()))
}

fn path_str(p: &Path) -> Option<String> {
    Some(p.to_string_lossy().into_owned())
}

impl Voice {
    pub fn load(model: &VoiceModel) -> Result<Self> {
        // Tuning knobs: PAPERRADIO_TTS_THREADS, PAPERRADIO_TTS_PROVIDER (cpu, coreml).
        let threads = std::env::var("PAPERRADIO_TTS_THREADS")
            .ok()
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or_else(|| {
                std::thread::available_parallelism()
                    .map(|n| n.get().min(4))
                    .unwrap_or(2) as i32
            });
        let provider = std::env::var("PAPERRADIO_TTS_PROVIDER").ok();
        let (model_config, sid, lang) = match model {
            VoiceModel::Kokoro { dir, voice } => {
                let sid = kokoro_speaker_id(voice)?;
                let onnx = find_file(dir, |n| n.ends_with(".onnx"))?;
                let lang = voice_language(KOKORO_VOICES[sid as usize]);
                // Without espeak, use the lexicon that ships with the model.
                let lexicon = (!USES_ESPEAK).then(|| {
                    dir.join(if lang == "en-gb" {
                        "lexicon-gb-en.txt"
                    } else {
                        "lexicon-us-en.txt"
                    })
                });
                let kokoro = OfflineTtsKokoroModelConfig {
                    model: path_str(&onnx),
                    voices: path_str(&dir.join("voices.bin")),
                    tokens: path_str(&dir.join("tokens.txt")),
                    lexicon: lexicon.as_deref().and_then(path_str),
                    length_scale: 1.0,
                    ..Default::default()
                };
                (
                    OfflineTtsModelConfig {
                        kokoro,
                        num_threads: threads,
                        provider: provider.clone(),
                        ..Default::default()
                    },
                    sid,
                    lang,
                )
            }
            VoiceModel::Piper { dir } => {
                if !cfg!(feature = "espeak") {
                    bail!("Piper voices need the espeak phonemizer (build with default features)");
                }
                let onnx = find_file(dir, |n| n.ends_with(".onnx"))?;
                let vits = OfflineTtsVitsModelConfig {
                    model: path_str(&onnx),
                    tokens: path_str(&dir.join("tokens.txt")),
                    ..Default::default()
                };
                (
                    OfflineTtsModelConfig {
                        vits,
                        num_threads: threads,
                        provider: provider.clone(),
                        ..Default::default()
                    },
                    0,
                    "en-us",
                )
            }
        };
        let config = OfflineTtsConfig {
            model: model_config,
            max_num_sentences: 1,
            ..Default::default()
        };
        let tts =
            OfflineTts::create(&config).ok_or_else(|| anyhow!("could not load the voice model"))?;
        Ok(Self { tts, sid, lang })
    }

    pub fn sample_rate(&self) -> u32 {
        self.tts.sample_rate() as u32
    }

    /// Speaks `text` and returns mono samples in [-1, 1].
    pub fn speak(&self, text: &str, speed: f32) -> Result<Vec<f32>> {
        let mut config = GenerationConfig {
            sid: self.sid,
            speed,
            ..Default::default()
        };
        let input = phonemize_into(text, self.lang, &mut config)?;
        let audio = self
            .tts
            .generate_with_config(&input, &config, None::<fn(&[f32], f32) -> bool>)
            .ok_or_else(|| anyhow!("speech generation failed"))?;
        Ok(audio.samples().to_vec())
    }
}

/// Fills `config.phoneme_codepoints` when the espeak phonemizer is built in;
/// returns the text to pass to the engine (empty when phonemes are used).
#[cfg(feature = "espeak")]
fn phonemize_into(text: &str, lang: &str, config: &mut GenerationConfig) -> Result<String> {
    let result =
        piper_phonemize::phonemize(text, lang).ok_or_else(|| anyhow!("phonemizer failed"))?;
    let sentences: Vec<Vec<i32>> = (0..result.num_sentences())
        .filter_map(|i| result.get_phonemes(i))
        .filter(|p| !p.is_empty())
        .collect();
    if sentences.is_empty() {
        bail!("nothing to say in {text:?}");
    }
    config.phoneme_codepoints = Some(sentences);
    Ok(String::new())
}

#[cfg(not(feature = "espeak"))]
fn phonemize_into(text: &str, _lang: &str, _config: &mut GenerationConfig) -> Result<String> {
    Ok(text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_voices() {
        assert_eq!(
            describe_voice("af_heart"),
            ("Heart".to_string(), "American", "female")
        );
        assert_eq!(
            describe_voice("bm_lewis"),
            ("Lewis".to_string(), "British", "male")
        );
    }

    #[test]
    fn voice_names_map_to_ids() {
        assert_eq!(kokoro_speaker_id("af_heart").unwrap(), 3);
        assert_eq!(kokoro_speaker_id("BM_LEWIS").unwrap(), 27);
        assert_eq!(kokoro_speaker_id("5").unwrap(), 5);
        assert!(kokoro_speaker_id("99").is_err());
        assert!(kokoro_speaker_id("nobody").is_err());
        assert_eq!(voice_language("bf_emma"), "en-gb");
        assert_eq!(voice_language("af_heart"), "en-us");
    }
}
