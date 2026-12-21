//! The Stamps popover: each stamp with a small preview, to place at the pointer, rename or delete.
use super::{Palette, button, panel, small, title};
use crate::app::AppState;
use crate::geometry;
use crate::render::{self, RenderContext};
use crate::scene::Viewport;
use rune::{El, col, el, row};

const PREVIEW: [f32; 2] = [72.0, 52.0];

pub(super) fn popover(s: &AppState, p: &Palette, w: f32, h: f32) -> El {
    let mut body = col().key("stamps-list").gap(6.0).w_full();
    if s.stamps.is_empty() {
        body = body.child(super::muted_wrap(
            p,
            "No stamps yet. Select something and press Ctrl+Alt+K.",
        ));
    }
    for stamp in &s.stamps {
        body = body.child(stamp_row(stamp, p));
    }
    let y = 20.0 + p.sp(76.0).max(60.0);
    let pop_w = p.sp(340.0).max(260.0).min((w - 16.0).max(200.0));
    let x = 24.0_f32.min((w - pop_w - 8.0).max(8.0));
    panel(p)
        .key("stamps")
        .absolute(x, y)
        .w(pop_w)
        .max_h((h - y - 10.0).max(80.0))
        .padding(p.sp(14.0).max(10.0))
        .gap(p.sp(10.0).max(6.0))
        .child(small(p, "STAMPS"))
        .child(title(p, "Place a saved drawing"))
        .child(super::muted_wrap(p, "Click a stamp to place it where the pointer was."))
        .child(super::scroll_body("stamps-scroll", body))
        .on_press(|_: &mut AppState| {})
}

fn stamp_row(stamp: &crate::stamps::Stamp, p: &Palette) -> El {
    let slug = stamp.slug.clone();
    let edit = slug.clone();
    let rename = slug.clone();
    let delete = slug.clone();
    let place = slug.clone();
    // The stamp's preview and details, then its actions on a line of their own, so a narrow
    // popover keeps the details readable.
    let details = row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(preview(stamp, p))
        .child(
            col().grow(1.0).shrink().gap(2.0).child(
                col()
                    .w_full()
                    .child(small(p, stamp.name.clone()).truncate())
                    .child(small(
                        p,
                        format!("{} × {}", stamp.size[0].round(), stamp.size[1].round()),
                    ))
                    .child(
                        small(p, stamp.detail.clone())
                            .truncate()
                            .key(format!("stamp-{slug}-detail")),
                    )
                    .child(palette_row(
                        p,
                        &stamp.palette,
                        &format!("stamp-{slug}-swatch"),
                    )),
            ),
        );
    let actions = row()
        .w_full()
        .gap(6.0)
        .child(
            button(p, "Edit", false)
                .key(format!("stamp-edit-{slug}"))
                .help("Rename this stamp's colours and change their defaults")
                .on_press(move |s: &mut AppState| s.begin_edit_stamp_palette(&edit)),
        )
        .child(
            button(p, "Rename", false)
                .key(format!("stamp-rename-{slug}"))
                .on_press(move |s: &mut AppState| s.begin_rename_stamp(&rename)),
        )
        .child(
            button(p, "Delete", false)
                .key(format!("stamp-delete-{slug}"))
                .on_press(move |s: &mut AppState| s.delete_stamp(&delete)),
        );
    col()
        .key(format!("stamp-{}", stamp.slug))
        .w_full()
        .gap(8.0)
        .padding(6.0)
        .radius(8.0)
        .fill(p.wash)
        .role("menuitem")
        .label(stamp.name.clone())
        .focusable(true)
        .on_press(move |s: &mut AppState| s.insert_stamp(&place))
        .child(details)
        .child(actions)
}

/// A row of the palette's colours, one swatch per entry, keyed `<key>-<index>`. An empty palette
/// is an empty row, so a stamp without colours has nothing to show.
pub(super) fn palette_row(p: &Palette, palette: &[crate::stamps::PaletteEntry], key: &str) -> El {
    let mut strip = row().gap(4.0).items_center();
    for (i, entry) in palette.iter().enumerate() {
        let fill = rune::color::hex(&entry.color).unwrap_or(p.wash);
        strip = strip.child(
            el().key(format!("{key}-{i}"))
                .label(entry.name.clone())
                .w(12.0)
                .h(12.0)
                .radius(3.0)
                .fill(fill)
                .border(1.0, p.border),
        );
    }
    strip
}

/// The stamp scaled to fit the preview box, drawn with the document renderer.
fn preview(stamp: &crate::stamps::Stamp, p: &Palette) -> El {
    let mut document = stamp.document.clone();
    let mut viewport = Viewport::default();
    if let Some(b) = geometry::content_bounds(&document, |_| true) {
        let width = (b[2] - b[0]).max(1.0);
        let height = (b[3] - b[1]).max(1.0);
        let zoom = ((PREVIEW[0] - 8.0) / width)
            .min((PREVIEW[1] - 8.0) / height)
            .min(2.0);
        viewport.zoom = zoom;
        viewport.pan_x = 4.0 - b[0] * zoom;
        viewport.pan_y = 4.0 - b[1] * zoom;
    }
    document.viewport = viewport.clone();
    let context = RenderContext::new(&viewport, PREVIEW, p.dark, &stamp.assets);
    let layer = render::document(
        el().key(format!("stamp-preview-{}", stamp.slug))
            .absolute(0.0, 0.0)
            .size(PREVIEW[0], PREVIEW[1]),
        &document,
        &context,
    );
    el().size(PREVIEW[0], PREVIEW[1])
        .radius(6.0)
        .fill(p.panel)
        .child(layer)
}
