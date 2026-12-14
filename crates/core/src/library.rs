//! The paper library: one folder per paper, plain JSON files, no database.
//!
//! ```text
//! <data>/papers/<id>/source.pdf     a copy of the PDF
//! <data>/papers/<id>/sections.json  detected sections
//! <data>/papers/<id>/meta.json      title, file name, when it was added
//! <data>/papers/<id>/state.json     where you stopped, per listening mode
//! <data>/papers/<id>/notes.json     bookmarks and dictated notes
//! <data>/papers/<id>/briefing.json  the AI briefing, once written
//! <data>/settings.json              voice, speed, citations
//! ```

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::notes::{self, Anchor, Note, NoteKind};
use crate::paper::{DataDir, analyze_with, read_json, write_json};
use crate::pdf::PdfReader;
use crate::structure::Paper;
use crate::tts::{DEFAULT_KOKORO_VOICE, Engine};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaperMeta {
    pub id: String,
    pub title: String,
    pub file_name: String,
    /// Unix seconds.
    pub added: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Position {
    /// Index into the script's sentences for that mode.
    pub index: usize,
    /// Sentences in that mode's script, to show progress in the library.
    pub total: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PaperState {
    /// Keyed by `Mode::key()`, e.g. "full", "skim".
    #[serde(default)]
    pub positions: BTreeMap<String, Position>,
    /// The mode last listened to.
    #[serde(default)]
    pub last_mode: Option<String>,
    /// Unix seconds.
    #[serde(default)]
    pub last_opened: Option<u64>,
}

impl PaperState {
    /// Fraction listened in the last-used mode, 0.0–1.0.
    pub fn progress(&self) -> f32 {
        let key = self.last_mode.as_deref().unwrap_or("full");
        match self.positions.get(key) {
            Some(p) if p.total > 0 => (p.index as f32 / p.total as f32).min(1.0),
            _ => 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LibraryEntry {
    #[serde(flatten)]
    pub meta: PaperMeta,
    pub progress: f32,
    pub last_opened: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub engine: Engine,
    pub voice: String,
    pub speed: f32,
    pub keep_citations: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            engine: Engine::Kokoro,
            voice: DEFAULT_KOKORO_VOICE.into(),
            speed: 1.0,
            keep_citations: false,
        }
    }
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Paper ids are 16 lowercase hex characters. Checking this keeps ids that
/// come from the UI from reaching outside the papers folder.
pub fn check_id(id: &str) -> Result<()> {
    if id.len() == 16
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Ok(())
    } else {
        bail!("not a paper id: {id:?}")
    }
}

#[derive(Clone, Debug)]
pub struct Library {
    data: DataDir,
}

impl Library {
    pub fn new(data: DataDir) -> Self {
        Self { data }
    }

    pub fn data(&self) -> &DataDir {
        &self.data
    }

    /// Analyses a PDF and adds it to the library. Importing the same file
    /// again re-analyses it but keeps its date and listening positions.
    pub fn import(&self, reader: &PdfReader, pdf: &Path) -> Result<PaperMeta> {
        self.import_with(reader, pdf, &mut |_, _| {})
    }

    /// Like [`Self::import`]; `on_recognize(done, total)` reports progress
    /// through scanned pages being read with OCR.
    pub fn import_with(
        &self,
        reader: &PdfReader,
        pdf: &Path,
        on_recognize: &mut dyn FnMut(usize, usize),
    ) -> Result<PaperMeta> {
        let (id, paper) = analyze_with(reader, &self.data, pdf, on_recognize)?;
        let file_name = pdf
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "paper.pdf".into());
        let previous = self.meta(&id).ok();
        let meta = PaperMeta {
            title: title_for(&paper, &file_name),
            file_name,
            added: previous.map(|m| m.added).unwrap_or_else(now),
            id,
        };
        write_json(&self.data.paper(&meta.id).join("meta.json"), &meta)?;
        Ok(meta)
    }

    /// Every paper, most recently opened (or added) first. Folders that
    /// can't be read are skipped.
    pub fn list(&self) -> Result<Vec<LibraryEntry>> {
        let dir = self.data.papers();
        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(e).with_context(|| format!("reading {}", dir.display())),
        };
        let mut out = vec![];
        for entry in entries.flatten() {
            let id = entry.file_name().to_string_lossy().into_owned();
            if check_id(&id).is_err() {
                continue;
            }
            let Ok(meta) = self.meta(&id) else { continue };
            let state = self.state(&id).unwrap_or_default();
            out.push(LibraryEntry {
                progress: state.progress(),
                last_opened: state.last_opened,
                meta,
            });
        }
        out.sort_by_key(|e| std::cmp::Reverse(e.last_opened.unwrap_or(e.meta.added)));
        Ok(out)
    }

    pub fn meta(&self, id: &str) -> Result<PaperMeta> {
        check_id(id)?;
        read_json(&self.data.paper(id).join("meta.json"))
    }

    pub fn paper(&self, id: &str) -> Result<Paper> {
        check_id(id)?;
        read_json(&self.data.paper(id).join("sections.json"))
    }

    pub fn source_pdf(&self, id: &str) -> Result<std::path::PathBuf> {
        check_id(id)?;
        Ok(self.data.paper(id).join("source.pdf"))
    }

    pub fn state(&self, id: &str) -> Result<PaperState> {
        check_id(id)?;
        let path = self.data.paper(id).join("state.json");
        if !path.exists() {
            return Ok(PaperState::default());
        }
        read_json(&path)
    }

    pub fn save_state(&self, id: &str, state: &PaperState) -> Result<()> {
        check_id(id)?;
        write_json(&self.data.paper(id).join("state.json"), state)
    }

    /// Records the listening position for one mode.
    pub fn save_position(&self, id: &str, mode_key: &str, position: Position) -> Result<()> {
        let mut state = self.state(id)?;
        state.positions.insert(mode_key.to_string(), position);
        state.last_mode = Some(mode_key.to_string());
        state.last_opened = Some(now());
        self.save_state(id, &state)
    }

    /// The paper's notes in reading order.
    pub fn notes(&self, id: &str) -> Result<Vec<Note>> {
        check_id(id)?;
        let path = self.data.paper(id).join("notes.json");
        if !path.exists() {
            return Ok(vec![]);
        }
        let mut list: Vec<Note> = read_json(&path)?;
        notes::sort(&mut list);
        Ok(list)
    }

    /// The paper's AI briefing, if one has been written.
    pub fn briefing(&self, id: &str) -> Result<Option<crate::briefing::Briefing>> {
        check_id(id)?;
        let path = self.data.paper(id).join("briefing.json");
        if !path.exists() {
            return Ok(None);
        }
        read_json(&path).map(Some)
    }

    pub fn save_briefing(&self, id: &str, briefing: &crate::briefing::Briefing) -> Result<()> {
        check_id(id)?;
        write_json(&self.data.paper(id).join("briefing.json"), briefing)
    }

    pub fn delete_briefing(&self, id: &str) -> Result<()> {
        check_id(id)?;
        let path = self.data.paper(id).join("briefing.json");
        if path.exists() {
            std::fs::remove_file(path)?;
        }
        Ok(())
    }

    fn save_notes(&self, id: &str, list: &[Note]) -> Result<()> {
        check_id(id)?;
        write_json(&self.data.paper(id).join("notes.json"), &list)
    }

    /// Adds a bookmark (empty `text`) or a dictated note at `anchor`.
    pub fn add_note(
        &self,
        id: &str,
        kind: NoteKind,
        text: &str,
        mode_key: &str,
        anchor: Anchor,
    ) -> Result<Note> {
        let mut list = self.notes(id)?;
        let note = Note {
            id: list.iter().map(|n| n.id).max().unwrap_or(0) + 1,
            kind,
            created: now(),
            text: text.trim().to_string(),
            quote: anchor.quote,
            chapter: anchor.chapter,
            section: anchor.section,
            page: anchor.page,
            mode: mode_key.to_string(),
            index: anchor.index,
        };
        list.push(note.clone());
        self.save_notes(id, &list)?;
        Ok(note)
    }

    /// Replaces a note's text (to fix a transcription or annotate a bookmark).
    pub fn edit_note(&self, id: &str, note_id: u64, text: &str) -> Result<Note> {
        let mut list = self.notes(id)?;
        let note = list
            .iter_mut()
            .find(|n| n.id == note_id)
            .context("That note no longer exists")?;
        note.text = text.trim().to_string();
        let updated = note.clone();
        self.save_notes(id, &list)?;
        Ok(updated)
    }

    pub fn delete_note(&self, id: &str, note_id: u64) -> Result<()> {
        let mut list = self.notes(id)?;
        list.retain(|n| n.id != note_id);
        self.save_notes(id, &list)
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        check_id(id)?;
        let dir = self.data.paper(id);
        if dir.exists() {
            fs::remove_dir_all(&dir).with_context(|| format!("deleting {}", dir.display()))?;
        }
        Ok(())
    }

    pub fn settings(&self) -> Settings {
        read_json(&self.data.root().join("settings.json")).unwrap_or_default()
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        write_json(&self.data.root().join("settings.json"), settings)
    }

    pub fn pronunciations_map(&self) -> Result<BTreeMap<String, String>> {
        let path = self.data.root().join("pronunciations.json");
        if !path.exists() {
            return Ok(BTreeMap::new());
        }
        read_json(&path)
    }

    pub fn save_pronunciations(&self, map: &BTreeMap<String, String>) -> Result<()> {
        let cleaned: BTreeMap<String, String> = map
            .iter()
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .filter(|(k, v)| !k.is_empty() && !v.is_empty())
            .collect();
        write_json(&self.data.root().join("pronunciations.json"), &cleaned)
    }
}

/// The detected title, or the file name without ".pdf" when there is none.
fn title_for(paper: &Paper, file_name: &str) -> String {
    paper
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            file_name
                .strip_suffix(".pdf")
                .or_else(|| file_name.strip_suffix(".PDF"))
                .unwrap_or(file_name)
                .to_string()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library() -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(DataDir::new(dir.path()));
        (dir, lib)
    }

    fn add(lib: &Library, id: &str, title: &str, added: u64) {
        let meta = PaperMeta {
            id: id.into(),
            title: title.into(),
            file_name: format!("{title}.pdf"),
            added,
        };
        write_json(&lib.data().paper(id).join("meta.json"), &meta).unwrap();
    }

    #[test]
    fn ids_are_checked() {
        assert!(check_id("0123456789abcdef").is_ok());
        assert!(check_id("../../etc/passwd").is_err());
        assert!(check_id("0123456789ABCDEF").is_err());
        assert!(check_id("0123").is_err());
        let (_d, lib) = library();
        assert!(lib.delete("..").is_err());
    }

    #[test]
    fn lists_most_recent_first_and_tracks_progress() {
        let (_d, lib) = library();
        assert!(lib.list().unwrap().is_empty());
        add(&lib, "aaaaaaaaaaaaaaaa", "Old", 100);
        add(&lib, "bbbbbbbbbbbbbbbb", "New", 200);
        fs::create_dir_all(lib.data().papers().join("not-a-paper")).unwrap();
        let titles: Vec<String> = lib
            .list()
            .unwrap()
            .into_iter()
            .map(|e| e.meta.title)
            .collect();
        assert_eq!(titles, ["New", "Old"]);

        lib.save_position(
            "aaaaaaaaaaaaaaaa",
            "skim",
            Position {
                index: 5,
                total: 20,
            },
        )
        .unwrap();
        let list = lib.list().unwrap();
        assert_eq!(
            list[0].meta.title, "Old",
            "opening a paper moves it to the top"
        );
        assert!((list[0].progress - 0.25).abs() < 1e-6);
        let state = lib.state("aaaaaaaaaaaaaaaa").unwrap();
        assert_eq!(state.positions["skim"].index, 5);
        assert_eq!(state.last_mode.as_deref(), Some("skim"));
    }

    #[test]
    fn delete_removes_the_folder() {
        let (_d, lib) = library();
        add(&lib, "cccccccccccccccc", "Gone", 1);
        lib.delete("cccccccccccccccc").unwrap();
        assert!(lib.list().unwrap().is_empty());
        lib.delete("cccccccccccccccc").unwrap();
    }

    #[test]
    fn settings_default_and_round_trip() {
        let (_d, lib) = library();
        let mut s = lib.settings();
        assert_eq!(s, Settings::default());
        s.speed = 1.25;
        s.engine = Engine::Piper;
        lib.save_settings(&s).unwrap();
        assert_eq!(lib.settings(), s);
        // Unknown or missing fields fall back to defaults.
        fs::write(lib.data().root().join("settings.json"), r#"{"speed": 1.5}"#).unwrap();
        assert_eq!(lib.settings().voice, DEFAULT_KOKORO_VOICE);
        assert_eq!(lib.settings().speed, 1.5);
    }

    #[test]
    fn pronunciations_are_trimmed_and_blank_rows_dropped() {
        let (_d, lib) = library();
        let mut map = BTreeMap::new();
        map.insert(" CRISPR ".to_string(), "crisper ".to_string());
        map.insert("".to_string(), "x".to_string());
        map.insert("y".to_string(), " ".to_string());
        lib.save_pronunciations(&map).unwrap();
        let back = lib.pronunciations_map().unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!(back["CRISPR"], "crisper");
        assert_eq!(
            lib.data().pronunciations().unwrap().apply("CRISPR"),
            "crisper"
        );
    }

    #[test]
    fn falls_back_to_file_name_for_title() {
        let paper = Paper {
            title: None,
            scanned_pages: vec![],
            sections: vec![],
        };
        assert_eq!(title_for(&paper, "resnet.pdf"), "resnet");
    }

    #[test]
    fn notes_are_added_edited_sorted_and_deleted() {
        let (_dir, lib) = library();
        let id = "0123456789abcdef";
        std::fs::create_dir_all(lib.data().paper(id)).unwrap();
        assert!(lib.notes(id).unwrap().is_empty());
        let at = |page: usize, quote: &str| Anchor {
            quote: quote.into(),
            chapter: "1 Introduction".into(),
            section: crate::structure::SectionKind::Introduction,
            page,
            index: page * 10,
        };
        let late = lib
            .add_note(
                id,
                NoteKind::Dictation,
                "  Check this. ",
                "full",
                at(4, "Late."),
            )
            .unwrap();
        let early = lib
            .add_note(id, NoteKind::Bookmark, "", "skim", at(1, "Early."))
            .unwrap();
        assert_eq!((late.id, early.id), (1, 2));
        assert_eq!(late.text, "Check this.");
        let list = lib.notes(id).unwrap();
        assert_eq!(
            list.iter().map(|n| n.id).collect::<Vec<_>>(),
            [2, 1],
            "page order"
        );
        lib.edit_note(id, 2, "Why 34 layers?").unwrap();
        assert_eq!(lib.notes(id).unwrap()[0].text, "Why 34 layers?");
        lib.delete_note(id, 1).unwrap();
        assert_eq!(lib.notes(id).unwrap().len(), 1);
        assert!(lib.edit_note(id, 1, "x").is_err());
        assert!(lib.notes("../etc").is_err());
    }
}
