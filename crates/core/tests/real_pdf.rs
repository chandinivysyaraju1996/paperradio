//! Integration tests against the real PDFium library and voice model.
//! They need `paperradio setup` to have run, so they are ignored by default:
//!
//!     cargo test -- --ignored

use paperradio_core::layout::layout_document;
use paperradio_core::models;
use paperradio_core::paper::DataDir;
use paperradio_core::pdf::{PdfReader, write_test_pdf};
use paperradio_core::script::{Mode, build_script};
use paperradio_core::structure::{SectionKind, build_paper};
use paperradio_core::tts::{DEFAULT_KOKORO_VOICE, Voice, VoiceModel};

fn data() -> DataDir {
    DataDir::default_location().expect("data dir")
}

fn reader() -> PdfReader {
    let data = data();
    let asset = models::pdfium_asset().unwrap();
    assert!(
        models::is_installed(&data.models(), &asset),
        "run `paperradio setup` first"
    );
    PdfReader::load(&models::install_dir(&data.models(), &asset)).unwrap()
}

#[test]
#[ignore = "needs PDFium from `paperradio setup`"]
fn two_column_pdf_round_trip() {
    let reader = reader();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("two-col.pdf");
    // A4 is 595 × 842 pt. Title across the top, then two columns.
    let mut lines: Vec<(usize, f32, f32, &str, f32, bool)> = vec![
        (0, 150.0, 780.0, "A Study of Listening", 18.0, true),
        (0, 50.0, 740.0, "1 Introduction", 12.0, true),
        (0, 50.0, 720.0, "Papers are long and dense", 10.0, false),
        (0, 50.0, 708.0, "and reading them takes time", 10.0, false),
        (0, 50.0, 696.0, "that many researchers lack.", 10.0, false),
        (0, 310.0, 740.0, "2 Methods", 12.0, true),
        (
            0,
            310.0,
            720.0,
            "We converted papers to speech",
            10.0,
            false,
        ),
        (0, 310.0, 708.0, "with an offline voice model", 10.0, false),
        (0, 310.0, 696.0, "running on a laptop.", 10.0, false),
    ];
    lines.push((0, 50.0, 684.0, "Listening helps on commutes.", 10.0, false));
    write_test_pdf(&reader, &path, 1, &lines).unwrap();

    let extracted = reader.extract(&path).unwrap();
    let paper = build_paper(layout_document(extracted.pages), &extracted.outline);
    assert_eq!(paper.title.as_deref(), Some("A Study of Listening"));
    let kinds: Vec<SectionKind> = paper.sections.iter().map(|s| s.kind).collect();
    assert_eq!(kinds, [SectionKind::Introduction, SectionKind::Methods]);
    assert_eq!(
        paper.sections[0].paragraphs[0].text,
        "Papers are long and dense and reading them takes time that many researchers lack. Listening helps on commutes."
    );
    assert_eq!(
        paper.sections[1].paragraphs[0].text,
        "We converted papers to speech with an offline voice model running on a laptop."
    );

    let script = build_script(
        &paper,
        &Mode::Full,
        None,
        &Default::default(),
        &Default::default(),
    );
    assert_eq!(script.chapters.len(), 3);
}

/// A page rendered from a text PDF, read back with the system's OCR.
#[cfg(all(target_os = "macos", feature = "ocr"))]
#[test]
#[ignore = "needs PDFium from `paperradio setup`"]
fn vision_reads_a_rendered_page() {
    let reader = reader();
    assert!(reader.can_recognize());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("page.pdf");
    let lines = [
        (0, 72.0, 760.0, "Deep Residual Learning", 18.0, true),
        (
            0,
            72.0,
            700.0,
            "Deeper neural networks are more difficult to train.",
            10.0,
            false,
        ),
    ];
    write_test_pdf(&reader, &path, 1, &lines).unwrap();
    let image = reader.render_page(&path, 0).unwrap();
    let found = paperradio_core::ocr::system_recognizer()
        .unwrap()
        .recognize(&image)
        .unwrap();
    let texts: Vec<&str> = found.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "Deep Residual Learning",
            "Deeper neural networks are more difficult to train."
        ]
    );
    // Top of the page first, in page fractions with the origin bottom-left.
    assert!(found[0].y0 > found[1].y1, "{found:?}");
    assert!(found.iter().all(|t| t.x0 > 0.1 && t.x0 < 0.15), "{found:?}");
}

