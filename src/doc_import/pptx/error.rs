//! Error and diagnostic values for the PPTX reader. Codes are stable strings
//! (spec §3.1 `Issue`); details are for logs and tests and never carry source text.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PptxError {
    pub code: &'static str,
    pub detail: String,
}

impl PptxError {
    pub fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Self { code, detail: detail.into() }
    }
}

impl fmt::Display for PptxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.detail)
    }
}

impl std::error::Error for PptxError {}

/// Non-fatal observation recorded while reading. Becomes an `Issue` in the shared core.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diag {
    pub code: &'static str,
    pub detail: String,
}

impl Diag {
    pub fn warn(code: &'static str, detail: impl Into<String>) -> Self {
        Self { code, detail: detail.into() }
    }
}
