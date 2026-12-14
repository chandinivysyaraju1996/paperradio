//! Page layout: running-head removal, column detection, reading order and
//! grouping lines into blocks (paragraphs, headings, captions, equations).
//!
//! Everything here is pure: it works on [`Page`]s of [`Line`]s, so it can be
//! unit-tested without PDFium. Coordinates are PDF points with the origin at
//! the bottom-left of the page (y grows upwards).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

/// One line of text on a page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub page: usize,
    pub x0: f32,
    pub x1: f32,
    /// Bottom edge.
    pub y0: f32,
    /// Top edge.
    pub y1: f32,
    pub text: String,
    pub font_size: f32,
    pub bold: bool,
}

/// One page of lines, in content-stream order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub index: usize,
    pub width: f32,
    pub height: f32,
    pub lines: Vec<Line>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BlockKind {
    Paragraph,
    Heading,
    Caption,
    /// Display maths, or a table body (mostly numbers/symbols).
    Equation,
}

/// A group of lines read as one unit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub page: usize,
    pub kind: BlockKind,
    pub text: String,
    pub font_size: f32,
    pub bold: bool,
}

/// Fraction of the page height treated as header/footer margin.
const MARGIN_FRACTION: f32 = 0.08;

static DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").unwrap());
static PAGE_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\s*(page\s+)?\d+(\s*(/|of)\s*\d+)?\s*$").unwrap());
static ARXIV_STAMP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^arXiv:\d{4}\.\d{4,5}").unwrap());

fn margin_key(text: &str) -> String {
    let lower = text.to_lowercase();
    let lowered = DIGITS.replace_all(&lower, "");
    lowered.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn in_margin(line: &Line, page: &Page) -> bool {
    let band = page.height * MARGIN_FRACTION;
    line.y0 >= page.height - band || line.y1 <= band
}

static LEADER_ENTRY: LazyLock<Regex> = LazyLock::new(|| {
    // "2.1 Metrics . . . . . 5" or "Metrics ……… 5": a contents entry.
    Regex::new(r"(?:\.\s*){4,}\s*[0-9ivxlc]{1,5}\s*$|…{2,}\s*[0-9ivxlc]{1,5}\s*$").unwrap()
});
static BARE_PAGE_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\s*(?:\d{1,4}|[ivxlc]{1,6})\s*$").unwrap());
static CHAPTER_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:chapter|part|section)\s+\S+\s*[.:]?\s*").unwrap());

/// A table of contents or list of figures/tables: mostly entries ending in
/// dot leaders and page numbers, or bare page numbers.
pub fn is_contents_page(page: &Page) -> bool {
    // Dot leaders are required: a numeric table also has many bare numbers.
    let leaders = page
        .lines
        .iter()
        .filter(|l| LEADER_ENTRY.is_match(&l.text))
        .count();
    let numbers = page
        .lines
        .iter()
        .filter(|l| BARE_PAGE_NUMBER.is_match(&l.text))
        .count();
    leaders >= 4 && (leaders + numbers) * 10 >= page.lines.len() * 3
}

/// Drops whole contents pages (table of contents, lists of figures and tables).
pub fn remove_contents_pages(pages: &mut [Page]) {
    for page in pages.iter_mut() {
        if is_contents_page(page) {
            page.lines.clear();
        }
    }
}

