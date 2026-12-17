//! X49: Jupyter notebooks (`.ipynb`). Reads Markdown, code cells, plain outputs and bounded stored
//! PNGs into heading sections. Nothing is executed: kernels are never started, JavaScript,
//! widgets and HTML outputs are suppressed with a warning, and only base64 PNG output images and
//! attachment images are decoded.

use super::build::{self, Flow, Out};
use super::json;
use super::markdown::{self, Block};
use super::{MAX_ASSET_BYTES, Options, ReadError, ReadUnit, UnitKind};
use base64::Engine;
use serde_json::Value;

const WIDTH: f32 = 960.0;

pub fn read(text: &str, _options: &Options) -> Result<Vec<ReadUnit>, ReadError> {
    let value = json::parse(text)?;
    let obj = value
        .as_object()
        .ok_or_else(|| ReadError::new("not_ipynb", "a notebook must be a JSON object"))?;
    if obj.get("nbformat").and_then(Value::as_i64).is_none()
        && !obj.contains_key("cells")
        && !obj.contains_key("worksheets")
    {
        return Err(ReadError::new(
            "not_ipynb",
            "the JSON object is not a Jupyter notebook",
        ));
    }
    let cells: Vec<&Value> = if let Some(cells) = obj.get("cells").and_then(Value::as_array) {
        cells.iter().collect()
    } else if let Some(worksheets) = obj.get("worksheets").and_then(Value::as_array) {
        worksheets
            .first()
            .and_then(|w| w.get("cells"))
            .and_then(Value::as_array)
            .map(|c| c.iter().collect())
            .unwrap_or_default()
    } else {
        return Err(ReadError::new(
            "not_ipynb",
            "the notebook has no cells array",
        ));
    };
    if cells.len() > 10_000 {
        return Err(ReadError::new(
            "too_many_cells",
            "the notebook has more than 10,000 cells",
        ));
    }
    let language = notebook_language(obj);
    let split_level = notebook_split_level(&cells);
    let mut builder = Builder {
        units: Vec::new(),
        current: None,
        split_level,
    };
    for cell in cells {
        let cell_type = cell.get("cell_type").and_then(Value::as_str).unwrap_or("");
        let source = join_text(cell.get("source"));
        match cell_type {
            "markdown" => {
                let blocks = markdown::blocks(&source);
                let attachments = cell.get("attachments").and_then(Value::as_object);
                builder.markdown(&blocks, attachments)?;
            }
            "code" => {
                builder.code(&source, &language, cell.get("outputs"))?;
            }
            "raw" => {
                if !source.trim().is_empty() {
                    builder.ensure("Notebook");
                    let Sec { out, flow, .. } = builder.current.as_mut().expect("started");
                    flow.code(out, &source, None)?;
                }
            }
            other => {
                if !other.is_empty() {
                    builder.ensure("Notebook");
                    let Sec { out, .. } = builder.current.as_mut().expect("started");
                    out.warn(
                        "unsupported_cell",
                        format!("cell type {other} is not imported"),
                    );
                }
            }
        }
    }
    if builder.current.is_some() {
        builder.flush();
    }
    if builder.units.is_empty() {
        let out = Out::new("x49", "section-1");
        builder
            .units
            .push(out.unit("section-1", 1, "Notebook", UnitKind::Section, None));
    }
    Ok(builder.units)
}

fn notebook_language(obj: &serde_json::Map<String, Value>) -> String {
    obj.get("metadata")
        .and_then(|m| m.get("kernelspec"))
        .and_then(|k| k.get("language"))
        .and_then(Value::as_str)
        .or_else(|| {
            obj.get("metadata")
                .and_then(|m| m.get("language_info"))
                .and_then(|k| k.get("name"))
                .and_then(Value::as_str)
        })
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 32)
        .unwrap_or("python")
        .to_ascii_lowercase()
}

fn notebook_split_level(cells: &[&Value]) -> Option<u8> {
    let mut min: Option<u8> = None;
    for cell in cells {
        if cell.get("cell_type").and_then(Value::as_str) != Some("markdown") {
            continue;
        }
        let source = join_text(cell.get("source"));
        for block in markdown::blocks(&source) {
            if let Block::Heading { level, .. } = block
                && level <= 2
            {
                min = Some(min.map_or(level, |m| m.min(level)));
            }
        }
    }
    min
}

fn join_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => {
            let mut out = String::new();
            for item in items {
                if let Some(s) = item.as_str() {
                    out.push_str(s);
                }
            }
            out
        }
        _ => String::new(),
    }
}

struct Builder {
    units: Vec<ReadUnit>,
    current: Option<Sec>,
    split_level: Option<u8>,
}

