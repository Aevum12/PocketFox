use super::find_highlight;
use crate::ui::response_search::SearchOptions;
use crate::ui::state::ResponseBodyView;
use eframe::egui::{self, Color32, FontId, TextFormat, text::LayoutJob};

const BASE: Color32 = Color32::from_rgb(205, 211, 220);
const KEY: Color32 = Color32::from_rgb(121, 175, 230);
const STRING: Color32 = Color32::from_rgb(150, 201, 141);
const NUMBER: Color32 = Color32::from_rgb(220, 174, 111);
const LITERAL: Color32 = Color32::from_rgb(197, 157, 232);
const MARKUP: Color32 = Color32::from_rgb(100, 190, 190);

pub(super) fn render(
    ui: &mut egui::Ui,
    text: &mut String,
    view: ResponseBodyView,
    document: u64,
    find: Option<&(SearchOptions, usize, usize)>,
) {
    let ranges = find.map(|(options, _, _)| find_highlight::ranges(ui, document, text, options));
    let selected = find.map_or(0, |(_, index, _)| *index);
    let view_differs = find
        .zip(ranges.as_ref())
        .is_some_and(|((_, _, total), ranges)| ranges.len() != *total);
    if view_differs {
        ui.label("Search results refer to the source. This view may differ or be truncated.");
    }
    let ranges = if view_differs { None } else { ranges };
    let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, wrap_width: f32| {
        let mut job = highlighted_job(buffer.as_str(), view);
        if let Some(ranges) = &ranges {
            job = find_highlight::apply(job, ranges, selected);
        }
        job.wrap.max_width = wrap_width;
        ui.fonts_mut(|fonts| fonts.layout_job(job))
    };
    let line_count = text.bytes().filter(|byte| *byte == b'\n').count() + 1;
    let edit = egui::TextEdit::multiline(text)
        .layouter(&mut layouter)
        .interactive(false);
    let output = numbered_editor(ui, line_count, edit);
    find_highlight::reveal(
        ui,
        document,
        text,
        ranges.as_deref().map_or(&[], |r| r.as_slice()),
        selected,
        &output,
    );
}

pub(super) fn render_editable(
    ui: &mut egui::Ui,
    text: &mut String,
    view: ResponseBodyView,
    hint: &str,
) -> egui::Response {
    if text.contains("\r\n") {
        let mut display = text.replace("\r\n", "\n");
        let response = render_editable_inner(ui, &mut display, view, hint);
        if response.changed() {
            *text = apply_display_edit(text, &display);
        }
        return response;
    }
    render_editable_inner(ui, text, view, hint)
}

