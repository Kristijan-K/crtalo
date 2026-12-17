#![allow(unused_imports)]

//! Smart Import document readers.
//!
//! The workbook adapter lives in [`xlsx`]. Its public entry points are [`probe`], which lists a
//! workbook's worksheets, and [`convert`], which lowers selected sheets into native Crtalo sections.

pub mod xlsx;

pub use xlsx::{
    ChartMode, ChartRecord, DateSystem, DefinedName, ExcludedSheet, ImportOptions, Issue, Issues,
    JobBudget, Limits, NativeAsset, NativeSection, Rect, Selection, Severity, SheetKind,
    SheetProbe, SheetState, Stats, TileRecord, VisualRecord, WorkbookOutput, WorkbookProbe,
    XlsxError, XlsxResult, convert, convert_with, probe, probe_with,
};
