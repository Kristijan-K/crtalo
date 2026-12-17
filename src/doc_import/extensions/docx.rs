//! X43: Word documents (`.docx`). Reads OPC parts through [`super::opc::Package`], splits the body
//! into heading-based canvas sections by default (no fake pagination), keeps paragraphs, lists,
//! native tables and inline images, and excludes tracked/hidden deletions. Headers and footers
//! are separate parts and are never duplicated into the body.

use super::build::{self, Flow, Out, add_warning};
use super::opc::{self, Package};
use super::{MAX_LABEL_BYTES, Options, ReadError, ReadUnit, UnitKind, Warning};
use std::collections::HashMap;

const WIDTH: f32 = 960.0;
const MAX_TABLE_ROWS: usize = 5_000;
const MAX_TABLE_COLS: usize = 300;

pub fn read(package: &Package<'_>, options: &Options) -> Result<Vec<ReadUnit>, ReadError> {
    let root_rels = package.root_rels()?;
    let doc_part = root_rels
        .iter()
        .find(|r| !r.external && (r.is("officeDocument") || r.is("document")))
        .map(|r| opc::resolve("", &r.target))
        .transpose()?
        .unwrap_or_else(|| "word/document.xml".to_owned());
    let document_xml = package.required_text(&doc_part)?;
    let doc = opc::parse_xml(&document_xml)?;
    if doc.root_element().tag_name().name() != "document" {
        return Err(ReadError::new(
            "not_docx",
            "the main part is not a WordprocessingML document",
        ));
    }
    let rels = package.rels(&doc_part)?;
    let mut rel_map: HashMap<String, (String, bool)> = HashMap::new();
    let mut global_warnings: Vec<Warning> = Vec::new();
    let mut header_footer = 0u32;
    let mut external = 0u32;
    for rel in rels {
        if rel.external {
            external += 1;
        }
        if rel.is("header") || rel.is("footer") {
            header_footer += 1;
        }
        rel_map.insert(rel.id.clone(), (rel.target.clone(), rel.external));
    }
    if header_footer > 0 {
        add_warning(
            &mut global_warnings,
            "header_footer_omitted",
            header_footer,
            "headers and footers are separate parts and are not copied into the body",
        );
    }
    if external > 0 {
        add_warning(
            &mut global_warnings,
            "external_relationship_ignored",
            external,
            "external relationships were reported and never followed",
        );
    }

    let numbering = read_numbering(package, &doc_part, &rel_map)?;
    let body = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "body")
        .ok_or_else(|| ReadError::new("not_docx", "the document has no body"))?;
    let min_heading = min_heading_level(body);

    let mut builder = Builder {
        units: Vec::new(),
        current: None,
        min_heading,
        numbering,
        rels: &rel_map,
        doc_part: &doc_part,
        package,
        options,
        media: HashMap::new(),
    };
    builder.body_children(body)?;
    builder.flush_list()?;
    if builder.current.is_some() {
        builder.flush()?;
    }
    if builder.units.is_empty() {
        let out = Out::new("x43", "section-1");
        builder
            .units
            .push(out.unit("section-1", 1, "Document", UnitKind::Section, None));
    }
    if !global_warnings.is_empty() {
        if let Some(first) = builder.units.first_mut() {
            for w in global_warnings {
                add_warning(&mut first.warnings, w.code, w.count, &w.detail);
            }
        }
    }
    Ok(builder.units)
}

struct Numbering {
    formats: HashMap<(String, String), String>,
    counters: HashMap<(String, String), u32>,
}

impl Numbering {
    fn prefix(&mut self, num_id: &str, ilvl: &str) -> String {
        let fmt = self
            .formats
            .get(&(num_id.to_owned(), ilvl.to_owned()))
            .map(String::as_str)
            .unwrap_or("bullet");
        if fmt == "bullet" || fmt == "none" {
            "- ".into()
        } else {
            let key = (num_id.to_owned(), ilvl.to_owned());
            let n = self.counters.entry(key).or_insert(0);
            *n += 1;
            format!("{n}. ")
        }
    }
}

