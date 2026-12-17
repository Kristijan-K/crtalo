//! Smart import document readers and native lowering (docs/next/smart-import.md).
#![allow(dead_code)]

pub mod pdf;

#[allow(unused_imports)]
pub use pdf::{
    ExtractOptions, LowerOptions, Manifest, NativePage, PageIr, PdfReader, Tools, convert_page,
    convert_page_default, lower_page, probe,
};
