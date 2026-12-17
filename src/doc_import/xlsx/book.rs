//! Workbook structure: the main part, sheets in tab order, states, date system, defined names, and the
//! shared string and style parts that cell decoding needs.

use super::cells::{SheetCtx, parse_shared_strings};
use super::error::{Issues, Severity, XlsxError, XlsxResult};
use super::parts::{
    PartSource, Rel, child, fetch, find_rel, malformed, named, read_rels, rel_attr, rels_of_type,
    require, resolve_target, with_xml,
};
use super::styles::Styles;

/// Sheets per workbook unless the caller lowers it.
pub(crate) const DEFAULT_MAX_SHEETS: usize = 2_000;
/// Defined names read from `workbook.xml`.
const MAX_DEFINED_NAMES: usize = 10_000;
/// Excel's limit on sheet-name length.
const MAX_SHEET_NAME_CHARS: usize = 31;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DateSystem {
    Date1900,
    Date1904,
}

impl DateSystem {
    pub(crate) fn is_1904(self) -> bool {
        self == DateSystem::Date1904
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SheetState {
    Visible,
    Hidden,
    VeryHidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SheetKind {
    Worksheet,
    /// Chart sheets are listed as excluded. They are not read as tables.
    Chartsheet,
    /// Dialog sheets and anything else. Listed as excluded with a reason.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SheetEntry {
    /// 1-based position in tab order.
    pub(crate) ordinal: u32,
    pub(crate) sheet_id: String,
    /// The workbook relationship Id. With `sheet_id` it is the stable key for this sheet.
    pub(crate) rid: String,
    pub(crate) name: String,
    pub(crate) state: SheetState,
    pub(crate) kind: SheetKind,
    /// The worksheet part for `Worksheet` entries.
    pub(crate) part: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DefinedName {
    pub(crate) name: String,
    /// Ordinal of the sheet for a local name, `None` for a workbook-wide name.
    pub(crate) scope: Option<u32>,
    pub(crate) hidden: bool,
    /// The stored definition text. It is never evaluated.
    pub(crate) refers_to: String,
}

#[derive(Debug, Clone)]
pub(crate) struct Book {
    pub(crate) main_part: String,
    pub(crate) date_system: DateSystem,
    pub(crate) sheets: Vec<SheetEntry>,
    pub(crate) defined_names: Vec<DefinedName>,
    pub(crate) strings: Vec<String>,
    pub(crate) styles: Styles,
    pub(crate) issues: Issues,
}

impl Book {
    /// Opens the workbook structure. Worksheet and chart parts are read later, per sheet.
    pub(crate) fn open(src: &dyn PartSource, max_sheets: usize) -> XlsxResult<Book> {
        let root_rels = read_rels(src, "")?;
        let main_part = match root_rels
            .iter()
            .find(|r| !r.external && r.ty.ends_with("/officeDocument"))
        {
            Some(rel) => resolve_target("", &rel.target)?,
            None => "xl/workbook.xml".to_owned(),
        };
        let wb_bytes = require(src, &main_part)?;
        let rels = read_rels(src, &main_part)?;
        let mut issues = Issues::default();
        if rels.iter().any(|r| r.external) {
            issues.add(
                "external_link_ignored",
                Severity::Info,
                None,
                rels.iter().filter(|r| r.external).count() as u64,
                "external relationships are never fetched",
            );
        }

        let (date_system, sheets, defined_names) = with_xml(&wb_bytes, &main_part, |doc| {
            let root = doc.root_element();
            let date1904 = child(root, "workbookPr")
                .and_then(|p| p.attribute("date1904"))
                .is_some_and(|v| v == "1" || v == "true");
            let mut sheets = Vec::new();
            if let Some(list) = child(root, "sheets") {
                for s in named(list, "sheet") {
                    if sheets.len() >= max_sheets {
                        return Err(XlsxError::new(
                            "budget_exceeded",
                            format!("more than {max_sheets} sheets"),
                        ));
                    }
                    let name = s
                        .attribute("name")
                        .ok_or_else(|| malformed(&main_part, "sheet without name"))?;
                    if name.is_empty() || name.chars().count() > MAX_SHEET_NAME_CHARS {
                        return Err(malformed(&main_part, "sheet name length"));
                    }
                    let state = match s.attribute("state") {
                        Some("hidden") => SheetState::Hidden,
                        Some("veryHidden") => SheetState::VeryHidden,
                        _ => SheetState::Visible,
                    };
                    let rid = rel_attr(s, "id")
                        .ok_or_else(|| malformed(&main_part, "sheet without r:id"))?;
                    let rel: &Rel = find_rel(&rels, &rid)
                        .ok_or_else(|| malformed(&main_part, "sheet relationship missing"))?;
                    let (kind, part) = if rel.ty.ends_with("/worksheet") {
                        (
                            SheetKind::Worksheet,
                            Some(resolve_target(&main_part, &rel.target)?),
                        )
                    } else if rel.ty.ends_with("/chartsheet") {
                        (SheetKind::Chartsheet, None)
                    } else {
                        (SheetKind::Other, None)
                    };
                    sheets.push(SheetEntry {
                        ordinal: sheets.len() as u32 + 1,
                        sheet_id: s.attribute("sheetId").unwrap_or_default().to_owned(),
                        rid: rid.clone(),
                        name: name.to_owned(),
                        state,
                        kind,
                        part,
                    });
                }
            }
            let mut names = Vec::new();
            if let Some(list) = child(root, "definedNames") {
                for d in named(list, "definedName") {
                    if names.len() >= MAX_DEFINED_NAMES {
                        break;
                    }
                    let scope = d
                        .attribute("localSheetId")
                        .and_then(|v| v.parse::<u32>().ok())
                        .map(|i| i + 1);
                    names.push(DefinedName {
                        name: d.attribute("name").unwrap_or_default().to_owned(),
                        scope,
                        hidden: matches!(d.attribute("hidden"), Some("1" | "true")),
                        refers_to: d.text().unwrap_or_default().to_owned(),
                    });
                }
            }
            let date_system = if date1904 {
                DateSystem::Date1904
            } else {
                DateSystem::Date1900
            };
            Ok((date_system, sheets, names))
        })?;

        let strings = match rels_of_type(&rels, "/sharedStrings").first() {
            Some(rel) => {
                let part = resolve_target(&main_part, &rel.target)?;
                match fetch(src, &part)? {
                    Some(bytes) => parse_shared_strings(&bytes)?,
                    None => Vec::new(),
                }
            }
            None => Vec::new(),
        };
        let styles = match rels_of_type(&rels, "/styles").first() {
            Some(rel) => {
                let part = resolve_target(&main_part, &rel.target)?;
                match fetch(src, &part)? {
                    Some(bytes) => Styles::parse(&bytes)?,
                    None => Styles::default(),
                }
            }
            None => Styles::default(),
        };

        Ok(Book {
            main_part,
            date_system,
            sheets,
            defined_names,
            strings,
            styles,
            issues,
        })
    }

    pub(crate) fn sheet(&self, ordinal: u32) -> Option<&SheetEntry> {
        self.sheets.get((ordinal as usize).checked_sub(1)?)
    }

    pub(crate) fn sheet_by_name(&self, name: &str) -> Option<&SheetEntry> {
        self.sheets
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(name))
    }

    /// Cell-decoding context for one worksheet.
    pub(crate) fn sheet_ctx(&self) -> SheetCtx<'_> {
        SheetCtx {
            strings: &self.strings,
            styles: &self.styles,
            date1904: self.date_system.is_1904(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::parts::MemoryParts;
    use super::*;

    #[test]
    fn missing_main_part_is_an_error() {
        let src = MemoryParts::default();
        assert_eq!(Book::open(&src, 10).unwrap_err().code, "missing_part");
    }

    #[test]
    fn unsafe_sheet_target_is_refused() {
        let src = MemoryParts::default()
            .with(
                "xl/workbook.xml",
                r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
                      xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
                    <sheets><sheet name="A" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            )
            .with(
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
                    <Relationship Id="rId1" Type="http://x/worksheet" Target="../../../../etc/x.xml"/>
                    </Relationships>"#,
            );
        assert_eq!(Book::open(&src, 10).unwrap_err().code, "unsafe_reference");
    }
}