/// Text of a heading for comparison: no numbering, "Chapter 2", case or
/// punctuation.
fn heading_key(text: &str) -> String {
    let t = CHAPTER_WORD.replace(text.trim(), "");
    let t = NUMBERING_PREFIX.replace(&t, "");
    t.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Removes page numbers, arXiv side stamps and running headers/footers:
/// margin lines that repeat (ignoring digits) on several pages, or that
/// repeat a real heading found elsewhere, like a thesis printing the chapter
/// title at the top of each of its pages.
pub fn remove_running_heads(pages: &mut [Page]) {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for page in pages.iter() {
        let mut seen = std::collections::HashSet::new();
        for line in page.lines.iter().filter(|l| in_margin(l, page)) {
            let key = margin_key(&line.text);
            if !key.is_empty() && seen.insert(key.clone()) {
                *counts.entry(key).or_default() += 1;
            }
        }
    }
    // In long documents a header that repeats on five pages is a header.
    let threshold = ((pages.len() as f32) * 0.4).ceil().clamp(2.0, 5.0) as usize;
    let repeats_enough = pages.len() >= 3;

    // Headings: lines clearly larger than the body text, outside the margins.
    let all: Vec<Line> = pages.iter().flat_map(|p| p.lines.iter().cloned()).collect();
    let body = body_font_size(&all);
    let mut headings = std::collections::HashSet::new();
    for page in pages.iter() {
        for line in &page.lines {
            if line.font_size >= body * 1.15 && !in_margin(line, page) {
                let key = heading_key(&line.text);
                if key.chars().filter(|c| c.is_alphabetic()).count() >= 3 {
                    headings.insert(key);
                }
            }
        }
    }

    for page in pages.iter_mut() {
        let (height, width) = (page.height, page.width);
        let probe = Page {
            index: page.index,
            width,
            height,
            lines: Vec::new(),
        };
        page.lines.retain(|line| {
            if ARXIV_STAMP.is_match(line.text.trim()) {
                return false;
            }
            if !in_margin(line, &probe) {
                return true;
            }
            if PAGE_NUMBER.is_match(&line.text) {
                return false;
            }
            let small = line.font_size < body * 1.15;
            if small && headings.contains(&heading_key(&line.text)) {
                return false;
            }
            let key = margin_key(&line.text);
            !(repeats_enough && counts.get(&key).copied().unwrap_or(0) >= threshold)
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Side {
    Left,
    Right,
    Full,
}

fn side_of(line: &Line, width: f32) -> Side {
    let mid = width / 2.0;
    let tol = width * 0.02;
    if line.x1 <= mid + tol {
        Side::Left
    } else if line.x0 >= mid - tol {
        Side::Right
    } else {
        Side::Full
    }
}

/// Puts pieces of text that share a baseline into rows (PDFs often draw a
/// line in several out-of-order pieces), orders each row left to right, and
/// joins pieces that are close together. Pieces on either side of the page's
/// centre gutter are not joined unless they almost touch.
pub fn merge_rows(lines: Vec<Line>, width: f32) -> Vec<Line> {
    let mut lines = lines;
    lines.sort_by(|a, b| b.y0.total_cmp(&a.y0));
    let mut rows: Vec<Vec<Line>> = Vec::new();
    for line in lines {
        let same_row = rows.last().is_some_and(|row| {
            let r = &row[0];
            (r.y0 - line.y0).abs() < 0.35 * r.font_size.min(line.font_size)
        });
        if same_row {
            rows.last_mut().unwrap().push(line);
        } else {
            rows.push(vec![line]);
        }
    }
    let mid = width / 2.0;
    let mut out = Vec::new();
    for mut row in rows {
        row.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        let mut merged: Vec<Line> = Vec::new();
        for piece in row {
            if let Some(prev) = merged.last_mut() {
                let size = prev.font_size.max(piece.font_size);
                let gap = piece.x0 - prev.x1;
                let crosses_gutter = prev.x1 < mid && piece.x0 > mid;
                let close = gap > -0.5 * size
                    && gap
                        < if crosses_gutter {
                            0.4 * size
                        } else {
                            0.8 * size
                        };
                if close && (prev.font_size - piece.font_size).abs() < 1.0 {
                    let joined = if piece.text.starts_with([',', '.', ';', ':', ')'])
                        || prev.text.ends_with('(')
                    {
                        format!("{}{}", prev.text, piece.text)
                    } else {
                        format!("{} {}", prev.text, piece.text)
                    };
                    if piece.text.len() > prev.text.len() {
                        prev.font_size = piece.font_size;
                    }
                    prev.text = joined;
                    prev.x1 = prev.x1.max(piece.x1);
                    prev.y0 = prev.y0.min(piece.y0);
                    prev.y1 = prev.y1.max(piece.y1);
                    prev.bold = prev.bold && piece.bold;
                    continue;
                }
            }
            merged.push(piece);
        }
        out.extend(merged);
    }
    out
}

/// True when the page looks like a two-column layout.
pub fn is_two_column(page: &Page) -> bool {
    columns_in(&page.lines, page.width)
}

fn columns_in(lines: &[Line], width: f32) -> bool {
    let (mut left, mut right, mut full) = (0usize, 0usize, 0usize);
    for line in lines {
        match side_of(line, width) {
            Side::Left => left += 1,
            Side::Right => right += 1,
            Side::Full => full += 1,
        }
    }
    let total = left + right + full;
    total > 0 && left >= 3 && right >= 3 && (left + right) as f32 >= 0.6 * total as f32
}

fn top_down(a: &Line, b: &Line) -> std::cmp::Ordering {
    b.y1.total_cmp(&a.y1).then(a.x0.total_cmp(&b.x0))
}

/// Returns the page's lines in reading order.
///
/// Single-column pages read top to bottom. Two-column pages are cut into
/// horizontal bands at every full-width line (title, wide figure caption…);
/// inside each band the left column is read before the right one.
pub fn reading_order(page: &Page) -> Vec<Line> {
    let mut lines = merge_rows(page.lines.clone(), page.width);
    lines.sort_by(top_down);
    if !columns_in(&lines, page.width) {
        return lines;
    }
    let mut out = Vec::with_capacity(lines.len());
    let (mut left, mut right): (Vec<Line>, Vec<Line>) = (Vec::new(), Vec::new());
    let flush = |out: &mut Vec<Line>, left: &mut Vec<Line>, right: &mut Vec<Line>| {
        out.append(left);
        out.append(right);
    };
    for line in lines {
        match side_of(&line, page.width) {
            Side::Left => left.push(line),
            Side::Right => right.push(line),
            Side::Full => {
                flush(&mut out, &mut left, &mut right);
                out.push(line);
            }
        }
    }
    flush(&mut out, &mut left, &mut right);
    out
}

/// The most common font size, weighted by characters (rounded to 0.5pt).
pub fn body_font_size(lines: &[Line]) -> f32 {
    let mut weights: HashMap<i32, usize> = HashMap::new();
    for line in lines {
        let key = (line.font_size * 2.0).round() as i32;
        *weights.entry(key).or_default() += line.text.chars().count();
    }
    weights
        .into_iter()
        .max_by_key(|&(size, weight)| (weight, -size))
        .map(|(key, _)| key as f32 / 2.0)
        .unwrap_or(10.0)
}

static NUMBERED_HEADING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:\d+(?:\.\d+)*\.?|[IVX]+\.|[A-H]\.?)\s+\p{Lu}").unwrap());
static NUMBERING_PREFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:\d+(?:\.\d+)*\.?|[IVX]+\.|[A-H]\.)\s*").unwrap());
static CAPTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:Figure|Fig\.|FIGURE|FIG\.|Table|TABLE|Supplementary (?:Figure|Table))\s*S?\d+[a-z]?\s*[.:|—–-]")
        .unwrap()
});
static KNOWN_SECTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(?:\d+(?:\.\d+)*\.?\s+|[IVX]+\.\s+)?(abstract|introduction|background|related work|methods?|materials and methods|methodology|results|discussion|conclusions?|references|bibliography|acknowledge?ments?|appendix|summary)\b",
    )
    .unwrap()
});

