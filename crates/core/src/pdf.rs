//! PDF text extraction with PDFium: characters → positioned lines per page,
//! plus the document's bookmark titles. Scanned pages, which have no text,
//! are rendered and read with OCR (see [`crate::ocr`]).

use std::path::Path;

use anyhow::{Context, Result};
use pdfium_render::prelude::*;

use crate::layout::{Line, Page};
use crate::ocr::{self, Bitmap, Recognizer};

/// What we take out of a PDF before any layout analysis.
#[derive(Clone, Debug)]
pub struct Extracted {
    pub pages: Vec<Page>,
    /// Bookmark (outline) titles, depth-first.
    pub outline: Vec<String>,
    /// Pages (0-based) whose text was recognised from the page image.
    pub recognized: Vec<usize>,
}

pub struct PdfReader {
    pdfium: Pdfium,
    recognizer: Option<Box<dyn Recognizer>>,
}

/// File name of the PDFium library inside the installed asset.
pub fn library_dir(pdfium_root: &Path) -> std::path::PathBuf {
    if cfg!(target_os = "windows") {
        pdfium_root.join("bin")
    } else {
        pdfium_root.join("lib")
    }
}

impl PdfReader {
    /// Loads PDFium from the installed asset folder (see `models::pdfium_asset`).
    pub fn load(pdfium_root: &Path) -> Result<Self> {
        let lib = Pdfium::pdfium_platform_library_name_at_path(&library_dir(pdfium_root));
        let bindings = Pdfium::bind_to_library(&lib).with_context(|| {
            format!(
                "loading PDFium from {} — run `paperradio setup`",
                lib.display()
            )
        })?;
        Ok(Self {
            pdfium: Pdfium::new(bindings),
            recognizer: ocr::system_recognizer(),
        })
    }

    /// Replaces the text recogniser used for scanned pages (`None`: leave
    /// them empty).
    pub fn set_recognizer(&mut self, recognizer: Option<Box<dyn Recognizer>>) {
        self.recognizer = recognizer;
    }

    /// Whether scanned pages can be read.
    pub fn can_recognize(&self) -> bool {
        self.recognizer.is_some()
    }

    /// Renders one page (0-based) for text recognition.
    pub fn render_page(&self, path: &Path, index: usize) -> Result<Bitmap> {
        let document = self
            .pdfium
            .load_pdf_from_file(path, None)
            .with_context(|| format!("opening {}", path.display()))?;
        let page = document.pages().get(index as i32)?;
        render(&page)
    }

    /// Extracts every page's lines, reading scanned pages with OCR.
    pub fn extract(&self, path: &Path) -> Result<Extracted> {
        self.extract_with(path, &mut |_, _| {})
    }

    /// Like [`Self::extract`]; `on_recognize(done, total)` reports progress
    /// through the scanned pages, which take a moment each.
    pub fn extract_with(
        &self,
        path: &Path,
        on_recognize: &mut dyn FnMut(usize, usize),
    ) -> Result<Extracted> {
        let document = self
            .pdfium
            .load_pdf_from_file(path, None)
            .with_context(|| format!("opening {}", path.display()))?;

        let outline = document
            .bookmarks()
            .iter()
            .filter_map(|b| b.title())
            .collect();

        let mut pages = Vec::new();
        for (index, page) in document.pages().iter().enumerate() {
            let width = page.width().value;
            let height = page.height().value;
            let lines = match page.text() {
                Ok(text) => page_lines(index, &text),
                Err(_) => Vec::new(),
            };
            pages.push(Page {
                index,
                width,
                height,
                lines,
            });
        }

        let mut recognized = vec![];
        if let Some(recognizer) = &self.recognizer {
            let todo = ocr::pages_to_recognize(&pages);
            for (done, &index) in todo.iter().enumerate() {
                on_recognize(done, todo.len());
                let page = document.pages().get(index as i32)?;
                let image = render(&page)?;
                let found = recognizer
                    .recognize(&image)
                    .with_context(|| format!("reading the scanned page {}", index + 1))?;
                let p = &mut pages[index];
                p.lines = ocr::to_lines(index, p.width, p.height, found);
                ocr::mark_bold(&mut p.lines, &image, p.width, p.height);
                recognized.push(index);
            }
            if !todo.is_empty() {
                on_recognize(todo.len(), todo.len());
            }
        }
        Ok(Extracted {
            pages,
            outline,
            recognized,
        })
    }
}

/// Renders a page in grey at [`ocr::RENDER_SCALE`] pixels per point.
fn render(page: &PdfPage) -> Result<Bitmap> {
    let config = PdfRenderConfig::new()
        .scale_page_by_factor(ocr::RENDER_SCALE)
        .use_grayscale_rendering(true)
        .render_form_data(false);
    let bitmap = page.render_with_config(&config)?;
    let (width, height) = (bitmap.width() as usize, bitmap.height() as usize);
    let mut rgba = bitmap.as_rgba_bytes();
    // Grey bitmaps come back with one byte per pixel.
    if rgba.len() == width * height {
        rgba = rgba.iter().flat_map(|&g| [g, g, g, 255]).collect();
    }
    anyhow::ensure!(
        rgba.len() == width * height * 4,
        "unexpected bitmap size {} for {width}×{height}",
        rgba.len()
    );
    Ok(Bitmap {
        width,
        height,
        rgba,
    })
}

