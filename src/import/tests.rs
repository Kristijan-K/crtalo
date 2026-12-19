use super::*;
/// An SVG of elements, for looking at layouts without the app.
pub fn svg(elements: &[Element]) -> String {
    let b = build::extent(elements);
    let mut out = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='{} {} {} {}' width='{}' height='{}' font-family='Noto Sans'>\n<rect x='{}' y='{}' width='100%' height='100%' fill='#fbfbfd'/>",
        b[0] - 20.0,
        b[1] - 20.0,
        b[2] + 40.0,
        b[3] + 40.0,
        b[2] + 40.0,
        b[3] + 40.0,
        b[0] - 20.0,
        b[1] - 20.0
    );
    let esc = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let ink = |c: &str| match c {
        "auto" => "#20243a".to_owned(),
        "transparent" => "none".to_owned(),
        c => c.to_owned(),
    };
    for e in elements {
        let s = &e.style;
        let dash = match s.dash {
            crate::scene::Dash::Solid => "",
            crate::scene::Dash::Dashed => "stroke-dasharray='6 4'",
            crate::scene::Dash::Dotted => "stroke-dasharray='2 4'",
        };
        let paint = format!(
            "fill='{}' stroke='{}' stroke-width='{}' opacity='{}' {dash}",
            ink(&s.fill),
            ink(&s.stroke),
            s.stroke_width,
            s.opacity
        );
        let points: Vec<[f32; 2]> = e.points.iter().map(|p| [p[0] + e.x, p[1] + e.y]).collect();
        let list = points
            .iter()
            .map(|p| format!("{:.1},{:.1}", p[0], p[1]))
            .collect::<Vec<_>>()
            .join(" ");
        let size = s.font_size.unwrap_or(14.0);
        match e.kind.as_str() {
            "ellipse" => {
                out += &format!(
                    "<ellipse cx='{}' cy='{}' rx='{}' ry='{}' {paint}/>\n",
                    e.x + e.w / 2.0,
                    e.y + e.h / 2.0,
                    e.w / 2.0,
                    e.h / 2.0
                )
            }
            "diamond" => {
                out += &format!(
                    "<polygon points='{},{} {},{} {},{} {},{}' {paint}/>\n",
                    e.x + e.w / 2.0,
                    e.y,
                    e.x + e.w,
                    e.y + e.h / 2.0,
                    e.x + e.w / 2.0,
                    e.y + e.h,
                    e.x,
                    e.y + e.h / 2.0
                )
            }
            "line" | "freehand" if e.d.is_some() => {
                out += &format!(
                    "<path transform='translate({} {})' d='{}' {paint}/>\n",
                    e.x,
                    e.y,
                    e.d.as_ref().unwrap()
                )
            }
            "line" | "freehand" => out += &format!("<polyline points='{list}' {paint}/>\n"),
            "arrow" => {
                out += &format!("<polyline points='{list}' {paint}/>\n");
                let n = points.len();
                for (p, q, h) in [
                    (points[0], points[1], s.arrow_start),
                    (
                        points[n - 1],
                        points[n - 2],
                        Some(s.arrow_end.unwrap_or(crate::scene::Arrowhead::Arrow)),
                    ),
                ] {
                    use crate::scene::Arrowhead as A;
                    let a = (q[1] - p[1]).atan2(q[0] - p[0]);
                    let at = |r: f32, t: f32| {
                        format!(
                            "{:.1},{:.1}",
                            p[0] + r * (a + t).cos(),
                            p[1] + r * (a + t).sin()
                        )
                    };
                    let st = format!("stroke='{}' stroke-width='1.75'", ink(&s.stroke));
                    match h.unwrap_or(A::None) {
                        A::None => {}
                        A::Arrow => {
                            out += &format!(
                                "<polyline points='{} {:.1},{:.1} {}' fill='none' {st}/>\n",
                                at(10.0, 0.45),
                                p[0],
                                p[1],
                                at(10.0, -0.45)
                            )
                        }
                        A::Triangle | A::TriangleOpen => {
                            let fill = if h == Some(A::TriangleOpen) {
                                "none"
                            } else {
                                "#fff"
                            };
                            out += &format!(
                                "<polygon points='{} {:.1},{:.1} {}' fill='{fill}' {st}/>\n",
                                at(14.0, 0.5),
                                p[0],
                                p[1],
                                at(14.0, -0.5)
                            )
                        }
                        A::Diamond | A::DiamondOpen => {
                            let fill = if h == Some(A::DiamondOpen) {
                                "none"
                            } else {
                                "#20243a"
                            };
                            out += &format!(
                                "<polygon points='{} {:.1},{:.1} {} {}' fill='{fill}' {st}/>\n",
                                at(9.0, 0.5),
                                p[0],
                                p[1],
                                at(9.0, -0.5),
                                at(16.0, 0.0)
                            )
                        }
                        A::Dot => {
                            out += &format!(
                                "<circle cx='{:.1}' cy='{:.1}' r='4' fill='#20243a'/>\n",
                                p[0] + 4.0 * a.cos(),
                                p[1] + 4.0 * a.sin()
                            )
                        }
                        A::Bar | A::One => {
                            out += &format!(
                                "<polyline points='{:.1},{:.1} {:.1},{:.1}' fill='none' {st}/>\n",
                                p[0] + 8.0 * a.cos() - 6.0 * a.sin(),
                                p[1] + 8.0 * a.sin() + 6.0 * a.cos(),
                                p[0] + 8.0 * a.cos() + 6.0 * a.sin(),
                                p[1] + 8.0 * a.sin() - 6.0 * a.cos()
                            )
                        }
                        A::Many => {
                            out += &format!(
                                "<polyline points='{:.1},{:.1} {} {:.1},{:.1}' fill='none' {st}/>\n",
                                p[0] - 6.0 * a.sin(),
                                p[1] + 6.0 * a.cos(),
                                at(11.0, 0.0),
                                p[0] + 6.0 * a.sin(),
                                p[1] - 6.0 * a.cos()
                            )
                        }
                        kind @ (A::ZeroOrOne | A::ExactlyOne | A::ZeroOrMany | A::OneOrMany) => {
                            for line in crate::geometry::head(kind, &[q, p], 1.75).strokes {
                                let points = line
                                    .iter()
                                    .map(|p| format!("{:.1},{:.1}", p[0], p[1]))
                                    .collect::<Vec<_>>()
                                    .join(" ");
                                out += &format!("<polyline points='{points}' fill='none' {st}/>\n");
                            }
                        }
                    }
                }
            }
            "table" => {
                let rows = &e.table.as_ref().unwrap().rows;
                let cols = build::table_columns(rows, 1.0);
                let k = e.w / cols.iter().sum::<f32>().max(1.0);
                let rh = e.h / rows.len().max(1) as f32;
                out += &format!(
                    "<rect x='{}' y='{}' width='{}' height='{}' rx='8' fill='#ffffff' stroke='{}' stroke-width='1.5'/>\n",
                    e.x,
                    e.y,
                    e.w,
                    e.h,
                    ink(&s.stroke)
                );
                out += &format!(
                    "<rect x='{}' y='{}' width='{}' height='{}' rx='8' fill='{}'/>\n",
                    e.x + 1.0,
                    e.y + 1.0,
                    e.w - 2.0,
                    rh - 1.0,
                    ink(&s.fill)
                );
                for (r, row) in rows.iter().enumerate() {
                    let mut x = e.x;
                    for (c, cell) in row.iter().enumerate() {
                        out += &format!(
                            "<text x='{:.1}' y='{:.1}' font-size='13' font-weight='{}' fill='#20243a'>{}</text>\n",
                            x + 12.0,
                            e.y + rh * (r as f32 + 0.5) + 4.5,
                            if r == 0 { 700 } else { 400 },
                            esc(cell)
                        );
                        x += cols[c] * k;
                    }
                    if r > 0 {
                        let y = e.y + rh * r as f32;
                        out += &format!(
                            "<line x1='{}' x2='{}' y1='{y}' y2='{y}' stroke='#d5d9e6'/>\n",
                            e.x,
                            e.x + e.w
                        );
                    }
                }
            }
            "code" => {
                let c = e.code.as_ref().unwrap();
                out += &format!(
                    "<rect x='{}' y='{}' width='{}' height='{}' rx='10' fill='#1e1d2b'/>\n",
                    e.x, e.y, e.w, e.h
                );
                for (i, l) in c.text.lines().enumerate() {
                    out += &format!(
                        "<text xml:space='preserve' x='{}' y='{}' font-family='monospace' font-size='13' fill='#ddd'>{}</text>\n",
                        e.x + 48.0,
                        e.y + 44.0 + 21.0 * i as f32 + 15.0,
                        esc(&l.replace('\t', "    "))
                    );
                }
            }
            "text" => {}
            _ => {
                out += &format!(
                    "<rect x='{}' y='{}' width='{}' height='{}' rx='{}' {paint}/>\n",
                    e.x,
                    e.y,
                    e.w,
                    e.h,
                    s.corner_radius.min(e.h / 2.0).min(e.w / 2.0)
                )
            }
        }
        let Some(label) = e.label.as_ref() else {
            continue;
        };
        let color = ink(s.text_color.as_deref().unwrap_or("auto"));
        let (lines, anchor, x, cy) = if e.kind == "arrow" {
            let m = build::label_point(&points);
            (
                label.lines().map(str::to_owned).collect::<Vec<_>>(),
                "middle",
                m[0],
                m[1],
            )
        } else {
            let lines = text::wrap(
                label,
                size,
                if e.kind == "text" {
                    e.w + 2.0
                } else {
                    e.w - 20.0
                },
            );
            match s.align {
                Some(crate::scene::Align::Left) => (lines, "start", e.x, e.y + e.h / 2.0),
                _ => (lines, "middle", e.x + e.w / 2.0, e.y + e.h / 2.0),
            }
        };
        let lh = size * 1.35;
        for (i, l) in lines.iter().enumerate() {
            let y = cy + (i as f32 - (lines.len() as f32 - 1.0) / 2.0) * lh + size * 0.36;
            let halo = if e.kind == "arrow" {
                "paint-order='stroke' stroke='#fbfbfd' stroke-width='5'"
            } else {
                ""
            };
            out += &format!(
                "<text x='{x:.1}' y='{y:.1}' font-size='{size}' text-anchor='{anchor}' fill='{color}' {halo}>{}</text>\n",
                esc(l)
            );
        }
    }
    out + "</svg>\n"
}