fn word_count(text: &str) -> usize {
    text.split_whitespace().count()
}

/// Whether a single line, on its own, looks like a section heading.
pub fn is_heading_line(line: &Line, body_size: f32) -> bool {
    let text = line.text.trim();
    let words = word_count(text);
    if words == 0 || words > 14 || text.ends_with(',') {
        return false;
    }
    if CAPTION.is_match(text) {
        return false;
    }
    // Mostly letters, starting with a capital: rules out table numbers and
    // lowercase table-header cells.
    let body_text = NUMBERING_PREFIX.replace(text, "");
    let letters = body_text.chars().filter(|c| c.is_alphabetic()).count();
    let visible = body_text
        .chars()
        .filter(|c| !c.is_whitespace())
        .count()
        .max(1);
    if letters < 3 || letters * 2 < visible {
        return false;
    }
    if body_text
        .chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(char::is_lowercase)
    {
        return false;
    }
    // Run-in heading followed by text ("Plain Network. Our baselines…").
    if body_text.trim_end_matches('.').contains(". ") {
        return false;
    }
    let larger = line.font_size >= body_size * 1.12;
    let known = KNOWN_SECTION.is_match(text) && words <= 6;
    let numbered = NUMBERED_HEADING.is_match(text) && words <= 10 && !text.ends_with('.');
    let ends_like_sentence = text.ends_with('.') && words > 6;
    (larger || known || (numbered && (line.bold || larger)) || (line.bold && words <= 8))
        && !ends_like_sentence
}

/// Joins two consecutive lines, removing end-of-line hyphenation.
pub fn join_lines(a: &str, b: &str) -> String {
    let a = a.trim_end();
    let b = b.trim_start();
    if a.is_empty() {
        return b.to_string();
    }
    if let Some(stem) = a.strip_suffix('-') {
        let before_is_letter = stem.chars().last().is_some_and(char::is_alphabetic);
        let next_is_lower = b.chars().next().is_some_and(char::is_lowercase);
        if before_is_letter && next_is_lower {
            return format!("{stem}{b}");
        }
    }
    if let Some(stem) = a.strip_suffix('\u{00AD}') {
        return format!("{stem}{b}");
    }
    if b.starts_with([',', ';', ':', '.', ')']) {
        return format!("{a}{b}");
    }
    // A URL wrapped onto the next line.
    let last_word = a.rsplit(' ').next().unwrap_or("");
    if (last_word.contains("://") || last_word.starts_with("www."))
        && last_word.ends_with(['/', '-', '.', '_', '=', '?', '&'])
    {
        return format!("{a}{b}");
    }
    format!("{a} {b}")
}

