//! Paper Radio desktop app: Tauri commands over the Rust core.
//!
//! The UI never touches files or audio. It calls these commands and listens
//! for events:
//!
//! - `player`          playback status (current sentence, playing, buffering)
//! - `player-error`    a message, e.g. the voice failed to load
//! - `setup-progress`  { id, done, total } while models download
//! - `import-progress` { file, done, total } while scanned pages are read (OCR)
//! - `export-progress` { done, total, chapter } while exporting audio
//! - `export-done`     the export report; `export-error` a message
//! - `dictation-setup`  { done, total } while the dictation model downloads
//! - `dictation-level`  microphone loudness 0–1 while recording
//!
//! The Mac's media keys and Now Playing widget are handled here too, in
//! [`media`], without the UI.

mod media;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use paperradio_core::asr::{self, Parakeet, Transcriber};
use paperradio_core::briefing::{BriefingProgress, Writer};
use paperradio_core::clean::{CleanOptions, clean_for_speech};
use paperradio_core::library::{Library, LibraryEntry, PaperMeta, Position, Settings, check_id};
use paperradio_core::models;
use paperradio_core::notes::{self, Note, NoteKind};
use paperradio_core::paper::DataDir;
use paperradio_core::pdf::PdfReader;
use paperradio_core::player::{self, Command, Event, Player, RodioOut, Track};
use paperradio_core::record::Recorder;
use paperradio_core::render::{self, RenderProgress};
use paperradio_core::script::{Mode, Script, build_script};
use paperradio_core::structure::SectionKind;
use paperradio_core::tts::{self, Engine, KOKORO_VOICES, Speaker, Voice};

type CmdResult<T> = Result<T, String>;

const PREVIEW_TAG: &str = "preview";
const PREVIEW_TEXT: &str = "This is how your papers will sound.";

struct AppState {
    library: Library,
    reader: Mutex<Option<PdfReader>>,
    player: Mutex<Option<Player>>,
    /// Tag of what's loaded in the player ("<id>|<mode key>" or "preview").
    loaded: Arc<Mutex<Option<String>>>,
    setting_up: AtomicBool,
    exporting: Arc<AtomicBool>,
    cancel_export: Arc<AtomicBool>,
    /// The dictation model, loaded on first use and kept.
    transcriber: Arc<Mutex<Option<Parakeet>>>,
    dictation: Mutex<Option<Dictation>>,
    downloading_dictation: AtomicBool,
    /// Paper whose AI briefing is being written, if any (one at a time).
    briefing: Mutex<Option<String>>,
    cancel_briefing: Arc<AtomicBool>,
    downloading_briefing: AtomicBool,
    /// What the media keys and Now Playing see of the player.
    now_playing: Arc<Mutex<media::NowPlaying>>,
}

/// A dictated note being recorded.
struct Dictation {
    recorder: Recorder,
    id: String,
    mode: Mode,
    index: usize,
    recording: Arc<AtomicBool>,
}

/// Runs `f` on a blocking thread with the app state, turning errors into
/// messages for the UI.
async fn blocking<T, F>(app: AppHandle, f: F) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce(&AppHandle, &AppState) -> Result<T> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        f(&app, &state)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("{e:#}"))
}

// ------------------------------------------------------------------ setup

#[derive(Serialize)]
struct AssetStatus {
    id: &'static str,
    description: &'static str,
    size: u64,
    installed: bool,
    /// PDFium and Kokoro are needed; Piper is optional.
    required: bool,
}

#[derive(Serialize)]
struct AppStatus {
    data_dir: String,
    assets: Vec<AssetStatus>,
    /// PDFium and at least one voice are installed.
    ready: bool,
}

fn app_status(lib: &Library) -> Result<AppStatus> {
    let models_dir = lib.data().models();
    let pdfium = models::pdfium_asset()?;
    let assets: Vec<AssetStatus> = [
        (pdfium, true),
        (models::KOKORO, true),
        (models::PIPER_LESSAC, false),
    ]
    .into_iter()
    .map(|(a, required)| AssetStatus {
        id: a.id,
        description: a.description,
        size: a.size,
        installed: models::is_installed(&models_dir, &a),
        required,
    })
    .collect();
    let ready = assets[0].installed && (assets[1].installed || assets[2].installed);
    Ok(AppStatus {
        data_dir: lib.data().root().display().to_string(),
        assets,
        ready,
    })
}

#[tauri::command]
async fn status(app: AppHandle) -> CmdResult<AppStatus> {
    blocking(app, |_, st| app_status(&st.library)).await
}

