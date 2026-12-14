//! Data folder layout and per-paper storage (plain JSON files, no database).
//!
//! ```text
//! <data>/models/<asset>/…            downloaded models and PDFium
//! <data>/papers/<paper-id>/source.pdf
//! <data>/papers/<paper-id>/sections.json
//! <data>/pronunciations.json         {"word": "spoken form"}
//! ```

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

use crate::clean::Pronunciations;
use crate::layout::layout_document;
use crate::pdf::PdfReader;
use crate::structure::{Paper, build_paper};

#[derive(Clone, Debug)]
pub struct DataDir {
    root: PathBuf,
}

impl DataDir {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// `$PAPERRADIO_HOME`, else the platform's local data folder
    /// (macOS: `~/Library/Application Support/PaperRadio`).
    pub fn default_location() -> Result<Self> {
        if let Some(home) = std::env::var_os("PAPERRADIO_HOME") {
            return Ok(Self::new(home));
        }
        let base = directories::BaseDirs::new().context("no home directory")?;
        Ok(Self::new(base.data_local_dir().join("PaperRadio")))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn models(&self) -> PathBuf {
        self.root.join("models")
    }

    pub fn papers(&self) -> PathBuf {
        self.root.join("papers")
    }

    pub fn paper(&self, id: &str) -> PathBuf {
        self.papers().join(id)
    }

    /// Loads `pronunciations.json` if present.
    pub fn pronunciations(&self) -> Result<Pronunciations> {
        let path = self.root.join("pronunciations.json");
        match fs::read_to_string(&path) {
            Ok(json) => Pronunciations::from_json(&json)
                .with_context(|| format!("reading {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Pronunciations::default()),
            Err(e) => Err(e.into()),
        }
    }
}

/// Stable id for a PDF: first 16 hex chars of its SHA-256.
pub fn paper_id(pdf_bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(pdf_bytes))[..16].to_string()
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(serde_json::from_slice(&bytes)?)
}

/// Extracts, lays out and sections a PDF, then saves a copy of the PDF and
/// `sections.json` in the paper's folder. Returns the id and the paper.
pub fn analyze(reader: &PdfReader, data: &DataDir, pdf: &Path) -> Result<(String, Paper)> {
    analyze_with(reader, data, pdf, &mut |_, _| {})
}

/// Like [`analyze`]; `on_recognize(done, total)` reports progress through
/// scanned pages being read with OCR.
pub fn analyze_with(
    reader: &PdfReader,
    data: &DataDir,
    pdf: &Path,
    on_recognize: &mut dyn FnMut(usize, usize),
) -> Result<(String, Paper)> {
    let bytes = fs::read(pdf).with_context(|| format!("reading {}", pdf.display()))?;
    let id = paper_id(&bytes);
    let extracted = reader.extract_with(pdf, on_recognize)?;
    if extracted.pages.iter().all(|p| p.lines.is_empty()) {
        if !extracted.pages.is_empty() && !reader.can_recognize() {
            bail!("its pages are scanned images, and this computer can't read scanned pages yet");
        }
        bail!("no text was found in it");
    }
    let blocks = layout_document(extracted.pages);
    let mut paper = build_paper(blocks, &extracted.outline);
    paper.scanned_pages = extracted.recognized;

    let folder = data.paper(&id);
    fs::create_dir_all(&folder)?;
    let source = folder.join("source.pdf");
    if !source.exists() {
        fs::write(&source, &bytes)?;
    }
    write_json(&folder.join("sections.json"), &paper)?;
    Ok((id, paper))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::structure::{Section, SectionKind};

    #[test]
    fn paper_ids_are_stable_and_short() {
        let a = paper_id(b"%PDF-1.7 hello");
        assert_eq!(a.len(), 16);
        assert_eq!(a, paper_id(b"%PDF-1.7 hello"));
        assert_ne!(a, paper_id(b"%PDF-1.7 other"));
    }

    #[test]
    fn json_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let paper = Paper {
            title: Some("T".into()),
            scanned_pages: vec![],
            sections: vec![Section {
                title: "Abstract".into(),
                kind: SectionKind::Abstract,
                level: 1,
                paragraphs: vec![],
            }],
        };
        let path = dir.path().join("x/sections.json");
        write_json(&path, &paper).unwrap();
        let back: Paper = read_json(&path).unwrap();
        assert_eq!(back, paper);
    }

    #[test]
    fn pronunciations_file_is_optional() {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::new(dir.path());
        assert!(data.pronunciations().unwrap().is_empty());
        fs::write(
            dir.path().join("pronunciations.json"),
            r#"{"CRISPR": "crisper"}"#,
        )
        .unwrap();
        assert_eq!(data.pronunciations().unwrap().apply("CRISPR"), "crisper");
    }
}
