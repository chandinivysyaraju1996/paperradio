//! Research notes: bookmarks and dictated thoughts, each anchored to the
//! sentence that was playing, plus Markdown export.
//!
//! Sentence numbers differ between listening modes, so a note keeps the
//! sentence's text, chapter and page as well as where it was made; that is
//! enough to find the same sentence again in any mode.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::library::PaperMeta;
use crate::script::Script;
use crate::structure::SectionKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoteKind {
    Bookmark,
    Dictation,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: u64,
    pub kind: NoteKind,
    /// Unix seconds.
    pub created: u64,
    /// The dictated or typed thought; empty for a plain bookmark.
    #[serde(default)]
    pub text: String,
    /// The sentence that was playing.
    pub quote: String,
    pub chapter: String,
    pub section: SectionKind,
    /// PDF page, counted from 0.
    pub page: usize,
    /// Listening mode key and sentence number where the note was made.
    pub mode: String,
    pub index: usize,
}

/// Where in a script a sentence is: what a note needs to remember.
#[derive(Clone, Debug, PartialEq)]
pub struct Anchor {
    pub quote: String,
    pub chapter: String,
    pub section: SectionKind,
    pub page: usize,
    pub index: usize,
}

/// The sentence at `index` (counting across chapters), if any.
pub fn anchor(script: &Script, index: usize) -> Option<Anchor> {
    let mut i = 0;
    for chapter in &script.chapters {
        if index < i + chapter.sentences.len() {
            let s = &chapter.sentences[index - i];
            return Some(Anchor {
                quote: s.text.clone(),
                chapter: chapter.title.clone(),
                section: chapter.kind,
                page: s.page,
                index,
            });
        }
        i += chapter.sentences.len();
    }
    None
}

/// Finds a note's sentence in `script` (built for listening mode `mode`):
/// the same position if the note was made in this mode and the text still
/// matches, else the first sentence with the same text, else the first
/// sentence on the note's page or later. `None` if the mode leaves that part
/// of the paper out entirely.
pub fn locate(script: &Script, mode: &str, note: &Note) -> Option<usize> {
    let sentences: Vec<(usize, &str)> = script
        .chapters
        .iter()
        .flat_map(|c| c.sentences.iter())
        .map(|s| (s.page, s.text.as_str()))
        .collect();
    if note.mode == mode && sentences.get(note.index).map(|s| s.1) == Some(note.quote.as_str()) {
        return Some(note.index);
    }
    if let Some(i) = sentences.iter().position(|s| s.1 == note.quote) {
        return Some(i);
    }
    sentences
        .iter()
        .enumerate()
        .skip(1) // the title is on page 0 in every mode
        .find(|(_, s)| s.0 >= note.page)
        .filter(|(_, s)| s.0 <= note.page + 1)
        .map(|(i, _)| i)
}

/// Notes in reading order: by page, then by when they were made.
pub fn sort(notes: &mut [Note]) {
    notes.sort_by_key(|n| (n.page, n.created, n.id));
}

static SPELLED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[A-Z](?: [A-Z]\b)+").unwrap());

/// Undoes the letter-by-letter spelling used for speech ("P E M" → "PEM")
/// so quotes read normally in writing.
pub fn unspell(text: &str) -> String {
    SPELLED
        .replace_all(text, |c: &regex::Captures| c[0].replace(' ', ""))
        .into_owned()
}