#[derive(Clone, Serialize)]
struct SetupProgress {
    id: &'static str,
    done: u64,
    total: u64,
}

/// Downloads PDFium and the chosen voices. Only this needs the internet.
#[tauri::command]
async fn setup(app: AppHandle, include_piper: bool) -> CmdResult<AppStatus> {
    blocking(app, move |app, st| {
        if st.setting_up.swap(true, Ordering::SeqCst) {
            bail!("a download is already running");
        }
        let result = (|| {
            let models_dir = st.library.data().models();
            let mut assets = vec![models::pdfium_asset()?, models::KOKORO];
            if include_piper {
                assets.push(models::PIPER_LESSAC);
            }
            for asset in assets {
                let mut last = 0u64;
                models::install(&models_dir, &asset, &mut |done, total| {
                    if done - last >= 512 * 1024 || done == total {
                        last = done;
                        let _ = app.emit(
                            "setup-progress",
                            SetupProgress {
                                id: asset.id,
                                done,
                                total,
                            },
                        );
                    }
                })?;
                let _ = app.emit(
                    "setup-progress",
                    SetupProgress {
                        id: asset.id,
                        done: asset.size,
                        total: asset.size,
                    },
                );
            }
            app_status(&st.library)
        })();
        st.setting_up.store(false, Ordering::SeqCst);
        result
    })
    .await
}

// ---------------------------------------------------------------- library

fn with_reader<T>(st: &AppState, f: impl FnOnce(&PdfReader) -> Result<T>) -> Result<T> {
    let mut guard = st.reader.lock().unwrap();
    if guard.is_none() {
        let asset = models::pdfium_asset()?;
        let models_dir = st.library.data().models();
        if !models::is_installed(&models_dir, &asset) {
            bail!("PDFium isn't installed yet. Finish the download first.");
        }
        *guard = Some(PdfReader::load(&models::install_dir(&models_dir, &asset))?);
    }
    f(guard.as_ref().unwrap())
}

#[tauri::command]
async fn list_papers(app: AppHandle) -> CmdResult<Vec<LibraryEntry>> {
    blocking(app, |_, st| st.library.list()).await
}

#[derive(Serialize)]
struct ImportFailure {
    file: String,
    error: String,
}

#[derive(Clone, Serialize)]
struct ImportProgress {
    file: String,
    /// Scanned pages read so far, of `total`.
    done: usize,
    total: usize,
}

#[derive(Serialize)]
struct ImportResult {
    imported: Vec<PaperMeta>,
    failed: Vec<ImportFailure>,
}

#[tauri::command]
async fn import_pdfs(app: AppHandle, paths: Vec<String>) -> CmdResult<ImportResult> {
    blocking(app, move |app, st| {
        let mut result = ImportResult {
            imported: vec![],
            failed: vec![],
        };
        for path in paths {
            let path = PathBuf::from(path);
            let file = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let is_pdf = path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
            let outcome = if is_pdf {
                with_reader(st, |reader| {
                    st.library.import_with(reader, &path, &mut |done, total| {
                        let file = file.clone();
                        let _ = app.emit("import-progress", ImportProgress { file, done, total });
                    })
                })
            } else {
                Err(anyhow::anyhow!("not a PDF"))
            };
            match outcome {
                Ok(meta) => result.imported.push(meta),
                Err(e) => result.failed.push(ImportFailure {
                    file,
                    error: format!("{e:#}"),
                }),
            }
        }
        Ok(result)
    })
    .await
}

#[tauri::command]
async fn delete_paper(app: AppHandle, id: String) -> CmdResult<()> {
    blocking(app, move |_, st| {
        check_id(&id)?;
        let playing_it = st
            .loaded
            .lock()
            .unwrap()
            .as_deref()
            .is_some_and(|t| t.starts_with(&id));
        if playing_it {
            send(st, Command::Stop);
        }
        st.library.delete(&id)
    })
    .await
}

/// Opens the original PDF in the default viewer.
#[tauri::command]
async fn open_pdf(app: AppHandle, id: String) -> CmdResult<()> {
    blocking(app, move |_, st| {
        open_with_system(&st.library.source_pdf(&id)?, false)
    })
    .await
}

fn open_with_system(path: &Path, reveal: bool) -> Result<()> {
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        if reveal {
            c.arg("-R");
        }
        c
    } else if cfg!(target_os = "windows") {
        let mut c = std::process::Command::new("explorer");
        if reveal {
            c.arg("/select,");
        }
        c
    } else {
        std::process::Command::new("xdg-open")
    };
    cmd.arg(path).spawn().context("opening the file")?;
    Ok(())
}