#[test]
fn sql_tables_have_a_single_title_cell_and_no_fixed_text_colour() {
    let imported = super::import(
        super::Format::Sql,
        "CREATE TABLE customers (id int primary key, email text);",
        &super::Options::default(),
    )
    .unwrap();
    let table = imported
        .elements
        .iter()
        .find(|e| e.kind == "table")
        .expect("an ER table");
    let rows = &table.table.as_ref().unwrap().rows;
    assert_eq!(
        rows[0],
        ["customers"],
        "the title is one cell spanning the table"
    );
    assert!(rows[1..].iter().all(|r| r.len() > 1));
    assert!(
        table.style.text_color.is_none(),
        "cells take their ink from the theme"
    );
}

#[test]
fn a_markdown_note_keeps_its_whole_text_and_one_card() {
    let text = "```\n# still text\n```";
    let imported = import(Format::Markdown, text, &Options::default()).unwrap();
    assert_eq!(imported.elements.len(), 1);
    let card = &imported.elements[0];
    assert_eq!(card.kind, "markdown");
    assert_eq!(
        card.markdown.as_ref().unwrap().text,
        text,
        "a fence around all of it is kept"
    );
    assert!(card.source.is_none(), "the card already holds its source");
    let plain = markdown_note("# as written", &Options::default(), true).unwrap();
    assert!(plain.elements[0].markdown.as_ref().unwrap().plain);
    assert!(markdown_note("   ", &Options::default(), false).is_err());
}

