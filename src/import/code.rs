//! Code cards retain the original text but limit their visible footprint.
use super::{build::Canvas, language, text, unfence};
use crate::scene::{CodeData, Hand};

pub fn import(source: &str, hand: Hand, dark: bool) -> Canvas {
    let (fence, body) = unfence(source);
    let lang = language::guess(source).map(str::to_owned);
    let title = fence.and_then(|header| {
        header.split_whitespace().find(|p| {
            p.contains('/')
                || p.contains('.')
                || p.rsplit_once(':')
                    .is_some_and(|(_, n)| n.chars().next().is_some_and(|c| c.is_ascii_digit()))
        })
    });
    let start_line = title
        .and_then(|p| p.rsplit_once(':'))
        .and_then(|(_, n)| n.split('-').next())
        .and_then(|n| n.parse::<u32>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(1);
    let lines = body.lines().count().max(1);
    let cols = body.lines().map(text::columns).max().unwrap_or(1);
    let mut canvas = Canvas::new(hand);
    if lines > 45 || cols > 120 {
        canvas
            .warnings
            .push("Code card size was capped; the full source is retained".into());
    }
    let w = (cols.min(120) as f32 * 8.5 + 80.0).clamp(280.0, 1_100.0);
    let h = (lines.min(45) as f32 * 21.0 + 60.0).clamp(120.0, 1_050.0);
    let e = canvas.add("code", [0.0, 0.0, w, h]);
    e.style.stroke = if dark { "#8a93b2" } else { "#7883a2" }.into();
    e.style.fill = if dark { "#202431" } else { "#f4f6fb" }.into();
    e.code = Some(CodeData {
        text: body.to_owned(),
        lang,
        title: title.map(str::to_owned),
        line_numbers: true,
        start_line,
        highlight: vec![],
        link: None,
        theme: None,
    });
    canvas
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fenced_code_keeps_language_and_file_hint() {
        let c = import(
            "```rust src/main.rs:42-44\nfn main() {}\n```",
            Hand::Clean,
            false,
        );
        let code = c.elements[0].code.as_ref().unwrap();
        assert_eq!(code.lang.as_deref(), Some("rust"));
        assert_eq!(code.title.as_deref(), Some("src/main.rs:42-44"));
        assert_eq!(code.start_line, 42);
        assert!(code.text.starts_with("fn main()"));
    }
}
