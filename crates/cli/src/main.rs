//! `paperradio` — listen to scientific papers, fully offline.

use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand, ValueEnum};
use indicatif::{ProgressBar, ProgressStyle};

use paperradio_core::audio::WavOut;
use paperradio_core::clean::CleanOptions;
use paperradio_core::layout::{BlockKind, is_two_column, reading_order, remove_running_heads};
use paperradio_core::library::Library;
use paperradio_core::models::{self, Asset};
use paperradio_core::paper::{DataDir, analyze};
use paperradio_core::pdf::PdfReader;
use paperradio_core::player::{self, Player, RodioOut};
use paperradio_core::render;
use paperradio_core::script::{Mode, Script, build_script};
use paperradio_core::structure::{Paper, SectionKind};
use paperradio_core::tts::{DEFAULT_KOKORO_VOICE, KOKORO_VOICES, Speaker, Voice, VoiceModel};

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
    /// Transcribe a .wav file with the dictation model
    Transcribe { wav: PathBuf },
    /// Speak a piece of text (to test voices and pronunciations)
    Say {
        text: String,
        /// Write to a .wav file instead of playing
        #[arg(long, short)]
        out: Option<PathBuf>,
        #[command(flatten)]
        voice: VoiceArgs,
    },
    /// Add PDFs to the library the desktop app shows
    Add {
        #[arg(required = true)]
        pdfs: Vec<PathBuf>,
    },
    /// List the papers in the library
    List,
    /// Show the detected title, sections and paragraphs (for checking extraction)
    Inspect {
        pdf: PathBuf,
        /// Also print every line in reading order, with page and font size
        #[arg(long)]
        lines: bool,
    },
    /// Print the AI briefing of a paper (overview, main ideas, takeaways),
    /// writing it first if needed; `--listen summary` reads it aloud
    Brief {
        pdf: PathBuf,
        /// Write a new briefing even if one is saved
        #[arg(long)]
        again: bool,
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

#[derive(Clone, Copy, ValueEnum, PartialEq)]
enum SetupVoice {
    Kokoro,
    Piper,
    All,
    /// The speech-to-text model for dictated notes (Parakeet v3, 671 MB)
    Dictation,
    /// The model that writes AI briefings (Qwen3.5 4B, 2.7 GB)
    Briefing,
}

#[derive(Clone, Copy, ValueEnum, PartialEq)]
enum Engine {
    Kokoro,
    Piper,
}

#[derive(Clone, Copy, ValueEnum)]
enum ModeArg {
    /// Whole paper, without front matter, contents, references, statements and appendices
    Full,
    /// ~5 minutes: abstract, end of introduction, captions, conclusion
    Skim,
    /// AI briefing of the whole paper: overview, main ideas, takeaways
    Summary,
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
        Command::Transcribe { wav } => {
            let started = std::time::Instant::now();
            let model = paperradio_core::asr::Parakeet::load(&data.models())?;
            let loaded = started.elapsed();
            let mut reader = hound::WavReader::open(&wav)?;
            let spec = reader.spec();
            let samples: Vec<f32> = match spec.sample_format {
                hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>()?,
                hound::SampleFormat::Int => {
                    let scale = (1i64 << (spec.bits_per_sample - 1)) as f32;
                    reader
                        .samples::<i32>()
                        .map(|s| s.map(|v| v as f32 / scale))
                        .collect::<Result<_, _>>()?
                }
            };
            let mono = paperradio_core::asr::to_mono(&samples, spec.channels as usize);
            let seconds = mono.len() as f32 / spec.sample_rate as f32;
            let t = std::time::Instant::now();
            use paperradio_core::asr::Transcriber;
            let text = model.transcribe(spec.sample_rate, &mono)?;
            eprintln!(
                "{seconds:.1} s of audio; model loaded in {:.1} s, transcribed in {:.1} s",
                loaded.as_secs_f32(),
                t.elapsed().as_secs_f32()
            );
            println!("{text}");
            Ok(())
        }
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
        Command::Add { pdfs } => add(&data, &pdfs),
        Command::List => list(&data),
        Command::Inspect { pdf, lines } => inspect(&data, &pdf, lines),
        Command::Brief { pdf, again } => brief(&data, &pdf, again),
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
    if voice == SetupVoice::Dictation {
        assets.extend(models::PARAKEET_V3);
    }
    if voice == SetupVoice::Briefing {
        assets.push(models::QWEN35_4B);
    }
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
        ModeArg::Summary => Mode::Summary,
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

fn brief(data: &DataDir, pdf: &Path, again: bool) -> Result<()> {
    let (id, paper) = analyze(&reader(data)?, data, pdf)?;
    if again {
        Library::new(data.clone()).delete_briefing(&id)?;
    }
    let briefing = briefing_for(data, &id, &paper)?;
    println!("{}", paperradio_core::briefing::to_text(&briefing));
    Ok(())
}

/// The saved briefing of a paper, written first if there is none.
fn briefing_for(
    data: &DataDir,
    id: &str,
    paper: &Paper,
) -> Result<paperradio_core::briefing::Briefing> {
    use paperradio_core::briefing::{BriefingProgress, Writer};
    let library = Library::new(data.clone());
    if let Some(b) = library.briefing(id)? {
        return Ok(b);
    }
    eprintln!("Writing the AI briefing (once per paper, a few minutes)...");
    let started = std::time::Instant::now();
    let writer = Writer::load(&data.models())
        .context("run `paperradio setup --voice briefing` first")?;
    let mut read_done = None;
    let briefing = writer.write(paper, &mut |p| {
        match p {
            BriefingProgress::Reading { done, total } => {
                eprint!("\rReading the paper: {}%   ", done * 100 / total.max(1));
                if done == total {
                    read_done = Some(started.elapsed());
                }
            }
            BriefingProgress::Writing { words } => eprint!("\rWriting: {words} words      "),
            BriefingProgress::Loading => {}
        }
        true
    })?;
    eprintln!(
        "\nDone in {:.0} s (reading took {:.0} s){}",
        started.elapsed().as_secs_f32(),
        read_done.unwrap_or_default().as_secs_f32(),
        if briefing.condensed { "; the paper was shortened to fit" } else { "" }
    );
    library.save_briefing(id, &briefing)?;
    Ok(briefing)
}

fn load_script(data: &DataDir, pdf: &Path, listen: &ListenArgs) -> Result<Script> {
    let mode = mode_of(listen)?;
    let (id, paper) = analyze(&reader(data)?, data, pdf)?;
    let opts = CleanOptions {
        keep_citations: listen.keep_citations,
    };
    let briefing = match mode {
        Mode::Summary => Some(briefing_for(data, &id, &paper)?),
        _ => None,
    };
    Ok(build_script(
        &paper,
        &mode,
        briefing.as_ref(),
        &opts,
        &data.pronunciations()?,
    ))
}

fn add(data: &DataDir, pdfs: &[PathBuf]) -> Result<()> {
    let reader = reader(data)?;
    let library = Library::new(data.clone());
    let mut failed = 0;
    for pdf in pdfs {
        match library.import(&reader, pdf) {
            Ok(meta) => println!("Added {} ({})", meta.title, meta.id),
            Err(e) => {
                failed += 1;
                eprintln!("Couldn't add {}: {e:#}", pdf.display());
            }
        }
    }
    if failed > 0 {
        bail!("{failed} file(s) weren't added");
    }
    Ok(())
}

fn list(data: &DataDir) -> Result<()> {
    let entries = Library::new(data.clone()).list()?;
    if entries.is_empty() {
        println!("The library is empty. Add papers with `paperradio add paper.pdf`.");
    }
    for e in entries {
        println!(
            "{}  {:>3.0}%  {}",
            e.meta.id,
            e.progress * 100.0,
            e.meta.title
        );
    }
    Ok(())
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
    if !paper.scanned_pages.is_empty() {
        println!(
            "Scanned pages read with OCR: {} of {}",
            paper.scanned_pages.len(),
            extracted.pages.len()
        );
    }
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
    render::output_is_m4a(out)?;
    let script = load_script(data, pdf, listen)?;
    eprintln!(
        "{}: {} chapters, {} sentences (about {:.0} min)",
        script.title,
        script.chapters.len(),
        script.sentence_count(),
        minutes_estimate(&script, args.speed)
    );
    let voice = load_voice(data, args)?;
    let bar = ProgressBar::new(script.sentence_count() as u64).with_style(
        ProgressStyle::with_template("{msg:28} [{bar:30}] {pos}/{len} sentences {eta}")
            .unwrap()
            .progress_chars("=> "),
    );
    let report = render::export(&voice, &script, args.speed, out, &mut |p| {
        bar.set_position(p.done as u64);
        bar.set_message(preview(&p.chapter, 28));
        true
    })?;
    bar.finish_and_clear();
    println!(
        "Wrote {} ({:.1} min of audio)",
        out.display(),
        report.seconds / 60.0
    );
    println!("Chapters: {}", report.chapters_file.display());
    println!(
        "Generated in {:.1} min — {:.2}× real time",
        report.elapsed / 60.0,
        report.elapsed / report.seconds.max(0.001)
    );
    if !report.skipped.is_empty() {
        println!(
            "{} sentence(s) could not be spoken and were skipped",
            report.skipped.len()
        );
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

fn play(data: &DataDir, pdf: &Path, listen: &ListenArgs, args: &VoiceArgs) -> Result<()> {
    let script = load_script(data, pdf, listen)?;
    let voice = load_voice(data, args)?;
    let tracks = player::tracks(&script);
    let chapters: Vec<String> = script.chapters.iter().map(|c| c.title.clone()).collect();
    let (tx, rx) = mpsc::channel();
    // The voice is already loaded; hand it to the speech thread once.
    let voice = std::sync::Mutex::new(Some(voice));
    let loader: player::Loader = Box::new(move |_| {
        let v = voice
            .lock()
            .unwrap()
            .take()
            .context("voice already in use")?;
        Ok(Box::new(v) as Box<dyn Speaker>)
    });
    let p = Player::spawn(RodioOut::open, loader, args.speed, move |e| {
        let _ = tx.send(e);
    });
    p.send(player::Command::SetVoice(VoiceModel::Piper {
        dir: PathBuf::new(),
    }));
    p.send(player::Command::Load {
        tag: script.title.clone(),
        tracks: tracks.clone(),
        start: 0,
        play: true,
    });
    eprintln!("Playing {} — Ctrl-C to stop", script.title);
    let mut shown: Option<usize> = None;
    for event in rx {
        match event {
            player::Event::Status(s) => {
                if s.finished {
                    break;
                }
                if shown != Some(s.index) && s.index < tracks.len() {
                    let t = &tracks[s.index];
                    if t.chapter_start {
                        println!("\n== {} ==", chapters[t.chapter]);
                    }
                    println!("  {}", t.text);
                    shown = Some(s.index);
                }
            }
            player::Event::Error(e) => bail!(e),
        }
    }
    Ok(())
}
