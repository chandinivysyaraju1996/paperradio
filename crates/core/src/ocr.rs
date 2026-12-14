//! Text recognition (OCR) for scanned papers.
//!
//! A scanned PDF's pages are pictures with no text to extract. When most of
//! a document's pages have no text, [`crate::pdf::PdfReader`] renders those
//! pages and hands them to a [`Recognizer`]. The recognised lines become
//! ordinary [`Line`]s, so reading order, sections and cleanup work as for
//! any other paper. Font sizes are estimated from line heights, which
//! jitter, so sizes near the page's body size are snapped to it. Short lines
//! printed darker than the page's body text count as bold, which is how
//! numbered headings are found. Sideways text (margin stamps, axis labels)
//! and lines the recogniser is unsure of are dropped.
//!
//! On macOS the recogniser is Apple's Vision framework (feature `ocr`):
//! built into the system, offline, nothing to download. Other platforms
//! have none yet, and scanned pages stay empty there.

use anyhow::Result;

use crate::layout::{Line, Page};

/// A rendered page.
pub struct Bitmap {
    pub width: usize,
    pub height: usize,
    /// RGBA pixels, top row first, no row padding.
    pub rgba: Vec<u8>,
}

/// One recognised line. Coordinates are fractions of the page with the
/// origin at the bottom-left, like PDF coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLine {
    pub text: String,
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    /// 0–1, as the recogniser reports it.
    pub confidence: f32,
}

pub trait Recognizer: Send + Sync {
    fn recognize(&self, image: &Bitmap) -> Result<Vec<TextLine>>;
}

/// The system's text recogniser, if this build has one.
pub fn system_recognizer() -> Option<Box<dyn Recognizer>> {
    #[cfg(all(target_os = "macos", feature = "ocr"))]
    {
        Some(Box::new(vision::Vision))
    }
    #[cfg(not(all(target_os = "macos", feature = "ocr")))]
    {
        None
    }
}

/// Pages are rendered at this many pixels per PDF point (216 dpi): body
/// text comes out about 20 pixels tall.
pub const RENDER_SCALE: f32 = 3.0;

/// Visible characters a page needs to count as having text. Scans often
/// carry a stray page number or stamp.
const MIN_CHARS: usize = 40;

/// A recognised line's box is a little taller than the font size; this
/// brings it back to roughly the size PDFium reports.
const BOX_TO_FONT: f32 = 0.95;

/// Line sizes within this range of the page's body size are the body size;
/// box heights vary that much between lines of the same text.
const BODY_RANGE: (f32, f32) = (0.75, 1.4);

/// Lines at least this long set the page's body size and darkness.
const BODY_LINE_CHARS: usize = 25;

/// Vision reports 0.3 for lines it mostly guessed (garbled text, or text
/// across a figure); 0.5 and 1.0 are usable.
const MIN_CONFIDENCE: f32 = 0.4;

/// A short line this much darker than the page's body text is bold. On a
/// scanned ResNet, bold headings measured 1.27–1.54× and 90% of body lines
/// under 1.12×.
const BOLD_DARKNESS: f32 = 1.25;

/// Only lines up to this many words can be bold: bold matters for headings,
/// and long dark lines are just dense text.
const BOLD_MAX_WORDS: usize = 10;

/// Capitals and digits carry more ink than lowercase, so labels like "RPN"
/// or "VGG-16" look dark; a bold line needs at least this share of
/// lowercase letters.
const BOLD_MIN_LOWERCASE: f32 = 0.5;

fn has_text(page: &Page) -> bool {
    let chars: usize = page
        .lines
        .iter()
        .map(|l| l.text.chars().filter(|c| !c.is_whitespace()).count())
        .sum();
    chars >= MIN_CHARS
}

/// The pages to recognise: those without text, but only when they're at
/// least half of the document (a scan). A born-digital paper's full-page
/// figure is left alone, so its pixels don't turn into stray words.
pub fn pages_to_recognize(pages: &[Page]) -> Vec<usize> {
    let empty: Vec<usize> = pages
        .iter()
        .filter(|p| !has_text(p))
        .map(|p| p.index)
        .collect();
    if empty.len() * 2 >= pages.len() {
        empty
    } else {
        vec![]
    }
}

