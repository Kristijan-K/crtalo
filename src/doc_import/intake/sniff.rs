//! Bytes decide the format; the extension is only a hint that must agree with them. Macro-enabled,
//! legacy binary and encrypted containers are named and refused, never imported as something else.

use super::super::types::{Fault, Format};

/// What the first bytes of a file say it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Magic {
    /// `%PDF-` near the start.
    Pdf,
    /// A ZIP local header. OOXML packages are ZIP files; the package layer decides which.
    Zip,
    /// The OLE compound-file signature: legacy Office, and encrypted OOXML packages.
    Compound,
    Other,
}

const PDF: &[u8] = b"%PDF-";
const ZIP: &[u8] = b"PK\x03\x04";
const COMPOUND: &[u8] = &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// The kind of file the first bytes name. `%PDF-` must start within the first 1,024 bytes.
pub fn magic(head: &[u8]) -> Magic {
    if head.starts_with(ZIP) {
        Magic::Zip
    } else if head.starts_with(COMPOUND) {
        Magic::Compound
    } else if head
        .get(..1024.min(head.len()))
        .is_some_and(|h| h.windows(5).any(|w| w == PDF))
    {
        Magic::Pdf
    } else {
        Magic::Other
    }
}

/// Decides the format from the extension hint, the magic and the file's tail.
///
/// A PDF must also end with an end-of-file marker in its last 1,024 bytes. A full catalog check
/// needs the object parser and is performed by the PDF probe (D20), not here.
pub fn check_kind(extension: &str, magic: Magic, tail: &[u8]) -> Result<Format, Fault> {
    let ext = extension.to_ascii_lowercase();
    if let Some(refusal) = refused_extension(&ext) {
        return Err(refusal);
    }
    let Some(format) = Format::from_extension(&ext) else {
        return Err(Fault::Unsupported(format!(
            "'.{ext}' is not a format this build imports"
        )));
    };
    if magic == Magic::Compound {
        return Err(Fault::Refused(
            "this is an encrypted or legacy Office file; save an unencrypted .pptx or .xlsx copy"
                .into(),
        ));
    }
    let agrees = match format {
        Format::Pptx | Format::Xlsx => magic == Magic::Zip,
        Format::Pdf => magic == Magic::Pdf && contains_eof(tail),
    };
    if !agrees {
        return Err(Fault::Malformed(
            "the file contents do not match its extension".into(),
        ));
    }
    Ok(format)
}

fn contains_eof(tail: &[u8]) -> bool {
    tail.windows(5).any(|w| w == b"%%EOF")
}

/// Extensions with a named refusal. Each explains what the user can do instead.
fn refused_extension(ext: &str) -> Option<Fault> {
    let text = match ext {
        "pptm" | "xlsm" | "ppsm" | "xltm" | "potm" => {
            "macro-enabled files are refused; save a plain .pptx or .xlsx copy"
        }
        "ppt" | "xls" | "doc" => {
            "legacy binary Office files are outside this import; save a .pptx or .xlsx copy"
        }
        "docx" | "docm" => "Word documents arrive with a later release",
        "odp" | "ods" | "odt" => "OpenDocument files arrive with a later release",
        "drawio" | "vsdx" | "excalidraw" | "ipynb" | "md" | "html" | "json" => {
            "this file type is not imported by this build"
        }
        _ => return None,
    };
    Some(Fault::Unsupported(text.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magic_recognises_each_container_and_nothing_else() {
        assert_eq!(magic(b"%PDF-1.7\n"), Magic::Pdf);
        assert_eq!(magic(b"PK\x03\x04rest"), Magic::Zip);
        assert_eq!(magic(COMPOUND), Magic::Compound);
        assert_eq!(magic(b"<html>"), Magic::Other);
        assert_eq!(magic(b""), Magic::Other);
    }

    #[test]
    fn a_pdf_needs_an_end_of_file_marker() {
        assert_eq!(
            check_kind("pdf", Magic::Pdf, b"...%%EOF\n").unwrap(),
            Format::Pdf
        );
        assert!(matches!(
            check_kind("pdf", Magic::Pdf, b"truncated"),
            Err(Fault::Malformed(_))
        ));
    }

    #[test]
    fn zip_containers_are_pptx_or_xlsx_by_extension_only() {
        assert_eq!(check_kind("PPTX", Magic::Zip, b"").unwrap(), Format::Pptx);
        assert_eq!(check_kind("xlsx", Magic::Zip, b"").unwrap(), Format::Xlsx);
        assert!(matches!(
            check_kind("pptx", Magic::Pdf, b"%%EOF"),
            Err(Fault::Malformed(_))
        ));
    }

    #[test]
    fn encrypted_and_legacy_containers_are_refused_with_a_way_out() {
        let refusal = check_kind("pptx", Magic::Compound, b"").unwrap_err();
        assert!(matches!(refusal, Fault::Refused(ref m) if m.contains("unencrypted")));
        let legacy = check_kind("ppt", Magic::Compound, b"").unwrap_err();
        assert!(matches!(legacy, Fault::Unsupported(ref m) if m.contains("save")));
    }

    #[test]
    fn macro_packages_are_named_and_refused() {
        let refusal = check_kind("pptm", Magic::Zip, b"").unwrap_err();
        assert!(matches!(refusal, Fault::Unsupported(ref m) if m.contains("macro")));
        assert!(check_kind("xlsm", Magic::Zip, b"").is_err());
    }

    #[test]
    fn unknown_extensions_are_not_guessed() {
        assert!(matches!(
            check_kind("bin", Magic::Zip, b""),
            Err(Fault::Unsupported(_))
        ));
    }
}
