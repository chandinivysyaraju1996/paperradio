//! Listening modes and the script: the chapters and sentences that get spoken.

use serde::{Deserialize, Serialize};

use crate::clean::{Acronyms, CleanOptions, Pronunciations, clean_for_speech, learn_acronyms};
use crate::layout::BlockKind;
use crate::sentences::{split_long, split_sentences};
use crate::structure::{Paper, Paragraph, Section, SectionKind};

/// Longest piece handed to the voice in one go (characters).
pub const MAX_SENTENCE_CHARS: usize = 350;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "sections", rename_all = "lowercase")]
pub enum Mode {
    /// Whole paper, without front matter, references, acknowledgements and appendices.
    Full,
    /// About five minutes: abstract, end of the introduction, figure and
    /// table captions, and the conclusion.
    Skim,
    /// The paper's argument in a fraction of the time: the abstract, the
    /// end of the introduction, the first sentence of every paragraph
    /// (its topic sentence; only the first paragraph of background and
    /// related work) and the conclusion. Nothing is reworded.
    Summary,
    /// Only the named section kinds, e.g. methods and results.
    Sections(Vec<SectionKind>),
}

impl Mode {
    /// Short stable name, used to remember a position per mode:
    /// "full", "skim", "sections:methods+results".
    pub fn key(&self) -> String {
        match self {
            Mode::Full => "full".into(),
            Mode::Skim => "skim".into(),
            Mode::Summary => "summary".into(),
            Mode::Sections(kinds) => {
                let names: Vec<&str> = kinds.iter().map(|k| k.name()).collect();
                format!("sections:{}", names.join("+"))
            }
        }
    }

    /// Inverse of [`Mode::key`].
    pub fn from_key(key: &str) -> Option<Mode> {
        match key {
            "full" => Some(Mode::Full),
            "skim" => Some(Mode::Skim),
            "summary" => Some(Mode::Summary),
            _ => {
                let names = key.strip_prefix("sections:")?;
                let kinds: Option<Vec<SectionKind>> =
                    names.split('+').map(SectionKind::from_name).collect();
                kinds.filter(|k| !k.is_empty()).map(Mode::Sections)
            }
        }
    }
}

/// What a sentence is, so a reader view can lay it out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// The spoken chapter title.
    Heading,
    #[default]
    Body,
    Caption,
    /// "Equation skipped."
    Skipped,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sentence {
    pub id: usize,
    pub page: usize,
    pub text: String,
    #[serde(default)]
    pub role: Role,
    /// First sentence of a paragraph.
    #[serde(default)]
    pub starts_paragraph: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Chapter {
    pub title: String,
    pub kind: SectionKind,
    pub sentences: Vec<Sentence>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Script {
    pub title: String,
    pub chapters: Vec<Chapter>,
    pub acronyms: Acronyms,
}

impl Script {
    pub fn sentence_count(&self) -> usize {
        self.chapters.iter().map(|c| c.sentences.len()).sum()
    }

    pub fn char_count(&self) -> usize {
        self.chapters
            .iter()
            .flat_map(|c| &c.sentences)
            .map(|s| s.text.chars().count())
            .sum()
    }
}

const EQUATION_SKIPPED: &str = "Equation skipped.";

struct Builder<'a> {
    opts: &'a CleanOptions,
    pron: &'a Pronunciations,
    next_id: usize,
    chapters: Vec<Chapter>,
}

impl Builder<'_> {
    fn chapter(&mut self, title: &str, kind: SectionKind, speak_title: bool) {
        let mut chapter = Chapter {
            title: title.to_string(),
            kind,
            sentences: vec![],
        };
        if speak_title {
            let spoken = clean_for_speech(
                &crate::structure::strip_numbering(title).0,
                self.opts,
                self.pron,
            );
            if !spoken.is_empty() {
                let text = if spoken.ends_with(['.', '!', '?', ':']) {
                    spoken
                } else {
                    format!("{spoken}.")
                };
                chapter.sentences.push(Sentence {
                    id: self.next_id,
                    page: 0,
                    text,
                    role: Role::Heading,
                    starts_paragraph: true,
                });
                self.next_id += 1;
            }
        }
        self.chapters.push(chapter);
    }

    fn paragraph(&mut self, p: &Paragraph) {
        let chapter = self.chapters.last_mut().expect("chapter started");
        if p.kind == BlockKind::Equation {
            // Tables and display maths: say "Equation skipped" once per run of
            // maths; drop number-only table rows silently.
            let has_math = !p.text.chars().any(|c| c.is_ascii_digit())
                || p.text.contains('=')
                || p.text.chars().any(|c| "∑∫√∂∇λσμαβγθ".contains(c));
            if has_math
                && chapter.sentences.last().map(|s| s.text.as_str()) != Some(EQUATION_SKIPPED)
            {
                chapter.sentences.push(Sentence {
                    id: self.next_id,
                    page: p.page,
                    text: EQUATION_SKIPPED.into(),
                    role: Role::Skipped,
                    starts_paragraph: true,
                });
                self.next_id += 1;
            }
            return;
        }
        let cleaned = clean_for_speech(&p.text, self.opts, self.pron);
        let role = if p.kind == BlockKind::Caption {
            Role::Caption
        } else {
            Role::Body
        };
        let mut first = true;
        for sentence in split_sentences(&cleaned) {
            for piece in split_long(&sentence, MAX_SENTENCE_CHARS) {
                if piece.chars().any(char::is_alphanumeric) {
                    chapter.sentences.push(Sentence {
                        id: self.next_id,
                        page: p.page,
                        text: piece,
                        role,
                        starts_paragraph: first,
                    });
                    first = false;
                    self.next_id += 1;
                }
            }
        }
    }
}

