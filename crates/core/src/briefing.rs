//! AI briefings: a short, whole-paper summary written by a small language
//! model on the device, in the shape of NotebookLM's briefing documents
//! (overview, main ideas, takeaways) but written to be listened to.
//!
//! The source text, the prompt and the reading of the answer are plain Rust
//! and always built; running the model needs the `briefing` feature
//! (llama.cpp through `llama-cpp-2`).

use serde::{Deserialize, Serialize};

use crate::clean::{normalize, remove_citations};
use crate::sentences::split_sentences;
use crate::layout::BlockKind;
use crate::structure::{Paper, SectionKind};

/// A written briefing, saved per paper.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Briefing {
    pub parts: Vec<BriefingPart>,
    /// Model that wrote it, e.g. "Qwen3.5 4B".
    pub model: String,
    /// Unix seconds.
    pub created: u64,
    /// The paper was too long for the model and was shortened first (the
    /// first sentences of the middle sections' paragraphs were kept).
    #[serde(default)]
    pub condensed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BriefingPart {
    pub title: String,
    pub paragraphs: Vec<String>,
}

pub const PART_TITLES: [&str; 3] = ["Overview", "Main ideas", "Takeaways"];

/// Section kind used for a briefing part's chapter.
pub fn part_kind(title: &str) -> SectionKind {
    match title {
        "Overview" => SectionKind::Abstract,
        "Takeaways" => SectionKind::Conclusion,
        _ => SectionKind::Other,
    }
}

const SYSTEM: &str = "You write audio briefings of scientific papers for a researcher who \
will listen to them, not read them. Use only what the paper says: never add facts, numbers, \
names or results that are not in it, and say so plainly if the paper does not report \
something. Write plain spoken English in full sentences. No bullet points, lists, tables, \
equations, symbols, citations such as [12], or markdown apart from the three headings. Say \
numbers the way a person would read them aloud.";

const TASK: &str = "Write a briefing of the paper above in exactly this shape:

## Overview
One paragraph of four to six sentences: the problem, why it matters, what the authors did, \
and the headline result.

## Main ideas
Three to five short paragraphs. Each covers one idea: the approach, how it was tested, and \
the key results with their most important numbers.

## Takeaways
Two to four sentences on what a reader should remember, including any limitations the \
authors state.

Keep the whole briefing under 450 words.";

/// The paper as plain text for the model: title, then each section the
/// listening modes read (no front matter, contents, references, statements
/// or appendices), with captions and without equations or citations.
pub fn source_text(paper: &Paper) -> Vec<(SectionKind, String, Vec<String>)> {
    paper
        .sections
        .iter()
        .filter(|s| {
            !matches!(
                s.kind,
                SectionKind::Front
                    | SectionKind::References
                    | SectionKind::Acknowledgements
                    | SectionKind::Appendix
                    | SectionKind::Contents
                    | SectionKind::Statements
            )
        })
        .map(|s| {
            let paragraphs = s
                .paragraphs
                .iter()
                .filter(|p| p.kind != BlockKind::Equation)
                .map(|p| remove_citations(&normalize(&p.text)))
                .filter(|t| t.split_whitespace().count() >= 3)
                .collect();
            (s.kind, s.title.clone(), paragraphs)
        })
        .collect()
}

/// Joins sections into the text given to the model.
fn render(title: &str, sections: &[(SectionKind, String, Vec<String>)]) -> String {
    let mut out = format!("Title: {}\n", title.trim());
    for (_, heading, paragraphs) in sections {
        if paragraphs.is_empty() {
            out.push_str(&format!("\n## {}\n", heading.trim()));
            continue;
        }
        out.push_str(&format!("\n## {}\n", heading.trim()));
        for p in paragraphs {
            out.push_str(p);
            out.push('\n');
        }
    }
    out
}

