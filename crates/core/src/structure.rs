//! Section detection: turns blocks into a paper with a title and sections
//! (Abstract, Introduction, Methods, …).

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::layout::{Block, BlockKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SectionKind {
    /// Title, authors, affiliations, keywords.
    Front,
    Abstract,
    Introduction,
    Background,
    Methods,
    Results,
    Discussion,
    Conclusion,
    References,
    Acknowledgements,
    Appendix,
    /// Table of contents, lists of figures and tables, acronyms, glossary.
    Contents,
    /// Funding, author contributions, competing interests, data
    /// availability, ethics and other declarations.
    Statements,
    Other,
}

impl SectionKind {
    pub const ALL: [SectionKind; 14] = [
        SectionKind::Front,
        SectionKind::Abstract,
        SectionKind::Introduction,
        SectionKind::Background,
        SectionKind::Methods,
        SectionKind::Results,
        SectionKind::Discussion,
        SectionKind::Conclusion,
        SectionKind::References,
        SectionKind::Acknowledgements,
        SectionKind::Appendix,
        SectionKind::Contents,
        SectionKind::Statements,
        SectionKind::Other,
    ];

    pub fn name(self) -> &'static str {
        match self {
            SectionKind::Front => "front",
            SectionKind::Abstract => "abstract",
            SectionKind::Introduction => "introduction",
            SectionKind::Background => "background",
            SectionKind::Methods => "methods",
            SectionKind::Results => "results",
            SectionKind::Discussion => "discussion",
            SectionKind::Conclusion => "conclusion",
            SectionKind::References => "references",
            SectionKind::Acknowledgements => "acknowledgements",
            SectionKind::Appendix => "appendix",
            SectionKind::Contents => "contents",
            SectionKind::Statements => "statements",
            SectionKind::Other => "other",
        }
    }

    pub fn from_name(name: &str) -> Option<SectionKind> {
        let n = name.trim().to_lowercase();
        SectionKind::ALL
            .into_iter()
            .find(|k| k.name() == n || n.starts_with(k.name()))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Paragraph {
    pub page: usize,
    pub kind: BlockKind,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub title: String,
    pub kind: SectionKind,
    /// 1 for top-level sections, 2+ for subsections.
    pub level: u8,
    pub paragraphs: Vec<Paragraph>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Paper {
    pub title: Option<String>,
    pub sections: Vec<Section>,
    /// Pages (0-based) that were scanned images, read with OCR.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scanned_pages: Vec<usize>,
}

impl Paper {
    pub fn sections_of(&self, kind: SectionKind) -> impl Iterator<Item = &Section> {
        self.sections.iter().filter(move |s| s.kind == kind)
    }
}

static NUMBERING: LazyLock<Regex> = LazyLock::new(|| {
    // "2.1", "IV.", "A." and appendix numbers like "B.3".
    Regex::new(r"^\s*(?:(\d+(?:\.\d+)*)\.?|([IVX]+)\.|([A-H](?:\.\d+)+)\.?|([A-H])\.)\s+").unwrap()
});
static ABSTRACT_LEAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?i:abstract)\s*[.:—–-]?\s*").unwrap());

/// Strips "2.1", "IV." or "A." numbering; returns (title, level).
pub fn strip_numbering(title: &str) -> (String, u8) {
    match NUMBERING.captures(title) {
        Some(c) => {
            let level = c
                .get(1)
                .or_else(|| c.get(3))
                .map(|m| m.as_str().split('.').count() as u8)
                .unwrap_or(1);
            (title[c.get(0).unwrap().end()..].trim().to_string(), level)
        }
        None => (title.trim().to_string(), 1),
    }
}

/// Maps a heading to a section kind using common section names, including
/// the back-matter statements journals require and the lists a thesis has.
pub fn classify_heading(title: &str) -> SectionKind {
    let (t, _) = strip_numbering(title);
    let t = t.to_lowercase();
    let t = t.trim_end_matches([':', '.']).trim();
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    let is = |words: &[&str]| words.contains(&t);
    if has(&[
        "funding",
        "author contribution",
        "authors' contribution",
        "authors contribution",
        "contributions of authors",
        "competing interest",
        "conflict of interest",
        "conflicts of interest",
        "declaration of interest",
        "data availability",
        "code availability",
        "availability of data",
        "data and code availability",
        "ethics",
        "ethical approval",
        "consent for publication",
        "consent to participate",
        "informed consent",
        "credit authorship",
        "declaration of authorship",
        "declaration of generative",
        "statutory declaration",
        "eidesstattliche",
        "selbstständigkeitserklärung",
        "erklärung",
        "reporting summary",
        "additional information",
        "author information",
        "inclusion and diversity",
    ]) || is(&[
        "declarations",
        "declaration",
        "disclosures",
        "financial support",
    ]) {
        SectionKind::Statements
    } else if has(&[
        "table of contents",
        "list of figures",
        "list of tables",
        "list of abbreviations",
        "list of symbols",
        "list of acronyms",
        "list of publications",
        "inhaltsverzeichnis",
        "abbildungsverzeichnis",
        "tabellenverzeichnis",
        "abkürzungsverzeichnis",
    ]) || is(&[
        "contents",
        "abbreviations",
        "acronyms",
        "nomenclature",
        "glossary",
        "index",
        "symbols",
    ]) {
        SectionKind::Contents
    } else if is(&["keywords", "key words", "index terms"]) {
        SectionKind::Front
    } else if has(&["abstract"])
        || is(&[
            "summary",
            "author summary",
            "lay summary",
            "plain language summary",
            "executive summary",
            "highlights",
            "research highlights",
            "significance",
            "significance statement",
            "in brief",
            "synopsis",
            "key points",
            "zusammenfassung",
            "kurzfassung",
        ])
    {
        SectionKind::Abstract
    } else if has(&["introduction"]) {
        SectionKind::Introduction
    } else if has(&[
        "references",
        "bibliography",
        "works cited",
        "literature cited",
        "literaturverzeichnis",
    ]) {
        SectionKind::References
    } else if has(&["acknowledg", "danksagung"]) {
        SectionKind::Acknowledgements
    } else if has(&[
        "appendix",
        "appendices",
        "supplementary",
        "supplemental",
        "anhang",
    ]) {
        SectionKind::Appendix
    } else if has(&[
        "conclusion",
        "concluding",
        "summary and outlook",
        "summary and future",
        "final remarks",
        "closing remarks",
        "fazit",
    ]) || is(&["outlook", "future work"])
    {
        SectionKind::Conclusion
    } else if has(&["result", "experiment", "evaluation", "findings"]) {
        SectionKind::Results
    } else if has(&["discussion"]) {
        SectionKind::Discussion
    } else if has(&[
        "method",
        "materials",
        "approach",
        "methodology",
        "study design",
        "data and",
    ]) {
        SectionKind::Methods
    } else if has(&[
        "background",
        "related work",
        "preliminar",
        "literature review",
        "prior work",
    ]) {
        SectionKind::Background
    } else {
        SectionKind::Other
    }
}

/// "2.6 Summary": numbered below the top level.
fn numbered_sub(title: &str) -> bool {
    strip_numbering(title).1 >= 2
}

fn normalize_title(t: &str) -> String {
    let (t, _) = strip_numbering(t);
    t.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Builds sections from blocks. `outline` holds the PDF's bookmark titles,
/// if any; blocks matching an outline entry are treated as headings.
pub fn build_paper(blocks: Vec<Block>, outline: &[String]) -> Paper {
    let outline: Vec<String> = outline
        .iter()
        .map(|t| normalize_title(t))
        .filter(|t| !t.is_empty())
        .collect();

    // Title: largest text on the first page that holds text.
    let first_page = blocks.first().map(|b| b.page).unwrap_or(0);
    let title_idx = blocks
        .iter()
        .enumerate()
        .filter(|(_, b)| b.page == first_page && b.text.split_whitespace().count() >= 2)
        .max_by(|a, b| a.1.font_size.total_cmp(&b.1.font_size).then(b.0.cmp(&a.0)))
        .map(|(i, _)| i);
    let title = title_idx.map(|i| blocks[i].text.clone());

    let mut sections = vec![Section {
        title: "Front matter".into(),
        kind: SectionKind::Front,
        level: 1,
        paragraphs: vec![],
    }];
    let mut top_kind = SectionKind::Front;
    let mut seen_references = false;
    let mut seen_results = false;
    let mut seen_intro = false;

    for (i, block) in blocks.into_iter().enumerate() {
        if Some(i) == title_idx {
            continue;
        }
        let in_outline = !outline.is_empty() && outline.contains(&normalize_title(&block.text));
        let is_heading = block.kind == BlockKind::Heading || in_outline;

        if is_heading {
            let (_, mut level) = strip_numbering(&block.text);
            let numbered = NUMBERING.is_match(&block.text);
            let mut kind = classify_heading(&block.text);
            // "Summary" after the paper has started: a chapter summary
            // (subsection) or a closing summary, not the abstract.
            if kind == SectionKind::Abstract
                && seen_intro
                && !block.text.to_lowercase().contains("abstract")
            {
                kind = if level >= 2 || numbered_sub(&block.text) {
                    SectionKind::Other
                } else {
                    SectionKind::Conclusion
                };
            }
            // After the references: supplementary material, except the
            // statements, lists and (Nature-style) methods that journals
            // place there.
            if seen_references
                && !matches!(
                    kind,
                    SectionKind::References
                        | SectionKind::Acknowledgements
                        | SectionKind::Statements
                        | SectionKind::Contents
                        | SectionKind::Methods
                        | SectionKind::Appendix
                        | SectionKind::Other
                )
                || (kind == SectionKind::Methods && top_kind == SectionKind::Appendix)
            {
                kind = SectionKind::Appendix;
            }
            // "C.4 Training Data" inside an appendix stays in the appendix.
            if seen_references
                && top_kind == SectionKind::Appendix
                && level >= 2
                && !matches!(
                    kind,
                    SectionKind::Statements | SectionKind::Contents | SectionKind::References
                )
            {
                kind = SectionKind::Appendix;
            }
            if kind == SectionKind::Other {
                if seen_references {
                    kind = SectionKind::Appendix;
                } else if top_kind == SectionKind::Front {
                    // Author lines and the like before the paper starts.
                    kind = SectionKind::Front;
                } else if numbered && level == 1 {
                    // A new numbered top-level section ("3. Deep Residual
                    // Learning"). Right after the introduction/background, an
                    // unnamed section is almost always the method.
                    let early = matches!(
                        top_kind,
                        SectionKind::Abstract
                            | SectionKind::Introduction
                            | SectionKind::Background
                            | SectionKind::Methods
                    );
                    kind = if early && !seen_results {
                        SectionKind::Methods
                    } else {
                        SectionKind::Other
                    };
                } else {
                    // Unknown subheading: belongs to the section it sits in.
                    kind = top_kind;
                    level = level.max(2);
                }
            }
            if kind == SectionKind::Results {
                seen_results = true;
            }
            if matches!(
                kind,
                SectionKind::Introduction
                    | SectionKind::Background
                    | SectionKind::Methods
                    | SectionKind::Results
            ) {
                seen_intro = true;
            }
            if level <= 1 {
                top_kind = kind;
            }
            if kind == SectionKind::References {
                seen_references = true;
            }
            sections.push(Section {
                title: block.text.trim().to_string(),
                kind,
                level,
                paragraphs: vec![],
            });
            continue;
        }

        // "Abstract — We propose…" without a separate heading.
        if top_kind == SectionKind::Front
            && block.kind == BlockKind::Paragraph
            && let Some(m) = ABSTRACT_LEAD.find(&block.text)
        {
            let rest = block.text[m.end()..].trim().to_string();
            top_kind = SectionKind::Abstract;
            sections.push(Section {
                title: "Abstract".into(),
                kind: SectionKind::Abstract,
                level: 1,
                paragraphs: vec![Paragraph {
                    page: block.page,
                    kind: BlockKind::Paragraph,
                    text: rest,
                }],
            });
            continue;
        }

        let current = sections.last_mut().unwrap();
        current.paragraphs.push(Paragraph {
            page: block.page,
            kind: block.kind,
            text: block.text,
        });
    }

    sections.retain(|s| !(s.kind == SectionKind::Front && s.paragraphs.is_empty()));
    Paper {
        title,
        sections,
        scanned_pages: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(kind: BlockKind, text: &str, size: f32) -> Block {
        Block {
            page: 0,
            kind,
            text: text.into(),
            font_size: size,
            bold: false,
        }
    }
    use BlockKind::*;

    #[test]
    fn strips_numbering() {
        assert_eq!(
            strip_numbering("2.1 Data Collection"),
            ("Data Collection".into(), 2)
        );
        assert_eq!(strip_numbering("IV. RESULTS"), ("RESULTS".into(), 1));
        assert_eq!(strip_numbering("B.3 Chroma"), ("Chroma".into(), 2));
        assert_eq!(strip_numbering("A. Proofs"), ("Proofs".into(), 1));
        assert_eq!(strip_numbering("Introduction"), ("Introduction".into(), 1));
    }

    #[test]
    fn classifies_back_matter_lists_and_summaries() {
        use SectionKind::*;
        for (h, k) in [
            ("Funding", Statements),
            ("Author contributions", Statements),
            ("Competing interests", Statements),
            ("Conflict of Interest Statement", Statements),
            ("Data availability", Statements),
            ("Ethics approval and consent to participate", Statements),
            ("Declarations", Statements),
            ("Eidesstattliche Erklärung", Statements),
            ("Contents", Contents),
            ("Table of Contents", Contents),
            ("List of Figures", Contents),
            ("Acronyms", Contents),
            ("Glossary", Contents),
            ("Summary", Abstract),
            ("Author summary", Abstract),
            ("Significance", Abstract),
            ("Highlights", Abstract),
            ("Keywords", Front),
            ("9.6 Concluding Remarks", Conclusion),
            ("Summary and Outlook", Conclusion),
            ("Bibliography", References),
            ("Supplementary Information", Appendix),
        ] {
            assert_eq!(classify_heading(h), k, "{h}");
        }
    }

    #[test]
    fn summaries_inside_the_paper_and_material_after_references() {
        let blocks = vec![
            b(Heading, "A Long Thesis Title Here", 20.0),
            b(Heading, "Summary", 14.0),
            b(Paragraph, "We did things.", 10.0),
            b(Heading, "1 Introduction", 14.0),
            b(Paragraph, "Intro.", 10.0),
            b(Heading, "1.4 Summary", 12.0),
            b(Paragraph, "The chapter in short.", 10.0),
            b(Heading, "2 Results", 14.0),
            b(Paragraph, "It works.", 10.0),
            b(Heading, "Summary", 14.0),
            b(Paragraph, "All in all.", 10.0),
            b(Heading, "References", 14.0),
            b(Paragraph, "[1] A. 2020.", 10.0),
            b(Heading, "Methods", 14.0),
            b(Paragraph, "Nature puts methods here.", 10.0),
            b(Heading, "A Additional Results", 14.0),
            b(Paragraph, "More tables.", 10.0),
            b(Heading, "A.1 Data and Methods", 12.0),
            b(Paragraph, "Details.", 10.0),
            b(Heading, "Competing interests", 14.0),
            b(Paragraph, "None.", 10.0),
        ];
        let paper = build_paper(blocks, &[]);
        let kinds: Vec<(String, SectionKind)> = paper
            .sections
            .iter()
            .map(|s| (s.title.clone(), s.kind))
            .collect();
        use SectionKind::*;
        assert_eq!(
            kinds,
            [
                ("Summary".to_string(), Abstract),
                ("1 Introduction".into(), Introduction),
                ("1.4 Summary".into(), Introduction),
                ("2 Results".into(), Results),
                ("Summary".into(), Conclusion),
                ("References".into(), References),
                ("Methods".into(), Methods),
                ("A Additional Results".into(), Appendix),
                ("A.1 Data and Methods".into(), Appendix),
                ("Competing interests".into(), Statements),
            ]
        );
    }

    #[test]
    fn classifies_headings() {
        assert_eq!(
            classify_heading("1 Introduction"),
            SectionKind::Introduction
        );
        assert_eq!(
            classify_heading("2 Materials and Methods"),
            SectionKind::Methods
        );
        assert_eq!(
            classify_heading("Results and Discussion"),
            SectionKind::Results
        );
        assert_eq!(classify_heading("5. Conclusions"), SectionKind::Conclusion);
        assert_eq!(classify_heading("REFERENCES"), SectionKind::References);
        assert_eq!(classify_heading("Related Work"), SectionKind::Background);
        assert_eq!(classify_heading("Model Architecture"), SectionKind::Other);
    }

    #[test]
    fn builds_sections_with_title_abstract_and_subsections() {
        let blocks = vec![
            b(Heading, "A Study of Things", 18.0),
            b(Paragraph, "Ada Lovelace, Alan Turing", 10.0),
            b(Paragraph, "Abstract—We study things carefully.", 9.0),
            b(Heading, "1 Introduction", 12.0),
            b(Paragraph, "Things matter.", 10.0),
            b(Heading, "2 Methods", 12.0),
            b(Heading, "2.1 Model Architecture", 11.0),
            b(Paragraph, "We built a model.", 10.0),
            b(Heading, "References", 12.0),
            b(Paragraph, "[1] A. Person. A paper. 2020.", 9.0),
            b(Heading, "Proof of Theorem 1", 12.0),
            b(Paragraph, "Trivial.", 10.0),
        ];
        let paper = build_paper(blocks, &[]);
        assert_eq!(paper.title.as_deref(), Some("A Study of Things"));
        let kinds: Vec<(SectionKind, u8)> =
            paper.sections.iter().map(|s| (s.kind, s.level)).collect();
        assert_eq!(
            kinds,
            [
                (SectionKind::Front, 1),
                (SectionKind::Abstract, 1),
                (SectionKind::Introduction, 1),
                (SectionKind::Methods, 1),
                (SectionKind::Methods, 2),
                (SectionKind::References, 1),
                (SectionKind::Appendix, 1),
            ]
        );
        assert_eq!(
            paper.sections[1].paragraphs[0].text,
            "We study things carefully."
        );
    }

    #[test]
    fn numbered_unknown_sections_and_author_headings() {
        let blocks = vec![
            b(
                Heading,
                "Deep Residual Learning for Image Recognition",
                18.0,
            ),
            b(Heading, "Kaiming He Xiangyu Zhang", 12.0),
            b(Heading, "Abstract", 12.0),
            b(Paragraph, "Deeper networks are harder to train.", 10.0),
            b(Heading, "1. Introduction", 12.0),
            b(Paragraph, "Intro.", 10.0),
            b(Heading, "3. Deep Residual Learning", 12.0),
            b(Paragraph, "We do it.", 10.0),
            b(Heading, "A Simple Observation", 11.0),
            b(Paragraph, "It holds.", 10.0),
            b(Heading, "4. Experiments", 12.0),
            b(Heading, "6. Broader Impact", 12.0),
        ];
        let paper = build_paper(blocks, &[]);
        let kinds: Vec<(SectionKind, u8)> =
            paper.sections.iter().map(|s| (s.kind, s.level)).collect();
        assert_eq!(
            kinds,
            // The author line becomes an empty front section, which is dropped.
            [
                (SectionKind::Abstract, 1),
                (SectionKind::Introduction, 1),
                (SectionKind::Methods, 1),
                (SectionKind::Methods, 2),
                (SectionKind::Results, 1),
                (SectionKind::Other, 1),
            ]
        );
    }

    #[test]
    fn outline_titles_become_headings() {
        let blocks = vec![
            b(Paragraph, "Big Title Here", 16.0),
            b(Paragraph, "Experimental Setup", 10.0),
            b(Paragraph, "We ran it.", 10.0),
        ];
        let paper = build_paper(blocks, &["3 Experimental setup".to_string()]);
        let last = paper.sections.last().unwrap();
        assert_eq!(last.title, "Experimental Setup");
        assert_eq!(last.kind, SectionKind::Results);
        assert_eq!(last.paragraphs.len(), 1);
    }

    #[test]
    fn section_kind_names_round_trip() {
        for k in SectionKind::ALL {
            assert_eq!(SectionKind::from_name(k.name()), Some(k));
        }
        assert_eq!(SectionKind::from_name("Method"), None);
        assert_eq!(
            SectionKind::from_name("conclusions"),
            Some(SectionKind::Conclusion)
        );
    }
}
