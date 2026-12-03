//! Detects pasted content and turns it into elements. Pure: see docs/next/contract.md.
#![allow(dead_code)]

mod build;
mod colour;
mod graph;
mod layout;
mod mermaid;
mod route;
mod text;

use crate::scene::{Document, Element, Hand};
#[cfg(test)]
mod tests;
