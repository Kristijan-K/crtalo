//! Optional local OCR for scanned pages (D23), run through `tesseract` in a sandboxed child.
//!
//! Words come back with pixel boxes from the TSV output; they are mapped through the image
//! placement (the render inverse) to display space. Words below the confidence threshold are
//! flagged `uncertain`. OCR text is never painted on the page as a second visible layer: the
//! caller uses it as a search transcript or as review data.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::display::{ExtractedImage, Encoded, RectPt, image_pixel_to_display};
use super::error::{Fault, Res};
use super::helper::{self, PrivateDir};

/// Default confidence below which a word is flagged (initial calibrated threshold from D23).
pub const DEFAULT_MIN_CONFIDENCE: f64 = 0.85;
const MAX_WORDS: usize = 50_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tesseract {
    pub program: PathBuf,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OcrOptions {
    /// Tesseract language list, for example `eng` or `eng+deu`.
    pub lang: String,
    pub min_confidence: f64,
}

impl Default for OcrOptions {
    fn default() -> Self {
        Self { lang: "eng".into(), min_confidence: DEFAULT_MIN_CONFIDENCE }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OcrWord {
    pub text: String,
    /// Box in pixels of the image that was recognized (top-left origin).
    pub bbox_px: [f64; 4],
    /// Box in display points after mapping through the image placement.
    pub bbox: RectPt,
    /// Confidence in 0..=1.
    pub confidence: f64,
    pub uncertain: bool,
}

/// Probes `tesseract` (explicit absolute path, or a trusted-directory match).
pub fn probe(explicit: Option<&Path>) -> Option<Tesseract> {
    let program = match explicit {
        Some(p) => helper::validate_program(p).ok()?,
        None => helper::locate("tesseract")?,
    };
    let out = helper::run(&program, &["--version"], Path::new("/"), &[], Duration::from_secs(20), 4096).ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    let version = text.lines().find(|l| l.starts_with("tesseract"))?.trim().to_string();
    Some(Tesseract { program, version })
}

/// Language codes are restricted to letters, digits, `_` and `+` (no option injection).
pub fn valid_lang(lang: &str) -> bool {
    !lang.is_empty() && lang.len() <= 64 && lang.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'+')
}

/// Recognizes words in one extracted image.
pub fn recognize(t: &Tesseract, img: &ExtractedImage, opts: &OcrOptions, base: &Path) -> Res<Vec<OcrWord>> {
    if !valid_lang(&opts.lang) {
        return Err(Fault::Unsupported("OCR language code"));
    }
    let (name, bytes) = match &img.data {
        Encoded::Png(b) => ("page.png", b.as_slice()),
        Encoded::Jpeg(b) => ("page.jpg", b.as_slice()),
    };
    let dir = PrivateDir::create(base)?;
    dir.write(name, bytes)?;
    let mut env: Vec<(&str, String)> = vec![("OMP_THREAD_LIMIT", "1".to_string())];
    if let Ok(prefix) = std::env::var("TESSDATA_PREFIX") {
        if Path::new(&prefix).is_absolute() {
            env.push(("TESSDATA_PREFIX", prefix));
        }
    }
    let args = [name, "stdout", "-l", opts.lang.as_str(), "tsv"];
    let out = helper::run(&t.program, &args, dir.path(), &env, Duration::from_secs(120), 16 << 20)?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(parse_tsv(&text, img, opts.min_confidence))
}

/// Parses tesseract TSV (`level` … `text`). Only word rows (level 5) with a confidence count.
pub fn parse_tsv(text: &str, img: &ExtractedImage, min_conf: f64) -> Vec<OcrWord> {
    let mut words = Vec::new();
    for line in text.lines().skip(1) {
        if words.len() >= MAX_WORDS {
            break;
        }
        let cols: Vec<&str> = line.splitn(12, '\t').collect();
        if cols.len() < 12 || cols[0] != "5" {
            continue;
        }
        let word = cols[11].trim();
        let Ok(conf) = cols[10].parse::<f64>() else { continue };
        if word.is_empty() || conf < 0.0 {
            continue;
        }
        let nums: Option<Vec<f64>> = cols[6..10].iter().map(|c| c.parse::<f64>().ok()).collect();
        let Some(n) = nums else { continue };
        let (l, t, w, h) = (n[0], n[1], n[2], n[3]);
        if !(l.is_finite() && t.is_finite() && w >= 0.0 && h >= 0.0) {
            continue;
        }
        let corners = [(l, t), (l + w, t), (l + w, t + h), (l, t + h)]
            .map(|(x, y)| image_pixel_to_display(img, x, y));
        let xs: Vec<f64> = corners.iter().map(|c| c[0]).collect();
        let ys: Vec<f64> = corners.iter().map(|c| c[1]).collect();
        let bbox = [
            xs.iter().copied().fold(f64::INFINITY, f64::min),
            ys.iter().copied().fold(f64::INFINITY, f64::min),
            xs.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            ys.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        ];
        let confidence = (conf / 100.0).clamp(0.0, 1.0);
        words.push(OcrWord {
            text: word.to_string(),
            bbox_px: [l, t, l + w, t + h],
            bbox,
            confidence,
            uncertain: confidence < min_conf,
        });
    }
    words
}
