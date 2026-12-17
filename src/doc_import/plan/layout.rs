//! Deterministic placement (F11 helper): row-major grid with maximum per-track extents or one
//! vertical column, top-left aligned at the anchor, with 80 world-unit gutters by default.

use crate::doc_import::api::HostLimits;
use crate::doc_import::types::{Fault, Layout};
use crate::scene::Element;

/// The design's default gutter between placed units, in world units.
pub const DEFAULT_GUTTER: f64 = 80.0;

/// The number of columns a layout uses for `count` units (`Layout::Vertical` is always 1).
pub fn columns_for(layout: &Layout, count: usize) -> Result<usize, Fault> {
    match layout {
        Layout::Vertical => Ok(1),
        Layout::Grid { columns } => {
            if *columns == 0 {
                return Err(Fault::Malformed(
                    "a grid layout needs at least one column".into(),
                ));
            }
            Ok(usize::try_from(*columns)
                .unwrap_or(usize::MAX)
                .min(count.max(1)))
        }
    }
}

/// Places unit sizes (world units) in a deterministic grid or vertical layout. Returns each
/// unit's top-left position in row-major order, starting at `anchor`.
pub fn place(
    sizes: &[[f64; 2]],
    layout: &Layout,
    anchor: [f64; 2],
) -> Result<Vec<[f64; 2]>, Fault> {
    place_with_gutter(sizes, layout, anchor, DEFAULT_GUTTER)
}

/// [`place`] with an explicit non-negative gutter.
pub fn place_with_gutter(
    sizes: &[[f64; 2]],
    layout: &Layout,
    anchor: [f64; 2],
    gutter: f64,
) -> Result<Vec<[f64; 2]>, Fault> {
    if !anchor.iter().all(|v| v.is_finite()) || !gutter.is_finite() || gutter < 0.0 {
        return Err(Fault::Malformed(
            "placement anchor and gutter must be finite and the gutter non-negative".into(),
        ));
    }
    for size in sizes {
        if !size.iter().all(|v| v.is_finite()) || size[0] < 0.0 || size[1] < 0.0 {
            return Err(Fault::Malformed(
                "unit sizes must be finite and non-negative".into(),
            ));
        }
    }
    let columns = columns_for(layout, sizes.len())?;
    if sizes.is_empty() {
        return Ok(Vec::new());
    }
    let rows = sizes.len().div_ceil(columns);
    let mut col_w = vec![0.0f64; columns];
    let mut row_h = vec![0.0f64; rows];
    for (index, size) in sizes.iter().enumerate() {
        let col = index % columns;
        let row = index / columns;
        col_w[col] = col_w[col].max(size[0]);
        row_h[row] = row_h[row].max(size[1]);
    }
    let mut col_x = vec![0.0f64; columns];
    let mut x = anchor[0];
    for (col, width) in col_w.iter().enumerate() {
        col_x[col] = x;
        x = x + width + gutter;
        if !x.is_finite() {
            return Err(Fault::Malformed("the placement grid overflows".into()));
        }
    }
    let mut row_y = vec![0.0f64; rows];
    let mut y = anchor[1];
    for (row, height) in row_h.iter().enumerate() {
        row_y[row] = y;
        y = y + height + gutter;
        if !y.is_finite() {
            return Err(Fault::Malformed("the placement grid overflows".into()));
        }
    }
    Ok(sizes
        .iter()
        .enumerate()
        .map(|(index, _)| [col_x[index % columns], row_y[index / columns]])
        .collect())
}

/// The union `[left, top, right, bottom]` of placed top-left positions and sizes.
pub fn placed_bounds(positions: &[[f64; 2]], sizes: &[[f64; 2]]) -> Option<[f64; 4]> {
    if positions.is_empty() || positions.len() != sizes.len() {
        return None;
    }
    let mut bounds = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for (position, size) in positions.iter().zip(sizes) {
        if !position.iter().all(|v| v.is_finite())
            || !size.iter().all(|v| v.is_finite())
            || size[0] < 0.0
            || size[1] < 0.0
        {
            return None;
        }
        bounds[0] = bounds[0].min(position[0]);
        bounds[1] = bounds[1].min(position[1]);
        bounds[2] = bounds[2].max(position[0] + size[0]);
        bounds[3] = bounds[3].max(position[1] + size[1]);
    }
    Some(bounds)
}

