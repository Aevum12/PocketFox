use crate::ui::state::ResponseBodyView;
use pocketfox_core::{JsonFormat, XmlFormat, format_json, format_xml};

pub(super) const RESPONSE_PREVIEW_BYTES: usize = 64 * 1024;

pub(super) struct BodyPreview {
    pub(super) text: String,
    pub(super) source_units: usize,
    pub(super) truncated: bool,
    pub(super) formatting_skipped: bool,
}

#[cfg(test)]
pub(super) fn response_body_text(body: &[u8], view: ResponseBodyView) -> String {
    let decoded = String::from_utf8_lossy(body);
    response_body_text_decoded(body, &decoded, view)
}

pub(super) fn response_body_text_decoded(
    body: &[u8],
    decoded: &str,
    view: ResponseBodyView,
) -> String {
    match view {
        ResponseBodyView::Auto
        | ResponseBodyView::Tree
        | ResponseBodyView::Text
        | ResponseBodyView::HtmlSource => decoded.to_owned(),
        ResponseBodyView::HtmlPretty => {
            let raw = decoded.to_owned();
            if body.len() > RESPONSE_PREVIEW_BYTES {
                raw
            } else {
                pocketfox_core::format_html(&raw)
            }
        }
        ResponseBodyView::Image => String::new(),
        ResponseBodyView::Bytes => format_hex_dump(body),
        ResponseBodyView::XmlPretty | ResponseBodyView::XmlCompact => {
            let raw = decoded.to_owned();
            if body.len() > RESPONSE_PREVIEW_BYTES {
                return raw;
            }
            let format = if view == ResponseBodyView::XmlPretty {
                XmlFormat::Pretty
            } else {
                XmlFormat::Compact
            };
            format_xml(&raw, format).unwrap_or(raw)
        }
        ResponseBodyView::Compact | ResponseBodyView::Pretty => {
            if body.len() > RESPONSE_PREVIEW_BYTES {
                return decoded.to_owned();
            }
            let format = if view == ResponseBodyView::Pretty {
                JsonFormat::Pretty
            } else {
                JsonFormat::Compact
            };
            format_json(decoded, format).unwrap_or_else(|_| decoded.to_owned())
        }
        ResponseBodyView::Raw => String::from_utf8_lossy(body).into_owned(),
    }
}

#[cfg(test)]
pub(super) fn json_format_error(body: &[u8], view: ResponseBodyView) -> Option<String> {
    let decoded = String::from_utf8_lossy(body);
    json_format_error_decoded(body.len(), &decoded, view)
}

pub(super) fn json_format_error_decoded(
    body_bytes: usize,
    decoded: &str,
    view: ResponseBodyView,
) -> Option<String> {
    if !matches!(view, ResponseBodyView::Pretty | ResponseBodyView::Compact)
        || body_bytes > RESPONSE_PREVIEW_BYTES
    {
        return None;
    }
    serde_json::from_str::<serde_json::Value>(decoded)
        .err()
        .map(|error| format!("line {}, column {}: {error}", error.line(), error.column()))
}

#[cfg(test)]
pub(super) fn response_body_preview(body: &[u8], view: ResponseBodyView) -> BodyPreview {
    let decoded = String::from_utf8_lossy(body);
    response_body_preview_decoded(body, &decoded, view)
}