struct Sec {
    ordinal: u32,
    key: String,
    name: String,
    out: Out,
    flow: Flow,
}

impl Builder {
    fn ensure(&mut self, name: &str) -> &mut Sec {
        if self.current.is_none() {
            let ordinal = self.units.len() as u32 + 1;
            let key = format!("section-{ordinal}");
            self.current = Some(Sec {
                ordinal,
                key: key.clone(),
                name: name.to_owned(),
                out: Out::new("x49", &key),
                flow: Flow::new(0.0, 0.0, WIDTH),
            });
        }
        self.current.as_mut().expect("started")
    }

    fn flush(&mut self) {
        if let Some(sec) = self.current.take() {
            self.units.push(sec.out.unit(
                &sec.key,
                sec.ordinal,
                &sec.name,
                UnitKind::Section,
                None,
            ));
        }
    }

    fn start_section(&mut self, name: &str) -> &mut Sec {
        if self
            .current
            .as_ref()
            .is_some_and(|s| !s.out.elements.is_empty())
        {
            self.flush();
        }
        if self.current.is_none() {
            let ordinal = self.units.len() as u32 + 1;
            let key = format!("section-{ordinal}");
            self.current = Some(Sec {
                ordinal,
                key: key.clone(),
                name: build::clip(name, 200),
                out: Out::new("x49", &key),
                flow: Flow::new(0.0, 0.0, WIDTH),
            });
        } else if let Some(sec) = self.current.as_mut() {
            sec.name = build::clip(name, 200);
        }
        self.current.as_mut().expect("started")
    }