/// World rectangles `[left, top, right, bottom]` for placed units.
pub fn placed_rects(positions: &[[f64; 2]], sizes: &[[f64; 2]]) -> Result<Vec<[f64; 4]>, Fault> {
    if positions.len() != sizes.len() {
        return Err(Fault::Internal(
            "placement positions and sizes have different lengths".into(),
        ));
    }
    positions
        .iter()
        .zip(sizes)
        .map(|(position, size)| {
            if !position.iter().all(|v| v.is_finite())
                || !size.iter().all(|v| v.is_finite())
                || size[0] < 0.0
                || size[1] < 0.0
            {
                return Err(Fault::Malformed(
                    "placed unit has a non-finite or negative extent".into(),
                ));
            }
            let rect = [
                position[0],
                position[1],
                position[0] + size[0],
                position[1] + size[1],
            ];
            if !rect.iter().all(|v| v.is_finite()) {
                return Err(Fault::Malformed("placed unit overflows".into()));
            }
            Ok(rect)
        })
        .collect()
}

/// Translates elements by a world offset, refusing non-finite or over-limit coordinates.
pub fn translate_elements(
    elements: &mut [Element],
    offset: [f64; 2],
    limits: &HostLimits,
) -> Result<(), Fault> {
    if !offset.iter().all(|v| v.is_finite()) {
        return Err(Fault::Malformed(
            "the translation offset is not finite".into(),
        ));
    }
    for element in elements {
        let x = f64::from(element.x) + offset[0];
        let y = f64::from(element.y) + offset[1];
        if !x.is_finite()
            || !y.is_finite()
            || x.abs() > limits.max_coord
            || y.abs() > limits.max_coord
            || x.abs() > f64::from(f32::MAX)
            || y.abs() > f64::from(f32::MAX)
        {
            return Err(Fault::Budget(format!(
                "element {} would exceed the coordinate limit of {}",
                element.id, limits.max_coord
            )));
        }
        element.x = x as f32;
        element.y = y as f32;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_places_max_track_extents_row_major_with_default_gutter() {
        let sizes = [
            [100.0, 50.0],
            [200.0, 80.0],
            [120.0, 30.0],
            [140.0, 90.0],
            [60.0, 40.0],
        ];
        let positions = place(&sizes, &Layout::Grid { columns: 3 }, [10.0, 20.0]).unwrap();
        // Columns (row-major): max(100, 140)=140, max(200, 60)=200, 120; rows: 80, 90.
        assert_eq!(positions[0], [10.0, 20.0]);
        assert_eq!(positions[1], [10.0 + 140.0 + 80.0, 20.0]);
        assert_eq!(positions[2], [10.0 + 140.0 + 80.0 + 200.0 + 80.0, 20.0]);
        assert_eq!(positions[3], [10.0, 20.0 + 80.0 + 80.0]);
        assert_eq!(positions[4], [10.0 + 140.0 + 80.0, 20.0 + 80.0 + 80.0]);
        assert_eq!(
            placed_bounds(&positions, &sizes),
            Some([
                10.0,
                20.0,
                10.0 + 140.0 + 80.0 + 200.0 + 80.0 + 120.0,
                20.0 + 80.0 + 80.0 + 90.0
            ])
        );
    }

    #[test]
    fn vertical_places_one_unit_per_row_and_grid_caps_columns_at_count() {
        let sizes = [[100.0, 50.0], [100.0, 30.0], [100.0, 70.0]];
        let vertical = place(&sizes, &Layout::Vertical, [0.0, 0.0]).unwrap();
        assert_eq!(vertical, vec![[0.0, 0.0], [0.0, 130.0], [0.0, 240.0]]);
        let wide = place(&sizes, &Layout::Grid { columns: 10 }, [0.0, 0.0]).unwrap();
        assert_eq!(wide, vec![[0.0, 0.0], [180.0, 0.0], [360.0, 0.0]]);
    }

    #[test]
    fn invalid_layout_inputs_and_coordinates_are_refused() {
        assert!(place(&[[1.0, 1.0]], &Layout::Grid { columns: 0 }, [0.0, 0.0]).is_err());
        assert!(place(&[[-1.0, 1.0]], &Layout::Vertical, [0.0, 0.0]).is_err());
        assert!(place(&[[1.0, 1.0]], &Layout::Vertical, [f64::NAN, 0.0]).is_err());
        let mut e = Element::new("rect", 0.0, 0.0);
        e.x = 0.0;
        e.y = 0.0;
        let limits = HostLimits {
            max_coord: 100.0,
            ..HostLimits::default()
        };
        assert!(translate_elements(std::slice::from_mut(&mut e), [500.0, 0.0], &limits).is_err());
        translate_elements(std::slice::from_mut(&mut e), [10.0, -5.0], &limits).unwrap();
        assert_eq!((e.x, e.y), (10.0, -5.0));
    }
}