fn test_themes() -> Vec<(&'static str, crate::render::Theme)> {
    let mut themes = vec![
        ("crtalo-light", crate::render::Theme::on_paper(None, false)),
        ("crtalo-dark", crate::render::Theme::on_paper(None, true)),
    ];
    for (name, toml) in [
        (
            "nord",
            include_str!("../../assets/themes/omarchy/nord.toml"),
        ),
        (
            "gruvbox",
            include_str!("../../assets/themes/omarchy/gruvbox.toml"),
        ),
        (
            "catppuccin",
            include_str!("../../assets/themes/omarchy/catppuccin.toml"),
        ),
        (
            "catppuccin-latte",
            include_str!("../../assets/themes/omarchy/catppuccin-latte.toml"),
        ),
    ] {
        let colors = crate::themes::ThemeColors::parse(toml).expect(name);
        let chrome = crate::themes::Chrome::derive(&colors);
        themes.push((name, crate::render::Theme::from_chrome(&chrome)));
    }
    themes
}

fn assert_theme_readable(
    theme_name: &str,
    case_name: &str,
    elements: &[Element],
    theme: &crate::render::Theme,
) {
    use crate::render::Theme;
    use crate::scene::FillStyle;
    let paper = if theme.paper.a > 0.5 {
        theme.paper
    } else if theme.dark {
        rune::Color::BLACK
    } else {
        rune::Color::WHITE
    };

    for (idx, e) in elements.iter().enumerate() {
        if e.kind == "table" {
            let header = theme.table_header(e);
            let hdr_bg = if header.a > 0.1 {
                Theme::composite_over(header, theme.panel)
            } else {
                theme.panel
            };
            let hdr_fg = theme.table_cell_text(e, true, header);
            let hdr_cr = Theme::contrast_ratio(hdr_fg, hdr_bg);
            assert!(
                hdr_cr >= 4.5,
                "{theme_name} / {case_name} table[{idx}] header contrast {hdr_cr:.2} < 4.5"
            );
            let body_fg = theme.table_cell_text(e, false, header);
            let body_cr = Theme::contrast_ratio(body_fg, theme.panel);
            assert!(
                body_cr >= 4.5,
                "{theme_name} / {case_name} table[{idx}] body contrast {body_cr:.2} < 4.5"
            );
            continue;
        }
        if e.kind == "code" {
            assert_eq!(e.style.stroke, "auto");
            assert_eq!(e.style.fill, "auto");
            continue;
        }
        if e.kind == "text" {
            let fg = e
                .style
                .text_color
                .as_deref()
                .map(|c| theme.color(c))
                .unwrap_or_else(|| theme.color(&e.style.stroke));
            let min_ratio = if e.style.font_size.unwrap_or(16.0) >= 24.0 {
                3.0
            } else {
                4.5
            };
            let cr = Theme::contrast_ratio(Theme::composite_over(fg, paper), paper);
            assert!(
                cr >= min_ratio,
                "{theme_name} / {case_name} text[{idx}] ({:?}) contrast {cr:.2} < {min_ratio}",
                e.label
            );
            continue;
        }
        if e.label.is_some() {
            let bg = if e.style.fill_style == FillStyle::Solid && e.style.fill != "transparent" {
                let f = theme.fill(e);
                if f.a >= 0.1 {
                    Theme::composite_over(f, paper)
                } else {
                    paper
                }
            } else {
                paper
            };
            let fg = theme.label(e);
            let min_ratio = if e.style.font_size.unwrap_or(14.0) >= 24.0 {
                3.0
            } else {
                4.5
            };
            let cr = Theme::contrast_ratio(Theme::composite_over(fg, bg), bg);
            assert!(
                cr >= min_ratio,
                "{theme_name} / {case_name} {}[{idx}] label contrast {cr:.2} < {min_ratio}",
                e.kind
            );
        }
        if e.style.stroke_width > 0.0 && e.style.stroke != "transparent" {
            let stroke = theme.color(&e.style.stroke);
            if stroke.a > 0.0 {
                let cr = Theme::contrast_ratio(Theme::composite_over(stroke, paper), paper);
                assert!(
                    cr >= 3.0,
                    "{theme_name} / {case_name} {}[{idx}] stroke '{}' contrast {cr:.2} < 3.0",
                    e.kind,
                    e.style.stroke
                );
            }
        }
    }
}

