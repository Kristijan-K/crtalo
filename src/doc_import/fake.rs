//! Test-only synthetic reader and in-memory context. It proves the contract end to end without any
//! real format, and it is never registered: [`super::registry::reader_for`] has no path to it.
//!
//! Three units: `u1` clean, `u2` carries an unsupported object with no fallback (must block the unit),
//! `u3` is hidden and holds a group with a child.

use super::api::{
    AssetLookup, BlobStore, EventSink, ReadCtx, Reader, RenderRequest, Rendered, StageSink,
};
use super::capabilities::Caps;
use super::jobs::events::EventKind;
use super::types::*;
use std::collections::HashMap;
use std::sync::Mutex;

pub const UNITS: [(&str, bool); 3] = [("u1", false), ("u2", false), ("u3", true)];

pub struct Synthetic;

impl Reader for Synthetic {
    fn probe(&self, _src: &Snapshot, cx: &ReadCtx) -> Result<Manifest, Fault> {
        let units = UNITS
            .iter()
            .enumerate()
            .map(|(i, (key, hidden))| UnitInfo {
                key: UnitKey::new(key).expect("fixture key"),
                ordinal: i as u32 + 1,
                kind: UnitKind::Slide,
                label: format!("Synthetic {}", i + 1),
                hidden: *hidden,
                size_pt: Some([960.0, 540.0]),
                hints: Hints::default(),
            })
            .collect();
        Ok(Manifest {
            format: Format::Pptx,
            units,
            caps: cx.caps.clone(),
            issues: Vec::new(),
        })
    }

    fn extract(&self, _src: &Snapshot, unit: &UnitSpec, cx: &ReadCtx) -> Result<UnitIR, Fault> {
        cx.check()?;
        let (ordinal, hidden) = UNITS
            .iter()
            .enumerate()
            .find(|(_, (k, _))| *k == unit.key.as_str())
            .map(|(i, (_, h))| (i as u32 + 1, *h))
            .ok_or_else(|| Fault::Malformed("no such synthetic unit".into()))?;
        let mut objects = vec![
            node(
                "box",
                0,
                rect(10.0, 10.0, 200.0, 100.0),
                Payload::Geometry(Primitive {
                    kind: PrimKind::Rect,
                }),
            ),
            node(
                "title",
                1,
                rect(20.0, 20.0, 180.0, 40.0),
                Payload::Text(vec![Paragraph {
                    runs: vec![Run {
                        text: "Synthetic title".into(),
                        family: "Sans".into(),
                        size_pt: 24.0,
                        bold: true,
                        italic: false,
                        color: Some(Srgb([0x1f, 0x2a, 0x44])),
                        link: None,
                    }],
                    ..Paragraph::default()
                }]),
            ),
        ];
        if unit.key.as_str() == "u2" {
            objects.push(node(
                "mystery",
                2,
                rect(300.0, 10.0, 100.0, 100.0),
                Payload::Unsupported {
                    code: IssueCode::UnsupportedObject,
                },
            ));
        }
        if unit.key.as_str() == "u3" {
            objects.push(Node {
                parent_group: None,
                ..node("group", 2, rect(300.0, 300.0, 200.0, 120.0), Payload::Group)
            });
            objects.push(Node {
                parent_group: Some(ObjectKey::new("group").expect("key")),
                ..node(
                    "child",
                    3,
                    rect(310.0, 310.0, 50.0, 50.0),
                    Payload::Geometry(Primitive {
                        kind: PrimKind::Ellipse,
                    }),
                )
            });
        }
        Ok(UnitIR {
            info: UnitInfo {
                key: unit.key.clone(),
                ordinal,
                kind: UnitKind::Slide,
                label: format!("Synthetic {ordinal}"),
                hidden,
                size_pt: Some([960.0, 540.0]),
                hints: Hints::default(),
            },
            extent_pt: [960.0, 540.0],
            objects,
            notes: None,
            reference: None,
            issues: Vec::new(),
        })
    }