fn read_numbering(
    package: &Package<'_>,
    doc_part: &str,
    rels: &HashMap<String, (String, bool)>,
) -> Result<Numbering, ReadError> {
    let part = rels
        .iter()
        .find(|(_, (target, external))| !external && target.ends_with("numbering.xml"))
        .map(|(_, (target, _))| opc::resolve(doc_part, target));
    let part = match part {
        Some(Ok(name)) => name,
        Some(Err(e)) => return Err(e),
        None => "word/numbering.xml".to_owned(),
    };
    let mut formats = HashMap::new();
    let Some(xml) = package.text(&part)? else {
        return Ok(Numbering {
            formats,
            counters: HashMap::new(),
        });
    };
    let doc = opc::parse_xml(&xml)?;
    let mut abstract_formats: HashMap<String, HashMap<String, String>> = HashMap::new();
    for node in doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "abstractNum")
    {
        let Some(abstract_id) = opc::attr(node, "abstractNumId").map(str::to_owned) else {
            continue;
        };
        let mut levels = HashMap::new();
        for lvl in opc::kids(node, "lvl") {
            let ilvl = opc::attr(lvl, "ilvl").unwrap_or("0").to_owned();
            let fmt = opc::kid(lvl, "numFmt")
                .and_then(|n| opc::attr(n, "val"))
                .unwrap_or("bullet")
                .to_owned();
            levels.insert(ilvl, fmt);
        }
        abstract_formats.insert(abstract_id, levels);
    }
    for node in doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "num")
    {
        let Some(num_id) = opc::attr(node, "numId").map(str::to_owned) else {
            continue;
        };
        let abstract_id = opc::kid(node, "abstractNumId")
            .and_then(|n| opc::attr(n, "val"))
            .unwrap_or("");
        if let Some(levels) = abstract_formats.get(abstract_id) {
            for (ilvl, fmt) in levels {
                formats.insert((num_id.clone(), ilvl.clone()), fmt.clone());
            }
        }
    }
    Ok(Numbering {
        formats,
        counters: HashMap::new(),
    })
}

fn min_heading_level(body: roxmltree::Node<'_, '_>) -> Option<u8> {
    body.descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "p")
        .filter_map(heading_level)
        .min()
}

fn heading_level(p: roxmltree::Node<'_, '_>) -> Option<u8> {
    let ppr = opc::kid(p, "pPr");
    if let Some(outline) = ppr
        .and_then(|p| opc::kid(p, "outlineLvl"))
        .and_then(|n| opc::attr(n, "val"))
        && let Ok(v) = outline.parse::<u8>()
        && v <= 8
    {
        return Some(v.saturating_add(1).min(6));
    }
    let style = ppr
        .and_then(|p| opc::kid(p, "pStyle"))
        .and_then(|n| opc::attr(n, "val"))?;
    let lowered: String = style
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    if lowered == "title" {
        return Some(1);
    }
    if let Some(rest) = lowered.strip_prefix("heading") {
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if let Ok(level) = digits.parse::<u8>()
            && (1..=6).contains(&level)
        {
            return Some(level);
        }
    }
    None
}

fn is_hidden_run(run: roxmltree::Node<'_, '_>) -> bool {
    let Some(rpr) = opc::kid(run, "rPr") else {
        return false;
    };
    let Some(vanish) = opc::kid(rpr, "vanish") else {
        return false;
    };
    !matches!(opc::attr(vanish, "val"), Some("0" | "false"))
}

#[derive(Clone, Debug)]
enum Seg {
    Text(String),
    Image { rid: String, alt: String },
}

struct Builder<'a, 'p> {
    units: Vec<ReadUnit>,
    current: Option<Section>,
    min_heading: Option<u8>,
    numbering: Numbering,
    rels: &'a HashMap<String, (String, bool)>,
    doc_part: &'a str,
    package: &'a Package<'p>,
    options: &'a Options,
    media: HashMap<String, Option<Vec<u8>>>,
}

struct Section {
    ordinal: u32,
    key: String,
    name: String,
    out: Out,
    flow: Flow,
    list: Vec<String>,
    titled: bool,
    warned_page_break: bool,
}

impl Section {
    fn new(ordinal: u32, name: &str) -> Self {
        let key = format!("section-{ordinal}");
        let out = Out::new("x43", &key);
        Section {
            ordinal,
            key,
            name: name.to_owned(),
            out,
            flow: Flow::new(0.0, 0.0, WIDTH),
            list: Vec::new(),
            titled: false,
            warned_page_break: false,
        }
    }
}

impl<'a, 'p> Builder<'a, 'p> {
    fn ensure(&mut self, name: &str) -> &mut Section {
        if self.current.is_none() {
            let ordinal = self.units.len() as u32 + 1;
            self.current = Some(Section::new(ordinal, name));
        }
        self.current.as_mut().expect("started")
    }

    fn flush(&mut self) -> Result<(), ReadError> {
        self.flush_list()?;
        if let Some(section) = self.current.take() {
            if section.out.elements.is_empty() {
                return Ok(());
            }
            self.units.push(section.out.unit(
                &section.key,
                section.ordinal,
                &section.name,
                UnitKind::Section,
                None,
            ));
        }
        Ok(())
    }

