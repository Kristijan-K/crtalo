//! Cell number formats.
//!
//! Covers the ECMA-376 built-in IDs and the common custom subset: digit placeholders, grouping,
//! percent, scientific, quoted and escaped literals, currency literals, and date and time tokens.
//! Anything else (fractions, conditions, scaling commas, colour-only sections) is `Unknown`. The
//! caller then shows the underlying value with a warning instead of guessing.

use std::collections::BTreeMap;

use super::error::XlsxResult;
use super::parts::{child, named, with_xml};

/// Excel allows 64,000 cell formats.
const MAX_XFS: usize = 64_000;
/// Excel rejects format codes longer than 255 characters.
const MAX_CODE_CHARS: usize = 255;
/// The last serial that Excel can display as a date (9999-12-31, 1900 system).
const MAX_SERIAL: f64 = 2_958_466.0;
/// `1970-01-01` relative to the 1900 system: serial 25569 is 1970-01-01.
const SERIAL_1970_1900: i64 = 25_569;
/// Serial 0 of the 1904 system is 1904-01-01, which is 24107 days before 1970-01-01.
const SERIAL_1970_1904: i64 = 24_107;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FormatKind {
    General,
    Text,
    Number,
    Percent,
    Currency,
    Scientific,
    Date,
    Time,
    DateTime,
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    /// `0`, `#` or `?`.
    Digit(u8),
    Point,
    Group,
    Percent,
    /// Exponent marker; `true` for `E+`, `false` for `E-`.
    Exp(bool),
    /// `@`, the text placeholder.
    TextSlot,
    General,
    Lit(String),
    Year(u8),
    /// 1 `m`, 2 `mm`, 3 `mmm`, 4 `mmmm`, 5 `mmmmm`. Resolved to `Minute` where it means minutes.
    Month(u8),
    /// 1 `d`, 2 `dd`, 3 `ddd`, 4 `dddd`.
    Day(u8),
    Hour(u8),
    Minute(u8),
    Second(u8),
    /// `AM/PM` (true) or `A/P` (false).
    Ampm(bool),
    /// Elapsed time `[h]`, `[mm]`, `[ss]`: unit letter and digit width.
    Elapsed(u8, usize),
}

/// A compiled number format. Sections are `positive;negative;zero;text` as in Excel.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Format {
    sections: Vec<Vec<Tok>>,
    kind: FormatKind,
}

/// One rendered value and the warning that applies to it, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rendered {
    pub(crate) text: String,
    pub(crate) warning: Option<&'static str>,
}

impl Format {
    pub(crate) fn parse(code: &str) -> Format {
        match tokenize(code) {
            Some(sections) => {
                let kind = classify(&sections);
                Format { sections, kind }
            }
            None => Format {
                sections: Vec::new(),
                kind: FormatKind::Unknown,
            },
        }
    }

    pub(crate) fn kind(&self) -> FormatKind {
        self.kind
    }

    /// Renders a stored number. `date1904` selects the workbook epoch for date kinds.
    pub(crate) fn render_number(&self, value: f64, date1904: bool) -> Rendered {
        match self.kind {
            FormatKind::Unknown => Rendered {
                text: general(value),
                warning: Some("unknown_number_format"),
            },
            FormatKind::General | FormatKind::Text => Rendered {
                text: general(value),
                warning: None,
            },
            FormatKind::Date | FormatKind::Time | FormatKind::DateTime => {
                self.render_date(value, date1904)
            }
            _ => {
                let (idx, neg) = self.section_for(value);
                Rendered {
                    text: numeric_render(&self.sections[idx], value.abs(), neg),
                    warning: None,
                }
            }
        }
    }

    /// Renders a text cell. Only a text placeholder changes the text; other text is shown as stored.
    pub(crate) fn render_text(&self, text: &str) -> String {
        let section = self.sections.get(3).or_else(|| self.sections.first());
        let Some(section) = section else {
            return text.to_owned();
        };
        if !section.contains(&Tok::TextSlot) {
            return text.to_owned();
        }
        let mut out = String::new();
        for tok in section {
            match tok {
                Tok::TextSlot => out.push_str(text),
                Tok::Lit(s) => out.push_str(s),
                _ => {}
            }
        }
        out
    }

