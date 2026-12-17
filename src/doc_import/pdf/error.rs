//! Typed failures, stable issue codes and the bounded issue ledger shared by the PDF reader.

use std::fmt;

/// Why a PDF read or helper call could not produce a result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// Bytes are not a PDF this reader can parse.
    Malformed(&'static str),
    /// The document is encrypted. Decryption is not attempted.
    Encrypted,
    /// A bounded resource ceiling was reached; the caller must narrow the request.
    Budget(&'static str),
    /// The caller's deadline passed or cancellation was requested.
    Cancelled,
    /// The requested one-based page ordinal does not exist.
    NoSuchPage(u32),
    /// An optional local helper is missing, refused or failed. Carries a fixed reason.
    Tool(&'static str),
    /// A valid feature this reader deliberately does not implement (for example a Type 3 font).
    Unsupported(&'static str),
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fault::Malformed(why) => write!(f, "malformed PDF: {why}"),
            Fault::Encrypted => write!(f, "encrypted PDF is not supported"),
            Fault::Budget(what) => write!(f, "budget exceeded: {what}"),
            Fault::Cancelled => write!(f, "cancelled"),
            Fault::NoSuchPage(n) => write!(f, "no page {n}"),
            Fault::Tool(why) => write!(f, "helper unavailable: {why}"),
            Fault::Unsupported(what) => write!(f, "unsupported PDF feature: {what}"),
        }
    }
}

impl std::error::Error for Fault {}

pub type Res<T> = Result<T, Fault>;

/// Issue severity. `Block` means the affected unit must not be imported as native output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info,
    Warn,
    Block,
}

/// A user-facing diagnostic. `code` is stable; `detail` is short and never contains source text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub code: &'static str,
    pub severity: Severity,
    /// One-based page ordinal, when the issue belongs to one page.
    pub page: Option<u32>,
    pub count: u32,
    pub detail: &'static str,
}

/// Collects issues, merging repeats with the same code, page and severity.
#[derive(Debug, Default, Clone)]
pub struct IssueLog {
    items: Vec<Issue>,
}

impl IssueLog {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records `count` occurrences. Repeats of the same (code, page) add to the first entry.
    pub fn add(
        &mut self,
        code: &'static str,
        severity: Severity,
        page: Option<u32>,
        count: u32,
        detail: &'static str,
    ) {
        if count == 0 {
            return;
        }
        if let Some(item) = self
            .items
            .iter_mut()
            .find(|i| i.code == code && i.page == page)
        {
            item.count = item.count.saturating_add(count);
            item.severity = item.severity.max(severity);
        } else {
            self.items.push(Issue {
                code,
                severity,
                page,
                count,
                detail,
            });
        }
    }

    pub fn items(&self) -> &[Issue] {
        &self.items
    }

    pub fn into_items(self) -> Vec<Issue> {
        self.items
    }

    pub fn extend(&mut self, other: IssueLog) {
        for i in other.items {
            self.add(i.code, i.severity, i.page, i.count, i.detail);
        }
    }
}