/// The paper's text, shortened until `fits` accepts it: the abstract,
/// introduction and conclusion stay whole; elsewhere each paragraph is cut
/// to its first two sentences, then its first, then sections are dropped
/// from the middle. Returns the text and whether it was shortened.
pub fn fitted_text(paper: &Paper, fits: &dyn Fn(&str) -> bool) -> (String, bool) {
    let title = paper.title.clone().unwrap_or_default();
    let sections = source_text(paper);
    let full = render(&title, &sections);
    if fits(&full) {
        return (full, false);
    }
    let keep_whole = |k: SectionKind| {
        matches!(
            k,
            SectionKind::Abstract | SectionKind::Introduction | SectionKind::Conclusion
        )
    };
    for keep in [2usize, 1] {
        let cut: Vec<_> = sections
            .iter()
            .map(|(k, h, ps)| {
                let ps = if keep_whole(*k) {
                    ps.clone()
                } else {
                    ps.iter()
                        .map(|p| split_sentences(p).into_iter().take(keep).collect::<Vec<_>>().join(" "))
                        .collect()
                };
                (*k, h.clone(), ps)
            })
            .collect();
        let text = render(&title, &cut);
        if fits(&text) {
            return (text, true);
        }
    }
    // Still too long: one sentence per paragraph, dropping middle sections
    // from the end until it fits.
    let mut cut: Vec<_> = sections
        .iter()
        .map(|(k, h, ps)| {
            let ps = ps
                .iter()
                .map(|p| split_sentences(p).into_iter().next().unwrap_or_default())
                .collect();
            (*k, h.clone(), ps)
        })
        .collect();
    while cut.len() > 1 {
        let text = render(&title, &cut);
        if fits(&text) {
            return (text, true);
        }
        match cut.iter().rposition(|(k, _, _)| !keep_whole(*k)) {
            Some(i) => {
                cut.remove(i);
            }
            None => {
                cut.pop();
            }
        }
    }
    (render(&title, &cut), true)
}

/// The full prompt in Qwen's chat format, with thinking switched off (an
/// empty think block) so the model answers straight away.
pub fn prompt(paper_text: &str) -> String {
    format!(
        "<|im_start|>system\n{SYSTEM}<|im_end|>\n<|im_start|>user\n{paper_text}\n\n{TASK}<|im_end|>\n\
         <|im_start|>assistant\n<think>\n\n</think>\n\n"
    )
}

/// Reads the model's answer into parts. Tolerates bold headings, bullets
/// and stray markdown; anything before the first heading goes to the
/// overview.
pub fn parse(answer: &str) -> Vec<BriefingPart> {
    let mut parts: Vec<BriefingPart> = vec![];
    let mut current: Option<BriefingPart> = None;
    let mut paragraph = String::new();

    fn flush(paragraph: &mut String, part: &mut Option<BriefingPart>) {
        let text = paragraph.trim().to_string();
        paragraph.clear();
        if text.is_empty() {
            return;
        }
        part.get_or_insert_with(|| BriefingPart {
            title: PART_TITLES[0].into(),
            paragraphs: vec![],
        })
        .paragraphs
        .push(text);
    }

    for raw in answer.lines() {
        let line = raw.trim();
        if let Some(title) = heading(line) {
            flush(&mut paragraph, &mut current);
            if let Some(done) = current.take().filter(|p| !p.paragraphs.is_empty()) {
                parts.push(done);
            }
            current = Some(BriefingPart {
                title,
                paragraphs: vec![],
            });
            continue;
        }
        if line.is_empty() {
            flush(&mut paragraph, &mut current);
            continue;
        }
        let text = strip_markdown(line);
        let bullet = line.starts_with(['-', '*', '•']) || line.chars().next().is_some_and(|c| c.is_ascii_digit()) && line.contains(". ");
        if bullet {
            // Each bullet becomes its own paragraph.
            flush(&mut paragraph, &mut current);
        }
        if !paragraph.is_empty() {
            paragraph.push(' ');
        }
        paragraph.push_str(&text);
    }
    flush(&mut paragraph, &mut current);
    if let Some(done) = current.filter(|p| !p.paragraphs.is_empty()) {
        parts.push(done);
    }
    parts
}

/// "## Main ideas", "**Takeaways**", "Overview:" → the canonical title.
fn heading(line: &str) -> Option<String> {
    let bare = line
        .trim_start_matches('#')
        .trim()
        .trim_matches('*')
        .trim()
        .trim_end_matches(':')
        .trim();
    let lower = bare.to_lowercase();
    let is_heading_line = line.starts_with('#') || line.starts_with("**") || line.ends_with(':');
    if !is_heading_line || bare.split_whitespace().count() > 4 {
        return None;
    }
    if lower.starts_with("overview") || lower == "summary" {
        Some(PART_TITLES[0].into())
    } else if lower.starts_with("main idea") || lower.starts_with("key idea") || lower.starts_with("main theme") {
        Some(PART_TITLES[1].into())
    } else if lower.starts_with("takeaway") || lower.starts_with("key takeaway") {
        Some(PART_TITLES[2].into())
    } else if line.starts_with('#') {
        Some(bare.to_string())
    } else {
        None
    }
}

fn strip_markdown(line: &str) -> String {
    let mut t = line.trim();
    if let Some(rest) = t.strip_prefix(['-', '*', '•']) {
        t = rest.trim_start();
    } else if let Some((num, rest)) = t.split_once(". ")
        && num.chars().all(|c| c.is_ascii_digit())
    {
        t = rest;
    }
    t.replace("**", "").replace('`', "").replace("__", "")
}