// ------------------------------------------------------------------ paper

#[derive(Serialize)]
struct PaperView {
    meta: PaperMeta,
    mode: Mode,
    mode_key: String,
    script: Script,
    /// Section kinds in this paper, for "pick sections".
    kinds: Vec<SectionKind>,
    /// Where to resume, as a sentence index.
    position: usize,
    /// About the AI briefing, when one has been written.
    briefing: Option<BriefingInfo>,
    /// Pages read with OCR because they were scanned images.
    scanned_pages: usize,
}

#[derive(Serialize)]
struct BriefingInfo {
    model: String,
    created: u64,
    condensed: bool,
}

fn script_for(lib: &Library, id: &str, mode: &Mode) -> Result<Script> {
    let paper = lib.paper(id)?;
    let settings = lib.settings();
    let opts = CleanOptions {
        keep_citations: settings.keep_citations,
    };
    let briefing = match mode {
        Mode::Summary => lib.briefing(id)?,
        _ => None,
    };
    Ok(build_script(
        &paper,
        mode,
        briefing.as_ref(),
        &opts,
        &lib.data().pronunciations()?,
    ))
}

#[tauri::command]
async fn open_paper(app: AppHandle, id: String, mode: Option<Mode>) -> CmdResult<PaperView> {
    blocking(app, move |_, st| {
        let lib = &st.library;
        let meta = lib.meta(&id)?;
        let state = lib.state(&id)?;
        let mode = mode
            .or_else(|| state.last_mode.as_deref().and_then(Mode::from_key))
            .unwrap_or(Mode::Full);
        let script = script_for(lib, &id, &mode)?;
        let total = script.sentence_count();
        let position = state
            .positions
            .get(&mode.key())
            .map(|p| p.index)
            .filter(|&i| i < total)
            .unwrap_or(0);
        let paper = lib.paper(&id)?;
        let scanned_pages = paper.scanned_pages.len();
        let mut kinds = vec![];
        for s in paper.sections {
            if s.kind != SectionKind::Front && !kinds.contains(&s.kind) {
                kinds.push(s.kind);
            }
        }
        let briefing = lib.briefing(&id)?.map(|b| BriefingInfo {
            model: b.model,
            created: b.created,
            condensed: b.condensed,
        });
        Ok(PaperView {
            meta,
            mode_key: mode.key(),
            mode,
            script,
            kinds,
            position,
            briefing,
            scanned_pages,
        })
    })
    .await
}

// ----------------------------------------------------------------- player

fn send(st: &AppState, cmd: Command) {
    if let Some(p) = st.player.lock().unwrap().as_ref() {
        p.send(cmd);
    }
}

fn check_voice(lib: &Library, engine: &Engine, voice: &str) -> Result<()> {
    if *engine == Engine::Kokoro && tts::kokoro_speaker_id(voice).is_err() {
        bail!("unknown voice {voice}");
    }
    let asset = tts::engine_asset(engine);
    if !models::is_installed(&lib.data().models(), &asset) {
        bail!("{} isn't downloaded yet", asset.description);
    }
    Ok(())
}

/// Starts the player threads on first use, with the voice from settings.
fn ensure_player(app: &AppHandle, st: &AppState) -> Result<()> {
    let mut guard = st.player.lock().unwrap();
    if guard.is_some() {
        return Ok(());
    }
    let settings = st.library.settings();
    check_voice(&st.library, &settings.engine, &settings.voice)?;
    let loader: player::Loader =
        Box::new(|model| Ok(Box::new(Voice::load(model)?) as Box<dyn Speaker>));
    let app = app.clone();
    let lib = st.library.clone();
    let loaded = st.loaded.clone();
    let now_playing = st.now_playing.clone();
    let saved: Mutex<Option<(String, usize)>> = Mutex::new(None);
    let player = Player::spawn(
        RodioOut::open,
        loader,
        settings.speed,
        move |event| match event {
            Event::Status(s) => {
                *loaded.lock().unwrap() = s.tag.clone();
                if let Some((id, key)) = s.tag.as_deref().and_then(|t| t.split_once('|')) {
                    let index = s.index.min(s.total);
                    let mut last = saved.lock().unwrap();
                    let now = (s.tag.clone().unwrap_or_default(), index);
                    if s.total > 0 && last.as_ref() != Some(&now) {
                        let _ = lib.save_position(
                            id,
                            key,
                            Position {
                                index,
                                total: s.total,
                            },
                        );
                        *last = Some(now);
                    }
                }
                let shown = now_playing.lock().unwrap().update(media::Status {
                    tag: s.tag.as_deref(),
                    index: s.index,
                    chapter: s.chapter,
                    playing: s.playing,
                    finished: s.finished,
                });
                if let Some(info) = shown {
                    let _ = app.run_on_main_thread(move || media::show(info.as_ref()));
                }
                let _ = app.emit("player", &s);
            }
            Event::Error(message) => {
                let _ = app.emit("player-error", message);
            }
        },
    );
    player.send(Command::SetVoice(tts::voice_model(
        &st.library.data().models(),
        &settings.engine,
        &settings.voice,
    )));
    *guard = Some(player);
    Ok(())
}

