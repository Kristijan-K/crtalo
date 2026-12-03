//! Hostile inputs are generated, never checked in as huge fixtures.
use super::*;
use std::fmt::Write as _;
use std::time::Instant;

pub fn hostile() -> Vec<(&'static str, String)> {
    let nested_svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg'>{}{}</svg>",
        "<g>".repeat(20_000),
        "</g>".repeat(20_000)
    );
    let brackets = "[".repeat(200_000);
    let mut aliases = String::from("a: &a [x,x,x,x,x,x,x,x,x]\n");
    for i in 1..11_u8 {
        let c = (b'a' + i) as char;
        let p = (b'a' + i - 1) as char;
        let _ = writeln!(
            aliases,
            "{c}: &{c} [{}]",
            vec![format!("*{p}"); 9].join(",")
        );
    }
    aliases.push_str("services: *k\n");
    let xml_entity = r#"<!DOCTYPE svg [<!ENTITY a "123456789"><!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;&a;">]><svg xmlns="http://www.w3.org/2000/svg"><text>&b;</text></svg>"#.to_owned();
    let mut long_graph = "flowchart LR\n".to_owned();
    for i in 0..3_000 {
        let _ = writeln!(long_graph, "N{i}-->N{}", (i + 1) % 3_000);
    }
    let mut dense = "flowchart LR\n".to_owned();
    for i in 0..120 {
        for k in 1..=20 {
            let _ = writeln!(dense, "N{i}-->N{}", (i + k) % 120);
        }
    }
    let mut subgraphs = "flowchart LR\n".to_owned();
    for i in 0..5_000 {
        let _ = writeln!(subgraphs, "subgraph g{i}");
    }
    subgraphs.push_str("A-->B\n");
    subgraphs.push_str(&"end\n".repeat(5_000));
    let mut tables = String::new();
    for i in 0..2_000 {
        let _ = writeln!(
            tables,
            "CREATE TABLE t{i} (id INT PRIMARY KEY, ref INT REFERENCES t{}(id));",
            (i + 1) % 2_000
        );
    }
    let sql_parens = format!("CREATE TABLE t {}", "(".repeat(200_000));
    let csv = format!("{}x\n{}x\n", "a,".repeat(99_999), "b,".repeat(99_999));
    let controls = "\0\u{202e}\u{feff}čćž".repeat(16_000);
    let html = "<table><tr><td>".repeat(50_000);
    let list = "- ".repeat(50_000);
    vec![
        ("nested-svg", nested_svg),
        ("brackets", brackets),
        ("aliases", aliases),
        ("xml-entity", xml_entity),
        ("graph-3000", long_graph),
        ("graph-dense", dense),
        ("subgraphs", subgraphs),
        ("tables-2000", tables),
        ("sql-parens", sql_parens),
        ("csv-wide", csv),
        ("controls", controls),
        ("html-nested", html),
        ("list", list),
    ]
}
pub const FORMATS: [Format; 12] = [
    Format::OpenDraw,
    Format::Excalidraw,
    Format::Svg,
    Format::Mermaid,
    Format::Sql,
    Format::Compose,
    Format::OpenApi,
    Format::Table,
    Format::Code,
    Format::Url,
    Format::Prose,
    Format::Text,
];

#[test]
#[ignore]
fn subprocess_probe() {
    let query = std::env::var("OPENDRAW_IMPORT_PROBE").expect("probe query");
    let (case, format) = query.split_once(':').unwrap();
    let inputs = hostile();
    let source = &inputs.iter().find(|(name, _)| *name == case).unwrap().1;
    let now = Instant::now();
    if format == "detect" {
        let c = detect(source, Some(source));
        eprintln!("probe {case} detect {:?} {:?}", now.elapsed(), c.first());
    } else {
        let f = FORMATS.iter().find(|f| format!("{f:?}") == format).unwrap();
        let r = import(*f, source, &Options::default());
        eprintln!(
            "probe {case} {format} {:?} {}",
            now.elapsed(),
            if r.is_ok() { "OK" } else { "ERR" }
        );
    }
}
#[test]
#[ignore]
fn baseline_detection() {
    for s in [
        "Hi Ana,\n\nthanks for the file. Let's meet at 10:30, then call Marko.\n\nBest, K",
        "class starts at nine and import duties apply; return the form to the function room.",
        "Here is the architecture:\n\n```mermaid\nflowchart LR\nA-->B\n```\n\nThanks!",
        "resource \"aws_s3_bucket\" \"b\" {\n  bucket = \"x\"\n}",
        "name,age,city\n\"Doe, J\",30,Zagreb\nAna,31,Split",
        "| a | b |\n|---|:-:|\n| 1 | 2 |",
        "The web app calls the Orders API, which writes to Postgres and publishes events to Kafka. A worker consumes the queue and sends emails.",
    ] {
        eprintln!("{:?} => {:?}", s, detect(s, None).first());
    }
    eprintln!(
        "soql => {:?}",
        guess_language(
            "SELECT Id, (SELECT Id FROM Contacts) FROM Account WHERE CreatedDate = LAST_N_DAYS:30"
        )
    );
}