/// Plain-text version for showing or copying.
pub fn to_text(b: &Briefing) -> String {
    b.parts
        .iter()
        .map(|p| format!("{}\n\n{}", p.title, p.paragraphs.join("\n\n")))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Progress while writing a briefing.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(tag = "stage", rename_all = "lowercase")]
pub enum BriefingProgress {
    Loading,
    /// The model is reading the paper.
    Reading { done: usize, total: usize },
    /// The model is writing; `words` so far.
    Writing { words: usize },
}

#[cfg(feature = "briefing")]
pub use llm::Writer;

#[cfg(feature = "briefing")]
mod llm {
    use std::num::NonZeroU32;
    use std::path::Path;
    use std::sync::OnceLock;

    use anyhow::{Context, Result, bail};
    use llama_cpp_2::context::params::LlamaContextParams;
    use llama_cpp_2::llama_backend::LlamaBackend;
    use llama_cpp_2::llama_batch::LlamaBatch;
    use llama_cpp_2::model::LlamaModel;
    use llama_cpp_2::model::params::LlamaModelParams;
    use llama_cpp_2::sampling::LlamaSampler;

    use super::{Briefing, BriefingProgress, fitted_text, parse, prompt};
    use crate::models::{self, QWEN35_4B};
    use crate::structure::Paper;

    /// Room for the paper in the model's context, in tokens. The rest is
    /// the prompt's instructions and the answer.
    const CONTEXT: u32 = 24_576;
    const MAX_ANSWER: usize = 1_000;
    const BATCH: usize = 512;