#[tauri::command]
async fn play(
    app: AppHandle,
    id: String,
    mode: Mode,
    index: usize,
    autoplay: bool,
) -> CmdResult<()> {
    blocking(app, move |app, st| {
        let script = script_for(&st.library, &id, &mode)?;
        ensure_player(app, st)?;
        let tag = format!("{id}|{}", mode.key());
        *st.loaded.lock().unwrap() = Some(tag.clone());
        st.now_playing.lock().unwrap().load(media::Loaded {
            tag: tag.clone(),
            title: script.title.clone(),
            mode: mode_name(&mode),
            chapters: script.chapters.iter().map(|c| c.title.clone()).collect(),
            starts: script
                .chapters
                .iter()
                .scan(0, |next, c| {
                    let start = *next;
                    *next += c.sentences.len();
                    Some(start)
                })
                .collect(),
            total: script.sentence_count(),
        });
        send(
            st,
            Command::Load {
                tag,
                tracks: player::tracks(&script),
                start: index,
                play: autoplay,
            },
        );
        Ok(())
    })
    .await
}

/// "toggle", "play", "pause" or "stop".
#[tauri::command]
async fn control(app: AppHandle, action: String) -> CmdResult<()> {
    blocking(app, move |_, st| {
        let cmd = match action.as_str() {
            "toggle" => Command::Toggle,
            "play" => Command::Play,
            "pause" => Command::Pause,
            "stop" => Command::Stop,
            other => bail!("unknown action {other}"),
        };
        send(st, cmd);
        Ok(())
    })
    .await
}

#[tauri::command]
async fn seek(app: AppHandle, index: usize) -> CmdResult<()> {
    blocking(app, move |_, st| {
        send(st, Command::Seek(index));
        Ok(())
    })
    .await
}

/// The listening mode as the UI names it, for Now Playing.
fn mode_name(mode: &Mode) -> String {
    match mode {
        Mode::Full => "Whole paper".into(),
        Mode::Skim => "Skim".into(),
        Mode::Summary => "Summary".into(),
        Mode::Sections(kinds) => kinds
            .iter()
            .map(|k| {
                let name = k.name();
                name[..1].to_uppercase() + &name[1..]
            })
            .collect::<Vec<_>>()
            .join(", "),
    }
}

/// A media key (keyboard, Control Center, headphones). Returns false when
/// nothing is loaded to act on. Runs on the main thread.
fn media_action(app: &AppHandle, action: media::Action) -> bool {
    let st = app.state::<AppState>();
    let cmd = match action {
        media::Action::Play => Command::Play,
        media::Action::Pause => Command::Pause,
        media::Action::Toggle => Command::Toggle,
        media::Action::Next | media::Action::Previous => {
            let target = st.now_playing.lock().unwrap().target(action);
            match target {
                Some(index) => Command::Seek(index),
                // Loaded but already in the last chapter: nothing to do.
                None => return st.loaded.lock().unwrap().is_some(),
            }
        }
    };
    let player = st.player.lock().unwrap();
    match player.as_ref() {
        Some(p) if st.loaded.lock().unwrap().is_some() => {
            p.send(cmd);
            true
        }
        _ => false,
    }
}