const MATH_SYMBOLS: &[char] = &[
    '=', '+', '−', '×', '÷', '∑', '∏', '∫', '√', '≤', '≥', '≈', '≠', '∈', '∀', '∃', '∂', '∇', '∞',
    '^', '_', '|', '⊂', '⊆', '∪', '∩', 'λ', 'θ', 'σ', 'μ', 'α', 'β', 'γ', 'δ', 'ε', 'π', 'φ', 'ω',
    '·', '→', '←', '⇒', '{', '}',
];

/// True for display equations and table bodies: few real words, mostly
/// numbers or symbols.
pub fn looks_like_equation_or_table(text: &str) -> bool {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.is_empty() {
        return false;
    }
    let real_words = tokens
        .iter()
        .filter(|t| {
            let letters = t.chars().filter(|c| c.is_alphabetic()).count();
            letters >= 3 && letters * 10 >= t.chars().count() * 8
        })
        .count();
    let ratio = real_words as f32 / tokens.len() as f32;
    let has_math = text.chars().any(|c| MATH_SYMBOLS.contains(&c));
    let numeric = tokens
        .iter()
        .filter(|t| t.chars().any(|c| c.is_ascii_digit()))
        .count() as f32
        / tokens.len() as f32;
    (has_math && ratio < 0.4) || (numeric > 0.5 && ratio < 0.3 && tokens.len() >= 3)
}

struct Builder {
    block: Block,
    last: Line,
}

/// Groups lines that are already in reading order into blocks.
///
/// A new block starts at a heading, a font-size change, a vertical gap larger
/// than normal line spacing, or a page/column change. Afterwards, paragraphs
/// split mid-sentence across a column or page break are merged back.
pub fn group_blocks(lines: &[Line]) -> Vec<Block> {
    let body = body_font_size(lines);
    let mut blocks: Vec<Block> = Vec::new();
    let mut current: Option<Builder> = None;

    for line in lines {
        let text = line.text.trim();
        if text.is_empty() {
            continue;
        }
        let heading = is_heading_line(line, body);
        let continues = current.as_ref().is_some_and(|b| {
            let prev = &b.last;
            let same_page = prev.page == line.page;
            let size_close = (prev.font_size - line.font_size).abs() < 0.6;
            let gap = prev.y0 - line.y1;
            let normal_gap = gap > -0.5 * line.font_size && gap < 0.8 * line.font_size;
            // A numbered heading starts its own heading, even right after
            // another one ("3. Method" then "3.1. Setup").
            let heading_run = b.block.kind == BlockKind::Heading
                && heading
                && size_close
                && !NUMBERED_HEADING.is_match(text);
            let paragraph_run = b.block.kind != BlockKind::Heading && !heading;
            // First-line indent after a finished sentence starts a new
            // paragraph (many templates add no extra space between them).
            let indented = line.x0 - prev.x0 > 0.8 * line.font_size
                && line.x0 - prev.x0 < 4.0 * line.font_size
                && ends_sentence(&prev.text);
            same_page && size_close && normal_gap && !indented && (heading_run || paragraph_run)
        });

        if continues {
            let b = current.as_mut().unwrap();
            b.block.text = join_lines(&b.block.text, text);
            b.last = line.clone();
        } else {
            if let Some(b) = current.take() {
                blocks.push(b.block);
            }
            let kind = if heading {
                BlockKind::Heading
            } else {
                BlockKind::Paragraph
            };
            current = Some(Builder {
                block: Block {
                    page: line.page,
                    kind,
                    text: text.to_string(),
                    font_size: line.font_size,
                    bold: line.bold,
                },
                last: line.clone(),
            });
        }
    }
    if let Some(b) = current {
        blocks.push(b.block);
    }

    for block in &mut blocks {
        if block.kind == BlockKind::Paragraph {
            if CAPTION.is_match(&block.text) {
                block.kind = BlockKind::Caption;
            } else if looks_like_equation_or_table(&block.text) {
                block.kind = BlockKind::Equation;
            }
        }
    }
    // Footnotes and text inside figures are set smaller than the body.
    blocks.retain(|b| !(b.kind == BlockKind::Paragraph && b.font_size < 0.85 * body));
    blocks.retain(|b| !is_fragment(b));
    let mut blocks = merge_split_paragraphs(blocks);
    // Short leftovers that never joined a sentence: table cells, labels.
    blocks.retain(|b| {
        !(b.kind == BlockKind::Paragraph && word_count(&b.text) <= 3 && !ends_sentence(&b.text))
    });
    blocks
}

