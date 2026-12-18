//! A fake backend for tests of the Smart Import window. It is compiled for tests only, so no build a
//! person runs can produce fake imports. It makes a five-unit deck with one hidden slide, and it can be
//! told to fail, to fail once (so a retry succeeds), to block Apply, or to refuse the probe.
use std::collections::HashSet;
use std::path::Path;
use std::sync::Mutex;

use crate::app::doc_import::bridge::{
    Additions, Cancel, ConvertOptions, Fault, ImportBackend, Issue, Mode, Probe, RedrawOptions,
    RenderedReference, Severity, SourceFormat, SourceToken, StagedAsset, UnitInfo, UnitKind,
};
use crate::scene::{Element, ImageData};

/// The units the fake probe reports, in source order. The third is hidden.
pub fn units() -> Vec<UnitInfo> {
    let titles = ["Title", "Agenda", "Backup", "Results", "Next steps"];
    titles
        .iter()
        .enumerate()
        .map(|(i, title)| UnitInfo {
            key: format!("s{}", i + 1),
            ordinal: i as u32 + 1,
            kind: UnitKind::Slide,
            label: (*title).into(),
            hidden: i == 2,
            size_pt: Some([960.0, 540.0]),
            objects: 2,
        })
        .collect()
}

#[derive(Default)]
pub struct FakeBackend {
    /// Units whose automatic conversion always fails.
    pub fail_always: Vec<String>,
    /// Units whose automatic conversion fails on the first try only.
    pub fail_once: Vec<String>,
    /// Units whose AI redraw fails.
    pub fail_redraw: Vec<String>,
    /// Units whose conversion reports a Block issue.
    pub block: Vec<String>,
    /// When set, the probe fails with this message.
    pub probe_error: Option<String>,
    /// When set, the backend says it is not available in this build.
    pub unavailable: bool,
    /// When set, each unit carries an image element that uses this staged asset.
    pub asset: Option<StagedAsset>,
    /// When set, the unit's Original preview is rendered from this staged image.
    pub reference: Option<StagedAsset>,
    /// Whether AI redraw is offered.
    pub redraw: bool,
    /// The conversions run, in order, as "key:mode:scenes:notes".
    pub calls: Mutex<Vec<String>>,
    /// Sources released through `discard`.
    pub discarded: Mutex<Vec<SourceToken>>,
    pub(crate) tried_once: Mutex<HashSet<String>>,
}

impl FakeBackend {
    pub fn ready() -> Self {
        Self {
            redraw: true,
            ..Self::default()
        }
    }

    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

/// The elements one unit converts to: a box and a title per unit, plus a scene when asked.
fn elements_for(key: &str, prefix: &str, options: ConvertOptions) -> Vec<Element> {
    let mut out = Vec::new();
    let mut bx = Element::new("rect", 0.0, 0.0);
    bx.id = format!("{prefix}{key}-box");
    bx.w = 640.0;
    bx.h = 360.0;
    out.push(bx);
    let mut title = Element::new("text", 40.0, 40.0);
    title.id = format!("{prefix}{key}-title");
    title.label = Some(format!("{key} title"));
    out.push(title);
    if options.scenes {
        let mut scene = Element::new("scene", 0.0, 0.0);
        scene.id = format!("{prefix}{key}-scene");
        scene.w = 640.0;
        scene.h = 360.0;
        out.push(scene);
    }
    out
}

fn image_for(key: &str, prefix: &str, asset: &StagedAsset) -> Element {
    let mut image = Element::new("image", 80.0, 80.0);
    image.id = format!("{prefix}{key}-image");
    image.w = 160.0;
    image.h = 100.0;
    image.image = Some(ImageData {
        asset: asset.name.clone(),
        natural: [160.0, 100.0],
        ..ImageData::default()
    });
    image
}

impl ImportBackend for FakeBackend {
    fn available(&self) -> bool {
        !self.unavailable
    }

    fn redraw_available(&self) -> bool {
        self.redraw
    }

    fn probe(&self, _path: &Path, cancel: &Cancel) -> Result<Probe, Fault> {
        if cancel.is_cancelled() {
            return Err(Fault::Cancelled);
        }
        if let Some(message) = &self.probe_error {
            return Err(Fault::Failed(message.clone()));
        }
        Ok(Probe {
            source: SourceToken(7),
            name: "deck.pptx".into(),
            format: SourceFormat::Pptx,
            bytes: 4096,
            units: units(),
            issues: Vec::new(),
        })
    }

    fn convert(
        &self,
        _source: SourceToken,
        unit: &str,
        mode: Mode,
        options: ConvertOptions,
        redraw: Option<&RedrawOptions>,
        cancel: &Cancel,
    ) -> Result<Additions, Fault> {
        if cancel.is_cancelled() {
            return Err(Fault::Cancelled);
        }
        self.calls.lock().unwrap().push(format!(
            "{unit}:{}:{}:{}",
            match mode {
                Mode::Automatic => "auto",
                Mode::Redraw => "redraw",
            },
            options.scenes,
            options.notes
        ));
        match mode {
            Mode::Automatic => {
                if self.fail_always.iter().any(|u| u == unit) {
                    return Err(Fault::Failed(format!("{unit} could not be read")));
                }
                if self.fail_once.iter().any(|u| u == unit)
                    && self.tried_once.lock().unwrap().insert(unit.to_owned())
                {
                    return Err(Fault::Failed(format!("{unit} failed once")));
                }
                let mut issues = Vec::new();
                if self.block.iter().any(|u| u == unit) {
                    issues.push(Issue {
                        code: "unreadable_text".into(),
                        severity: Severity::Block,
                        unit: Some(unit.into()),
                        count: 1,
                        detail: format!("Text on {unit} cannot be read safely"),
                    });
                }
                let mut elements = elements_for(unit, "", options);
                let mut assets = Vec::new();
                if let Some(asset) = &self.asset {
                    elements.push(image_for(unit, "", asset));
                    assets.push(asset.clone());
                }
                Ok(Additions {
                    unit: unit.into(),
                    elements,
                    assets,
                    issues,
                })
            }
            Mode::Redraw => {
                let Some(_options) = redraw else {
                    return Err(Fault::Failed("No redraw options were given".into()));
                };
                if self.fail_redraw.iter().any(|u| u == unit) {
                    return Err(Fault::Failed(
                        "The agent did not finish within 180 s".into(),
                    ));
                }
                let mut elements = elements_for(unit, "ai-", options);
                let mut assets = Vec::new();
                if let Some(asset) = &self.asset {
                    elements.push(image_for(unit, "ai-", asset));
                    assets.push(asset.clone());
                }
                Ok(Additions {
                    unit: unit.into(),
                    elements,
                    assets,
                    issues: vec![Issue {
                        code: "ai_redrawn".into(),
                        severity: Severity::Info,
                        unit: Some(unit.into()),
                        count: 1,
                        detail: "Redrawn with AI".into(),
                    }],
                })
            }
        }
    }

    fn reference(
        &self,
        _source: SourceToken,
        _unit: &str,
        cancel: &Cancel,
    ) -> Result<RenderedReference, Fault> {
        if cancel.is_cancelled() {
            return Err(Fault::Cancelled);
        }
        match &self.reference {
            Some(asset) => Ok(RenderedReference {
                asset: asset.clone(),
                pixels: [160, 90],
                renderer: "fake renderer".into(),
            }),
            None => Err(Fault::Unavailable(
                "Original not rendered: this test backend has no reference renderer".into(),
            )),
        }
    }

    fn discard(&self, source: SourceToken) {
        self.discarded.lock().unwrap().push(source);
    }
}