/// Turns recognised lines into page lines in PDF points.
pub fn to_lines(page: usize, width: f32, height: f32, found: Vec<TextLine>) -> Vec<Line> {
    let mut lines: Vec<Line> = found
        .into_iter()
        .filter_map(|t| {
            let text = t.text.split_whitespace().collect::<Vec<_>>().join(" ");
            let (x0, x1, y0, y1) = (t.x0 * width, t.x1 * width, t.y0 * height, t.y1 * height);
            // Empty, unsure, or running up the page rather than across it.
            if text.is_empty() || t.confidence < MIN_CONFIDENCE || y1 - y0 > x1 - x0 {
                return None;
            }
            Some(Line {
                page,
                x0,
                x1,
                y0,
                y1,
                text,
                font_size: ((y1 - y0) * BOX_TO_FONT).max(1.0),
                bold: false,
            })
        })
        .collect();
    let body = median(
        lines
            .iter()
            .filter(|l| l.text.chars().count() >= BODY_LINE_CHARS)
            .map(|l| l.font_size),
    );
    if let Some(body) = body {
        for l in &mut lines {
            let ratio = l.font_size / body;
            if ratio >= BODY_RANGE.0 && ratio <= BODY_RANGE.1 {
                l.font_size = body;
            }
        }
    }
    lines
}

/// Marks short lines printed noticeably darker than the page's body text
/// as bold. Text smaller than the body (figure labels, table cells) and
/// mostly-capital lines never are. `width` and `height` are the page's size
/// in points.
pub fn mark_bold(lines: &mut [Line], image: &Bitmap, width: f32, height: f32) {
    let ink: Vec<f32> = lines
        .iter()
        .map(|l| darkness(image, width, height, l))
        .collect();
    let body: Vec<(f32, f32)> = lines
        .iter()
        .zip(&ink)
        .filter(|(l, _)| l.text.chars().count() >= BODY_LINE_CHARS)
        .map(|(l, &d)| (d, l.font_size))
        .collect();
    let (Some(body_ink), Some(body_size)) = (
        median(body.iter().map(|b| b.0)),
        median(body.iter().map(|b| b.1)),
    ) else {
        return;
    };
    for (line, d) in lines.iter_mut().zip(ink) {
        let letters = line.text.chars().filter(|c| c.is_alphabetic()).count();
        let lower = line.text.chars().filter(|c| c.is_lowercase()).count();
        line.bold = d >= BOLD_DARKNESS * body_ink
            && line.font_size >= body_size
            && line.text.split_whitespace().count() <= BOLD_MAX_WORDS
            && lower as f32 >= BOLD_MIN_LOWERCASE * letters as f32;
    }
}

fn median(values: impl Iterator<Item = f32>) -> Option<f32> {
    let mut v: Vec<f32> = values.collect();
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied()
}

/// Mean darkness (0 white – 1 black) of a line's box on the rendered page.
fn darkness(image: &Bitmap, width: f32, height: f32, line: &Line) -> f32 {
    let sx = image.width as f32 / width;
    let sy = image.height as f32 / height;
    let clamp = |v: f32, max: usize| (v.max(0.0) as usize).min(max);
    let (x0, x1) = (
        clamp(line.x0 * sx, image.width),
        clamp(line.x1 * sx, image.width),
    );
    let (r0, r1) = (
        clamp((height - line.y1) * sy, image.height),
        clamp((height - line.y0) * sy, image.height),
    );
    let mut sum = 0u64;
    for r in r0..r1 {
        let row = &image.rgba[r * image.width * 4..(r + 1) * image.width * 4];
        for px in row[x0 * 4..x1 * 4].as_chunks::<4>().0 {
            sum += 255 - px[1] as u64;
        }
    }
    let area = ((x1 - x0) * (r1 - r0)).max(1) as f32;
    sum as f32 / area / 255.0
}

/// Encodes a bitmap as an uncompressed 24-bit BMP, which every image
/// decoder reads and which costs nothing to write.
pub fn bmp(image: &Bitmap) -> Vec<u8> {
    let row = (image.width * 3).div_ceil(4) * 4;
    let pixels = row * image.height;
    let mut out = Vec::with_capacity(54 + pixels);
    let u32le = |out: &mut Vec<u8>, v: usize| out.extend_from_slice(&(v as u32).to_le_bytes());
    out.extend_from_slice(b"BM");
    u32le(&mut out, 54 + pixels);
    u32le(&mut out, 0);
    u32le(&mut out, 54);
    u32le(&mut out, 40); // BITMAPINFOHEADER
    u32le(&mut out, image.width);
    u32le(&mut out, image.height); // positive: bottom row first
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    u32le(&mut out, 0); // no compression
    u32le(&mut out, pixels);
    u32le(&mut out, 2835); // 72 dpi
    u32le(&mut out, 2835);
    u32le(&mut out, 0);
    u32le(&mut out, 0);
    for y in (0..image.height).rev() {
        let start = y * image.width * 4;
        for px in image.rgba[start..start + image.width * 4]
            .as_chunks::<4>()
            .0
        {
            out.extend_from_slice(&[px[2], px[1], px[0]]);
        }
        out.resize(out.len() + row - image.width * 3, 0);
    }
    out
}