/// Speaks a short text (cleaned and with your pronunciations), e.g. to try
/// a voice or a pronunciation fix. Replaces whatever is playing.
#[tauri::command]
async fn say(app: AppHandle, text: Option<String>) -> CmdResult<()> {
    blocking(app, move |app, st| {
        let pron = st.library.data().pronunciations()?;
        let opts = CleanOptions {
            keep_citations: true,
        };
        let text = text.unwrap_or_else(|| PREVIEW_TEXT.into());
        let spoken = clean_for_speech(&text, &opts, &pron);
        if spoken.trim().is_empty() {
            bail!("nothing to say");
        }
        ensure_player(app, st)?;
        st.now_playing.lock().unwrap().load(media::Loaded {
            tag: PREVIEW_TAG.into(),
            title: "Voice preview".into(),
            mode: "Paper Radio".into(),
            chapters: vec![],
            starts: vec![0],
            total: 1,
        });
        send(
            st,
            Command::Load {
                tag: PREVIEW_TAG.into(),
                tracks: vec![Track {
                    sentence_id: 0,
                    chapter: 0,
                    text: spoken,
                    chapter_start: true,
                }],
                start: 0,
                play: true,
            },
        );
        Ok(())
    })
    .await
}

// ------------------------------------------------------------------ notes

/// A note plus where its sentence is in the mode being listened to.
#[derive(Serialize)]
struct NoteView {
    #[serde(flatten)]
    note: Note,
    /// Sentence index in the current mode, if this mode reads that part.
    at: Option<usize>,
}

fn note_views(lib: &Library, id: &str, mode: &Mode) -> Result<Vec<NoteView>> {
    let script = script_for(lib, id, mode)?;
    let key = mode.key();
    Ok(lib
        .notes(id)?
        .into_iter()
        .map(|note| NoteView {
            at: notes::locate(&script, &key, &note),
            note,
        })
        .collect())
}

#[tauri::command]
async fn list_notes(app: AppHandle, id: String, mode: Mode) -> CmdResult<Vec<NoteView>> {
    blocking(app, move |_, st| note_views(&st.library, &id, &mode)).await
}

fn add_note(
    lib: &Library,
    id: &str,
    mode: &Mode,
    index: usize,
    kind: NoteKind,
    text: &str,
) -> Result<NoteView> {
    let script = script_for(lib, id, mode)?;
    let anchor = notes::anchor(&script, index).context("That sentence isn't in this paper")?;
    let note = lib.add_note(id, kind, text, &mode.key(), anchor)?;
    Ok(NoteView {
        at: Some(index),
        note,
    })
}

#[tauri::command]
async fn add_bookmark(app: AppHandle, id: String, mode: Mode, index: usize) -> CmdResult<NoteView> {
    blocking(app, move |_, st| {
        add_note(&st.library, &id, &mode, index, NoteKind::Bookmark, "")
    })
    .await
}

#[tauri::command]
async fn edit_note(app: AppHandle, id: String, note_id: u64, text: String) -> CmdResult<Note> {
    blocking(app, move |_, st| st.library.edit_note(&id, note_id, &text)).await
}

#[tauri::command]
async fn delete_note(app: AppHandle, id: String, note_id: u64) -> CmdResult<()> {
    blocking(app, move |_, st| st.library.delete_note(&id, note_id)).await
}

#[tauri::command]
async fn notes_markdown(app: AppHandle, id: String) -> CmdResult<String> {
    blocking(app, move |_, st| {
        let meta = st.library.meta(&id)?;
        Ok(notes::to_markdown(
            &meta,
            &st.library.notes(&id)?,
            library_now(),
        ))
    })
    .await
}

/// Writes the notes as Markdown to `path` (adds `.md` if missing).
#[tauri::command]
async fn export_notes(app: AppHandle, id: String, path: String) -> CmdResult<String> {
    blocking(app, move |_, st| {
        let meta = st.library.meta(&id)?;
        let md = notes::to_markdown(&meta, &st.library.notes(&id)?, library_now());
        let mut out = PathBuf::from(path);
        if out.extension().is_none() {
            out.set_extension("md");
        }
        std::fs::write(&out, md).with_context(|| format!("writing {}", out.display()))?;
        Ok(out.display().to_string())
    })
    .await
}

fn library_now() -> u64 {
    paperradio_core::library::now()
}

// -------------------------------------------------------------- dictation

#[derive(Serialize)]
struct DictationStatus {
    installed: bool,
    downloading: bool,
    size: u64,
}

#[tauri::command]
async fn dictation_status(app: AppHandle) -> CmdResult<DictationStatus> {
    blocking(app, |_, st| {
        Ok(DictationStatus {
            installed: asr::is_installed(&st.library.data().models()),
            downloading: st.downloading_dictation.load(Ordering::SeqCst),
            size: asr::download_size(),
        })
    })
    .await
}

#[derive(Clone, Serialize)]
struct Progress {
    done: u64,
    total: u64,
}

