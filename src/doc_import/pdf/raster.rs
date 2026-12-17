//! Raster fallback: renders one page to PNG with an optional local helper (`pdftoppm`).
//!
//! The helper is a capability, not a dependency. When it is missing the caller gets
//! `Fault::Tool` and must keep the page region as unrendered; no blank stand-in is produced.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::error::{Fault, Res};
use super::helper::{self, PrivateDir};

const PNG_SIG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const MAX_PNG_BYTES: u64 = 64 << 20;
const MIN_LONG_EDGE: u32 = 64;
const MAX_LONG_EDGE: u32 = 3200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raster {
    pub program: PathBuf,
    /// Version text as reported by the helper, for capability display and reports.
    pub version: String,
}

/// Probes `pdftoppm`: an explicit absolute path, or the first trusted-directory match.
pub fn probe(explicit: Option<&Path>) -> Option<Raster> {
    let program = match explicit {
        Some(p) => helper::validate_program(p).ok()?,
        None => helper::locate("pdftoppm")?,
    };
    let out = helper::run(&program, &["-v"], Path::new("/"), &[], Duration::from_secs(10), 4096).ok()?;
    // pdftoppm prints its version on stderr.
    let text = String::from_utf8_lossy(&out.stderr).into_owned() + &String::from_utf8_lossy(&out.stdout);
    let version = text.lines().find(|l| l.contains("version"))?.trim().to_string();
    Some(Raster { program, version })
}

/// Renders page `ordinal` so its longer side is `long_edge` pixels (clamped to 64..=3200).
pub fn render_png(r: &Raster, pdf: &[u8], ordinal: u32, long_edge: u32, base: &Path) -> Res<Vec<u8>> {
    let edge = long_edge.clamp(MIN_LONG_EDGE, MAX_LONG_EDGE).to_string();
    let page = ordinal.to_string();
    let dir = PrivateDir::create(base)?;
    dir.write("input.pdf", pdf)?;
    let args = ["-f", page.as_str(), "-l", page.as_str(), "-singlefile", "-png", "-scale-to", edge.as_str(), "input.pdf", "page"];
    helper::run(&r.program, &args, dir.path(), &[], Duration::from_secs(120), 1 << 20)?;
    let out = dir.path().join("page.png");
    let meta = fs::metadata(&out).map_err(|_| Fault::Tool("renderer wrote no page"))?;
    if meta.len() > MAX_PNG_BYTES {
        return Err(Fault::Budget("rendered page size"));
    }
    let bytes = fs::read(&out).map_err(|_| Fault::Tool("read rendered page"))?;
    if !bytes.starts_with(PNG_SIG) {
        return Err(Fault::Tool("renderer output is not PNG"));
    }
    Ok(bytes)
}