/// `YYYY-MM-DD` for a Unix time (UTC).
pub fn date(unix: u64) -> String {
    // Howard Hinnant's days-to-civil algorithm.
    let z = (unix / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The notes as Markdown, grouped by chapter in reading order: the quoted
/// sentence with its page, then the thought.
pub fn to_markdown(meta: &PaperMeta, notes: &[Note], exported: u64) -> String {
    let mut notes = notes.to_vec();
    sort(&mut notes);
    let mut out = format!("# Notes on “{}”\n\n", meta.title.trim());
    out.push_str(&format!(
        "Source: {} · {} note{} · exported {}\n",
        meta.file_name,
        notes.len(),
        if notes.len() == 1 { "" } else { "s" },
        date(exported)
    ));
    let mut chapter: Option<&str> = None;
    for note in &notes {
        if chapter != Some(note.chapter.as_str()) {
            chapter = Some(note.chapter.as_str());
            out.push_str(&format!("\n## {}\n", note.chapter.trim()));
        }
        out.push_str(&format!(
            "\n> {} (p. {})\n",
            unspell(note.quote.trim()),
            note.page + 1
        ));
        let text = note.text.trim();
        if !text.is_empty() {
            out.push_str(&format!("\n{text}\n"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script::{Chapter, Role, Sentence};

    fn script(chapters: &[(&str, &[(usize, &str)])]) -> Script {
        let mut id = 0;
        Script {
            title: "T".into(),
            chapters: chapters
                .iter()
                .map(|(title, ss)| Chapter {
                    title: title.to_string(),
                    kind: SectionKind::Other,
                    sentences: ss
                        .iter()
                        .map(|(page, text)| {
                            id += 1;
                            Sentence {
                                id: id - 1,
                                page: *page,
                                text: text.to_string(),
                                role: Role::Body,
                                starts_paragraph: false,
                            }
                        })
                        .collect(),
                })
                .collect(),
            acronyms: Default::default(),
        }
    }

    fn note(quote: &str, page: usize, mode: &str, index: usize) -> Note {
        Note {
            id: 1,
            kind: NoteKind::Bookmark,
            created: 0,
            text: String::new(),
            quote: quote.into(),
            chapter: "1 Introduction".into(),
            section: SectionKind::Introduction,
            page,
            mode: mode.into(),
            index,
        }
    }

    #[test]
    fn anchors_count_across_chapters() {
        let s = script(&[("T", &[(0, "T.")]), ("1 Intro", &[(1, "A."), (1, "B.")])]);
        let a = anchor(&s, 2).unwrap();
        assert_eq!(
            (a.quote.as_str(), a.chapter.as_str(), a.page),
            ("B.", "1 Intro", 1)
        );
        assert!(anchor(&s, 3).is_none());
    }

    #[test]
    fn finds_the_sentence_again_in_any_mode() {
        let full = script(&[
            ("T", &[(0, "T.")]),
            ("1", &[(1, "A."), (1, "B."), (2, "C.")]),
        ]);
        let skim = script(&[("T", &[(0, "T.")]), ("1", &[(2, "C.")])]);
        assert_eq!(locate(&full, "full", &note("B.", 1, "full", 2)), Some(2));
        // Same text elsewhere in another mode.
        assert_eq!(locate(&skim, "skim", &note("C.", 2, "full", 3)), Some(1));
        // Text not in this mode: nearest sentence on the same or next page.
        assert_eq!(locate(&skim, "skim", &note("B.", 1, "full", 2)), Some(1));
        // Nothing near it.
        assert_eq!(locate(&skim, "skim", &note("Z.", 9, "full", 7)), None);
    }

    #[test]
    fn unspells_acronyms_for_writing() {
        assert_eq!(
            unspell("The P E M fell (C N N) and R Q 1 holds. I agree."),
            "The PEM fell (CNN) and RQ 1 holds. I agree."
        );
    }

    #[test]
    fn formats_dates() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(1_796_852_000), "2026-12-09");
        assert_eq!(date(951_782_400), "2000-02-29");
    }

    #[test]
    fn exports_markdown_by_chapter_in_page_order() {
        let meta = PaperMeta {
            id: "0123456789abcdef".into(),
            title: "Deep Things".into(),
            file_name: "deep.pdf".into(),
            added: 0,
        };
        let mut later = note("The P E M fell.", 5, "full", 40);
        later.chapter = "4 Results".into();
        later.kind = NoteKind::Dictation;
        later.text = "Compare with table 2.".into();
        later.created = 10;
        let first = note("Depth helps.", 1, "full", 3);
        let md = to_markdown(&meta, &[later, first], 1_796_852_000);
        assert_eq!(
            md,
            "# Notes on “Deep Things”\n\n\
             Source: deep.pdf · 2 notes · exported 2026-12-09\n\
             \n## 1 Introduction\n\n> Depth helps. (p. 2)\n\
             \n## 4 Results\n\n> The PEM fell. (p. 6)\n\nCompare with table 2.\n"
        );
    }
}