/// Downloads the dictation model (one time, 671 MB).
#[tauri::command]
async fn setup_dictation(app: AppHandle) -> CmdResult<()> {
    blocking(app, |app, st| {
        if st.downloading_dictation.swap(true, Ordering::SeqCst) {
            bail!("The dictation model is already downloading");
        }
        let mut last = 0u64;
        let result = asr::install(&st.library.data().models(), &mut |done, total| {
            if done - last >= 1 << 20 || done == total {
                last = done;
                let _ = app.emit("dictation-setup", Progress { done, total });
            }
        });
        st.downloading_dictation.store(false, Ordering::SeqCst);
        result
    })
    .await
}

// --------------------------------------------------------------- briefing

#[derive(Serialize)]
struct BriefingStatus {
    installed: bool,
    downloading: bool,
    size: u64,
    /// Paper whose briefing is being written.
    writing: Option<String>,
}

#[tauri::command]
async fn briefing_status(app: AppHandle) -> CmdResult<BriefingStatus> {
    blocking(app, |_, st| {
        Ok(BriefingStatus {
            installed: Writer::is_installed(&st.library.data().models()),
            downloading: st.downloading_briefing.load(Ordering::SeqCst),
            size: models::QWEN35_4B.size,
            writing: st.briefing.lock().unwrap().clone(),
        })
    })
    .await
}

/// Downloads the briefing model (one time, 2.7 GB).
#[tauri::command]
async fn setup_briefing(app: AppHandle) -> CmdResult<()> {
    blocking(app, |app, st| {
        if st.downloading_briefing.swap(true, Ordering::SeqCst) {
            bail!("The briefing model is already downloading");
        }
        let mut last = 0u64;
        let result = models::install(
            &st.library.data().models(),
            &models::QWEN35_4B,
            &mut |done, total| {
                if done - last >= 4 << 20 || done == total {
                    last = done;
                    let _ = app.emit("briefing-setup", Progress { done, total });
                }
            },
        );
        st.downloading_briefing.store(false, Ordering::SeqCst);
        result.map(|_| ())
    })
    .await
}

#[derive(Clone, Serialize)]
struct BriefingEvent {
    id: String,
    #[serde(flatten)]
    progress: BriefingProgress,
}

/// Writes the paper's AI briefing (replacing any saved one) and saves it.
/// Progress goes out as "briefing-progress" events. The model is loaded for
/// the job and freed afterwards, as it needs about 3 GB of memory.
#[tauri::command]
async fn write_briefing(app: AppHandle, id: String) -> CmdResult<()> {
    blocking(app, move |app, st| {
        check_id(&id)?;
        {
            let mut slot = st.briefing.lock().unwrap();
            if let Some(other) = slot.as_ref() {
                bail!(if *other == id {
                    "This briefing is already being written".to_string()
                } else {
                    "Another paper's briefing is being written; try again when it's done".to_string()
                });
            }
            *slot = Some(id.clone());
        }
        st.cancel_briefing.store(false, Ordering::SeqCst);
        let result = (|| {
            let paper = st.library.paper(&id)?;
            let emit = |progress| {
                let _ = app.emit(
                    "briefing-progress",
                    BriefingEvent {
                        id: id.clone(),
                        progress,
                    },
                );
            };
            emit(BriefingProgress::Loading);
            let writer = Writer::load(&st.library.data().models())?;
            let cancel = st.cancel_briefing.clone();
            let briefing = writer.write(&paper, &mut |p| {
                emit(p);
                !cancel.load(Ordering::SeqCst)
            })?;
            drop(writer);
            st.library.save_briefing(&id, &briefing)?;
            // A new briefing has new sentences: start it from the top, and
            // make the player reload it.
            let total = script_for(&st.library, &id, &Mode::Summary)?.sentence_count();
            st.library
                .save_position(&id, "summary", Position { index: 0, total })?;
            let tag = format!("{id}|summary");
            let mut loaded = st.loaded.lock().unwrap();
            if loaded.as_deref() == Some(tag.as_str()) {
                send(st, Command::Stop);
                *loaded = None;
            }
            Ok(())
        })();
        *st.briefing.lock().unwrap() = None;
        result
    })
    .await
}

#[tauri::command]
async fn cancel_briefing(app: AppHandle) -> CmdResult<()> {
    blocking(app, |_, st| {
        st.cancel_briefing.store(true, Ordering::SeqCst);
        Ok(())
    })
    .await
}

