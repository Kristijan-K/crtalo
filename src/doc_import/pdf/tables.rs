//! Rules and table inference (D22). A table is accepted only when a complete grid of rules bounds
//! its cells and every text run lies unambiguously inside one cell. Otherwise the rules stay as
//! primitives and the text stays as text.

use super::display::{PathObj, RectPt};
use super::text::Run;

/// Thin lines shorter than this are not rules.
const MIN_RULE_LEN: f64 = 6.0;
/// Maximum thickness for a line to count as a rule.
const MAX_RULE_THICKNESS: f64 = 1.5;
/// Merge tolerance for rule positions and edge coverage.
const TOL: f64 = 1.5;
/// Largest number of rules considered; beyond this table detection is skipped.
const MAX_RULES: usize = 5_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub bbox: RectPt,
    pub horizontal: bool,
    pub thickness: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub bbox: RectPt,
    /// Column boundaries (x), ascending, including both outer edges.
    pub xs: Vec<f64>,
    /// Row boundaries (y), ascending, including both outer edges.
    pub ys: Vec<f64>,
    /// `rows × cols` cell texts, top-left first.
    pub cells: Vec<Vec<String>>,
    /// Indices into the run list that were placed in cells.
    pub run_ids: Vec<usize>,
    /// Earliest paint order of the content placed in this table.
    pub order: u32,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Detected {
    pub rules: Vec<Rule>,
    pub tables: Vec<Table>,
    /// Table candidates rejected because a run crossed a grid line or the grid was incomplete.
    pub rejected: u32,
    /// Indices of runs placed in accepted tables.
    pub consumed: Vec<usize>,
}

pub fn detect(paths: &[PathObj], runs: &[Run]) -> Detected {
    let mut out = Detected::default();
    for p in paths.iter().filter(|p| p.straight_axis && (p.fill || p.stroke)) {
        let [x0, y0, x1, y1] = p.bbox;
        let (w, h) = (x1 - x0, y1 - y0);
        if h <= MAX_RULE_THICKNESS && w >= MIN_RULE_LEN {
            out.rules.push(Rule { bbox: p.bbox, horizontal: true, thickness: h });
        } else if w <= MAX_RULE_THICKNESS && h >= MIN_RULE_LEN {
            out.rules.push(Rule { bbox: p.bbox, horizontal: false, thickness: w });
        }
    }
    if out.rules.len() < 4 || out.rules.len() > MAX_RULES {
        return out;
    }

    // Connected clusters of rules (touching within TOL) are candidate tables.
    let n = out.rules.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for i in 0..n {
        for j in i + 1..n {
            if touches(&out.rules[i].bbox, &out.rules[j].bbox) {
                let (a, b) = (find(&mut parent, i), find(&mut parent, j));
                parent[a] = b;
            }
        }
    }
    let mut clusters: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
    for i in 0..n {
        let r = find(&mut parent, i);
        clusters.entry(r).or_default().push(i);
    }

    let mut consumed = vec![false; runs.len()];
    for members in clusters.values() {
        let rules: Vec<&Rule> = members.iter().map(|&i| &out.rules[i]).collect();
        let hs: Vec<&Rule> = rules.iter().copied().filter(|r| r.horizontal).collect();
        let vs: Vec<&Rule> = rules.iter().copied().filter(|r| !r.horizontal).collect();
        if hs.len() < 2 || vs.len() < 2 {
            continue;
        }
        let ys = cluster_positions(hs.iter().map(|r| (r.bbox[1] + r.bbox[3]) / 2.0).collect());
        let xs = cluster_positions(vs.iter().map(|r| (r.bbox[0] + r.bbox[2]) / 2.0).collect());
        if ys.len() < 2 || xs.len() < 2 {
            continue;
        }
        let rows = ys.len() - 1;
        let cols = xs.len() - 1;
        let bounded = count_bounded(&hs, &vs, &xs, &ys);
        if bounded * 10 < rows * cols * 9 {
            out.rejected += 1;
            continue;
        }
        let bbox = [xs[0], ys[0], xs[cols], ys[rows]];
        let mut cells: Vec<Vec<(f64, f64, String)>> = vec![Vec::new(); rows * cols];
        let mut ids = Vec::new();
        let mut ambiguous = false;
        for (ri, run) in runs.iter().enumerate() {
            if consumed[ri] || !run.is_horizontal() {
                continue;
            }
            let (rx0, ry0, rx1, ry1) = (run.bbox[0], run.bbox[1], run.bbox[2], run.bbox[3]);
            let (cx, cy) = ((rx0 + rx1) / 2.0, (ry0 + ry1) / 2.0);
            if cx < bbox[0] || cx > bbox[2] || cy < bbox[1] || cy > bbox[3] {
                continue;
            }
            let crosses = xs.iter().any(|&x| rx0 + 0.5 < x && x < rx1 - 0.5) || ys.iter().any(|&y| ry0 + 0.5 < y && y < ry1 - 0.5);
            if crosses {
                ambiguous = true;
                break;
            }
            let c = (0..cols).find(|&c| xs[c] <= cx && cx < xs[c + 1]).unwrap_or(cols - 1);
            let r = (0..rows).find(|&r| ys[r] <= cy && cy < ys[r + 1]).unwrap_or(rows - 1);
            cells[r * cols + c].push((ry0, rx0, run.text.clone()));
            ids.push(ri);
        }
        if ambiguous {
            out.rejected += 1;
            continue;
        }
        for id in &ids {
            consumed[*id] = true;
        }
        let grid: Vec<Vec<String>> = (0..rows)
            .map(|r| {
                (0..cols)
                    .map(|c| {
                        let mut v = std::mem::take(&mut cells[r * cols + c]);
                        v.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
                        v.into_iter().map(|t| t.2).collect::<Vec<_>>().join(" ")
                    })
                    .collect()
            })
            .collect();
        let table_order = ids.iter().filter_map(|&ri| runs.get(ri).map(|r| r.order)).min().unwrap_or(0);
        out.tables.push(Table { bbox, xs: xs.clone(), ys: ys.clone(), cells: grid, run_ids: ids, order: table_order });
    }
    out.consumed = consumed.iter().enumerate().filter(|(_, c)| **c).map(|(i, _)| i).collect();
    out
}