#[cfg(all(target_os = "macos", feature = "ocr"))]
mod vision {
    use super::{Bitmap, Recognizer, TextLine, bmp};
    use anyhow::{Result, anyhow};
    use objc2::AnyThread;
    use objc2::rc::autoreleasepool;
    use objc2_foundation::{NSArray, NSData, NSDictionary};
    use objc2_vision::{
        VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel,
    };

    /// Apple's Vision framework, accurate mode with language correction.
    pub struct Vision;

    impl Recognizer for Vision {
        fn recognize(&self, image: &Bitmap) -> Result<Vec<TextLine>> {
            let data = NSData::with_bytes(&bmp(image));
            autoreleasepool(|_| {
                let request = VNRecognizeTextRequest::new();
                request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
                request.setUsesLanguageCorrection(true);
                request.setAutomaticallyDetectsLanguage(true);
                let handler = VNImageRequestHandler::initWithData_options(
                    VNImageRequestHandler::alloc(),
                    &data,
                    &NSDictionary::new(),
                );
                let requests: [&VNRequest; 1] = [&request];
                handler
                    .performRequests_error(&NSArray::from_slice(&requests))
                    .map_err(|e| {
                        anyhow!("text recognition failed: {}", e.localizedDescription())
                    })?;
                let mut lines = vec![];
                for observation in request.results().unwrap_or_default().iter() {
                    let Some(best) = observation.topCandidates(1).firstObject() else {
                        continue;
                    };
                    // SAFETY: a plain struct getter on a finished observation.
                    let b = unsafe { observation.boundingBox() };
                    lines.push(TextLine {
                        text: best.string().to_string(),
                        confidence: best.confidence(),
                        x0: b.origin.x as f32,
                        y0: b.origin.y as f32,
                        x1: (b.origin.x + b.size.width) as f32,
                        y1: (b.origin.y + b.size.height) as f32,
                    });
                }
                Ok(lines)
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(index: usize, text: &str) -> Page {
        Page {
            index,
            width: 600.0,
            height: 800.0,
            lines: if text.is_empty() {
                vec![]
            } else {
                to_lines(
                    index,
                    600.0,
                    800.0,
                    vec![TextLine {
                        text: text.into(),
                        x0: 0.1,
                        y0: 0.5,
                        x1: 0.9,
                        y1: 0.52,
                        confidence: 1.0,
                    }],
                )
            },
        }
    }

    const BODY: &str =
        "Deep neural networks have led to a series of breakthroughs in image classification.";

    #[test]
    fn recognises_only_scans() {
        // Scanned: every page empty, or just a page number.
        let scan = [page(0, ""), page(1, "2"), page(2, "")];
        assert_eq!(pages_to_recognize(&scan), vec![0, 1, 2]);
        // Born-digital with one full-page figure: leave it alone.
        let digital = [page(0, BODY), page(1, ""), page(2, BODY)];
        assert!(pages_to_recognize(&digital).is_empty());
        // Half scanned (e.g. a scanned appendix): recognise the empty half.
        let mixed = [page(0, BODY), page(1, "")];
        assert_eq!(pages_to_recognize(&mixed), vec![1]);
        assert!(pages_to_recognize(&[]).is_empty());
    }

    #[test]
    fn recognised_lines_are_in_page_points() {
        let lines = to_lines(
            3,
            600.0,
            800.0,
            vec![
                TextLine {
                    text: "  1.  Introduction ".into(),
                    x0: 0.1,
                    y0: 0.5,
                    x1: 0.4,
                    y1: 0.525,
                    confidence: 1.0,
                },
                TextLine {
                    text: " ".into(),
                    x0: 0.0,
                    y0: 0.0,
                    x1: 0.1,
                    y1: 0.1,
                    confidence: 1.0,
                },
            ],
        );
        assert_eq!(lines.len(), 1);
        let l = &lines[0];
        assert_eq!(l.text, "1. Introduction");
        assert_eq!(l.page, 3);
        let close = |a: f32, b: f32| (a - b).abs() < 1e-3;
        assert!(close(l.x0, 60.0) && close(l.x1, 240.0), "{l:?}");
        assert!(close(l.y0, 400.0) && close(l.y1, 420.0), "{l:?}");
        assert!(close(l.font_size, 19.0), "{l:?}");
        assert!(!l.bold);
    }

    fn found(text: &str, y0: f32, height: f32) -> TextLine {
        TextLine {
            text: text.into(),
            x0: 0.1,
            y0,
            x1: 0.45,
            y1: y0 + height,
            confidence: 1.0,
        }
    }

    #[test]
    fn body_sizes_are_evened_out_and_sideways_text_dropped() {
        // Page 1000 points tall: a 0.01 box is 9.5 pt of text.
        let lines = to_lines(
            0,
            1000.0,
            1000.0,
            vec![
                found("Deep Residual Learning for Image Recognition", 0.9, 0.017),
                found("of networks that are substantially deeper than", 0.8, 0.010),
                found(
                    "previously. We explicitly reformulate the layers",
                    0.79,
                    0.0085,
                ),
                found(
                    "ing residual functions with reference to the layer",
                    0.78,
                    0.013,
                ),
                found(
                    "ization, COCO detection, and COCO segmentation.",
                    0.77,
                    0.011,
                ),
                found("footnote in small print", 0.1, 0.006),
                // The arXiv stamp up the margin: tall and narrow.
                TextLine {
                    text: "arXiv:1512.03385v1 [cs.CV]".into(),
                    x0: 0.02,
                    y0: 0.3,
                    x1: 0.04,
                    y1: 0.7,
                    confidence: 1.0,
                },
            ],
        );
        let sizes: Vec<(&str, f32)> = lines
            .iter()
            .map(|l| (&l.text[..8], (l.font_size * 10.0).round() / 10.0))
            .collect();
        assert_eq!(
            sizes,
            [
                ("Deep Res", 16.2),
                ("of netwo", 10.4),
                ("previous", 10.4),
                ("ing resi", 10.4),
                ("ization,", 10.4),
                ("footnote", 5.7),
            ]
        );
    }

    #[test]
    fn unsure_lines_are_dropped() {
        let mut garbled = found("presenter ested emine, are one if case", 0.5, 0.01);
        garbled.confidence = 0.3;
        let mut fair = found("networks are easier to optimize", 0.4, 0.01);
        fair.confidence = 0.5;
        let lines = to_lines(0, 100.0, 100.0, vec![garbled, fair]);
        let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["networks are easier to optimize"]);
    }

    #[test]
    fn darker_short_lines_are_bold() {
        // A 100×100 page at one pixel per point. Body lines are 20% ink,
        // the heading 30%, and a long dark line stays regular.
        let mut rgba = vec![255u8; 100 * 100 * 4];
        let mut shade = |top: usize, ink: f32| {
            for r in top..top + 10 {
                for x in 0..100 {
                    // Every fifth (or so) pixel black, to get the ink level.
                    if (x as f32 * ink).fract() + ink >= 1.0 {
                        rgba[(r * 100 + x) * 4..(r * 100 + x) * 4 + 3].fill(0);
                    }
                }
            }
        };
        shade(0, 0.3);
        shade(20, 0.2);
        shade(40, 0.2);
        shade(60, 0.2);
        shade(80, 0.3);
        let image = Bitmap {
            width: 100,
            height: 100,
            rgba,
        };
        let line = |top: f32, text: &str| Line {
            page: 0,
            x0: 0.0,
            x1: 100.0,
            y0: 100.0 - top - 10.0,
            y1: 100.0 - top,
            text: text.into(),
            font_size: 10.0,
            bold: false,
        };
        let mut lines = vec![
            line(0.0, "3.1. Residual Learning"),
            line(20.0, "Let us consider H(x) as an underlying mapping"),
            line(40.0, "to be fit by a few stacked layers, with x"),
            line(60.0, "denoting the inputs to the first of these layers."),
            line(
                80.0,
                "and the leading results on the challenging ImageNet dataset all exploit",
            ),
        ];
        mark_bold(&mut lines, &image, 100.0, 100.0);
        let bold: Vec<bool> = lines.iter().map(|l| l.bold).collect();
        assert_eq!(bold, [true, false, false, false, false]);

        // The same dark line as a capitals-only label, or in small print.
        lines[0].text = "VGG-16 RPN".into();
        mark_bold(&mut lines, &image, 100.0, 100.0);
        assert!(!lines[0].bold);
        lines[0].text = "Residual Learning".into();
        lines[0].font_size = 7.0;
        mark_bold(&mut lines, &image, 100.0, 100.0);
        assert!(!lines[0].bold);
    }

    #[test]
    fn bmp_rows_are_padded_and_bottom_up() {
        // 2×2: top row red, green; bottom row blue, white.
        let image = Bitmap {
            width: 2,
            height: 2,
            rgba: vec![
                255, 0, 0, 255, 0, 255, 0, 255, //
                0, 0, 255, 255, 255, 255, 255, 255,
            ],
        };
        let out = bmp(&image);
        assert_eq!(&out[..2], b"BM");
        assert_eq!(out.len(), 54 + 2 * 8);
        assert_eq!(u32::from_le_bytes(out[2..6].try_into().unwrap()), 70);
        // Bottom row first, as BGR: blue, white, then 2 bytes of padding.
        assert_eq!(&out[54..62], &[255, 0, 0, 255, 255, 255, 0, 0]);
        // Then the top row: red, green.
        assert_eq!(&out[62..70], &[0, 0, 255, 0, 255, 0, 0, 0]);
    }
}