/// Loads the dictation model in the background if it isn't loaded yet, so it
/// is ready by the time the user stops talking.
fn warm_transcriber(st: &AppState) {
    let slot = st.transcriber.clone();
    let models_dir = st.library.data().models();
    std::thread::spawn(move || {
        let mut guard = slot.lock().unwrap();
        if guard.is_none() {
            match Parakeet::load(&models_dir) {
                Ok(m) => *guard = Some(m),
                Err(e) => eprintln!("dictation model: {e:#}"),
            }
        }
    });
}

/// Starts recording a note for the sentence at `index`. The UI pauses
/// playback first so the microphone doesn't hear the voice.
#[tauri::command]
async fn start_dictation(app: AppHandle, id: String, mode: Mode, index: usize) -> CmdResult<()> {
    blocking(app, move |app, st| {
        check_id(&id)?;
        if !asr::is_installed(&st.library.data().models()) {
            bail!("The dictation model isn't downloaded yet");
        }
        let mut slot = st.dictation.lock().unwrap();
        if slot.is_some() {
            bail!("Already recording");
        }
        warm_transcriber(st);
        let recorder = Recorder::start()?;
        let recording = Arc::new(AtomicBool::new(true));
        let (meter, flag, app) = (recorder.meter(), recording.clone(), app.clone());
        std::thread::spawn(move || {
            while flag.load(Ordering::SeqCst) {
                let _ = app.emit("dictation-level", meter.level());
                std::thread::sleep(std::time::Duration::from_millis(80));
            }
        });
        *slot = Some(Dictation {
            recorder,
            id,
            mode,
            index,
            recording,
        });
        Ok(())
    })
    .await
}

fn take_dictation(st: &AppState) -> Option<Dictation> {
    let d = st.dictation.lock().unwrap().take();
    if let Some(d) = &d {
        d.recording.store(false, Ordering::SeqCst);
    }
    d
}

/// Stops recording, transcribes and saves the note. Returns `None` when
/// there was nothing to keep (too short or silent).
#[tauri::command]
async fn stop_dictation(app: AppHandle) -> CmdResult<Option<NoteView>> {
    blocking(app, |_, st| {
        let d = take_dictation(st).context("Not recording")?;
        let recording = d.recorder.stop()?;
        if recording.seconds() < 0.4 || asr::is_silent(&recording.samples) {
            return Ok(None);
        }
        warm_transcriber(st);
        let text = {
            let guard = st.transcriber.lock().unwrap();
            let model = match guard.as_ref() {
                Some(m) => m,
                None => bail!("The dictation model couldn't be loaded"),
            };
            model.transcribe(recording.sample_rate, &recording.samples)?
        };
        if text.trim().is_empty() {
            return Ok(None);
        }
        add_note(
            &st.library,
            &d.id,
            &d.mode,
            d.index,
            NoteKind::Dictation,
            &text,
        )
        .map(Some)
    })
    .await
}

#[tauri::command]
async fn cancel_dictation(app: AppHandle) -> CmdResult<()> {
    blocking(app, |_, st| {
        if let Some(d) = take_dictation(st) {
            let _ = d.recorder.stop();
        }
        Ok(())
    })
    .await
}

// --------------------------------------------------------------- settings

#[tauri::command]
async fn get_settings(app: AppHandle) -> CmdResult<Settings> {
    blocking(app, |_, st| Ok(st.library.settings())).await
}

/// Saves settings and applies voice and speed changes to the player.
#[tauri::command]
async fn save_settings(app: AppHandle, settings: Settings) -> CmdResult<Settings> {
    blocking(app, move |_, st| {
        let mut settings = settings;
        settings.speed = settings.speed.clamp(0.5, 2.0);
        check_voice(&st.library, &settings.engine, &settings.voice)?;
        let old = st.library.settings();
        st.library.save_settings(&settings)?;
        if old.engine != settings.engine || old.voice != settings.voice {
            send(
                st,
                Command::SetVoice(tts::voice_model(
                    &st.library.data().models(),
                    &settings.engine,
                    &settings.voice,
                )),
            );
        }
        if old.speed != settings.speed {
            send(st, Command::SetSpeed(settings.speed));
        }
        Ok(settings)
    })
    .await
}

#[derive(Serialize)]
struct VoiceInfo {
    id: &'static str,
    name: String,
    accent: &'static str,
    gender: &'static str,
}