fn captions(section: &Section) -> impl Iterator<Item = &Paragraph> {
    section
        .paragraphs
        .iter()
        .filter(|p| p.kind == BlockKind::Caption)
}

fn body(section: &Section) -> impl Iterator<Item = &Paragraph> {
    section
        .paragraphs
        .iter()
        .filter(|p| p.kind != BlockKind::Caption)
}

fn excluded_from_full(kind: SectionKind) -> bool {
    matches!(
        kind,
        SectionKind::Front
            | SectionKind::References
            | SectionKind::Acknowledgements
            | SectionKind::Appendix
            | SectionKind::Contents
            | SectionKind::Statements
    )
}

/// Builds the spoken script for `paper` in the given mode.
pub fn build_script(
    paper: &Paper,
    mode: &Mode,
    opts: &CleanOptions,
    pron: &Pronunciations,
) -> Script {
    let mut acronyms = Acronyms::new();
    for s in &paper.sections {
        for p in &s.paragraphs {
            learn_acronyms(&p.text, &mut acronyms);
        }
    }
    let title = paper
        .title
        .clone()
        .unwrap_or_else(|| "Untitled paper".into());
    let mut b = Builder {
        opts,
        pron,
        next_id: 0,
        chapters: vec![],
    };
    b.chapter(&title, SectionKind::Front, true);

    match mode {
        Mode::Full | Mode::Sections(_) => {
            let wanted = |k: SectionKind| match mode {
                Mode::Sections(kinds) => kinds.contains(&k),
                _ => !excluded_from_full(k),
            };
            for section in paper.sections.iter().filter(|s| wanted(s.kind)) {
                b.chapter(&section.title, section.kind, true);
                for p in body(section) {
                    b.paragraph(p);
                }
                // Captions go after the section text so they don't interrupt it.
                for p in captions(section) {
                    b.paragraph(p);
                }
            }
        }
        Mode::Summary => {
            let intro_last = paper
                .sections_of(SectionKind::Introduction)
                .flat_map(body)
                .filter(|p| p.kind == BlockKind::Paragraph)
                .last()
                .cloned();
            for section in paper
                .sections
                .iter()
                .filter(|s| !excluded_from_full(s.kind))
            {
                b.chapter(&section.title, section.kind, true);
                let whole = matches!(
                    section.kind,
                    SectionKind::Abstract | SectionKind::Conclusion
                );
                // Related work: what each part is about, not every study.
                let limit = if section.kind == SectionKind::Background {
                    1
                } else {
                    usize::MAX
                };
                for p in body(section)
                    .filter(|p| p.kind == BlockKind::Paragraph)
                    .take(limit)
                {
                    if whole || intro_last.as_ref() == Some(p) {
                        // The research question usually closes the introduction.
                        b.paragraph(p);
                    } else if let Some(first) = split_sentences(&p.text).into_iter().next() {
                        b.paragraph(&Paragraph {
                            text: first,
                            ..p.clone()
                        });
                    }
                }
            }
        }
        Mode::Skim => {
            for section in paper.sections_of(SectionKind::Abstract) {
                b.chapter(&section.title, section.kind, true);
                body(section).for_each(|p| b.paragraph(p));
            }
            let intro_last = paper
                .sections_of(SectionKind::Introduction)
                .flat_map(body)
                .filter(|p| p.kind == BlockKind::Paragraph)
                .last();
            if let Some(p) = intro_last {
                b.chapter(
                    "Introduction, last paragraph",
                    SectionKind::Introduction,
                    true,
                );
                b.paragraph(p);
            }
            // Main-text captions only, first two sentences each ("Figure 3."
            // plus its one-line description).
            let all_captions: Vec<Paragraph> = paper
                .sections
                .iter()
                .filter(|s| !excluded_from_full(s.kind))
                .flat_map(captions)
                .map(|p| Paragraph {
                    text: split_sentences(&p.text)
                        .into_iter()
                        .take(2)
                        .collect::<Vec<_>>()
                        .join(" "),
                    ..p.clone()
                })
                .collect();
            if !all_captions.is_empty() {
                b.chapter("Figures and tables", SectionKind::Other, true);
                all_captions.iter().for_each(|p| b.paragraph(p));
            }
            let conclusion: Vec<&Section> = paper.sections_of(SectionKind::Conclusion).collect();
            if !conclusion.is_empty() {
                for section in conclusion {
                    b.chapter(&section.title, section.kind, true);
                    body(section).for_each(|p| b.paragraph(p));
                }
            } else {
                let discussion: Vec<&Paragraph> = paper
                    .sections_of(SectionKind::Discussion)
                    .flat_map(body)
                    .filter(|p| p.kind == BlockKind::Paragraph)
                    .collect();
                if !discussion.is_empty() {
                    b.chapter("Discussion, last paragraphs", SectionKind::Discussion, true);
                    let start = discussion.len().saturating_sub(2);
                    discussion[start..].iter().for_each(|p| b.paragraph(p));
                }
            }
        }
    }

    b.chapters.retain(|c| !c.sentences.is_empty());
    Script {
        title,
        chapters: b.chapters,
        acronyms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use BlockKind::{Caption, Equation};

    #[test]
    fn modes_have_keys_and_tagged_json() {
        assert_eq!(Mode::Full.key(), "full");
        let m = Mode::Sections(vec![SectionKind::Methods, SectionKind::Results]);
        assert_eq!(m.key(), "sections:methods+results");
        assert_eq!(Mode::from_key(&m.key()), Some(m.clone()));
        assert_eq!(Mode::from_key("skim"), Some(Mode::Skim));
        assert_eq!(Mode::from_key("sections:"), None);
        assert_eq!(Mode::from_key("nonsense"), None);
        let json = serde_json::to_string(&m).unwrap();
        assert_eq!(
            json,
            r#"{"kind":"sections","sections":["methods","results"]}"#
        );
        assert_eq!(
            serde_json::to_string(&Mode::Skim).unwrap(),
            r#"{"kind":"skim"}"#
        );
        let back: Mode = serde_json::from_str(r#"{"kind":"full"}"#).unwrap();
        assert_eq!(back, Mode::Full);
    }

    fn para(kind: BlockKind, text: &str) -> Paragraph {
        Paragraph {
            page: 1,
            kind,
            text: text.into(),
        }
    }
    fn sec(title: &str, kind: SectionKind, ps: Vec<Paragraph>) -> Section {
        Section {
            title: title.into(),
            kind,
            level: 1,
            paragraphs: ps,
        }
    }

    fn paper() -> Paper {
        Paper {
            title: Some("Deep Things".into()),
            sections: vec![
                sec(
                    "Front matter",
                    SectionKind::Front,
                    vec![para(BlockKind::Paragraph, "A. Author, B. Author")],
                ),
                sec(
                    "Abstract",
                    SectionKind::Abstract,
                    vec![para(BlockKind::Paragraph, "We study deep things.")],
                ),
                sec(
                    "1 Introduction",
                    SectionKind::Introduction,
                    vec![
                        para(BlockKind::Paragraph, "Intro one."),
                        para(BlockKind::Paragraph, "Intro two. We contribute X."),
                    ],
                ),
                sec(
                    "2 Methods",
                    SectionKind::Methods,
                    vec![
                        para(
                            Caption,
                            "Figure 1: The setup. It has three parts. Each part is long.",
                        ),
                        para(
                            BlockKind::Paragraph,
                            "We used a convolutional neural network (CNN) [3].",
                        ),
                        para(Equation, "L = ∑ y log p (1)"),
                        para(Equation, "x = y + z (2)"),
                    ],
                ),
                sec(
                    "3 Discussion",
                    SectionKind::Discussion,
                    vec![para(BlockKind::Paragraph, "It works.")],
                ),
                sec(
                    "4 Conclusion",
                    SectionKind::Conclusion,
                    vec![para(BlockKind::Paragraph, "Things are deep.")],
                ),
                sec(
                    "Funding",
                    SectionKind::Statements,
                    vec![para(BlockKind::Paragraph, "Funded by a grant.")],
                ),
                sec(
                    "References",
                    SectionKind::References,
                    vec![para(BlockKind::Paragraph, "[1] Someone. 2020.")],
                ),
                sec(
                    "Acronyms",
                    SectionKind::Contents,
                    vec![para(
                        BlockKind::Paragraph,
                        "CNN convolutional neural network",
                    )],
                ),
            ],
        }
    }

    #[test]
    fn summary_mode_reads_topic_sentences() {
        let mut p = paper();
        p.sections[3].paragraphs.push(para(
            BlockKind::Paragraph,
            "We trained it for long. It took days. Nobody slept.",
        ));
        let s = build_script(
            &p,
            &Mode::Summary,
            &CleanOptions::default(),
            &Pronunciations::default(),
        );
        let t = texts(&s);
        let titles: Vec<&str> = t.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Deep Things",
                "Abstract",
                "1 Introduction",
                "2 Methods",
                "3 Discussion",
                "4 Conclusion"
            ],
            "statements, references and lists are left out"
        );
        assert_eq!(
            t[2].1,
            [
                "Introduction.",
                "Intro one.",
                "Intro two.",
                "We contribute X."
            ],
            "the last paragraph of the introduction is read whole"
        );
        assert_eq!(
            t[3].1,
            [
                "Methods.",
                "We used a convolutional neural network (C N N).",
                "We trained it for long."
            ],
            "first sentence of each paragraph; no captions or equations"
        );
        assert_eq!(Mode::from_key("summary"), Some(Mode::Summary));
    }

    fn texts(s: &Script) -> Vec<(String, Vec<String>)> {
        s.chapters
            .iter()
            .map(|c| {
                (
                    c.title.clone(),
                    c.sentences.iter().map(|x| x.text.clone()).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn full_mode_skips_front_and_references_and_moves_captions() {
        let s = build_script(
            &paper(),
            &Mode::Full,
            &CleanOptions::default(),
            &Pronunciations::default(),
        );
        let t = texts(&s);
        assert_eq!(t[0], ("Deep Things".into(), vec!["Deep Things.".into()]));
        let titles: Vec<&str> = t.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Deep Things",
                "Abstract",
                "1 Introduction",
                "2 Methods",
                "3 Discussion",
                "4 Conclusion"
            ]
        );
        assert_eq!(
            t[3].1,
            [
                "Methods.",
                "We used a convolutional neural network (C N N).",
                "Equation skipped.",
                "Figure 1: The setup.",
                "It has three parts.",
                "Each part is long."
            ]
        );
        let methods = &s.chapters[3].sentences;
        let roles: Vec<Role> = methods.iter().map(|x| x.role).collect();
        use Role::{Body, Heading, Skipped};
        assert_eq!(
            roles,
            [
                Heading,
                Body,
                Skipped,
                Role::Caption,
                Role::Caption,
                Role::Caption
            ]
        );
        let starts: Vec<bool> = methods.iter().map(|x| x.starts_paragraph).collect();
        assert_eq!(starts, [true, true, true, true, false, false]);
        assert_eq!(
            s.acronyms.get("CNN").map(String::as_str),
            Some("convolutional neural network")
        );
        let ids: Vec<usize> = s
            .chapters
            .iter()
            .flat_map(|c| &c.sentences)
            .map(|x| x.id)
            .collect();
        assert_eq!(ids, (0..ids.len()).collect::<Vec<_>>());
    }

    #[test]
    fn skim_mode_picks_key_parts() {
        let s = build_script(
            &paper(),
            &Mode::Skim,
            &CleanOptions::default(),
            &Pronunciations::default(),
        );
        let titles: Vec<String> = texts(&s).into_iter().map(|(t, _)| t).collect();
        assert_eq!(
            titles,
            [
                "Deep Things",
                "Abstract",
                "Introduction, last paragraph",
                "Figures and tables",
                "4 Conclusion"
            ]
        );
        assert_eq!(
            s.chapters[3].sentences.len(),
            3,
            "title + first two caption sentences"
        );
        assert_eq!(s.chapters[2].sentences[1].text, "Intro two.");
        assert_eq!(s.chapters[2].sentences[2].text, "We contribute X.");
    }

    #[test]
    fn skim_falls_back_to_discussion_without_conclusion() {
        let mut p = paper();
        p.sections.retain(|s| s.kind != SectionKind::Conclusion);
        let s = build_script(
            &p,
            &Mode::Skim,
            &CleanOptions::default(),
            &Pronunciations::default(),
        );
        assert_eq!(
            s.chapters.last().unwrap().title,
            "Discussion, last paragraphs"
        );
    }

    #[test]
    fn sections_mode_only_reads_selected() {
        let mode = Mode::Sections(vec![SectionKind::Methods, SectionKind::References]);
        let s = build_script(
            &paper(),
            &mode,
            &CleanOptions::default(),
            &Pronunciations::default(),
        );
        let titles: Vec<String> = texts(&s).into_iter().map(|(t, _)| t).collect();
        assert_eq!(titles, ["Deep Things", "2 Methods", "References"]);
    }
}