    fn markdown(
        &mut self,
        blocks: &[Block],
        attachments: Option<&serde_json::Map<String, Value>>,
    ) -> Result<(), ReadError> {
        for block in blocks {
            match block {
                Block::Heading { level, text } => {
                    if self.split_level == Some(*level) {
                        let sec = self.start_section(text);
                        let Sec { out, flow, .. } = sec;
                        flow.heading(out, text, *level)?;
                    } else {
                        let sec = self.ensure("Notebook");
                        let Sec { out, flow, .. } = sec;
                        flow.heading(out, text, *level)?;
                    }
                }
                Block::Paragraph(text) => {
                    if text.trim().is_empty() {
                        continue;
                    }
                    let sec = self.ensure("Notebook");
                    let Sec { out, flow, .. } = sec;
                    flow.paragraph(out, text)?;
                }
                Block::List(items) => {
                    if items.is_empty() {
                        continue;
                    }
                    let text = items
                        .iter()
                        .map(|item| format!("- {item}"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    let sec = self.ensure("Notebook");
                    let Sec { out, flow, .. } = sec;
                    flow.markdown(out, &text, false)?;
                }
                Block::Code { lang, text } => {
                    if text.trim().is_empty() {
                        continue;
                    }
                    let sec = self.ensure("Notebook");
                    let Sec { out, flow, .. } = sec;
                    flow.code(out, text, lang.as_deref())?;
                }
                Block::Image { alt, src } => {
                    let sec = self.ensure("Notebook");
                    let Sec { out, flow, .. } = sec;
                    if let Some((asset, natural)) = notebook_image(out, src, attachments) {
                        flow.image(out, &asset, natural, Some(alt))?;
                    }
                }
            }
        }
        Ok(())
    }

    fn code(
        &mut self,
        source: &str,
        language: &str,
        outputs: Option<&Value>,
    ) -> Result<(), ReadError> {
        let outputs = outputs.and_then(Value::as_array);
        let has_code = !source.trim().is_empty();
        let has_outputs = outputs.is_some_and(|o| !o.is_empty());
        if !has_code && !has_outputs {
            return Ok(());
        }
        let sec = self.ensure("Notebook");
        if has_code {
            let Sec { out, flow, .. } = sec;
            flow.code(out, source, Some(language))?;
        }
        let Some(outputs) = outputs else {
            return Ok(());
        };
        for output in outputs {
            let output_type = output
                .get("output_type")
                .and_then(Value::as_str)
                .unwrap_or("");
            match output_type {
                "stream" => {
                    let text = join_text(output.get("text"));
                    let sec = self.ensure("Notebook");
                    let Sec { out, flow, .. } = sec;
                    if build::clean(&text, super::MAX_LABEL_BYTES).len() >= super::MAX_LABEL_BYTES {
                        out.warn(
                            "output_truncated",
                            "a plain output was clipped to 50,000 bytes",
                        );
                    }
                    if !text.trim().is_empty() {
                        flow.paragraph(out, &text)?;
                    }
                }
                "execute_result" | "display_data" | "update_display_data" => {
                    let sec = self.ensure("Notebook");
                    let Sec { out, flow, .. } = sec;
                    let Some(data) = output.get("data").and_then(Value::as_object) else {
                        out.warn("empty_output", "an output has no data");
                        continue;
                    };
                    let active = ["text/html", "application/javascript", "text/javascript"]
                        .iter()
                        .any(|mime| data.contains_key(*mime))
                        || data
                            .keys()
                            .any(|k| k.contains("widget") || k.contains("javascript"));
                    let mut shown = false;
                    if let Some(png) = data.get("image/png").and_then(|v| match v {
                        Value::String(s) => Some(s.clone()),
                        Value::Array(items) => {
                            let mut s = String::new();
                            for item in items {
                                if let Some(part) = item.as_str() {
                                    s.push_str(part);
                                }
                            }
                            Some(s)
                        }
                        _ => None,
                    }) {
                        if let Some((asset, natural)) = decode_base64_image(out, &png) {
                            flow.image(out, &asset, natural, Some("Notebook output"))?;
                            shown = true;
                        }
                    } else if data.contains_key("image/svg+xml") || data.contains_key("image/jpeg")
                    {
                        out.warn(
                            "unsupported_output_image",
                            "only stored PNG output images are imported",
                        );
                    }
                    if !shown && let Some(text) = data.get("text/plain") {
                        let text = join_text(Some(text));
                        if !text.trim().is_empty() {
                            flow.paragraph(out, &text)?;
                            shown = true;
                        }
                    }
                    if active {
                        out.warn(
                            "active_output_suppressed",
                            "HTML, JavaScript or widget output was not rendered",
                        );
                    }
                    if !shown && !active {
                        out.warn("empty_output", "an output had no supported representation");
                    }
                }
                "error" => {
                    let ename = output
                        .get("ename")
                        .and_then(Value::as_str)
                        .unwrap_or("Error");
                    let evalue = output.get("evalue").and_then(Value::as_str).unwrap_or("");
                    let text = if evalue.is_empty() {
                        ename.to_owned()
                    } else {
                        format!("{ename}: {evalue}")
                    };
                    let sec = self.ensure("Notebook");
                    let Sec { out, flow, .. } = sec;
                    flow.paragraph(out, &text)?;
                }
                other => {
                    let sec = self.ensure("Notebook");
                    let Sec { out, .. } = sec;
                    out.warn(
                        "unsupported_output",
                        format!("output type {other} is not imported"),
                    );
                }
            }
        }
        Ok(())
    }
}

fn notebook_image(
    out: &mut Out,
    src: &str,
    attachments: Option<&serde_json::Map<String, Value>>,
) -> Option<(String, [f32; 2])> {
    let src = src.trim();
    if let Some(name) = src.strip_prefix("attachment:") {
        let entries = attachments?.get(name)?.as_object()?;
        let encoded = entries
            .get("image/png")
            .or_else(|| entries.get("image/jpeg"))
            .or_else(|| entries.get("image/webp"))
            .or_else(|| entries.values().next())?
            .as_str()?;
        return decode_base64_image(out, encoded);
    }
    if src.starts_with("data:") {
        let rest = src.strip_prefix("data:")?;
        let (meta, data) = rest.split_once(',')?;
        let mime = meta
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if !matches!(
            mime.as_str(),
            "image/png" | "image/jpeg" | "image/jpg" | "image/webp"
        ) {
            out.warn(
                "unsupported_image",
                "only PNG, JPEG and WebP data images are supported",
            );
            return None;
        }
        if !meta
            .split(';')
            .skip(1)
            .any(|p| p.trim().eq_ignore_ascii_case("base64"))
        {
            out.warn("unsupported_image", "only base64 data images are decoded");
            return None;
        }
        return decode_base64_image(out, data);
    }
    if src.contains("://") || src.starts_with("//") {
        out.warn(
            "external_image_skipped",
            "a markdown image URL was not loaded",
        );
    } else {
        out.warn(
            "image_unavailable",
            "a relative markdown image has no notebook attachment",
        );
    }
    None
}

fn decode_base64_image(out: &mut Out, encoded: &str) -> Option<(String, [f32; 2])> {
    if encoded.len() > MAX_ASSET_BYTES * 2 {
        out.warn(
            "asset_too_large",
            "an embedded image exceeds the asset limit",
        );
        return None;
    }
    let clean: String = encoded
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(clean.as_bytes()) else {
        out.warn("image_unreadable", "an embedded image is not valid base64");
        return None;
    };
    if bytes.len() > MAX_ASSET_BYTES {
        out.warn(
            "asset_too_large",
            "an embedded image exceeds the asset limit",
        );
        return None;
    }
    out.asset(&bytes)
}
