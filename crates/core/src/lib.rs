//! Paper Radio core: turns a scientific PDF into a listenable script and
//! speech, fully offline once models are downloaded.
//!
//! Pipeline: [`pdf`] (PDFium → positioned lines) → [`layout`] (reading order,
//! blocks) → [`structure`] (sections) → [`script`] (cleaned sentences per
//! listening mode, via [`clean`] and [`sentences`]) → [`tts`] + [`audio`].

pub mod asr;
pub mod audio;
pub mod briefing;
pub mod clean;
pub mod layout;
pub mod library;
pub mod models;
pub mod notes;
pub mod ocr;
pub mod paper;
pub mod pdf;
pub mod player;
#[cfg(feature = "record")]
pub mod record;
pub mod render;
pub mod script;
pub mod sentences;
pub mod structure;
pub mod tts;
