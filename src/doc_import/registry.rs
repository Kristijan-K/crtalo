//! The adapter registry and the disabled entry point. Nothing is registered in this build, so every
//! format reports `Unsupported` and no menu, palette, paste or service route can start an import.
//! A format adapter is added by its own row, and only after its gate is green (§12).

use super::api::{ReadCtx, Reader, RenderRequest, Rendered};
use super::types::{Fault, Format, Manifest, Snapshot, UnitIR, UnitSpec};

/// Whether any import entry point is switched on. Stays `false` until a gate turns it on.
pub const IMPORT_ENABLED: bool = false;

/// The refusal every disabled entry point returns, with a stable code.
pub fn disabled() -> Fault {
    Fault::Unsupported("document import is not enabled in this build".into())
}

/// The reader registered for a format. Returns an explicit `Unsupported` until an adapter is
/// registered; never a placeholder that pretends to read.
pub fn reader_for(format: Format) -> Result<&'static dyn Reader, Fault> {
    if !IMPORT_ENABLED {
        return Err(disabled());
    }
    static PPTX: Unregistered = Unregistered(Format::Pptx);
    static PDF: Unregistered = Unregistered(Format::Pdf);
    static XLSX: Unregistered = Unregistered(Format::Xlsx);
    match format {
        Format::Pptx => Ok(&PPTX),
        Format::Pdf => Ok(&PDF),
        Format::Xlsx => Ok(&XLSX),
    }
}

/// Placeholder for a format with no adapter yet. Every operation refuses.
pub struct Unregistered(pub Format);

impl Reader for Unregistered {
    fn probe(&self, _: &Snapshot, _: &ReadCtx) -> Result<Manifest, Fault> {
        Err(not_registered(self.0))
    }

    fn extract(&self, _: &Snapshot, _: &UnitSpec, _: &ReadCtx) -> Result<UnitIR, Fault> {
        Err(not_registered(self.0))
    }

    fn render(&self, _: &Snapshot, _: &RenderRequest, _: &ReadCtx) -> Result<Rendered, Fault> {
        Err(not_registered(self.0))
    }
}

fn not_registered(format: Format) -> Fault {
    Fault::Unsupported(format!(
        "no {} adapter is registered in this build",
        format.extension()
    ))
}
