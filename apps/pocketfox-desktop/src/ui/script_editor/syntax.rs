use eframe::egui::{Color32, FontId, TextFormat, text::LayoutJob};

const KEYWORD: Color32 = Color32::from_rgb(197, 157, 232);
const STRING: Color32 = Color32::from_rgb(150, 201, 141);
const NUMBER: Color32 = Color32::from_rgb(220, 174, 111);
const COMMENT: Color32 = Color32::from_rgb(130, 137, 147);

pub(super) fn highlight(source: &str, base: Color32) -> LayoutJob {
    if source.is_empty() {
        return LayoutJob::simple(String::new(), FontId::monospace(14.0), base, f32::INFINITY);
    }
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let bytes = source.as_bytes();
    let mut start = 0;
    let mut segment_start = 0;
    let mut segment_color = base;
    while start < bytes.len() {
        let mut end = start + 1;
        let color = match bytes[start] {
            b'\'' | b'"' | b'`' => {
                let quote = bytes[start];
                while end < bytes.len() {
                    if bytes[end] == b'\\' {
                        end = (end + 2).min(bytes.len());
                    } else if bytes[end] == quote {
                        end += 1;
                        break;
                    } else {
                        end += 1;
                    }
                }
                STRING
            }
            b'/' if bytes.get(end) == Some(&b'/') => {
                while end < bytes.len() && bytes[end] != b'\n' {
                    end += 1;
                }
                COMMENT
            }
            b'/' if bytes.get(end) == Some(&b'*') => {
                end += 1;
                while end < bytes.len() && bytes.get(end..end + 2) != Some(b"*/") {
                    end += 1;
                }
                end = (end + 2).min(bytes.len());
                COMMENT
            }
            b'0'..=b'9' => {
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'.')
                {
                    end += 1;
                }
                NUMBER
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' | b'$' => {
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'_' | b'$'))
                {
                    end += 1;
                }
                match &source[start..end] {
                    "const" | "let" | "var" | "function" | "return" | "if" | "else" | "for"
                    | "while" | "throw" | "new" | "try" | "catch" | "async" | "await" | "true"
                    | "false" | "null" | "undefined" => KEYWORD,
                    _ => base,
                }
            }
            _ => {
                end = start + source[start..].chars().next().unwrap().len_utf8();
                base
            }
        };
        if color != segment_color {
            append(&mut job, &source[segment_start..start], segment_color);
            segment_start = start;
            segment_color = color;
        }
        start = end;
    }
    append(&mut job, &source[segment_start..], segment_color);
    job
}

fn append(job: &mut LayoutJob, text: &str, color: Color32) {
    if !text.is_empty() {
        job.append(
            text,
            0.0,
            TextFormat {
                font_id: FontId::monospace(14.0),
                color,
                ..Default::default()
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_unicode_and_incomplete_tokens() {
        let source = "const имя = `текст`; // комментарий\n/* unfinished";
        let job = highlight(source, Color32::WHITE);
        assert_eq!(job.text, source);
        assert!(
            job.sections
                .iter()
                .any(|section| section.format.color == KEYWORD)
        );
        assert!(
            job.sections
                .iter()
                .any(|section| section.format.color == COMMENT)
        );
    }
}