    fn section_for(&self, value: f64) -> (usize, bool) {
        let n = self.sections.len();
        if value < 0.0 && n >= 2 {
            (1, false)
        } else if value == 0.0 && n >= 3 {
            (2, false)
        } else {
            (0, value < 0.0)
        }
    }

    fn render_date(&self, value: f64, date1904: bool) -> Rendered {
        let fallback = Rendered {
            text: general(value),
            warning: Some("date_out_of_range"),
        };
        if !value.is_finite() || value < 0.0 || value >= MAX_SERIAL {
            return fallback;
        }
        let whole = value.floor() as i64;
        let mut secs = ((value - value.floor()) * 86_400.0).round() as i64;
        let mut whole_days = whole;
        if secs >= 86_400 {
            whole_days += 1;
            secs -= 86_400;
        }
        let parts = if self.kind == FormatKind::Time {
            // Time-only formats do not depend on the calendar day.
            Some((1900, 1, 1, 0usize))
        } else {
            date_parts(whole_days, date1904)
        };
        let Some((year, month, day, weekday)) = parts else {
            return fallback;
        };
        let toks = &self.sections[0];
        let ampm = toks.iter().any(|t| matches!(t, Tok::Ampm(_)));
        let hour24 = secs / 3600;
        let hour12 = if hour24 % 12 == 0 { 12 } else { hour24 % 12 };
        let total = whole_days * 86_400 + secs;
        let mut out = String::new();
        for tok in toks {
            match tok {
                Tok::Lit(s) => out.push_str(s),
                Tok::Point => out.push('.'),
                Tok::Group => out.push(','),
                Tok::Year(2) => out.push_str(&format!("{:02}", year.rem_euclid(100))),
                Tok::Year(_) => out.push_str(&format!("{year:04}")),
                Tok::Month(1) => out.push_str(&month.to_string()),
                Tok::Month(2) => out.push_str(&format!("{month:02}")),
                Tok::Month(3) => out.push_str(&MONTHS_LONG[month as usize - 1][..3]),
                Tok::Month(4) => out.push_str(MONTHS_LONG[month as usize - 1]),
                Tok::Month(_) => out.push_str(&MONTHS_LONG[month as usize - 1][..1]),
                Tok::Day(1) => out.push_str(&day.to_string()),
                Tok::Day(2) => out.push_str(&format!("{day:02}")),
                Tok::Day(3) => out.push_str(&WEEKDAYS_LONG[weekday][..3]),
                Tok::Day(_) => out.push_str(WEEKDAYS_LONG[weekday]),
                Tok::Hour(w) => {
                    let h = if ampm { hour12 } else { hour24 };
                    out.push_str(&pad(h, *w));
                }
                Tok::Minute(w) => out.push_str(&pad((secs / 60) % 60, *w)),
                Tok::Second(w) => out.push_str(&pad(secs % 60, *w)),
                Tok::Ampm(long) => {
                    let am = hour24 < 12;
                    out.push_str(match (am, long) {
                        (true, true) => "AM",
                        (false, true) => "PM",
                        (true, false) => "A",
                        (false, false) => "P",
                    });
                }
                Tok::Elapsed(unit, width) => {
                    let n = match unit {
                        b'h' => total / 3600,
                        b'm' => total / 60,
                        _ => total,
                    };
                    out.push_str(&format!("{n:0width$}", width = *width));
                }
                _ => {}
            }
        }
        Rendered {
            text: out,
            warning: None,
        }
    }
}

const MONTHS_LONG: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS_LONG: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

fn pad(n: i64, width: u8) -> String {
    if width >= 2 {
        format!("{n:02}")
    } else {
        n.to_string()
    }
}

