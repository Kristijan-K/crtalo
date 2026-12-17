//! Text bodies: paragraphs and runs with property inheritance (spec §5.1 item 2, §5.2).
//!
//! Each run resolves every property independently through this precedence, first set wins:
//! run `a:rPr` → paragraph `a:pPr/a:defRPr` → shape `a:lstStyle` → placeholder inheritance
//! (layout, then master) → master `p:txStyles` for the placeholder family → theme.
//! Theme font references (`+mj-lt`, `+mn-lt`) resolve through the theme; any other `+`
//! reference stays unresolved (`None`) so the caller reports a substitution.

use roxmltree::Node;

use super::color::Scheme;
use super::ir::{Paragraph, Run};
use super::master::{bullet_of, level_from_ppr, rpr_defaults, Bullet, LevelDefaults};
use super::theme::Theme;
use super::xml::{self, NS_A};

/// Inheritance layers for one text body, highest precedence first. Each layer holds nine
/// list levels. Callers build them from the shape, its placeholder and the master.
pub struct TextCtx<'a> {
    pub layers: &'a [Vec<LevelDefaults>],
    pub scheme: &'a Scheme,
    pub theme: &'a Theme,
}

/// Reads `p:txBody` (or `c:rich`-style `a:txBody`) into paragraphs.
pub fn paragraphs(body: Node<'_, '_>, ctx: &TextCtx<'_>) -> Vec<Paragraph> {
    let mut out = Vec::new();
    let mut autonum = [0u32; 9];
    for p in xml::children(body, NS_A, "p") {
        let ppr = xml::child(p, NS_A, "pPr");
        let level = ppr
            .and_then(|n| xml::int_attr(n, "lvl").ok().flatten())
            .map_or(0, |v| v.clamp(0, 8));
        let level_idx = usize::try_from(level).unwrap_or(0);
        let para_defaults = ppr.map(|n| level_from_ppr(n, ctx.scheme)).unwrap_or_default();
        let inherited_align = ctx
            .layers
            .iter()
            .filter_map(|l| l.get(level_idx))
            .find_map(|d| d.align.clone());
        let explicit_bullet = ppr.and_then(bullet_of);
        let inherited_bullet = ctx
            .layers
            .iter()
            .filter_map(|l| l.get(level_idx))
            .find_map(|d| d.bullet.clone());
        let bullet = bullet_prefix(explicit_bullet.or(inherited_bullet), &mut autonum[level_idx]);
        for c in &mut autonum[level_idx + 1..] {
            *c = 0;
        }

        let mut runs = Vec::new();
        for child in p.children().filter(roxmltree::Node::is_element) {
            match child.tag_name().name() {
                "r" | "fld" => runs.push(run(child, &para_defaults, level_idx, ctx)),
                "br" => runs.push(break_run(child, &para_defaults, level_idx, ctx)),
                _ => {} // endParaRPr and other non-text children carry no content
            }
        }
        out.push(Paragraph {
            level: u8::try_from(level).unwrap_or(0),
            align: para_defaults.align.clone().or(inherited_align),
            bullet,
            runs,
        });
    }
    out
}

fn run(
    node: Node<'_, '_>,
    para: &LevelDefaults,
    level: usize,
    ctx: &TextCtx<'_>,
) -> Run {
    let text: String = xml::child(node, NS_A, "t")
        .map(|t| t.text().unwrap_or_default().to_string())
        .unwrap_or_default();
    let explicit = xml::child(node, NS_A, "rPr")
        .map(|r| rpr_defaults(r, ctx.scheme))
        .unwrap_or_default();
    let merged = merge(&[&explicit, para], level, ctx);
    Run {
        text,
        size_pt: merged.size_pt,
        bold: merged.bold.unwrap_or(false),
        italic: merged.italic.unwrap_or(false),
        color: merged.color,
        family: family(merged.latin.as_deref(), ctx.theme),
    }
}

fn break_run(node: Node<'_, '_>, para: &LevelDefaults, level: usize, ctx: &TextCtx<'_>) -> Run {
    let explicit = xml::child(node, NS_A, "rPr")
        .map(|r| rpr_defaults(r, ctx.scheme))
        .unwrap_or_default();
    let merged = merge(&[&explicit, para], level, ctx);
    Run {
        text: "\n".to_string(),
        size_pt: merged.size_pt,
        bold: merged.bold.unwrap_or(false),
        italic: merged.italic.unwrap_or(false),
        color: merged.color,
        family: family(merged.latin.as_deref(), ctx.theme),
    }
}

/// First-set-wins merge over the explicit layers, then the inheritance layers for `level`.
fn merge(explicit: &[&LevelDefaults], level: usize, ctx: &TextCtx<'_>) -> LevelDefaults {
    let mut out = LevelDefaults::default();
    let inherited = ctx.layers.iter().filter_map(|l| l.get(level));
    for layer in explicit.iter().copied().chain(inherited) {
        out.size_pt = out.size_pt.or(layer.size_pt);
        out.bold = out.bold.or(layer.bold);
        out.italic = out.italic.or(layer.italic);
        out.color = out.color.or(layer.color);
        if out.latin.is_none() {
            out.latin.clone_from(&layer.latin);
        }
    }
    out
}

/// Resolves a Latin family reference. Literal names pass through; theme references map to
/// the theme font; anything else starting with `+` is unknown and stays unresolved.
pub fn family(name: Option<&str>, theme: &Theme) -> Option<String> {
    match name? {
        "+mj-lt" => theme.major_latin.clone(),
        "+mn-lt" => theme.minor_latin.clone(),
        n if n.starts_with('+') => None,
        n => Some(n.to_string()),
    }
}

/// Bullet or number prefix for one paragraph, from its own properties or an inherited level.
/// `None` means no visible bullet.
fn bullet_prefix(bullet: Option<Bullet>, counter: &mut u32) -> Option<String> {
    match bullet? {
        Bullet::None => None,
        Bullet::Char(c) => Some(format!("{c} ")),
        Bullet::AutoNum(kind) => {
            *counter += 1;
            let n = *counter;
            Some(match kind.as_str() {
                "arabicParenR" | "arabicParenBoth" => format!("{n}) "),
                "romanLcPeriod" => format!("{} ", roman(n, false)),
                // Other numbering schemes are rendered as arabic and reported by the caller.
                _ => format!("{n}. "),
            })
        }
    }
}

fn roman(n: u32, upper: bool) -> String {
    const TABLE: [(u32, &str); 13] = [
        (1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"),
        (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i"),
    ];
    let mut rest = n;
    let mut out = String::new();
    for (v, s) in TABLE {
        while rest >= v {
            out.push_str(s);
            rest -= v;
        }
    }
    if upper { out.to_uppercase() } else { out }
}