#[test]
fn pasted_formats_meet_wcag_contrast_across_light_dark_and_omarchy_themes() {
    let cases: &[(&str, Format, &str)] = &[
        (
            "csv",
            Format::Table,
            "Name,Role,Score\nAlice,Admin,98\nBob,User,84",
        ),
        (
            "tsv",
            Format::Table,
            "Name\tRole\tScore\nAlice\tAdmin\t98\nBob\tUser\t84",
        ),
        (
            "markdown_table",
            Format::Table,
            "| Name | Role |\n| --- | --- |\n| Alice | Admin |",
        ),
        (
            "html_table",
            Format::Table,
            "<table><tr><th>Item</th><th>Qty</th></tr><tr><td>Apples</td><td>4</td></tr></table>",
        ),
        (
            "sql_erd",
            Format::Sql,
            "CREATE TABLE users (id int primary key, name text);\nCREATE TABLE orders (id int primary key, user_id int references users(id));",
        ),
        (
            "mermaid_erd",
            Format::Mermaid,
            "erDiagram\nCUSTOMER ||--o{ ORDER : places\nCUSTOMER {\nstring name\n}",
        ),
        (
            "mermaid_flowchart",
            Format::Mermaid,
            "flowchart LR\nA[Client] --> B{Gateway}\nB --> C[(Database)]\nclassDef hot fill:#111111,color:#222222\nclass A hot",
        ),
        (
            "mermaid_sequence",
            Format::Mermaid,
            "sequenceDiagram\nAlice->>Bob: Hello\nNote right of Bob: Sticky note\nBob-->>Alice: Hi",
        ),
        (
            "compose",
            Format::Compose,
            "services:\n  web:\n    image: nginx\n    depends_on: [db]\n  db:\n    image: postgres",
        ),
        (
            "code",
            Format::Code,
            "```rust src/lib.rs:1\npub fn hello() -> &'static str { \"hi\" }\n```",
        ),
        (
            "excalidraw",
            Format::Excalidraw,
            r##"{"type":"excalidraw","elements":[
                {"id":"r1","type":"rectangle","x":0,"y":0,"width":140,"height":80,"strokeColor":"#1e1e1e","backgroundColor":"transparent"},
                {"id":"t1","type":"text","x":10,"y":10,"width":100,"height":30,"text":"Black Excalidraw Text","strokeColor":"#000000"},
                {"id":"a1","type":"arrow","x":140,"y":40,"points":[[0,0],[80,0]],"strokeColor":"#1e1e1e"}
            ]}"##,
        ),
        (
            "svg",
            Format::Svg,
            r##"<svg viewBox="0 0 200 100" width="200" height="100">
                <text x="10" y="30">Default SVG Text</text>
                <text x="10" y="60" fill="#000000">Explicit Black Text</text>
                <line x1="10" y1="80" x2="180" y2="80" stroke="#000000" stroke-width="2"/>
            </svg>"##,
        ),
    ];

    for (theme_name, theme) in test_themes() {
        let options = Options {
            at: [0.0, 0.0],
            hand: Hand::Clean,
            dark: theme.dark,
            theme: Some(theme),
        };
        for &(case_name, format, source) in cases {
            let imported = import(format, source, &options)
                .unwrap_or_else(|e| panic!("{theme_name} / {case_name} failed: {e}"));
            assert!(
                !imported.elements.is_empty(),
                "{theme_name} / {case_name} produced no elements"
            );
            assert_theme_readable(theme_name, case_name, &imported.elements, &theme);
        }
    }
}