fn touches(a: &RectPt, b: &RectPt) -> bool {
    a[0] - TOL <= b[2] && b[0] - TOL <= a[2] && a[1] - TOL <= b[3] && b[1] - TOL <= a[3]
}

/// Sorts positions and merges values within TOL of each other.
fn cluster_positions(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(|a, b| a.total_cmp(b));
    let mut out: Vec<(f64, usize)> = Vec::new();
    for x in v {
        match out.last_mut() {
            Some((sum, n)) if x - (*sum / *n as f64) <= TOL => {
                *sum += x;
                *n += 1;
            }
            _ => out.push((x, 1)),
        }
    }
    out.into_iter().map(|(s, n)| s / n as f64).collect()
}

/// Cells whose four edges are all covered by rules spanning the cell.
fn count_bounded(hs: &[&Rule], vs: &[&Rule], xs: &[f64], ys: &[f64]) -> usize {
    let h_covers = |y: f64, x0: f64, x1: f64| {
        hs.iter().any(|r| {
            ((r.bbox[1] + r.bbox[3]) / 2.0 - y).abs() <= TOL && r.bbox[0] <= x0 + TOL && r.bbox[2] >= x1 - TOL
        })
    };
    let v_covers = |x: f64, y0: f64, y1: f64| {
        vs.iter().any(|r| ((r.bbox[0] + r.bbox[2]) / 2.0 - x).abs() <= TOL && r.bbox[1] <= y0 + TOL && r.bbox[3] >= y1 - TOL)
    };
    let mut n = 0usize;
    for r in 0..ys.len() - 1 {
        for c in 0..xs.len() - 1 {
            let (x0, x1, y0, y1) = (xs[c], xs[c + 1], ys[r], ys[r + 1]);
            if h_covers(y0, x0, x1) && h_covers(y1, x0, x1) && v_covers(x0, y0, y1) && v_covers(x1, y0, y1) {
                n += 1;
            }
        }
    }
    n
}