    fn flush_list(&mut self) -> Result<(), ReadError> {
        let Some(section) = self.current.as_mut() else {
            return Ok(());
        };
        if section.list.is_empty() {
            return Ok(());
        }
        let lines = std::mem::take(&mut section.list);
        let text = lines.join("\n");
        let Section { out, flow, .. } = section;
        flow.markdown(out, &text, false)?;
        Ok(())
    }

    fn body_children(&mut self, parent: roxmltree::Node<'_, '_>) -> Result<(), ReadError> {
        for child in parent.children().filter(|n| n.is_element()) {
            match child.tag_name().name() {
                "p" => self.paragraph(child)?,
                "tbl" => self.table(child)?,
                "sdt" => {
                    if let Some(content) = opc::kid(child, "sdtContent") {
                        self.body_children(content)?;
                    }
                }
                "sdtContent" | "customXml" | "smartTag" | "ins" => self.body_children(child)?,
                "del" | "moveFrom" | "sectPr" | "bookmarkStart" | "bookmarkEnd" => {}
                _ => {}
            }
        }
        Ok(())
    }

    fn paragraph(&mut self, p: roxmltree::Node<'_, '_>) -> Result<(), ReadError> {
        let ppr = opc::kid(p, "pPr");
        let page_break_before = ppr
            .and_then(|p| opc::kid(p, "pageBreakBefore"))
            .is_some_and(|n| !matches!(opc::attr(n, "val"), Some("0" | "false")));
        let hidden_para = ppr
            .and_then(|p| opc::kid(p, "rPr"))
            .and_then(|r| opc::kid(r, "vanish"))
            .is_some_and(|n| !matches!(opc::attr(n, "val"), Some("0" | "false")));
        if hidden_para && !self.options.include_hidden {
            return Ok(());
        }
        let heading = heading_level(p);
        let num = ppr.and_then(|p| opc::kid(p, "numPr")).and_then(|n| {
            let num_id = opc::kid(n, "numId").and_then(|x| opc::attr(x, "val"))?;
            let ilvl = opc::kid(n, "ilvl")
                .and_then(|x| opc::attr(x, "val"))
                .unwrap_or("0");
            Some((num_id.to_owned(), ilvl.to_owned()))
        });

        let mut breaks = page_break_before;
        let mut segs: Vec<Seg> = Vec::new();
        collect_inline(p, &mut segs, &mut breaks, self.options.include_hidden);
        let mut text = String::new();
        let mut images: Vec<(String, String)> = Vec::new();
        for seg in segs {
            match seg {
                Seg::Text(t) => text.push_str(&t),
                Seg::Image { rid, alt } => images.push((rid, alt)),
            }
        }
        let text = build::clean(&text, MAX_LABEL_BYTES);
        if breaks {
            if !text.trim().is_empty() || !images.is_empty() || heading.is_some() {
                let section = self.ensure("Document");
                if !section.warned_page_break {
                    section.warned_page_break = true;
                    section.out.warn(
                        "page_breaks_flattened",
                        "hard page breaks are kept in flow; no page scenes were inferred",
                    );
                }
            } else if let Some(section) = self.current.as_mut()
                && !section.warned_page_break
            {
                section.warned_page_break = true;
                section.out.warn(
                    "page_breaks_flattened",
                    "hard page breaks are kept in flow; no page scenes were inferred",
                );
            }
        }
        if text.trim().is_empty() && images.is_empty() {
            return Ok(());
        }

        if let Some(level) = heading {
            let split = self.min_heading == Some(level);
            if split
                && self
                    .current
                    .as_ref()
                    .is_some_and(|s| !s.out.elements.is_empty() || !s.list.is_empty())
            {
                self.flush()?;
            }
            let section = self.ensure(&text);
            if split && !section.titled {
                section.name = build::clip(&text, 200);
                section.titled = true;
            }
            let Section { out, flow, .. } = section;
            flow.heading(out, &text, level)?;
            for (rid, alt) in images {
                self.add_image(rid, alt)?;
            }
            return Ok(());
        }

        if let Some((num_id, ilvl)) = num {
            let prefix = self.numbering.prefix(&num_id, &ilvl);
            let section = self.ensure("Document");
            let line = format!("{prefix}{}", text.replace('\n', " "));
            if !line.trim().is_empty() {
                section.list.push(line);
            }
            for (rid, alt) in images {
                self.flush_list()?;
                self.add_image(rid, alt)?;
            }
            return Ok(());
        }

        self.flush_list()?;
        let section = self.ensure("Document");
        if !text.trim().is_empty() {
            let Section { out, flow, .. } = section;
            flow.paragraph(out, &text)?;
        }
        for (rid, alt) in images {
            self.add_image(rid, alt)?;
        }
        Ok(())
    }