/// Calendar date and weekday (0 = Sunday) for a whole serial number. `None` for serials that
/// do not name a day in the workbook's system.
fn date_parts(serial: i64, date1904: bool) -> Option<(i64, u32, u32, usize)> {
    let days_since_1970 = if date1904 {
        serial - SERIAL_1970_1904
    } else if serial == 0 {
        return None;
    } else if serial == 60 {
        // Excel's phantom 1900-02-29: it sits between 28 Feb and 1 Mar of 1900.
        return Some((1900, 2, 29, 3));
    } else if serial < 60 {
        days_from_civil(1900, 1, 1) + (serial - 1)
    } else {
        serial - SERIAL_1970_1900
    };
    let (y, m, d) = civil_from_days(days_since_1970);
    let weekday = (days_since_1970 + 4).rem_euclid(7) as usize;
    Some((y, m, d, weekday))
}

/// Howard Hinnant's civil-from-days, days counted from 1970-01-01.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Inverse of `civil_from_days`.
pub(crate) fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let mp = if m > 2 { m - 3 } else { m + 9 } as u64;
    let doy = (153 * mp + 2) / 5 + d as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

/// Excel's General display: up to 11 significant digits, with exponent form outside 1e-4..1e11.
pub(crate) fn general(value: f64) -> String {
    if value == 0.0 || !value.is_finite() {
        return if value.is_finite() {
            "0".to_owned()
        } else {
            String::new()
        };
    }
    let rounded: f64 = format!("{value:.10e}").parse().unwrap_or(value);
    let a = rounded.abs();
    if (1e-4..1e11).contains(&a) {
        return format!("{rounded}");
    }
    let s = format!("{rounded:.10E}");
    match s.split_once('E') {
        Some((mantissa, exp)) => {
            let mantissa = if mantissa.contains('.') {
                mantissa.trim_end_matches('0').trim_end_matches('.')
            } else {
                mantissa
            };
            let exp: i32 = exp.parse().unwrap_or(0);
            let sign = if exp < 0 { '-' } else { '+' };
            format!("{mantissa}E{sign}{:02}", exp.abs())
        }
        None => s,
    }
}

fn numeric_render(toks: &[Tok], value: f64, neg: bool) -> String {
    let scaled = if toks.contains(&Tok::Percent) {
        value * 100.0
    } else {
        value
    };
    let point = toks.iter().position(|t| *t == Tok::Point);
    let after_point = point.map_or(&toks[0..0], |p| &toks[p + 1..]);
    let dec_total = after_point
        .iter()
        .take_while(|t| !matches!(t, Tok::Exp(_) | Tok::Lit(_)))
        .filter(|t| matches!(t, Tok::Digit(_)))
        .count();
    let dec_zero = after_point
        .iter()
        .take_while(|t| !matches!(t, Tok::Exp(_) | Tok::Lit(_)))
        .filter(|t| matches!(t, Tok::Digit(b'0')))
        .count();
    let int_zero = toks[..point.unwrap_or(toks.len())]
        .iter()
        .filter(|t| matches!(t, Tok::Digit(b'0')))
        .count();
    let grouping = toks.contains(&Tok::Group);
    let exp_at = toks.iter().position(|t| matches!(t, Tok::Exp(_)));

    let digits = match exp_at {
        Some(e) => {
            let width = toks[e + 1..]
                .iter()
                .filter(|t| matches!(t, Tok::Digit(_)))
                .count()
                .max(1);
            let (mantissa, exp) = scientific(scaled, dec_total);
            let sign = match toks[e] {
                Tok::Exp(true) => "+",
                _ if exp < 0 => "-",
                _ => "",
            };
            format!("{mantissa}E{sign}{:0width$}", exp.abs(), width = width)
        }
        None => {
            let fixed = format!("{scaled:.dec_total$}");
            let (ip, fp) = fixed.split_once('.').unwrap_or((fixed.as_str(), ""));
            let mut frac = fp.to_owned();
            while frac.len() > dec_zero && frac.ends_with('0') {
                frac.pop();
            }
            let mut int = ip.trim_start_matches('0').to_owned();
            if int.len() < int_zero {
                int = "0".repeat(int_zero - int.len()) + &int;
            }
            if grouping {
                int = group_thousands(&int);
            }
            if dec_total > 0 {
                format!("{int}.{frac}")
            } else {
                int
            }
        }
    };

    let show_sign = neg && digits.chars().any(|c| c.is_ascii_digit() && c != '0');
    let mut out = String::new();
    if show_sign {
        out.push('-');
    }
    let mut placed = false;
    for tok in toks {
        match tok {
            Tok::Digit(_) | Tok::Point | Tok::Group | Tok::Exp(_) => {
                if !placed {
                    out.push_str(&digits);
                    placed = true;
                }
            }
            Tok::Percent => out.push('%'),
            Tok::Lit(s) => out.push_str(s),
            Tok::General => out.push_str(&general(scaled)),
            _ => {}
        }
    }
    out
}