fn apply_display_edit(original: &str, display: &str) -> String {
    let previous = original.replace("\r\n", "\n");
    let prefix = previous
        .chars()
        .zip(display.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum::<usize>();
    let suffix = previous[prefix..]
        .chars()
        .rev()
        .zip(display[prefix..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum::<usize>();
    let original_offset = |normalized: usize| {
        let mut offset = 0;
        let mut normalized_offset = 0;
        while normalized_offset < normalized {
            let character = original[offset..].chars().next().unwrap();
            let bytes = if original[offset..].starts_with("\r\n") {
                2
            } else {
                character.len_utf8()
            };
            offset += bytes;
            normalized_offset += if bytes == 2 && character == '\r' {
                1
            } else {
                bytes
            };
        }
        offset
    };
    let start = original_offset(prefix);
    let end = original_offset(previous.len() - suffix);
    format!(
        "{}{}{}",
        &original[..start],
        display[prefix..display.len() - suffix].replace('\n', "\r\n"),
        &original[end..]
    )
}

fn render_editable_inner(
    ui: &mut egui::Ui,
    text: &mut String,
    view: ResponseBodyView,
    hint: &str,
) -> egui::Response {
    let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, wrap_width: f32| {
        let mut job = highlighted_job(buffer.as_str(), view);
        job.wrap.max_width = wrap_width;
        ui.fonts_mut(|fonts| fonts.layout_job(job))
    };
    let line_count = text.bytes().filter(|byte| *byte == b'\n').count() + 1;
    // The editor lives in a vertical scroll area, whose layout height is unbounded.
    // Use its visible viewport and leave room for validation below the field.
    let height = request_editor_height(ui.clip_rect().bottom() - ui.cursor().top());
    let edit = egui::TextEdit::multiline(text)
        .layouter(&mut layouter)
        .desired_rows(1)
        .min_size(egui::vec2(0.0, height))
        .hint_text(hint);
    numbered_editor(ui, line_count, edit).response.response
}

pub(in crate::ui) fn request_editor_height(remaining: f32) -> f32 {
    (remaining - 38.0).clamp(64.0, 600.0)
}

pub(in crate::ui) fn numbered_editor(
    ui: &mut egui::Ui,
    line_count: usize,
    edit: egui::TextEdit<'_>,
) -> egui::text_edit::TextEditOutput {
    let digits = line_count.ilog10() as usize + 1;
    let font = FontId::monospace(14.0);
    let gutter_width = 10.0 + digits as f32 * font.size * 0.65;
    let frame = egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .stroke(ui.visuals().widgets.inactive.bg_stroke)
        .corner_radius(4)
        .inner_margin(6);
    let framed = frame.show(ui, |ui| {
        ui.horizontal_top(|ui| {
            let (gutter, _) =
                ui.allocate_exact_size(egui::vec2(gutter_width, 1.0), egui::Sense::hover());
            let output = edit
                .frame(egui::Frame::NONE)
                .desired_width(ui.available_width())
                .show(ui);
            let rows = &output.galley.rows;
            for (row, number) in rows
                .iter()
                .zip(numbered_rows(rows.iter().map(|row| row.ends_with_newline)))
            {
                if let Some(line) = number
                    && ui.is_rect_visible(row.rect().translate(output.galley_pos.to_vec2()))
                {
                    ui.painter().text(
                        egui::pos2(gutter.right(), output.galley_pos.y + row.pos.y),
                        egui::Align2::RIGHT_TOP,
                        line.to_string(),
                        font.clone(),
                        Color32::from_rgb(130, 137, 147),
                    );
                }
            }
            output
        })
        .inner
    });
    let output = framed.inner;
    if output.response.has_focus() {
        ui.painter().rect_stroke(
            framed.response.rect,
            4,
            ui.visuals().selection.stroke,
            egui::StrokeKind::Inside,
        );
    }
    output
}

fn numbered_rows(newlines: impl Iterator<Item = bool>) -> impl Iterator<Item = Option<usize>> {
    newlines.scan((1, true), |(line, first), newline| {
        let number = first.then_some(*line);
        if newline {
            *line += 1;
        }
        *first = newline;
        Some(number)
    })
}

pub(in crate::ui) fn highlighted_job(source: &str, view: ResponseBodyView) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.break_anywhere = false;
    let mut cursor = 0;
    let mut index = 0;
    let mut raw_text_tag: Option<&[u8]> = None;
    let bytes = source.as_bytes();
    while index < bytes.len() {
        if let Some(tag) = raw_text_tag {
            if is_closing_tag(bytes, index, tag) {
                raw_text_tag = None;
            } else {
                index += source[index..]
                    .chars()
                    .next()
                    .map(char::len_utf8)
                    .unwrap_or(1);
                continue;
            }
        }
        let token = match view {
            ResponseBodyView::Pretty | ResponseBodyView::Compact => json_token(bytes, index),
            ResponseBodyView::XmlPretty
            | ResponseBodyView::XmlCompact
            | ResponseBodyView::HtmlPretty
            | ResponseBodyView::HtmlSource => markup_token(bytes, index),
            _ => None,
        };
        if let Some((end, color)) = token {
            if matches!(
                view,
                ResponseBodyView::HtmlPretty | ResponseBodyView::HtmlSource
            ) {
                raw_text_tag = opening_raw_text_tag(&bytes[index..end]);
            }
            append(&mut job, &source[cursor..index], BASE);
            append(&mut job, &source[index..end], color);
            index = end;
            cursor = end;
        } else {
            index += source[index..]
                .chars()
                .next()
                .map(char::len_utf8)
                .unwrap_or(1);
        }
    }
    append(&mut job, &source[cursor..], BASE);
    job
}

fn opening_raw_text_tag(tag: &[u8]) -> Option<&'static [u8]> {
    let name = tag.strip_prefix(b"<")?;
    if name.starts_with(b"/") || name.starts_with(b"!") || name.starts_with(b"?") {
        return None;
    }
    let end = name
        .iter()
        .position(|byte| !byte.is_ascii_alphanumeric())
        .unwrap_or(name.len());
    if name[..end].eq_ignore_ascii_case(b"script") {
        Some(b"script")
    } else if name[..end].eq_ignore_ascii_case(b"style") {
        Some(b"style")
    } else {
        None
    }
}

fn is_closing_tag(bytes: &[u8], start: usize, tag: &[u8]) -> bool {
    if bytes.get(start..start + 2) != Some(b"</") {
        return false;
    }
    let name_start = start + 2;
    let Some(name_end) = name_start.checked_add(tag.len()) else {
        return false;
    };
    bytes
        .get(name_start..name_end)
        .is_some_and(|name| name.eq_ignore_ascii_case(tag))
        && bytes
            .get(name_end)
            .is_some_and(|byte| byte.is_ascii_whitespace() || matches!(byte, b'>' | b'/'))
}

fn json_token(bytes: &[u8], start: usize) -> Option<(usize, Color32)> {
    match bytes[start] {
        b'"' => {
            let mut end = start + 1;
            let mut escaped = false;
            while end < bytes.len() {
                let byte = bytes[end];
                end += 1;
                if escaped {
                    escaped = false;
                } else if byte == b'\\' {
                    escaped = true;
                } else if byte == b'"' {
                    break;
                }
            }
            let is_key = bytes[end..]
                .iter()
                .copied()
                .find(|byte| !byte.is_ascii_whitespace())
                == Some(b':');
            Some((end, if is_key { KEY } else { STRING }))
        }
        b'-' | b'0'..=b'9' => {
            let mut end = start + 1;
            while end < bytes.len()
                && matches!(bytes[end], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')
            {
                end += 1;
            }
            Some((end, NUMBER))
        }
        b't' if bytes[start..].starts_with(b"true") => Some((start + 4, LITERAL)),
        b'f' if bytes[start..].starts_with(b"false") => Some((start + 5, LITERAL)),
        b'n' if bytes[start..].starts_with(b"null") => Some((start + 4, LITERAL)),
        _ => None,
    }
}

fn markup_token(bytes: &[u8], start: usize) -> Option<(usize, Color32)> {
    if bytes[start] != b'<' {
        return None;
    }
    let mut quote = None;
    for (offset, byte) in bytes[start + 1..].iter().copied().enumerate() {
        match (quote, byte) {
            (Some(current), value) if current == value => quote = None,
            (None, b'\'' | b'"') => quote = Some(byte),
            (None, b'>') => return Some((start + offset + 2, MARKUP)),
            _ => {}
        }
    }
    Some((bytes.len(), MARKUP))
}

fn append(job: &mut LayoutJob, text: &str, color: Color32) {
    if text.is_empty() {
        return;
    }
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

#[cfg(test)]
mod tests {
    use super::{
        KEY, LITERAL, MARKUP, NUMBER, STRING, apply_display_edit, highlighted_job, numbered_rows,
        request_editor_height,
    };
    use crate::ui::state::ResponseBodyView;
    use eframe::egui::{self, Pos2, Rect, Vec2};

    #[test]
    fn request_editor_uses_visible_space_with_room_for_validation() {
        assert_eq!(request_editor_height(320.0), 282.0);
        assert_eq!(request_editor_height(40.0), 64.0);
        assert_eq!(request_editor_height(900.0), 600.0);
    }

    #[test]
    fn gutter_numbers_logical_lines_without_repeating_wrapped_rows() {
        assert_eq!(
            numbered_rows([false, true, true, false].into_iter()).collect::<Vec<_>>(),
            vec![Some(1), None, Some(2), Some(3)]
        );
    }

    #[test]
    fn editing_display_preserves_untouched_line_endings_and_unicode() {
        assert_eq!(
            apply_display_edit("я\r\nfox\nend", "я!\nfox\nend"),
            "я!\r\nfox\nend"
        );
        assert_eq!(apply_display_edit("a\r\nb", "a\nx\nb"), "a\r\nx\r\nb");
    }

    #[test]
    fn editable_syntax_view_keeps_existing_crlf_when_text_is_inserted() {
        let context = egui::Context::default();
        let mut source = "{\r\n  \"name\": \"api\"\r\n}".to_owned();
        let screen_rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 600.0));
        let mut editor_rect = Rect::NOTHING;
        let first = context.run_ui(
            egui::RawInput {
                screen_rect: Some(screen_rect),
                ..Default::default()
            },
            |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    editor_rect = super::super::render_request_body_editor(
                        ui,
                        &mut source,
                        ResponseBodyView::Pretty,
                        "JSON request body",
                    )
                    .rect;
                });
            },
        );
        first.drop_without_applying_deltas();

        let click_position = editor_rect.left_top() + Vec2::new(14.0, 12.0);
        let click = context.run_ui(
            egui::RawInput {
                screen_rect: Some(screen_rect),
                events: vec![
                    egui::Event::PointerMoved(click_position),
                    egui::Event::PointerButton {
                        pos: click_position,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::default(),
                    },
                    egui::Event::PointerButton {
                        pos: click_position,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::default(),
                    },
                ],
                ..Default::default()
            },
            |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    super::super::render_request_body_editor(
                        ui,
                        &mut source,
                        ResponseBodyView::Pretty,
                        "JSON request body",
                    );
                });
            },
        );
        click.drop_without_applying_deltas();

        let edited = context.run_ui(
            egui::RawInput {
                screen_rect: Some(screen_rect),
                events: vec![egui::Event::Text("edited".into())],
                ..Default::default()
            },
            |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    super::super::render_request_body_editor(
                        ui,
                        &mut source,
                        ResponseBodyView::Pretty,
                        "JSON request body",
                    );
                });
            },
        );
        edited.drop_without_applying_deltas();

        assert!(
            source.contains("edited"),
            "input was not applied: {source:?}"
        );
        assert!(
            source.split("\r\n").next().unwrap().contains("edited"),
            "input did not land on the first line: {source:?}"
        );
        assert!(source.contains("\r\n"), "CRLF was normalized: {source:?}");
        assert!(
            !source.replace("\r\n", "").contains('\n'),
            "source contains a standalone LF: {source:?}"
        );
    }

    #[test]
    fn json_highlighting_preserves_source_and_distinguishes_token_classes() {
        let source = "{\r\n  \"name\": \"api\",\r\n  \"count\": 123,\r\n  \"active\": true\r\n}";
        let job = highlighted_job(source, ResponseBodyView::Pretty);
        assert_eq!(job.text, source);
        let colors = job
            .sections
            .iter()
            .map(|section| section.format.color)
            .collect::<Vec<_>>();
        assert!(colors.contains(&KEY));
        assert!(colors.contains(&STRING));
        assert!(colors.contains(&NUMBER));
        assert!(colors.contains(&LITERAL));
    }

    #[test]
    fn markup_highlighting_preserves_source_and_marks_tags() {
        let source = "<root attr=\"x>y\">value</root>";
        let job = highlighted_job(source, ResponseBodyView::HtmlSource);
        assert_eq!(job.text, source);
        assert!(
            job.sections
                .iter()
                .any(|section| section.format.color == MARKUP)
        );
    }

    #[test]
    fn html_raw_text_contents_are_not_highlighted_as_markup() {
        let source =
            "<script>if (a < b) x = '<tag>';</script><style>.x { width: calc(2px < 3px); }</style>";
        let job = highlighted_job(source, ResponseBodyView::HtmlPretty);
        assert_eq!(job.text, source);
        let markup_sections = job
            .sections
            .iter()
            .filter(|section| section.format.color == MARKUP)
            .count();
        assert_eq!(markup_sections, 3);
        assert!(job.sections.iter().any(|section| {
            section.format.color != MARKUP
                && source[section.byte_range.start.0..section.byte_range.end.0]
                    .contains("if (a < b)")
        }));
    }
}