#[test]
#[ignore = "needs the Kokoro voice from `paperradio setup`"]
fn kokoro_speaks() {
    let data = data();
    assert!(
        models::is_installed(&data.models(), &models::KOKORO),
        "run `paperradio setup` first"
    );
    let dir = models::install_dir(&data.models(), &models::KOKORO);
    let voice = Voice::load(&VoiceModel::Kokoro {
        dir,
        voice: DEFAULT_KOKORO_VOICE.into(),
    })
    .unwrap();
    let samples = voice
        .speak("Saccharomyces cerevisiae grows quickly.", 1.0)
        .unwrap();
    let seconds = samples.len() as f32 / voice.sample_rate() as f32;
    assert!((1.0..10.0).contains(&seconds), "{seconds}s");
    assert!(samples.iter().any(|s| s.abs() > 0.05), "audio is silent");
}

/// Plays clips instantly and silently, counting the samples.
struct CountingOut(std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl paperradio_core::player::AudioOut for CountingOut {
    fn append(&mut self, samples: Vec<f32>, _rate: u32) {
        self.0
            .fetch_add(samples.len(), std::sync::atomic::Ordering::SeqCst);
    }
    fn queued(&self) -> usize {
        0
    }
    fn set_paused(&mut self, _: bool) {}
    fn clear(&mut self) {}
}

#[test]
#[ignore = "needs the Kokoro voice from `paperradio setup`"]
fn player_speaks_a_script_with_kokoro() {
    use paperradio_core::player::{self, Command, Event, Player, Track};
    use paperradio_core::tts::Speaker;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let data = data();
    let model = VoiceModel::Kokoro {
        dir: models::install_dir(&data.models(), &models::KOKORO),
        voice: DEFAULT_KOKORO_VOICE.into(),
    };
    let samples = Arc::new(AtomicUsize::new(0));
    let out_samples = samples.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let loader: player::Loader = Box::new(|m| Ok(Box::new(Voice::load(m)?) as Box<dyn Speaker>));
    let p = Player::spawn(
        move || Ok(CountingOut(out_samples)),
        loader,
        1.0,
        move |e| {
            let _ = tx.send(e);
        },
    );
    p.send(Command::SetVoice(model));
    let tracks: Vec<Track> = ["Methods.", "We trained a residual network.", "It worked."]
        .iter()
        .enumerate()
        .map(|(i, t)| Track {
            sentence_id: i,
            chapter: 0,
            text: t.to_string(),
            chapter_start: i == 0,
        })
        .collect();
    p.send(Command::Load {
        tag: "test".into(),
        tracks,
        start: 0,
        play: true,
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let mut finished = false;
    while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(Event::Status(s)) if s.finished => {
                finished = true;
                break;
            }
            Ok(Event::Error(e)) => panic!("player error: {e}"),
            Ok(_) => {}
            Err(_) => break,
        }
    }
    assert!(finished, "played to the end");
    // Three sentences of speech at 24 kHz: well over a second of audio.
    assert!(samples.load(Ordering::SeqCst) > 24_000);
}

/// Kokoro says a note; Parakeet should write the same words back.
/// Needs `paperradio setup --voice dictation`.
#[test]
#[ignore = "needs the Kokoro and Parakeet models (paperradio setup --voice dictation)"]
fn parakeet_transcribes_kokoro_speech() {
    use paperradio_core::asr::{self, Parakeet, Transcriber};

    let data = data();
    let voice = Voice::load(&VoiceModel::Kokoro {
        dir: models::install_dir(&data.models(), &models::KOKORO),
        voice: DEFAULT_KOKORO_VOICE.into(),
    })
    .unwrap();
    let said = "Compare this with the residual network results in table two.";
    let samples = voice.speak(said, 1.0).unwrap();
    let model = Parakeet::load(&data.models()).unwrap();
    let heard = model.transcribe(voice.sample_rate(), &samples).unwrap();
    let words = |s: &str| {
        s.to_lowercase()
            .replace("2", "two")
            .chars()
            .filter(|c| c.is_alphanumeric() || c.is_whitespace())
            .collect::<String>()
    };
    assert_eq!(words(&heard), words(said), "heard {heard:?}");
    assert!(asr::is_silent(&vec![0.0; 16_000]));
}