/// Bits of figures and tables: one or two words, or a few tokens that are
/// mostly not ordinary lowercase words ("34 layers", "VGG-19", "(1)").
fn is_fragment(block: &Block) -> bool {
    if block.kind != BlockKind::Paragraph || ends_sentence(&block.text) {
        return false;
    }
    let tokens: Vec<&str> = block.text.split_whitespace().collect();
    if tokens.len() <= 2 {
        return true;
    }
    let wordy = tokens
        .iter()
        .filter(|t| {
            t.chars().all(|c| c.is_lowercase() || c == ',' || c == '-')
                && t.chars().any(char::is_alphabetic)
        })
        .count();
    tokens.len() <= 5 && wordy * 2 < tokens.len()
}

fn ends_sentence(text: &str) -> bool {
    let t = text.trim_end_matches(['"', '\'', ')', '”', '’']);
    t.ends_with(['.', '!', '?', ':'])
}

/// Merges a paragraph into the previous paragraph when the previous one stops
/// mid-sentence (column/page break) and the font matches. Captions and
/// equations that sit between the two halves stay where they are, after the
/// merged paragraph.
fn merge_split_paragraphs(blocks: Vec<Block>) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::with_capacity(blocks.len());
    for block in blocks {
        if block.kind == BlockKind::Paragraph {
            let starts_lower = block
                .text
                .chars()
                .next()
                .is_some_and(|c| c.is_lowercase() || matches!(c, ',' | ';' | ':' | ')'));
            // Last text block, looking back past captions and equations.
            let last_text = out
                .iter()
                .rposition(|b| matches!(b.kind, BlockKind::Paragraph | BlockKind::Heading));
            if let Some(j) = last_text {
                let interrupted = j + 1 < out.len();
                let prev = &mut out[j];
                // Ending on a lowercase word ("…error on the") means the
                // sentence carries on, even if the next block starts with a
                // capital ("ImageNet test set…").
                let mid_sentence = prev.text.split_whitespace().last().is_some_and(|w| {
                    w.chars().all(|c| c.is_lowercase() || c == '-')
                        && w.chars().any(char::is_alphabetic)
                });
                if prev.kind == BlockKind::Paragraph
                    && !ends_sentence(&prev.text)
                    && (prev.font_size - block.font_size).abs() < 0.6
                    && (starts_lower || interrupted || mid_sentence || prev.page != block.page)
                {
                    prev.text = join_lines(&prev.text, &block.text);
                    continue;
                }
            }
        }
        out.push(block);
    }
    out
}