pub(super) fn response_body_preview_decoded(
    body: &[u8],
    decoded: &str,
    view: ResponseBodyView,
) -> BodyPreview {
    match view {
        ResponseBodyView::Auto => {
            let text = decoded
                .chars()
                .take(RESPONSE_PREVIEW_BYTES)
                .collect::<String>();
            BodyPreview {
                source_units: text.chars().count(),
                truncated: body.len() > RESPONSE_PREVIEW_BYTES,
                text,
                formatting_skipped: false,
            }
        }
        ResponseBodyView::Bytes => {
            let shown = body.len().min(RESPONSE_PREVIEW_BYTES);
            BodyPreview {
                text: format_hex_dump(&body[..shown]),
                source_units: shown,
                truncated: shown < body.len(),
                formatting_skipped: false,
            }
        }
        ResponseBodyView::Raw | ResponseBodyView::Text | ResponseBodyView::HtmlSource => {
            let text = if view == ResponseBodyView::Raw {
                String::from_utf8_lossy(&body[..body.len().min(RESPONSE_PREVIEW_BYTES)])
                    .into_owned()
            } else {
                decoded.chars().take(RESPONSE_PREVIEW_BYTES).collect()
            };
            BodyPreview {
                source_units: text.chars().count(),
                truncated: body.len() > RESPONSE_PREVIEW_BYTES,
                text,
                formatting_skipped: false,
            }
        }
        ResponseBodyView::Pretty
        | ResponseBodyView::Compact
        | ResponseBodyView::XmlPretty
        | ResponseBodyView::XmlCompact
        | ResponseBodyView::HtmlPretty
            if body.len() > RESPONSE_PREVIEW_BYTES =>
        {
            BodyPreview {
                text: decoded.chars().take(RESPONSE_PREVIEW_BYTES).collect(),
                source_units: decoded.chars().count().min(RESPONSE_PREVIEW_BYTES),
                truncated: true,
                formatting_skipped: true,
            }
        }
        ResponseBodyView::Pretty => {
            let text = response_body_text_decoded(body, decoded, view);
            let source_units = text.chars().count().min(RESPONSE_PREVIEW_BYTES);
            let truncated = text.chars().count() > source_units;
            BodyPreview {
                text: text.chars().take(source_units).collect(),
                source_units,
                truncated,
                formatting_skipped: false,
            }
        }
        ResponseBodyView::Compact => {
            let text = response_body_text_decoded(body, decoded, view);
            let source_units = text.chars().count().min(RESPONSE_PREVIEW_BYTES);
            let truncated = text.chars().count() > source_units;
            BodyPreview {
                text: text.chars().take(source_units).collect(),
                source_units,
                truncated,
                formatting_skipped: false,
            }
        }
        ResponseBodyView::Tree => BodyPreview {
            text: decoded.to_owned(),
            source_units: body.len(),
            truncated: false,
            formatting_skipped: false,
        },
        ResponseBodyView::Image => BodyPreview {
            text: String::new(),
            source_units: 0,
            truncated: false,
            formatting_skipped: false,
        },
        ResponseBodyView::XmlPretty
        | ResponseBodyView::XmlCompact
        | ResponseBodyView::HtmlPretty => {
            let text = response_body_text_decoded(body, decoded, view);
            let source_units = text.chars().count().min(RESPONSE_PREVIEW_BYTES);
            let truncated = text.chars().count() > source_units;
            BodyPreview {
                text: text.chars().take(source_units).collect(),
                source_units,
                truncated,
                formatting_skipped: false,
            }
        }
    }
}

pub(super) fn format_hex_dump(bytes: &[u8]) -> String {
    let mut output = String::new();
    for (line_index, chunk) in bytes.chunks(16).enumerate() {
        if line_index > 0 {
            output.push('\n');
        }
        use std::fmt::Write as _;
        let offset = line_index * 16;
        let _ = write!(output, "{offset:08x}  ");
        for byte in chunk {
            let _ = write!(output, "{byte:02x} ");
        }
        for _ in chunk.len()..16 {
            output.push_str("   ");
        }
        output.push_str(" |");
        for byte in chunk {
            output.push(if (0x20..=0x7e).contains(byte) {
                char::from(*byte)
            } else {
                '.'
            });
        }
        output.push('|');
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_views_preserve_key_order_and_invalid_source() {
        let source = br#"{"z":1,"a":2}"#;
        for view in [ResponseBodyView::Pretty, ResponseBodyView::Compact] {
            let formatted = response_body_text(source, view);
            assert!(formatted.find("\"z\"").unwrap() < formatted.find("\"a\"").unwrap());
            assert_eq!(response_body_text(b"{broken", view), "{broken");
        }
    }
}