    fn render(
        &self,
        _src: &Snapshot,
        req: &RenderRequest,
        cx: &ReadCtx,
    ) -> Result<Rendered, Fault> {
        cx.check()?;
        let key = AssetKey::of(format!("synthetic:{}", req.unit.as_str()).as_bytes());
        Ok(Rendered {
            key,
            pixels: [req.long_edge, req.long_edge / 2],
            point_to_pixel: Affine::IDENTITY,
            renderer: "synthetic 1".into(),
        })
    }
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> RectPt {
    RectPt { x, y, w, h }
}

fn node(key: &str, z: u32, rect: RectPt, data: Payload) -> Node {
    Node {
        key: ObjectKey::new(key).expect("fixture key"),
        z,
        parent_group: None,
        rect,
        transform: Affine::IDENTITY,
        clip: None,
        style: Paint {
            stroke: Some(Srgb([0x1f, 0x2a, 0x44])),
            stroke_width_pt: 1.0,
            ..Paint::default()
        },
        data,
        fallback: None,
    }
}

/// A snapshot with no real bytes behind it: enough for the contract, which never reads the blob here.
pub fn snapshot() -> Snapshot {
    Snapshot {
        id: SourceId::of(b"synthetic deck"),
        name: "synthetic.pptx".into(),
        kind: Format::Pptx,
        size: 14,
        blob: BlobId(1),
    }
}

/// Owns everything a [`ReadCtx`] borrows, so a test can build one in a single line.
pub struct TestCx {
    pub caps: Caps,
    pub cancel: CancelFlag,
    pub blobs: NoBlobs,
    pub stage: MemStage,
    pub events: Recorder,
}

impl Default for TestCx {
    fn default() -> Self {
        TestCx {
            caps: Caps::default(),
            cancel: CancelFlag::new(),
            blobs: NoBlobs,
            stage: MemStage::default(),
            events: Recorder::default(),
        }
    }
}

impl TestCx {
    pub fn read(&self) -> ReadCtx<'_> {
        ReadCtx {
            blobs: &self.blobs,
            stage: &self.stage,
            caps: &self.caps,
            cancel: &self.cancel,
            deadline: None,
            events: &self.events,
        }
    }
}

#[derive(Default)]
pub struct NoBlobs;

impl BlobStore for NoBlobs {
    fn len(&self, _: BlobId) -> Result<u64, Fault> {
        Err(Fault::Io("no blobs in the test context".into()))
    }

    fn read_at(&self, _: BlobId, _: u64, _: &mut [u8]) -> Result<usize, Fault> {
        Err(Fault::Io("no blobs in the test context".into()))
    }
}

/// Staged bytes and their natural size, by content key.
type Staged = HashMap<AssetKey, (Vec<u8>, [f64; 2])>;

/// Keeps bytes in memory, keyed by their content hash.
#[derive(Default)]
pub struct MemStage {
    pub assets: Mutex<Staged>,
}

impl StageSink for MemStage {
    fn put(&self, bytes: &[u8]) -> Result<AssetKey, Fault> {
        let key = AssetKey::of(bytes);
        self.assets
            .lock()
            .map_err(|_| Fault::Internal("stage poisoned".into()))?
            .insert(key, (bytes.to_vec(), [1.0, 1.0]));
        Ok(key)
    }
}

impl AssetLookup for MemStage {
    fn natural(&self, key: &AssetKey) -> Option<[f64; 2]> {
        self.assets.lock().ok()?.get(key).map(|(_, size)| *size)
    }
}

#[derive(Default)]
pub struct Recorder {
    pub events: Mutex<Vec<EventKind>>,
}

impl EventSink for Recorder {
    fn emit(&self, kind: EventKind) {
        if let Ok(mut events) = self.events.lock() {
            events.push(kind);
        }
    }
}

/// The unit spec for a synthetic key, with defaults.
pub fn spec(key: &str) -> UnitSpec {
    UnitSpec {
        key: UnitKey::new(key).expect("fixture key"),
        mode: Mode::Auto,
        conversion: Conversion::Editable,
        ocr: false,
        include_hidden: key == "u3",
    }
}