/// Full layout pipeline for a document: running heads removed, each page in
/// reading order, then grouped into blocks.
pub fn layout_document(mut pages: Vec<Page>) -> Vec<Block> {
    remove_contents_pages(&mut pages);
    remove_running_heads(&mut pages);
    let ordered: Vec<Line> = pages.iter().flat_map(reading_order).collect();
    group_blocks(&ordered)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn line(page: usize, x0: f32, x1: f32, top: f32, text: &str, size: f32) -> Line {
        Line {
            page,
            x0,
            x1,
            y0: top - size,
            y1: top,
            text: text.into(),
            font_size: size,
            bold: false,
        }
    }

    fn page(index: usize, lines: Vec<Line>) -> Page {
        Page {
            index,
            width: 600.0,
            height: 800.0,
            lines,
        }
    }

    #[test]
    fn two_column_reads_left_column_first() {
        let mut lines = vec![line(0, 50.0, 550.0, 760.0, "A Wide Title", 16.0)];
        for i in 0..5 {
            let top = 700.0 - i as f32 * 12.0;
            lines.push(line(0, 320.0, 550.0, top, &format!("R{i}"), 10.0));
            lines.push(line(0, 50.0, 280.0, top, &format!("L{i}"), 10.0));
        }
        let p = page(0, lines);
        assert!(is_two_column(&p));
        let order: Vec<String> = reading_order(&p).into_iter().map(|l| l.text).collect();
        assert_eq!(
            order,
            [
                "A Wide Title",
                "L0",
                "L1",
                "L2",
                "L3",
                "L4",
                "R0",
                "R1",
                "R2",
                "R3",
                "R4"
            ]
        );
    }

    #[test]
    fn full_width_line_splits_bands() {
        let mut lines = Vec::new();
        for i in 0..3 {
            let top = 700.0 - i as f32 * 12.0;
            lines.push(line(0, 50.0, 280.0, top, &format!("A{i}"), 10.0));
            lines.push(line(0, 320.0, 550.0, top, &format!("B{i}"), 10.0));
        }
        lines.push(line(0, 50.0, 550.0, 600.0, "Figure 1: wide caption", 9.0));
        for i in 0..3 {
            let top = 560.0 - i as f32 * 12.0;
            lines.push(line(0, 50.0, 280.0, top, &format!("C{i}"), 10.0));
            lines.push(line(0, 320.0, 550.0, top, &format!("D{i}"), 10.0));
        }
        let order: Vec<String> = reading_order(&page(0, lines))
            .into_iter()
            .map(|l| l.text)
            .collect();
        assert_eq!(
            order,
            [
                "A0",
                "A1",
                "A2",
                "B0",
                "B1",
                "B2",
                "Figure 1: wide caption",
                "C0",
                "C1",
                "C2",
                "D0",
                "D1",
                "D2"
            ]
        );
    }

    #[test]
    fn joins_out_of_order_pieces_of_one_line_but_not_across_the_gutter() {
        let lines = vec![
            line(0, 140.0, 280.0, 500.0, ", where we also won the 1st", 10.0),
            line(0, 50.0, 138.0, 500.5, "& COCO 2015 competitions", 10.0),
            line(0, 320.0, 550.0, 500.0, "right column text", 10.0),
        ];
        let merged = merge_rows(lines, 600.0);
        let texts: Vec<&str> = merged.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "& COCO 2015 competitions, where we also won the 1st",
                "right column text"
            ]
        );
    }

    #[test]
    fn single_column_reads_top_down() {
        let lines = vec![
            line(0, 50.0, 550.0, 600.0, "second", 10.0),
            line(0, 50.0, 550.0, 700.0, "first", 10.0),
        ];
        let p = page(0, lines);
        assert!(!is_two_column(&p));
        let order: Vec<String> = reading_order(&p).into_iter().map(|l| l.text).collect();
        assert_eq!(order, ["first", "second"]);
    }

    #[test]
    fn drops_contents_pages_but_not_numeric_tables() {
        let mut lines = vec![line(0, 72.0, 300.0, 700.0, "Contents", 20.0)];
        lines.push(line(0, 72.0, 200.0, 670.0, "1 Introduction", 11.0));
        lines.push(line(0, 500.0, 510.0, 670.0, "1", 11.0));
        for i in 0..6 {
            lines.push(line(
                0,
                72.0,
                520.0,
                650.0 - 15.0 * i as f32,
                &format!("2.{i} Some section . . . . . . . . . . {}", i + 3),
                11.0,
            ));
        }
        let contents = page(0, lines);
        assert!(is_contents_page(&contents));

        let table: Vec<Line> = (0..12)
            .map(|i| {
                line(
                    1,
                    300.0,
                    320.0,
                    700.0 - 14.0 * i as f32,
                    &format!("{}", 90 + i),
                    10.0,
                )
            })
            .collect();
        assert!(!is_contents_page(&page(1, table)));

        let mut pages = vec![contents];
        remove_contents_pages(&mut pages);
        assert!(pages[0].lines.is_empty());
    }

    #[test]
    fn removes_running_heads_that_repeat_a_chapter_heading() {
        // A4 page: 842 pt tall; the top 8% band starts at y ≈ 775.
        let body = |p: usize, top: f32, t: &str| line(p, 72.0, 520.0, top, t, 11.0);
        let mut first = vec![line(0, 72.0, 300.0, 700.0, "2 Background", 20.0)];
        let mut second = vec![body(1, 800.0, "2 Background")];
        for i in 0..20 {
            first.push(body(
                0,
                650.0 - 14.0 * i as f32,
                "Body text of the chapter goes on here.",
            ));
            second.push(body(
                1,
                700.0 - 14.0 * i as f32,
                "More body text of the chapter here.",
            ));
        }
        // An ordinary margin line that only appears once stays.
        second.push(body(1, 30.0, "Draft for review only"));
        let mut pages = vec![page(0, first), page(1, second)];
        remove_running_heads(&mut pages);
        assert_eq!(
            pages[0].lines[0].text, "2 Background",
            "the real heading stays"
        );
        assert!(pages[1].lines.iter().all(|l| l.text != "2 Background"));
        assert!(
            pages[1]
                .lines
                .iter()
                .any(|l| l.text == "Draft for review only")
        );
    }

    #[test]
    fn removes_page_numbers_running_heads_and_arxiv_stamp() {
        let mut pages = Vec::new();
        for i in 0..4 {
            pages.push(page(
                i,
                vec![
                    line(
                        i,
                        50.0,
                        550.0,
                        790.0,
                        &format!("Journal of Things, Vol. {} 2024", 10 + i),
                        8.0,
                    ),
                    line(i, 50.0, 550.0, 500.0, "Body text stays.", 10.0),
                    line(i, 290.0, 310.0, 30.0, &format!("{}", i + 1), 8.0),
                    line(
                        i,
                        10.0,
                        30.0,
                        400.0,
                        "arXiv:2101.00001v2 [cs.CL] 3 Jan 2021",
                        8.0,
                    ),
                ],
            ));
        }
        remove_running_heads(&mut pages);
        for p in &pages {
            let texts: Vec<&str> = p.lines.iter().map(|l| l.text.as_str()).collect();
            assert_eq!(texts, ["Body text stays."]);
        }
    }

    #[test]
    fn keeps_margin_text_that_does_not_repeat() {
        let mut pages = vec![
            page(
                0,
                vec![line(
                    0,
                    50.0,
                    550.0,
                    790.0,
                    "A unique title in the margin",
                    14.0,
                )],
            ),
            page(1, vec![line(1, 50.0, 550.0, 500.0, "body", 10.0)]),
            page(2, vec![line(2, 50.0, 550.0, 500.0, "body", 10.0)]),
        ];
        remove_running_heads(&mut pages);
        assert_eq!(pages[0].lines.len(), 1);
    }

    #[test]
    fn dehyphenates_only_real_line_break_hyphens() {
        assert_eq!(join_lines("an exam-", "ple of"), "an example of");
        assert_eq!(join_lines("state-of-the-", "Art"), "state-of-the- Art");
        assert_eq!(join_lines("word", "next"), "word next");
        assert_eq!(join_lines("soft\u{00AD}", "hyphen"), "softhyphen");
        assert_eq!(
            join_lines("see http://host.org/board/", "page.php?id=1 now"),
            "see http://host.org/board/page.php?id=1 now"
        );
    }

    #[test]
    fn detects_headings() {
        let body = 10.0;
        let h = |t: &str, size: f32, bold: bool| Line {
            bold,
            ..line(0, 50.0, 300.0, 500.0, t, size)
        };
        assert!(is_heading_line(&h("1 Introduction", 10.0, false), body));
        assert!(is_heading_line(&h("1. Introduction", 12.0, true), body));
        assert!(is_heading_line(
            &h("A. Object Detection Baselines", 12.0, true),
            body
        ));
        assert!(is_heading_line(&h("2.1 Data Collection", 10.0, true), body));
        assert!(is_heading_line(&h("Methods", 12.0, false), body));
        assert!(is_heading_line(&h("RESULTS", 10.0, false), body));
        assert!(!is_heading_line(
            &h(
                "We collected data from 20 sites across the region.",
                10.0,
                false
            ),
            body
        ));
        assert!(!is_heading_line(
            &h("Figure 2: Accuracy by model", 10.0, true),
            body
        ));
        assert!(!is_heading_line(&h("25.03", 10.0, true), body));
        assert!(!is_heading_line(&h("method", 10.0, true), body));
        assert!(!is_heading_line(
            &h(
                "Residual Representations. In image recognition, VLAD",
                10.0,
                true
            ),
            body
        ));
    }

    #[test]
    fn rejoins_sentence_across_columns_before_a_capitalised_word() {
        let lines = vec![
            line(
                0,
                50.0,
                280.0,
                120.0,
                "Our ensemble has 3.57 percent error on the",
                10.0,
            ),
            line(
                0,
                320.0,
                550.0,
                700.0,
                "ImageNet test set and won first place.",
                10.0,
            ),
        ];
        let texts: Vec<String> = group_blocks(&lines).into_iter().map(|b| b.text).collect();
        assert_eq!(
            texts,
            ["Our ensemble has 3.57 percent error on the ImageNet test set and won first place."]
        );
    }

    #[test]
    fn indented_first_line_starts_a_new_paragraph() {
        let lines = vec![
            line(
                0,
                60.0,
                280.0,
                700.0,
                "Deep networks have led to many",
                10.0,
            ),
            line(0, 50.0, 280.0, 688.0, "breakthroughs in vision.", 10.0),
            line(0, 60.0, 280.0, 676.0, "Driven by the significance of", 10.0),
            line(0, 50.0, 280.0, 664.0, "depth, a question arises.", 10.0),
        ];
        let texts: Vec<String> = group_blocks(&lines).into_iter().map(|b| b.text).collect();
        assert_eq!(
            texts,
            [
                "Deep networks have led to many breakthroughs in vision.",
                "Driven by the significance of depth, a question arises."
            ]
        );
    }

    #[test]
    fn rejoins_paragraph_after_an_earlier_caption() {
        let lines = vec![
            line(0, 50.0, 280.0, 300.0, "Deep networks were trained on", 10.0),
            line(0, 320.0, 550.0, 700.0, "Figure 1: Training error.", 9.0),
            line(0, 320.0, 550.0, 650.0, "many datasets and then", 10.0),
            line(1, 50.0, 280.0, 700.0, "F(x) + x", 9.2),
            line(1, 50.0, 280.0, 650.0, "Figure 2: A building block.", 9.0),
            line(1, 50.0, 280.0, 600.0, "evaluated on ImageNet.", 10.0),
        ];
        let blocks = group_blocks(&lines);
        assert_eq!(
            blocks[0].text,
            "Deep networks were trained on many datasets and then evaluated on ImageNet."
        );
        let kinds: Vec<BlockKind> = blocks.iter().map(|b| b.kind).collect();
        assert_eq!(
            kinds,
            [
                BlockKind::Paragraph,
                BlockKind::Caption,
                BlockKind::Equation,
                BlockKind::Caption
            ]
        );
    }

    #[test]
    fn drops_fragments_and_footnotes_and_rejoins_around_them() {
        let lines = vec![
            line(
                0,
                50.0,
                300.0,
                700.0,
                "We won first place in the 2015 competitions",
                10.0,
            ),
            line(0, 50.0, 300.0, 680.0, "34 layers", 10.0),
            line(0, 50.0, 300.0, 660.0, "VGG-19", 10.0),
            line(
                0,
                320.0,
                550.0,
                700.0,
                ", where we also won detection.",
                10.0,
            ),
            line(
                0,
                50.0,
                300.0,
                100.0,
                "1http://image-net.org/challenges/ and more footnote text here",
                8.0,
            ),
        ];
        let blocks = group_blocks(&lines);
        let texts: Vec<&str> = blocks.iter().map(|b| b.text.as_str()).collect();
        assert_eq!(
            texts,
            ["We won first place in the 2015 competitions, where we also won detection."]
        );
    }

    #[test]
    fn equation_and_table_detection() {
        assert!(looks_like_equation_or_table("L = ∑ y log p + λ ||w||² (3)"));
        assert!(looks_like_equation_or_table("0.91 0.88 0.93 0.87 0.90"));
        assert!(!looks_like_equation_or_table(
            "The loss is minimised with Adam at a rate of 0.001."
        ));
    }

    #[test]
    fn stacked_numbered_headings_stay_apart() {
        // Same size and weight, as in a scanned paper: "3. …" then "3.1. …".
        let bold = |top: f32, text: &str| Line {
            bold: true,
            ..line(0, 50.0, 300.0, top, text, 10.0)
        };
        let lines = vec![
            bold(700.0, "3. Deep Residual Learning"),
            bold(684.0, "3.1. Residual Learning"),
            line(0, 50.0, 300.0, 668.0, "Let us consider H(x) as an underlying mapping.", 10.0),
        ];
        let blocks = group_blocks(&lines);
        let found: Vec<(BlockKind, &str)> =
            blocks.iter().map(|b| (b.kind, b.text.as_str())).collect();
        assert_eq!(
            found,
            [
                (BlockKind::Heading, "3. Deep Residual Learning"),
                (BlockKind::Heading, "3.1. Residual Learning"),
                (BlockKind::Paragraph, "Let us consider H(x) as an underlying mapping."),
            ]
        );
    }

    #[test]
    fn groups_paragraphs_headings_and_captions() {
        let lines = vec![
            line(0, 50.0, 300.0, 700.0, "1 Introduction", 12.0),
            line(
                0,
                50.0,
                300.0,
                680.0,
                "Deep learning has changed many fields and con-",
                10.0,
            ),
            line(0, 50.0, 300.0, 668.0, "tinues to grow.", 10.0),
            line(
                0,
                50.0,
                300.0,
                640.0,
                "A second paragraph starts here.",
                10.0,
            ),
            line(0, 50.0, 300.0, 610.0, "Figure 1: The pipeline.", 9.0),
        ];
        let blocks = group_blocks(&lines);
        let kinds: Vec<BlockKind> = blocks.iter().map(|b| b.kind).collect();
        assert_eq!(
            kinds,
            [
                BlockKind::Heading,
                BlockKind::Paragraph,
                BlockKind::Paragraph,
                BlockKind::Caption
            ]
        );
        assert_eq!(
            blocks[1].text,
            "Deep learning has changed many fields and continues to grow."
        );
    }

    #[test]
    fn merges_paragraph_split_across_columns_and_moves_caption_after() {
        let lines = vec![
            line(0, 50.0, 280.0, 120.0, "The model was trained on the", 10.0),
            line(0, 320.0, 550.0, 700.0, "Figure 2: Training curves.", 9.0),
            line(0, 320.0, 550.0, 660.0, "full dataset for ten epochs.", 10.0),
        ];
        let blocks = group_blocks(&lines);
        assert_eq!(blocks.len(), 2);
        assert_eq!(
            blocks[0].text,
            "The model was trained on the full dataset for ten epochs."
        );
        assert_eq!(blocks[1].kind, BlockKind::Caption);
    }
}