/// Mantissa with `decimals` places and the decimal exponent, with rounding carried into it.
fn scientific(value: f64, decimals: usize) -> (String, i32) {
    if value == 0.0 {
        return (format!("{:.decimals$}", 0.0), 0);
    }
    let mut exp = value.log10().floor() as i32;
    let mut mantissa = value / 10f64.powi(exp);
    let mut text = format!("{mantissa:.decimals$}");
    if text.starts_with("10") {
        exp += 1;
        mantissa /= 10.0;
        text = format!("{mantissa:.decimals$}");
    }
    (text, exp)
}

fn group_thousands(int: &str) -> String {
    let mut out = String::new();
    for (i, ch) in int.chars().enumerate() {
        if i > 0 && (int.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn starts_ci(rest: &[char], pattern: &str) -> bool {
    pattern
        .chars()
        .enumerate()
        .all(|(k, p)| rest.get(k).is_some_and(|c| c.to_ascii_lowercase() == p))
}

fn flush(sec: &mut Vec<Tok>, lit: &mut String) {
    if !lit.is_empty() {
        sec.push(Tok::Lit(std::mem::take(lit)));
    }
}

fn tokenize(code: &str) -> Option<Vec<Vec<Tok>>> {
    let chars: Vec<char> = code.chars().collect();
    if chars.len() > MAX_CODE_CHARS {
        return None;
    }
    let mut sections: Vec<Vec<Tok>> = vec![Vec::new()];
    let mut lit = String::new();
    let mut i = 0;
    while i < chars.len() {
        let rest = &chars[i..];
        let c = chars[i];
        let lower = c.to_ascii_lowercase();
        let run = rest
            .iter()
            .take_while(|x| x.to_ascii_lowercase() == lower)
            .count();
        let sec = sections.last_mut()?;
        let step = match lower {
            '"' => {
                let close = rest[1..].iter().position(|&x| x == '"')?;
                lit.extend(&rest[1..=close]);
                close + 2
            }
            '\\' => {
                if let Some(&next) = rest.get(1) {
                    lit.push(next);
                }
                2
            }
            // `_x` leaves the width of x; treat it as one space.
            '_' => {
                lit.push(' ');
                2
            }
            // `*x` repeats x to fill a cell. Fill is not reproduced, so drop it.
            '*' => 2,
            '[' => {
                let close = rest.iter().position(|&x| x == ']')?;
                let body: String = rest[1..close].iter().collect();
                let lower_body = body.to_ascii_lowercase();
                if let Some(symbol) = body.strip_prefix('$') {
                    lit.push_str(symbol.split('-').next().unwrap_or(""));
                } else if matches!(lower_body.as_str(), "h" | "hh") {
                    flush(sec, &mut lit);
                    sec.push(Tok::Elapsed(b'h', lower_body.len()));
                } else if matches!(lower_body.as_str(), "m" | "mm") {
                    flush(sec, &mut lit);
                    sec.push(Tok::Elapsed(b'm', lower_body.len()));
                } else if matches!(lower_body.as_str(), "s" | "ss") {
                    flush(sec, &mut lit);
                    sec.push(Tok::Elapsed(b's', lower_body.len()));
                } else if !matches!(
                    lower_body.as_str(),
                    "red" | "blue" | "green" | "black" | "white" | "yellow" | "cyan" | "magenta"
                ) && !lower_body.starts_with("color")
                {
                    // Conditions such as [>100] are outside the supported subset.
                    return None;
                }
                close + 1
            }
            ';' => {
                flush(sec, &mut lit);
                sections.push(Vec::new());
                1
            }
            '0' | '#' | '?' => {
                flush(sec, &mut lit);
                sec.push(Tok::Digit(lower as u8));
                1
            }
            '.' => {
                flush(sec, &mut lit);
                sec.push(Tok::Point);
                1
            }
            ',' => {
                flush(sec, &mut lit);
                sec.push(Tok::Group);
                1
            }
            '%' => {
                flush(sec, &mut lit);
                sec.push(Tok::Percent);
                1
            }
            '@' => {
                flush(sec, &mut lit);
                sec.push(Tok::TextSlot);
                1
            }
            'e' if matches!(rest.get(1), Some('+' | '-')) => {
                flush(sec, &mut lit);
                sec.push(Tok::Exp(rest[1] == '+'));
                2
            }
            'g' if starts_ci(rest, "general") => {
                flush(sec, &mut lit);
                sec.push(Tok::General);
                7
            }
            'y' => {
                flush(sec, &mut lit);
                sec.push(Tok::Year(if run >= 3 { 4 } else { 2 }));
                run
            }
            'm' => {
                flush(sec, &mut lit);
                sec.push(Tok::Month(run.min(5) as u8));
                run
            }
            'd' => {
                flush(sec, &mut lit);
                sec.push(Tok::Day(run.min(4) as u8));
                run
            }
            'h' => {
                flush(sec, &mut lit);
                sec.push(Tok::Hour(run.min(2) as u8));
                run
            }
            's' => {
                flush(sec, &mut lit);
                sec.push(Tok::Second(run.min(2) as u8));
                run
            }
            'a' if starts_ci(rest, "am/pm") => {
                flush(sec, &mut lit);
                sec.push(Tok::Ampm(true));
                5
            }
            'a' if starts_ci(rest, "a/p") => {
                flush(sec, &mut lit);
                sec.push(Tok::Ampm(false));
                3
            }
            _ => {
                lit.push(c);
                1
            }
        };
        i += step;
    }
    let last = sections.last_mut()?;
    flush(last, &mut lit);
    if sections.len() > 4 {
        return None;
    }
    for sec in &mut sections {
        resolve_minutes(sec);
    }
    Some(sections)
}

/// `m` and `mm` mean minutes next to an hour token or before a second token, and months otherwise.
fn resolve_minutes(sec: &mut [Tok]) {
    for idx in 0..sec.len() {
        let Tok::Month(width) = sec[idx] else {
            continue;
        };
        if width > 2 {
            continue;
        }
        let prev = sec[..idx].iter().rev().find(|t| !matches!(t, Tok::Lit(_)));
        let next = sec[idx + 1..].iter().find(|t| !matches!(t, Tok::Lit(_)));
        let minutes = matches!(prev, Some(Tok::Hour(_))) || matches!(next, Some(Tok::Second(_)));
        if minutes {
            sec[idx] = Tok::Minute(width);
        }
    }
}

fn classify(sections: &[Vec<Tok>]) -> FormatKind {
    let toks: Vec<&Tok> = sections.iter().flatten().collect();
    let has = |f: &dyn Fn(&Tok) -> bool| toks.iter().any(|t| f(t));
    let date = has(&|t| matches!(t, Tok::Year(_) | Tok::Month(_) | Tok::Day(_)));
    let time = has(&|t| {
        matches!(
            t,
            Tok::Hour(_) | Tok::Minute(_) | Tok::Second(_) | Tok::Elapsed(..) | Tok::Ampm(_)
        )
    });
    // Point and group are literal in date and time formats (`mmmm d, yyyy`), so only digit
    // placeholders, percent and exponent make a format numeric.
    let numeric = has(&|t| matches!(t, Tok::Digit(_) | Tok::Percent | Tok::Exp(_)));
    let literal = has(&|t| matches!(t, Tok::Lit(s) if !s.trim().is_empty()));
    let fraction = numeric && has(&|t| matches!(t, Tok::Lit(s) if s.contains('/')));
    let currency = has(&|t| matches!(t, Tok::Lit(s) if s.chars().any(|c| "$€£¥".contains(c))));
    if fraction {
        FormatKind::Unknown
    } else if date && time {
        if numeric {
            FormatKind::Unknown
        } else {
            FormatKind::DateTime
        }
    } else if date {
        if numeric {
            FormatKind::Unknown
        } else {
            FormatKind::Date
        }
    } else if time {
        if numeric {
            FormatKind::Unknown
        } else {
            FormatKind::Time
        }
    } else if numeric {
        if has(&|t| matches!(t, Tok::Exp(_))) {
            FormatKind::Scientific
        } else if has(&|t| matches!(t, Tok::Percent)) {
            FormatKind::Percent
        } else if currency {
            FormatKind::Currency
        } else {
            FormatKind::Number
        }
    } else if has(&|t| matches!(t, Tok::General)) {
        if literal {
            FormatKind::Unknown
        } else {
            FormatKind::General
        }
    } else if has(&|t| matches!(t, Tok::TextSlot)) {
        FormatKind::Text
    } else {
        FormatKind::Unknown
    }
}

/// Built-in number formats (ECMA-376 Part 1, 18.8.30). Date formats use locale-neutral equivalents,
/// so output is the same on every machine.
fn builtin(id: u32) -> Option<&'static str> {
    Some(match id {
        0 => "General",
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        12 => "# ?/?",
        13 => "# ??/??",
        14 => "yyyy-mm-dd",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        22 => "yyyy-mm-dd h:mm",
        37 => "#,##0 ;(#,##0)",
        38 => "#,##0 ;[Red](#,##0)",
        39 => "#,##0.00;(#,##0.00)",
        40 => "#,##0.00;[Red](#,##0.00)",
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        47 => "mm:ss.0",
        48 => "##0.0E+0",
        49 => "@",
        _ => return None,
    })
}

/// Cell formats of one workbook: custom codes plus the compiled format of each cell style.
#[derive(Debug, Clone)]
pub(crate) struct Styles {
    codes: BTreeMap<u32, String>,
    xf_formats: Vec<u32>,
    compiled: BTreeMap<u32, Format>,
    general: Format,
}

impl Default for Styles {
    fn default() -> Self {
        let general = Format::parse("General");
        Styles {
            codes: BTreeMap::new(),
            xf_formats: Vec::new(),
            compiled: BTreeMap::new(),
            general,
        }
    }
}

impl Styles {
    /// Reads `xl/styles.xml`. The caller supplies the bytes; a missing part uses `Default`.
    pub(crate) fn parse(bytes: &[u8]) -> XlsxResult<Styles> {
        with_xml(bytes, "xl/styles.xml", |doc| {
            let root = doc.root_element();
            let mut styles = Styles::default();
            if let Some(list) = child(root, "numFmts") {
                for fmt in named(list, "numFmt") {
                    let Some(id) = fmt
                        .attribute("numFmtId")
                        .and_then(|v| v.parse::<u32>().ok())
                    else {
                        continue;
                    };
                    styles.codes.insert(
                        id,
                        fmt.attribute("formatCode").unwrap_or_default().to_owned(),
                    );
                }
            }
            if let Some(list) = child(root, "cellXfs") {
                for xf in named(list, "xf") {
                    if styles.xf_formats.len() >= MAX_XFS {
                        break;
                    }
                    styles.xf_formats.push(
                        xf.attribute("numFmtId")
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0),
                    );
                }
            }
            let ids: Vec<u32> = styles.xf_formats.clone();
            for id in ids {
                if styles.compiled.contains_key(&id) {
                    continue;
                }
                let code = styles
                    .codes
                    .get(&id)
                    .map(String::as_str)
                    .or_else(|| builtin(id))
                    .unwrap_or("General");
                let compiled = Format::parse(code);
                styles.compiled.insert(id, compiled);
            }
            Ok(styles)
        })
    }

    /// The compiled format for a cell's style index. Unknown indexes use General.
    pub(crate) fn format_of(&self, style: u32) -> &Format {
        let id = self.xf_formats.get(style as usize).copied().unwrap_or(0);
        self.compiled.get(&id).unwrap_or(&self.general)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(code: &str, value: f64) -> String {
        Format::parse(code).render_number(value, false).text
    }

    #[test]
    fn general_is_compact() {
        assert_eq!(general(0.0), "0");
        assert_eq!(general(3.0), "3");
        assert_eq!(general(0.1 + 0.2), "0.3");
        assert_eq!(general(-12.5), "-12.5");
        assert_eq!(general(1.0e20), "1E+20");
    }

    #[test]
    fn serial_1900_system_including_phantom_day() {
        let f = Format::parse("yyyy-mm-dd");
        assert_eq!(f.render_number(1.0, false).text, "1900-01-01");
        assert_eq!(f.render_number(59.0, false).text, "1900-02-28");
        assert_eq!(f.render_number(60.0, false).text, "1900-02-29");
        assert_eq!(f.render_number(61.0, false).text, "1900-03-01");
        assert_eq!(f.render_number(45292.0, false).text, "2024-01-01");
    }

    #[test]
    fn serial_1904_system() {
        let f = Format::parse("yyyy-mm-dd");
        assert_eq!(f.render_number(0.0, true).text, "1904-01-01");
        assert_eq!(f.render_number(43830.0, true).text, "2024-01-01");
    }

    #[test]
    fn time_fraction_and_elapsed() {
        assert_eq!(
            Format::parse("h:mm:ss").render_number(0.5, false).text,
            "12:00:00"
        );
        assert_eq!(
            Format::parse("h:mm AM/PM").render_number(0.75, false).text,
            "6:00 PM"
        );
        assert_eq!(
            Format::parse("[h]:mm:ss").render_number(1.5, false).text,
            "36:00:00"
        );
    }

    #[test]
    fn numbers_percent_currency_and_padding() {
        assert_eq!(render("#,##0.00", 1234.5), "1,234.50");
        assert_eq!(render("0.00%", 0.25), "25.00%");
        assert_eq!(render("0%", 0.25), "25%");
        assert_eq!(render("\"€\"#,##0.00", 1234.5), "€1,234.50");
        assert_eq!(render("00000", 123.0), "00123");
        assert_eq!(render("0.00E+00", 12345.0), "1.23E+04");
        assert_eq!(render("#.##", 0.5), ".5");
        assert_eq!(render("#,##0.00", -1234.5), "-1,234.50");
    }

    #[test]
    fn negative_section_drops_sign() {
        assert_eq!(render("0;(0)", -5.0), "(5)");
        assert_eq!(render("0;-0;\"zero\"", 0.0), "zero");
    }

    #[test]
    fn unknown_formats_fall_back_with_warning() {
        let f = Format::parse("[>100]\"big\";0");
        assert_eq!(f.kind(), FormatKind::Unknown);
        let r = f.render_number(1234.0, false);
        assert_eq!(r.text, "1234");
        assert_eq!(r.warning, Some("unknown_number_format"));
        assert_eq!(Format::parse("# ?/?").kind(), FormatKind::Unknown);
    }

    #[test]
    fn text_placeholder() {
        assert_eq!(Format::parse("@").render_text("00123"), "00123");
        assert_eq!(Format::parse("\"ID \"@").render_text("00123"), "ID 00123");
        assert_eq!(Format::parse("0;0;0;\"[\"@\"]\"").render_text("x"), "[x]");
    }

    #[test]
    fn leap_and_month_names() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(days_from_civil(2000, 2, 29)), (2000, 2, 29));
        assert_eq!(
            Format::parse("mmmm d, yyyy")
                .render_number(45292.0, false)
                .text,
            "January 1, 2024"
        );
    }
}
