//! Errors and non-fatal issues for the XLSX reader.
//!
//! Codes are stable identifiers. Details are developer text and never contain cell values, labels or
//! formula text.

use std::fmt;

/// A failure that stops reading one part or the whole workbook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XlsxError {
    pub code: &'static str,
    pub detail: String,
}

impl XlsxError {
    pub(crate) fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }
}

impl fmt::Display for XlsxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.detail)
    }
}

pub type XlsxResult<T> = Result<T, XlsxError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Info,
    Warn,
    Block,
}

/// A non-fatal finding, aggregated per (code, sheet, severity).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub code: &'static str,
    pub severity: Severity,
    pub sheet: Option<String>,
    pub count: u64,
    pub detail: String,
}

const DETAIL_MAX_BYTES: usize = 200;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Issues {
    items: Vec<Issue>,
}

impl Issues {
    /// Adds `count` occurrences. The first detail text for a key is kept, truncated.
    pub fn add(
        &mut self,
        code: &'static str,
        severity: Severity,
        sheet: Option<&str>,
        count: u64,
        detail: impl Into<String>,
    ) {
        if count == 0 {
            return;
        }
        if let Some(item) = self
            .items
            .iter_mut()
            .find(|i| i.code == code && i.severity == severity && i.sheet.as_deref() == sheet)
        {
            item.count = item.count.saturating_add(count);
            return;
        }
        let mut detail: String = detail.into();
        if detail.len() > DETAIL_MAX_BYTES {
            let mut end = DETAIL_MAX_BYTES;
            while !detail.is_char_boundary(end) {
                end -= 1;
            }
            detail.truncate(end);
        }
        self.items.push(Issue {
            code,
            severity,
            sheet: sheet.map(str::to_owned),
            count,
            detail,
        });
    }

    pub fn items(&self) -> &[Issue] {
        &self.items
    }

    /// Total count for one code across sheets and severities.
    pub fn count(&self, code: &str) -> u64 {
        self.items
            .iter()
            .filter(|i| i.code == code)
            .map(|i| i.count)
            .sum()
    }

    pub fn extend(&mut self, other: Issues) {
        for item in other.items {
            self.add(
                item.code,
                item.severity,
                item.sheet.as_deref(),
                item.count,
                item.detail,
            );
        }
    }
}