    fn table(&mut self, tbl: roxmltree::Node<'_, '_>) -> Result<(), ReadError> {
        self.flush_list()?;
        let mut rows: Vec<Vec<String>> = Vec::new();
        let mut header = false;
        let mut truncated = false;
        collect_table(tbl, &mut rows, &mut header, &mut truncated);
        let section = self.ensure("Document");
        if truncated {
            section.out.warn(
                "table_truncated",
                "a table exceeded the row or column budget and was clipped",
            );
        }
        if rows.is_empty() {
            return Ok(());
        }
        if !header && row_is_bold_header(opc::kids(tbl, "tr").first().copied()) {
            header = true;
        }
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        for row in &mut rows {
            row.resize(width, String::new());
        }
        let Section { out, flow, .. } = section;
        flow.table(out, &rows, header)?;
        Ok(())
    }

    fn add_image(&mut self, rid: String, alt: String) -> Result<(), ReadError> {
        let Some((target, external)) = self.rels.get(&rid).cloned() else {
            let section = self.ensure("Document");
            section.out.warn(
                "missing_image",
                format!("image relationship {rid} is unknown"),
            );
            return Ok(());
        };
        if external {
            let section = self.ensure("Document");
            section.out.warn(
                "external_relationship_ignored",
                "an external image was not loaded",
            );
            return Ok(());
        }
        let target = match opc::resolve(self.doc_part, &target) {
            Ok(t) => t,
            Err(_) => {
                let section = self.ensure("Document");
                section.out.warn(
                    "image_path_invalid",
                    "an image target is not a package part",
                );
                return Ok(());
            }
        };
        if !self.media.contains_key(&target) {
            let bytes = self.package.bytes(&target)?;
            self.media.insert(target.clone(), bytes);
        }
        let bytes = match self.media.get(&target) {
            Some(Some(b)) => b.clone(),
            _ => {
                let section = self.ensure("Document");
                section
                    .out
                    .warn("missing_image", "an image part is missing");
                return Ok(());
            }
        };
        let section = self.ensure("Document");
        if let Some((asset, natural)) = section.out.asset(&bytes) {
            let Section { out, flow, .. } = section;
            flow.image(out, &asset, natural, Some(&alt))?;
        }
        Ok(())
    }
}

fn collect_inline(
    node: roxmltree::Node<'_, '_>,
    segs: &mut Vec<Seg>,
    breaks: &mut bool,
    include_hidden: bool,
) {
    for child in node.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "pPr" | "rPr" | "sectPr" | "bookmarkStart" | "bookmarkEnd" | "proofErr"
            | "commentRangeStart" | "commentRangeEnd" | "del" | "moveFrom" | "delText"
            | "instrText" | "fldChar" => {}
            "r" => {
                if !include_hidden && is_hidden_run(child) {
                    continue;
                }
                collect_run(child, segs, breaks, include_hidden);
            }
            "hyperlink" | "ins" | "moveTo" | "smartTag" | "fldSimple" | "sdt" | "sdtContent"
            | "customXml" | "dir" | "bdo" | "alternateContent" | "Choice" | "Fallback" => {
                collect_inline(child, segs, breaks, include_hidden)
            }
            "t" => segs.push(Seg::Text(opc::text_of(child))),
            "br" => {
                if opc::attr(child, "type") == Some("page") {
                    *breaks = true;
                } else {
                    segs.push(Seg::Text("\n".into()));
                }
            }
            "tab" => segs.push(Seg::Text(" ".into())),
            "cr" => segs.push(Seg::Text("\n".into())),
            "noBreakHyphen" => segs.push(Seg::Text("-".into())),
            "drawing" | "pict" => {
                if let Some(seg) = image_of(child) {
                    segs.push(seg);
                }
            }
            "object" => {}
            _ => collect_inline(child, segs, breaks, include_hidden),
        }
    }
}

