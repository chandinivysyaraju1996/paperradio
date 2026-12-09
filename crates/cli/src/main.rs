//! `paperradio` — listen to scientific papers, fully offline.

use std::collections::VecDeque;
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand, ValueEnum};
use indicatif::{ProgressBar, ProgressStyle};

use paperradio_core::audio::{self, CHAPTER_PAUSE, ChapterMark, SENTENCE_PAUSE, WavOut};
use paperradio_core::clean::CleanOptions;
use paperradio_core::layout::{BlockKind, is_two_column, reading_order, remove_running_heads};
use paperradio_core::models::{self, Asset};
use paperradio_core::paper::{DataDir, analyze};
use paperradio_core::pdf::PdfReader;
use paperradio_core::script::{Mode, Script, build_script};
use paperradio_core::structure::{Paper, SectionKind};
use paperradio_core::tts::{DEFAULT_KOKORO_VOICE, KOKORO_VOICES, Voice, VoiceModel};

#[derive(Parser)]
#[command(
    name = "paperradio",
    version,
    about = "Listen to scientific papers, fully offline."
)]
struct Cli {
    /// Data folder for models and papers [default: platform data dir, or $PAPERRADIO_HOME]
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Download and verify PDFium and a voice (one time; the only step that uses the internet)
    Setup {
        #[arg(long, value_enum, default_value = "kokoro")]
        voice: SetupVoice,
    },
    /// List the Kokoro voices
    Voices,
    /// Speak a piece of text (to test voices and pronunciations)
    Say {
        text: String,
        /// Write to a .wav file instead of playing
        #[arg(long, short)]
        out: Option<PathBuf>,
        #[command(flatten)]
        voice: VoiceArgs,
    },
    /// Show the detected title, sections and paragraphs (for checking extraction)
    Inspect {
        pdf: PathBuf,
        /// Also print every line in reading order, with page and font size
        #[arg(long)]
        lines: bool,
    },
    /// Print the text that would be read aloud
    Text {
        pdf: PathBuf,
        #[command(flatten)]
        listen: ListenArgs,
    },
    /// Write the paper as audio (.wav, or .m4a on macOS) plus a chapter list
    Read {
        pdf: PathBuf,
        /// Output file: .wav or .m4a
        #[arg(long, short)]
        out: PathBuf,
        #[command(flatten)]
        listen: ListenArgs,
        #[command(flatten)]
        voice: VoiceArgs,
    },
    /// Play the paper aloud, printing each sentence as it is spoken
    Play {
        pdf: PathBuf,
        #[command(flatten)]
        listen: ListenArgs,
        #[command(flatten)]
        voice: VoiceArgs,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum SetupVoice {
    Kokoro,
    Piper,
    All,
}

#[derive(Clone, Copy, ValueEnum, PartialEq)]
enum Engine {
    Kokoro,
    Piper,
}

#[derive(Clone, Copy, ValueEnum)]
enum ModeArg {
    /// Whole paper, without front matter, references, acknowledgements and appendices
    Full,
    /// ~5 minutes: abstract, end of introduction, captions, conclusion
    Skim,
    /// Only the sections named with --sections
    Sections,
}

#[derive(Args)]
struct ListenArgs {
    #[arg(long, value_enum, default_value = "full")]
    mode: ModeArg,
    /// With --mode sections: comma-separated kinds, e.g. methods,results
    #[arg(long, value_delimiter = ',')]
    sections: Vec<String>,
    /// Keep citations like [12] and (Smith et al., 2020)
    #[arg(long)]
    keep_citations: bool,
}

#[derive(Args)]
struct VoiceArgs {
    #[arg(long, value_enum, default_value = "kokoro")]
    engine: Engine,
    /// Kokoro voice name or id (see `paperradio voices`)
    #[arg(long, default_value = DEFAULT_KOKORO_VOICE)]
    voice: String,
    /// Speaking speed, 0.5–2.0
    #[arg(long, default_value_t = 1.0)]
    speed: f32,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let data = match cli.data_dir {
        Some(dir) => DataDir::new(dir),
        None => DataDir::default_location()?,
    };
    match cli.command {
        Command::Setup { voice } => setup(&data, voice),
        Command::Voices => {
            for (id, name) in KOKORO_VOICES.iter().enumerate() {
                let accent = if name.starts_with('a') {
                    "American"
                } else {
                    "British"
                };
                let gender = if name.chars().nth(1) == Some('f') {
                    "female"
                } else {
                    "male"
                };
                let default = if *name == DEFAULT_KOKORO_VOICE {
                    "  (default)"
                } else {
                    ""
                };
                println!("{id:>2}  {name:<12} {accent} {gender}{default}");
            }
            Ok(())
        }
        Command::Say { text, out, voice } => say(&data, &text, out.as_deref(), &voice),
        Command::Inspect { pdf, lines } => inspect(&data, &pdf, lines),
        Command::Text { pdf, listen } => {
            let script = load_script(&data, &pdf, &listen)?;
            print_script(&script);
            Ok(())
        }
        Command::Read {
            pdf,
            out,
            listen,
            voice,
        } => read(&data, &pdf, &out, &listen, &voice),
        Command::Play { pdf, listen, voice } => play(&data, &pdf, &listen, &voice),
    }
}

// ------------------------------------------------------------------- setup

fn bytes_style() -> ProgressStyle {
    ProgressStyle::with_template("{msg:32} [{bar:30}] {bytes}/{total_bytes} {eta}")
        .unwrap()
        .progress_chars("=> ")
}

fn install(data: &DataDir, asset: &Asset) -> Result<PathBuf> {
    let models_dir = data.models();
    if models::is_installed(&models_dir, asset) {
        println!("✓ {} (already installed)", asset.description);
        return Ok(models::install_dir(&models_dir, asset));
    }
    let bar = ProgressBar::new(asset.size)
        .with_style(bytes_style())
        .with_message(asset.description);
    let dir = models::install(&models_dir, asset, &mut |done, _| bar.set_position(done))?;
    bar.finish_and_clear();
    println!("✓ {} — downloaded, SHA-256 verified", asset.description);
    Ok(dir)
}

fn setup(data: &DataDir, voice: SetupVoice) -> Result<()> {
    println!("Data folder: {}", data.root().display());
    let pdfium = models::pdfium_asset()?;
    let mut assets = vec![pdfium];
    if matches!(voice, SetupVoice::Kokoro | SetupVoice::All) {
        assets.push(models::KOKORO);
    }
    if matches!(voice, SetupVoice::Piper | SetupVoice::All) {
        assets.push(models::PIPER_LESSAC);
    }
    let total: u64 = assets
        .iter()
        .filter(|a| !models::is_installed(&data.models(), a))
        .map(|a| a.size)
        .sum();
    if total > 0 {
        println!(
            "Downloading {:.0} MB (one time). After this, Paper Radio works offline.",
            total as f64 / 1e6
        );
    }
    for asset in &assets {
        install(data, asset)?;
    }
    println!("Ready.");
    Ok(())
}

// --------------------------------------------------------------- analysis

fn reader(data: &DataDir) -> Result<PdfReader> {
    let asset = models::pdfium_asset()?;
    if !models::is_installed(&data.models(), &asset) {
        bail!("PDFium isn't installed yet — run `paperradio setup` first");
    }
    PdfReader::load(&models::install_dir(&data.models(), &asset))
}

fn mode_of(listen: &ListenArgs) -> Result<Mode> {
    Ok(match listen.mode {
        ModeArg::Full => Mode::Full,
        ModeArg::Skim => Mode::Skim,
        ModeArg::Sections => {
            if listen.sections.is_empty() {
                bail!("--mode sections needs --sections, e.g. --sections methods,results");
            }
            let kinds = listen
                .sections
                .iter()
                .map(|s| {
                    SectionKind::from_name(s).with_context(|| {
                        let names: Vec<&str> = SectionKind::ALL.iter().map(|k| k.name()).collect();
                        format!("unknown section '{s}'; choose from {}", names.join(", "))
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            Mode::Sections(kinds)
        }
    })
}

fn load_script(data: &DataDir, pdf: &Path, listen: &ListenArgs) -> Result<Script> {
    let mode = mode_of(listen)?;
    let (_, paper) = analyze(&reader(data)?, data, pdf)?;
    let opts = CleanOptions {
        keep_citations: listen.keep_citations,
    };
    Ok(build_script(&paper, &mode, &opts, &data.pronunciations()?))
}

fn preview(text: &str, max: usize) -> String {
    let t: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        format!("{t}…")
    } else {
        t
    }
}

fn inspect(data: &DataDir, pdf: &Path, show_lines: bool) -> Result<()> {
    let reader = reader(data)?;
    let mut extracted = reader.extract(pdf)?;
    let two_col = extracted.pages.iter().filter(|p| is_two_column(p)).count();
    println!("Pages: {} ({} two-column)", extracted.pages.len(), two_col);
    println!("Bookmarks: {}", extracted.outline.len());

    if show_lines {
        remove_running_heads(&mut extracted.pages);
        for page in &extracted.pages {
            println!("\n--- page {} ---", page.index + 1);
            for line in reading_order(page) {
                let bold = if line.bold { " B" } else { "" };
                println!("[{:>5.1}{bold}] {}", line.font_size, line.text);
            }
        }
        println!();
    }

    let (id, paper) = analyze(&reader, data, pdf)?;
    print_paper(&paper);
    println!("\nSaved to {}", data.paper(&id).display());
    Ok(())
}

fn print_paper(paper: &Paper) {
    println!("Title: {}", paper.title.as_deref().unwrap_or("(not found)"));
    for s in &paper.sections {
        let count = |k: BlockKind| s.paragraphs.iter().filter(|p| p.kind == k).count();
        let indent = "  ".repeat(s.level.saturating_sub(1) as usize);
        println!(
            "\n{indent}[{}] {} — {} paragraphs, {} captions, {} equations/tables",
            s.kind.name(),
            s.title,
            count(BlockKind::Paragraph),
            count(BlockKind::Caption),
            count(BlockKind::Equation)
        );
        for p in s.paragraphs.iter().take(3) {
            println!(
                "{indent}    p{} {:?}: {}",
                p.page + 1,
                p.kind,
                preview(&p.text, 90)
            );
        }
        if s.paragraphs.len() > 3 {
            println!("{indent}    …");
        }
    }
}

fn minutes_estimate(script: &Script, speed: f32) -> f64 {
    // About 900 characters per minute at normal speed.
    script.char_count() as f64 / 900.0 / speed.max(0.1) as f64
}

fn print_script(script: &Script) {
    for chapter in &script.chapters {
        println!("\n## {}\n", chapter.title);
        for s in &chapter.sentences {
            println!("{}", s.text);
        }
    }
    if !script.acronyms.is_empty() {
        println!("\n## Acronyms learned\n");
        for (a, long) in &script.acronyms {
            println!("{a} = {long}");
        }
    }
    eprintln!(
        "\n{} chapters, {} sentences, about {:.0} min at 1.0×",
        script.chapters.len(),
        script.sentence_count(),
        minutes_estimate(script, 1.0)
    );
}

// ------------------------------------------------------------------ speech

fn load_voice(data: &DataDir, args: &VoiceArgs) -> Result<Voice> {
    if !(0.5..=2.0).contains(&args.speed) {
        bail!("--speed must be between 0.5 and 2.0");
    }
    let models_dir = data.models();
    let (asset, model) = match args.engine {
        Engine::Kokoro => {
            let dir = models::install_dir(&models_dir, &models::KOKORO);
            (
                models::KOKORO,
                VoiceModel::Kokoro {
                    dir,
                    voice: args.voice.clone(),
                },
            )
        }
        Engine::Piper => {
            let dir = models::install_dir(&models_dir, &models::PIPER_LESSAC);
            (models::PIPER_LESSAC, VoiceModel::Piper { dir })
        }
    };
    if !models::is_installed(&models_dir, &asset) {
        let flag = if args.engine == Engine::Piper {
            " --voice piper"
        } else {
            ""
        };
        bail!(
            "{} isn't installed yet — run `paperradio setup{flag}`",
            asset.description
        );
    }
    let start = Instant::now();
    let voice = Voice::load(&model)?;
    eprintln!("Voice loaded in {:.1}s", start.elapsed().as_secs_f32());
    Ok(voice)
}

fn read(
    data: &DataDir,
    pdf: &Path,
    out: &Path,
    listen: &ListenArgs,
    args: &VoiceArgs,
) -> Result<()> {
    let ext = out
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_lowercase);
    let wants_m4a = match ext.as_deref() {
        Some("wav") => false,
        Some("m4a") => true,
        _ => bail!("--out must end in .wav or .m4a"),
    };
    let script = load_script(data, pdf, listen)?;
    eprintln!(
        "{}: {} chapters, {} sentences (about {:.0} min)",
        script.title,
        script.chapters.len(),
        script.sentence_count(),
        minutes_estimate(&script, args.speed)
    );
    let voice = load_voice(data, args)?;
    let rate = voice.sample_rate();
    let wav_path = if wants_m4a {
        out.with_extension("tmp.wav")
    } else {
        out.to_path_buf()
    };
    let mut wav = WavOut::create(&wav_path, rate)?;

    let bar = ProgressBar::new(script.sentence_count() as u64).with_style(
        ProgressStyle::with_template("{msg:28} [{bar:30}] {pos}/{len} sentences {eta}")
            .unwrap()
            .progress_chars("=> "),
    );
    let start = Instant::now();
    let mut marks = Vec::new();
    let mut skipped = 0;
    for (i, chapter) in script.chapters.iter().enumerate() {
        if i > 0 {
            wav.write(&audio::silence(CHAPTER_PAUSE, rate))?;
        }
        marks.push(ChapterMark {
            start_seconds: wav.position(),
            title: chapter.title.clone(),
        });
        bar.set_message(preview(&chapter.title, 28));
        for sentence in &chapter.sentences {
            match voice.speak(&sentence.text, args.speed) {
                Ok(samples) => {
                    wav.write(&samples)?;
                    wav.write(&audio::silence(SENTENCE_PAUSE / args.speed, rate))?;
                }
                Err(e) => {
                    skipped += 1;
                    bar.println(format!("skipped sentence {}: {e}", sentence.id));
                }
            }
            bar.inc(1);
        }
    }
    bar.finish_and_clear();
    let duration = wav.position();
    wav.finish()?;
    if wants_m4a {
        audio::encode_m4a(&wav_path, out)?;
        std::fs::remove_file(&wav_path)?;
    }
    let chapters_path = out.with_extension("chapters.txt");
    std::fs::write(&chapters_path, audio::chapters_text(&marks))?;

    let elapsed = start.elapsed().as_secs_f64();
    println!(
        "Wrote {} ({:.1} min of audio)",
        out.display(),
        duration / 60.0
    );
    println!("Chapters: {}", chapters_path.display());
    println!(
        "Generated in {:.1} min — {:.2}× real time",
        elapsed / 60.0,
        elapsed / duration.max(0.001)
    );
    if skipped > 0 {
        println!("{skipped} sentence(s) could not be spoken and were skipped");
    }
    Ok(())
}

fn say(data: &DataDir, text: &str, out: Option<&Path>, args: &VoiceArgs) -> Result<()> {
    let pron = data.pronunciations()?;
    let cleaned = paperradio_core::clean::clean_for_speech(
        text,
        &CleanOptions {
            keep_citations: true,
        },
        &pron,
    );
    if cleaned != text {
        eprintln!("Spoken as: {cleaned}");
    }
    let voice = load_voice(data, args)?;
    let start = Instant::now();
    let samples = voice.speak(&cleaned, args.speed)?;
    let seconds = samples.len() as f64 / voice.sample_rate() as f64;
    eprintln!(
        "{seconds:.1}s of audio in {:.1}s — {:.2}× real time",
        start.elapsed().as_secs_f64(),
        start.elapsed().as_secs_f64() / seconds.max(0.001)
    );
    match out {
        Some(path) => {
            let mut wav = WavOut::create(path, voice.sample_rate())?;
            wav.write(&samples)?;
            wav.finish()?;
            println!("Wrote {}", path.display());
        }
        None => {
            let sink = rodio::DeviceSinkBuilder::open_default_sink()
                .context("opening the audio output")?;
            let player = rodio::Player::connect_new(sink.mixer());
            let rate = NonZero::new(voice.sample_rate()).context("bad sample rate")?;
            player.append(rodio::buffer::SamplesBuffer::new(
                NonZero::new(1u16).unwrap(),
                rate,
                samples,
            ));
            player.sleep_until_end();
        }
    }
    Ok(())
}

struct Clip {
    chapter: Option<String>,
    text: String,
    samples: Vec<f32>,
}

fn play(data: &DataDir, pdf: &Path, listen: &ListenArgs, args: &VoiceArgs) -> Result<()> {
    let script = load_script(data, pdf, listen)?;
    let voice = load_voice(data, args)?;
    let rate = voice.sample_rate();
    let speed = args.speed;

    // Generate a few sentences ahead on a worker thread.
    let (tx, rx) = mpsc::sync_channel::<Clip>(4);
    let chapters = script.chapters.clone();
    let worker = std::thread::spawn(move || {
        for (i, chapter) in chapters.iter().enumerate() {
            for (j, sentence) in chapter.sentences.iter().enumerate() {
                let Ok(mut samples) = voice.speak(&sentence.text, speed) else {
                    continue;
                };
                if j == 0 && i > 0 {
                    let mut lead = audio::silence(CHAPTER_PAUSE, rate);
                    lead.append(&mut samples);
                    samples = lead;
                }
                samples.extend(audio::silence(SENTENCE_PAUSE / speed, rate));
                let clip = Clip {
                    chapter: (j == 0).then(|| chapter.title.clone()),
                    text: sentence.text.clone(),
                    samples,
                };
                if tx.send(clip).is_err() {
                    return;
                }
            }
        }
    });

    let sink = rodio::DeviceSinkBuilder::open_default_sink().context("opening the audio output")?;
    let player = rodio::Player::connect_new(sink.mixer());
    let mut labels: VecDeque<(Option<String>, String)> = VecDeque::new();
    let mut appended = 0usize;
    let mut shown = 0usize;
    let mut producing = true;
    eprintln!("Playing {} — Ctrl-C to stop", script.title);

    loop {
        if producing {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(clip) => {
                    let channels = NonZero::new(1u16).unwrap();
                    let sample_rate = NonZero::new(rate).context("bad sample rate")?;
                    player.append(rodio::buffer::SamplesBuffer::new(
                        channels,
                        sample_rate,
                        clip.samples,
                    ));
                    labels.push_back((clip.chapter, clip.text));
                    appended += 1;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => producing = false,
            }
        } else {
            std::thread::sleep(Duration::from_millis(100));
        }
        // The clip now playing is the first one not yet finished.
        let playing = appended - player.len();
        while shown <= playing && shown < appended {
            let (chapter, text) = labels.pop_front().unwrap_or_default();
            if let Some(title) = chapter {
                println!("\n== {title} ==");
            }
            println!("  {text}");
            shown += 1;
        }
        if !producing && player.empty() {
            break;
        }
    }
    worker.join().ok();
    Ok(())
}