#[test]
fn tables_code_excalidraw_and_svg_default_to_theme_native_auto() {
    let dark_opts = Options {
        at: [0.0, 0.0],
        hand: Hand::Clean,
        dark: true,
        theme: Some(crate::render::Theme::on_paper(None, true)),
    };

    // CSV table
    let csv = import(Format::Table, "a,b\n1,2", &dark_opts).unwrap();
    assert_eq!(csv.elements[0].style.stroke, "auto");
    assert_eq!(csv.elements[0].style.fill, "auto");
    assert_eq!(csv.elements[0].style.text_color, None);

    // Code card
    let code = import(Format::Code, "fn main() {}", &dark_opts).unwrap();
    assert_eq!(code.elements[0].style.stroke, "auto");
    assert_eq!(code.elements[0].style.fill, "auto");

    // Excalidraw default black -> auto
    let ex = import(
        Format::Excalidraw,
        r##"{"type":"excalidraw","elements":[
            {"id":"r1","type":"rectangle","x":0,"y":0,"width":100,"height":60,"strokeColor":"#1e1e1e"},
            {"id":"t1","type":"text","x":10,"y":10,"width":80,"height":20,"text":"Hi","strokeColor":"#000000"}
        ]}"##,
        &dark_opts,
    )
    .unwrap();
    assert_eq!(ex.elements[0].style.stroke, "auto");
    assert_eq!(ex.elements[1].style.stroke, "auto");
    assert_eq!(ex.elements[1].style.text_color, None);

    // SVG unspecified fill -> auto
    let svg_imp = import(
        Format::Svg,
        r#"<svg viewBox="0 0 100 100" width="100" height="100"><text x="10" y="20">Hi</text></svg>"#,
        &dark_opts,
    )
    .unwrap();
    assert_eq!(svg_imp.elements[0].style.stroke, "auto");
    assert_eq!(svg_imp.elements[0].style.text_color, None);
}