#[derive(Default)]
struct LineBuilder {
    text: String,
    x0: f32,
    x1: f32,
    y0: f32,
    y1: f32,
    baseline: f32,
    sizes: Vec<f32>,
    bold_chars: usize,
    chars: usize,
    pending_space: bool,
}

impl LineBuilder {
    fn finish(mut self, page: usize) -> Option<Line> {
        let text = self.text.trim().to_string();
        if text.is_empty() {
            return None;
        }
        self.sizes.sort_by(f32::total_cmp);
        let font_size = self
            .sizes
            .get(self.sizes.len() / 2)
            .copied()
            .unwrap_or(10.0);
        Some(Line {
            page,
            x0: self.x0,
            x1: self.x1,
            y0: self.y0,
            y1: self.y1,
            text,
            font_size,
            bold: self.bold_chars * 5 >= self.chars * 4,
        })
    }
}

fn is_bold(ch: &PdfPageTextChar) -> bool {
    matches!(
        ch.font_weight(),
        Some(
            PdfFontWeight::Weight600
                | PdfFontWeight::Weight700Bold
                | PdfFontWeight::Weight800
                | PdfFontWeight::Weight900
        )
    ) || {
        let name = ch.font_name().to_lowercase();
        name.contains("bold") || name.contains("black") || name.contains("heavy")
    }
}

/// Groups a page's characters into lines. A new line starts at a generated
/// line break, a baseline change, a jump backwards, or a gap wide enough to
/// be a column gutter.
fn page_lines(page: usize, text: &PdfPageText) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut current: Option<LineBuilder> = None;

    for ch in text.chars().iter() {
        let Some(mut c) = ch.unicode_char() else {
            continue;
        };
        // PDFium reports an end-of-line hyphen as U+0002.
        if c == '\u{2}' || c == '\u{AD}' {
            c = '-';
        }
        if c == '\r' || c == '\n' {
            if let Some(b) = current.take() {
                lines.extend(b.finish(page));
            }
            continue;
        }
        if c.is_control() {
            continue;
        }
        if c.is_whitespace() {
            if let Some(b) = current.as_mut() {
                b.pending_space = true;
            }
            continue;
        }
        // Skip rotated text (margin stamps, rotated table headers).
        if ch
            .angle_degrees()
            .map(|a| a.abs() > 1.0 && (a - 360.0).abs() > 1.0)
            .unwrap_or(false)
        {
            continue;
        }
        let Ok(rect) = ch.loose_bounds() else {
            continue;
        };
        let (left, right, bottom, top) = (
            rect.left().value,
            rect.right().value,
            rect.bottom().value,
            rect.top().value,
        );
        let mut size = ch.scaled_font_size().value;
        if size < 2.0 {
            size = (top - bottom).max(1.0);
        }
        let baseline = ch.origin_y().map(|y| y.value).unwrap_or(bottom);

        // Superscripts/subscripts (footnote marks, citation numbers, indices):
        // small and off the baseline. Skip them instead of breaking the line.
        let is_script = current.as_ref().is_some_and(|b| {
            let line_size = b.sizes.first().copied().unwrap_or(size);
            let shift = (baseline - b.baseline).abs();
            size < 0.8 * line_size
                && shift > 0.1 * line_size
                && shift < line_size
                && left >= b.x1 - 0.5 * line_size
        });
        if is_script {
            continue;
        }
        let starts_new = current.as_ref().is_some_and(|b| {
            let tolerance = 0.5 * size.max(b.sizes.last().copied().unwrap_or(size));
            (baseline - b.baseline).abs() > tolerance
                || left < b.x1 - 2.0 * size
                || left - b.x1 > 3.0 * size
        });
        if starts_new && let Some(b) = current.take() {
            lines.extend(b.finish(page));
        }

        let b = current.get_or_insert_with(|| LineBuilder {
            x0: left,
            x1: right,
            y0: bottom,
            y1: top,
            baseline,
            ..Default::default()
        });
        if !b.text.is_empty() && (b.pending_space || left - b.x1 > 0.5 * size) {
            b.text.push(' ');
        }
        b.pending_space = false;
        b.text.push(c);
        b.x0 = b.x0.min(left);
        b.x1 = b.x1.max(right);
        b.y0 = b.y0.min(bottom);
        b.y1 = b.y1.max(top);
        b.sizes.push(size);
        b.chars += 1;
        if is_bold(&ch) {
            b.bold_chars += 1;
        }
    }
    if let Some(b) = current {
        lines.extend(b.finish(page));
    }
    lines
}

/// Writes a simple PDF with the given text lines, for tests:
/// `(page, x, y, text, font_size, bold)`.
pub fn write_test_pdf(
    reader: &PdfReader,
    path: &Path,
    pages: usize,
    lines: &[(usize, f32, f32, &str, f32, bool)],
) -> Result<()> {
    let mut document = reader.pdfium.create_new_pdf()?;
    let regular = document.fonts_mut().times_roman();
    let bold = document.fonts_mut().times_bold();
    for page_index in 0..pages {
        let mut page = document
            .pages_mut()
            .create_page_at_end(PdfPagePaperSize::a4())?;
        for (p, x, y, text, size, is_bold) in lines.iter().filter(|l| l.0 == page_index) {
            let _ = p;
            let font = if *is_bold { bold } else { regular };
            page.objects_mut().create_text_object(
                PdfPoints::new(*x),
                PdfPoints::new(*y),
                *text,
                font,
                PdfPoints::new(*size),
            )?;
        }
    }
    document.save_to_file(path)?;
    Ok(())
}