    fn backend() -> Result<&'static LlamaBackend> {
        static BACKEND: OnceLock<LlamaBackend> = OnceLock::new();
        if let Some(b) = BACKEND.get() {
            return Ok(b);
        }
        // Route llama.cpp's and Metal's logs to `tracing`, which nothing
        // listens to, so they don't flood the console.
        llama_cpp_2::send_logs_to_tracing(llama_cpp_2::LogOptions::default());
        let b = LlamaBackend::init().context("starting llama.cpp")?;
        Ok(BACKEND.get_or_init(|| b))
    }

    /// The briefing model, loaded once.
    pub struct Writer {
        model: LlamaModel,
    }

    impl Writer {
        pub fn is_installed(models_dir: &Path) -> bool {
            models::is_installed(models_dir, &QWEN35_4B)
        }

        pub fn load(models_dir: &Path) -> Result<Self> {
            if !Self::is_installed(models_dir) {
                bail!("The briefing model isn't downloaded yet");
            }
            let path = models::installed_file(models_dir, &QWEN35_4B);
            let params = LlamaModelParams::default().with_n_gpu_layers(999);
            let model = LlamaModel::load_from_file(backend()?, &path, &params)
                .context("loading the briefing model")?;
            Ok(Self { model })
        }

        fn count_tokens(&self, text: &str) -> usize {
            self.model.vocab().tokenize(text.as_bytes(), false, true).len()
        }

        /// Writes a briefing of `paper`. `progress` returns false to stop.
        pub fn write(
            &self,
            paper: &Paper,
            progress: &mut dyn FnMut(BriefingProgress) -> bool,
        ) -> Result<Briefing> {
            let budget = CONTEXT as usize - MAX_ANSWER - 600;
            let (text, condensed) = fitted_text(paper, &|t| self.count_tokens(t) <= budget);
            let tokens = self
                .model
                .vocab()
                .tokenize(prompt(&text).as_bytes(), false, true);
            if tokens.len() + MAX_ANSWER > CONTEXT as usize {
                bail!("This paper is too long for the briefing model");
            }
            let threads = std::thread::available_parallelism()
                .map(|n| n.get().clamp(1, 4) as i32)
                .unwrap_or(4);
            let params = LlamaContextParams::default()
                .with_n_ctx(NonZeroU32::new(CONTEXT))
                .with_n_batch(BATCH as u32)
                .with_n_threads(threads)
                .with_n_threads_batch(threads);
            let mut ctx = self
                .model
                .new_context(backend()?, params)
                .context("preparing the briefing model")?;

            // Read the paper in batches.
            let mut batch = LlamaBatch::new(BATCH, 1);
            let total = tokens.len();
            for (start, chunk) in tokens.chunks(BATCH).enumerate() {
                batch.clear();
                let base = start * BATCH;
                for (i, &t) in chunk.iter().enumerate() {
                    let pos = base + i;
                    batch.add(t, pos as i32, &[0], pos == total - 1)?;
                }
                ctx.decode(&mut batch).context("reading the paper")?;
                if !progress(BriefingProgress::Reading {
                    done: base + chunk.len(),
                    total,
                }) {
                    bail!("Stopped");
                }
            }

            // Write. Qwen's suggested settings for answers without thinking.
            let mut sampler = LlamaSampler::chain_simple([
                LlamaSampler::top_k(20),
                LlamaSampler::top_p(0.8, 1),
                LlamaSampler::temp(0.7),
                LlamaSampler::dist(42),
            ]);
            let vocab = self.model.vocab();
            let mut answer = Vec::<u8>::new();
            for pos in (total..).take(MAX_ANSWER) {
                let token = sampler.sample(&ctx, batch.n_tokens() - 1);
                sampler.accept(token);
                if vocab.is_eog(token) {
                    break;
                }
                answer.extend(vocab.token_to_piece(token, false, None));
                batch.clear();
                batch.add(token, pos as i32, &[0], true)?;
                ctx.decode(&mut batch).context("writing the briefing")?;
                let words = String::from_utf8_lossy(&answer).split_whitespace().count();
                if !progress(BriefingProgress::Writing { words }) {
                    bail!("Stopped");
                }
            }
            let answer = String::from_utf8_lossy(&answer);
            let answer = answer
                .split("</think>")
                .last()
                .unwrap_or_default()
                .trim();
            let parts = parse(answer);
            if parts.iter().map(|p| p.paragraphs.len()).sum::<usize>() == 0 {
                bail!("The model didn't write a usable briefing; try again");
            }
            Ok(Briefing {
                parts,
                model: "Qwen3.5 4B".into(),
                created: crate::library::now(),
                condensed,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::structure::{Paragraph, Section};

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
        use BlockKind::{Caption, Equation, Paragraph as Text};
        Paper {
            title: Some("Deep Things".into()),
            scanned_pages: vec![],
            sections: vec![
                sec("Front matter", SectionKind::Front, vec![para(Text, "A. Author, B. Author and C. Author")]),
                sec("Abstract", SectionKind::Abstract, vec![para(Text, "We study deep things in detail.")]),
                sec(
                    "2 Method",
                    SectionKind::Methods,
                    vec![
                        para(Text, "We use a network [3]. It has many layers. It is trained long."),
                        para(Equation, "y = f(x) + x (1)"),
                        para(Caption, "Figure 1: The network and its parts."),
                    ],
                ),
                sec("5 Conclusion", SectionKind::Conclusion, vec![para(Text, "Depth helps a lot. More work is needed.")]),
                sec("References", SectionKind::References, vec![para(Text, "[1] Someone else, 2020, a book.")]),
            ],
        }
    }

    #[test]
    fn source_leaves_out_back_matter_equations_and_citations() {
        let (text, condensed) = fitted_text(&paper(), &|_| true);
        assert!(!condensed);
        assert!(text.starts_with("Title: Deep Things\n"));
        assert!(text.contains("## 2 Method\nWe use a network. It has many layers."));
        assert!(text.contains("Figure 1: The network and its parts."));
        assert!(!text.contains("y = f(x)"));
        assert!(!text.contains("Someone else"));
        assert!(!text.contains("B. Author"));
    }

    #[test]
    fn long_papers_are_shortened_keeping_abstract_and_conclusion() {
        let (text, condensed) = fitted_text(&paper(), &|t| t.len() < 190);
        assert!(condensed);
        assert!(text.contains("We use a network."));
        assert!(!text.contains("many layers"), "{text}");
        assert!(text.contains("Depth helps a lot. More work is needed."));
    }

    #[test]
    fn prompt_turns_thinking_off() {
        let p = prompt("Title: X");
        assert!(p.starts_with("<|im_start|>system\n"));
        assert!(p.ends_with("<|im_start|>assistant\n<think>\n\n</think>\n\n"));
        assert!(p.contains("## Takeaways"));
    }

    #[test]
    fn parses_answers_in_several_styles() {
        let answer = "## Overview\nThe paper asks a question.\nIt answers it.\n\n\
                      **Main ideas**\n- First, a **bold** idea.\n- Second idea.\n\n\
                      ### Takeaways:\nRemember this.";
        let parts = parse(answer);
        assert_eq!(
            parts,
            vec![
                BriefingPart {
                    title: "Overview".into(),
                    paragraphs: vec!["The paper asks a question. It answers it.".into()]
                },
                BriefingPart {
                    title: "Main ideas".into(),
                    paragraphs: vec!["First, a bold idea.".into(), "Second idea.".into()]
                },
                BriefingPart {
                    title: "Takeaways".into(),
                    paragraphs: vec!["Remember this.".into()]
                },
            ]
        );
        // No headings at all: everything is the overview.
        assert_eq!(parse("Just text.\n\nMore text.")[0].paragraphs.len(), 2);
    }
}
