//! Caption cues: split narration into sentences, wrap each sentence into lines of at most 42
//! characters and group at most two lines per cue, with time proportional to characters.

/// One caption cue in seconds from the start of the video.
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub start: f32,
    pub end: f32,
    pub text: String,
}

const MAX_LINE_CHARS: usize = 42;
const MAX_LINES_PER_CUE: usize = 2;

/// Splits narration into caption cues. `start` is the clip's start in the video and `seconds`
/// its duration; the cues cover exactly `start..start + seconds`.
pub fn cues(text: &str, start: f32, seconds: f32) -> Vec<Cue> {
    if !start.is_finite() || !seconds.is_finite() || seconds <= 0.0 {
        return Vec::new();
    }
    let normalized = collapse_whitespace(text);
    if normalized.is_empty() {
        return Vec::new();
    }
    let mut texts: Vec<String> = Vec::new();
    for sentence in split_sentences(&normalized) {
        let lines = wrap_sentence(&sentence, MAX_LINE_CHARS);
        for chunk in lines.chunks(MAX_LINES_PER_CUE) {
            if !chunk.is_empty() {
                texts.push(chunk.join("\n"));
            }
        }
    }
    if texts.is_empty() {
        return Vec::new();
    }
    let weights: Vec<f32> = texts
        .iter()
        .map(|text| text.chars().count().max(1) as f32)
        .collect();
    let total: f32 = weights.iter().sum();
    let count = texts.len();
    let mut cursor = start;
    let mut out = Vec::with_capacity(count);
    for (index, (text, weight)) in texts.into_iter().zip(weights).enumerate() {
        let end = if index + 1 == count {
            start + seconds
        } else {
            cursor + seconds * (weight / total)
        };
        out.push(Cue {
            start: cursor,
            end,
            text,
        });
        cursor = end;
    }
    out
}

fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn split_sentences(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut sentences = Vec::new();
    let mut current = String::new();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        current.push(ch);
        index += 1;
        if matches!(ch, '.' | '!' | '?' | '…') {
            while index < chars.len()
                && matches!(
                    chars[index],
                    '.' | '!' | '?' | '…' | '"' | '\'' | ')' | ']' | '}' | '”' | '’'
                )
            {
                current.push(chars[index]);
                index += 1;
            }
            if index >= chars.len() || chars[index].is_whitespace() {
                let trimmed = current.trim();
                if !trimmed.is_empty() {
                    sentences.push(trimmed.to_owned());
                }
                current.clear();
                while index < chars.len() && chars[index].is_whitespace() {
                    index += 1;
                }
            }
        }
    }
    let trimmed = current.trim();
    if !trimmed.is_empty() {
        sentences.push(trimmed.to_owned());
    }
    sentences
}

fn wrap_sentence(sentence: &str, max_chars: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in sentence.split_whitespace() {
        let mut remaining = word;
        while !remaining.is_empty() {
            let room = if current.is_empty() {
                max_chars
            } else {
                max_chars.saturating_sub(current.chars().count() + 1)
            };
            if remaining.chars().count() <= room {
                if !current.is_empty() {
                    current.push(' ');
                }
                current.push_str(remaining);
                break;
            }
            if current.is_empty() {
                let split_at = remaining
                    .char_indices()
                    .nth(max_chars)
                    .map(|(index, _)| index)
                    .unwrap_or(remaining.len());
                let (head, tail) = remaining.split_at(split_at);
                lines.push(head.to_owned());
                remaining = tail;
            } else {
                lines.push(std::mem::take(&mut current));
            }
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}
