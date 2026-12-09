//! Paper Radio desktop app: Tauri commands over the Rust core.
//!
//! The UI never touches files or audio. It calls these commands and listens
//! for events:
//!
//! - `player`          playback status (current sentence, playing, buffering)
//! - `player-error`    a message, e.g. the voice failed to load
//! - `setup-progress`  { id, done, total } while models download
//! - `export-progress` { done, total, chapter } while exporting audio
//! - `export-done`     the export report; `export-error` a message

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use paperradio_core::clean::{CleanOptions, clean_for_speech};
use paperradio_core::library::{Library, LibraryEntry, PaperMeta, Position, Settings, check_id};
use paperradio_core::models;
use paperradio_core::paper::DataDir;
use paperradio_core::pdf::PdfReader;
use paperradio_core::player::{self, Command, Event, Player, RodioOut, Track};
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

#[derive(Serialize)]
struct ImportResult {
    imported: Vec<PaperMeta>,
    failed: Vec<ImportFailure>,
}

#[tauri::command]
async fn import_pdfs(app: AppHandle, paths: Vec<String>) -> CmdResult<ImportResult> {
    blocking(app, move |_, st| {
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
                with_reader(st, |reader| st.library.import(reader, &path))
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
}

fn script_for(lib: &Library, id: &str, mode: &Mode) -> Result<Script> {
    let paper = lib.paper(id)?;
    let settings = lib.settings();
    let opts = CleanOptions {
        keep_citations: settings.keep_citations,
    };
    Ok(build_script(
        &paper,
        mode,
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
        let mut kinds = vec![];
        for s in lib.paper(&id)?.sections {
            if s.kind != SectionKind::Front && !kinds.contains(&s.kind) {
                kinds.push(s.kind);
            }
        }
        Ok(PaperView {
            meta,
            mode_key: mode.key(),
            mode,
            script,
            kinds,
            position,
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
        ])
        .run(tauri::generate_context!())
        .expect("error while running Paper Radio");
}