fn collect_run(
    run: roxmltree::Node<'_, '_>,
    segs: &mut Vec<Seg>,
    breaks: &mut bool,
    include_hidden: bool,
) {
    for child in run.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "rPr" | "instrText" | "fldChar" | "delText" | "commentReference" => {}
            "t" => segs.push(Seg::Text(opc::text_of(child))),
            "tab" => segs.push(Seg::Text(" ".into())),
            "br" => {
                if opc::attr(child, "type") == Some("page") {
                    *breaks = true;
                } else {
                    segs.push(Seg::Text("\n".into()));
                }
            }
            "cr" => segs.push(Seg::Text("\n".into())),
            "noBreakHyphen" => segs.push(Seg::Text("-".into())),
            "drawing" | "pict" => {
                if let Some(seg) = image_of(child) {
                    segs.push(seg);
                }
            }
            _ => collect_inline(child, segs, breaks, include_hidden),
        }
    }
}

fn image_of(node: roxmltree::Node<'_, '_>) -> Option<Seg> {
    let mut rid: Option<String> = None;
    let mut alt = String::new();
    for d in node.descendants().filter(|n| n.is_element()) {
        match d.tag_name().name() {
            "blip" => {
                if let Some(embed) = opc::attr(d, "embed") {
                    rid = Some(embed.to_owned());
                } else if let Some(link) = opc::attr(d, "link") {
                    rid = Some(link.to_owned());
                }
            }
            "imagedata" => {
                if let Some(id) = opc::attr(d, "id") {
                    rid = Some(id.to_owned());
                }
                if alt.is_empty()
                    && let Some(title) = opc::attr(d, "title")
                {
                    alt = title.to_owned();
                }
            }
            "docPr" => {
                if alt.is_empty() {
                    alt = opc::attr(d, "descr")
                        .or_else(|| opc::attr(d, "title"))
                        .or_else(|| opc::attr(d, "name"))
                        .unwrap_or("")
                        .to_owned();
                }
            }
            _ => {}
        }
    }
    rid.filter(|r| !r.is_empty()).map(|rid| Seg::Image {
        rid,
        alt: build::clean(&alt, 512),
    })
}

fn collect_table(
    node: roxmltree::Node<'_, '_>,
    rows: &mut Vec<Vec<String>>,
    header: &mut bool,
    truncated: &mut bool,
) {
    for tr in opc::kids(node, "tr") {
        if rows.len() >= MAX_TABLE_ROWS {
            *truncated = true;
            break;
        }
        let row_header = opc::kid(tr, "trPr")
            .and_then(|p| opc::kid(p, "tblHeader"))
            .is_some();
        if rows.is_empty() && row_header {
            *header = true;
        }
        let mut row = Vec::new();
        for tc in opc::kids(tr, "tc") {
            if row.len() >= MAX_TABLE_COLS {
                *truncated = true;
                break;
            }
            let mut cell = String::new();
            for p in tc
                .children()
                .filter(|n| n.is_element() && n.tag_name().name() == "p")
            {
                let mut segs = Vec::new();
                let mut breaks = false;
                collect_inline(p, &mut segs, &mut breaks, true);
                let part: String = segs
                    .into_iter()
                    .filter_map(|s| match s {
                        Seg::Text(t) => Some(t),
                        Seg::Image { .. } => None,
                    })
                    .collect();
                if !part.trim().is_empty() {
                    if !cell.is_empty() {
                        cell.push('\n');
                    }
                    cell.push_str(part.trim());
                }
            }
            row.push(cell);
            let span = opc::kid(tc, "tcPr")
                .and_then(|p| opc::kid(p, "gridSpan"))
                .and_then(|g| opc::attr(g, "val"))
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(1)
                .clamp(1, 64);
            for _ in 1..span {
                if row.len() >= MAX_TABLE_COLS {
                    break;
                }
                row.push(String::new());
            }
        }
        if !row.is_empty() {
            rows.push(row);
        }
    }
    for child in node.children().filter(|n| n.is_element()) {
        if child.tag_name().name() == "sdt"
            && let Some(content) = opc::kid(child, "sdtContent")
        {
            collect_table(content, rows, header, truncated);
        }
    }
}

fn row_is_bold_header(tr: Option<roxmltree::Node<'_, '_>>) -> bool {
    let Some(tr) = tr else {
        return false;
    };
    let mut bold = false;
    let mut plain = false;
    for run in tr
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "r")
    {
        let has_text = run.children().any(|c| {
            c.is_element() && c.tag_name().name() == "t" && !opc::text_of(c).trim().is_empty()
        });
        if !has_text {
            continue;
        }
        let is_bold = opc::kid(run, "rPr")
            .and_then(|r| opc::kid(r, "b"))
            .is_some_and(|b| !matches!(opc::attr(b, "val"), Some("0" | "false")));
        if is_bold {
            bold = true;
        } else {
            plain = true;
        }
    }
    bold && !plain
}