#[tauri::command]
fn voices() -> Vec<VoiceInfo> {
    KOKORO_VOICES
        .iter()
        .map(|id| {
            let (name, accent, gender) = tts::describe_voice(id);
            VoiceInfo {
                id,
                name,
                accent,
                gender,
            }
        })
        .collect()
}

#[tauri::command]
async fn get_pronunciations(app: AppHandle) -> CmdResult<BTreeMap<String, String>> {
    blocking(app, |_, st| st.library.pronunciations_map()).await
}

#[tauri::command]
async fn save_pronunciations(
    app: AppHandle,
    map: BTreeMap<String, String>,
) -> CmdResult<BTreeMap<String, String>> {
    blocking(app, move |_, st| {
        st.library.save_pronunciations(&map)?;
        st.library.pronunciations_map()
    })
    .await
}

// ----------------------------------------------------------------- export

/// Starts exporting a paper to audio in the background. Progress and the
/// result arrive as events.
#[tauri::command]
async fn export_audio(app: AppHandle, id: String, mode: Mode, path: String) -> CmdResult<()> {
    blocking(app, move |app, st| {
        let mut out = PathBuf::from(path);
        if out.extension().is_none() {
            out.set_extension(if cfg!(target_os = "macos") {
                "m4a"
            } else {
                "wav"
            });
        }
        render::output_is_m4a(&out)?;
        let script = script_for(&st.library, &id, &mode)?;
        let settings = st.library.settings();
        check_voice(&st.library, &settings.engine, &settings.voice)?;
        if st.exporting.swap(true, Ordering::SeqCst) {
            bail!("an export is already running");
        }
        st.cancel_export.store(false, Ordering::SeqCst);
        let model = tts::voice_model(
            &st.library.data().models(),
            &settings.engine,
            &settings.voice,
        );
        let (app, exporting, cancel) =
            (app.clone(), st.exporting.clone(), st.cancel_export.clone());
        std::thread::spawn(move || {
            let result = (|| {
                let voice = Voice::load(&model)?;
                let mut last = 0;
                render::export(
                    &voice,
                    &script,
                    settings.speed,
                    &out,
                    &mut |p: &RenderProgress| {
                        if p.done == p.total || p.done - last >= 2 {
                            last = p.done;
                            let _ = app.emit("export-progress", p);
                        }
                        !cancel.load(Ordering::SeqCst)
                    },
                )
            })();
            exporting.store(false, Ordering::SeqCst);
            match result {
                Ok(report) => {
                    let _ = app.emit("export-done", report);
                }
                Err(e) => {
                    let _ = app.emit("export-error", format!("{e:#}"));
                }
            }
        });
        Ok(())
    })
    .await
}

#[tauri::command]
fn cancel_export(state: tauri::State<'_, AppState>) {
    state.cancel_export.store(true, Ordering::SeqCst);
}

#[tauri::command]
async fn reveal(path: String) -> CmdResult<()> {
    open_with_system(Path::new(&path), true).map_err(|e| format!("{e:#}"))
}

// -------------------------------------------------------------------- run

pub fn run() {
    let data = DataDir::default_location().expect("finding the data folder");
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            library: Library::new(data),
            reader: Mutex::new(None),
            player: Mutex::new(None),
            loaded: Arc::new(Mutex::new(None)),
            setting_up: AtomicBool::new(false),
            exporting: Arc::new(AtomicBool::new(false)),
            cancel_export: Arc::new(AtomicBool::new(false)),
            transcriber: Arc::new(Mutex::new(None)),
            dictation: Mutex::new(None),
            downloading_dictation: AtomicBool::new(false),
            briefing: Mutex::new(None),
            cancel_briefing: Arc::new(AtomicBool::new(false)),
            downloading_briefing: AtomicBool::new(false),
            now_playing: Arc::new(Mutex::new(media::NowPlaying::default())),
        })
        .setup(|app| {
            let handle = app.handle().clone();
            media::listen(move |action| media_action(&handle, action));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            status,
            setup,
            list_papers,
            import_pdfs,
            delete_paper,
            open_pdf,
            open_paper,
            play,
            control,
            seek,
            say,
            get_settings,
            save_settings,
            voices,
            get_pronunciations,
            save_pronunciations,
            export_audio,
            cancel_export,
            reveal,
            list_notes,
            add_bookmark,
            edit_note,
            delete_note,
            notes_markdown,
            export_notes,
            dictation_status,
            setup_dictation,
            start_dictation,
            stop_dictation,
            cancel_dictation,
            briefing_status,
            setup_briefing,
            write_briefing,
            cancel_briefing,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Paper Radio");
}
