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
        &Default::default(),
        &Default::default(),
    );
    assert_eq!(script.chapters.len(), 3);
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
