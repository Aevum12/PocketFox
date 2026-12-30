use std::{
    hash::{Hash, Hasher},
    ops::Range,
    sync::Arc,
};

use eframe::egui::{self, Color32, TextFormat, text::LayoutJob};
use regex::RegexBuilder;

use super::super::response_search::SearchOptions;

const MAX_MATCHES: usize = 10_000;

pub(super) fn ranges(
    ui: &egui::Ui,
    document: u64,
    text: &str,
    options: &SearchOptions,
) -> Arc<Vec<Range<usize>>> {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hash);
    options.query.hash(&mut hash);
    options.case_sensitive.hash(&mut hash);
    options.regular_expression.hash(&mut hash);
    let key = hash.finish();
    let id = egui::Id::unique(("response-find-ranges", document));
    if let Some((previous, ranges)) = ui
        .ctx()
        .data_mut(|data| data.get_temp::<(u64, Arc<Vec<Range<usize>>>)>(id))
        && previous == key
    {
        return ranges;
    }
    let ranges = Arc::new(find_ranges(text, options));
    ui.ctx()
        .data_mut(|data| data.insert_temp(id, (key, ranges.clone())));
    ranges
}

fn find_ranges(text: &str, options: &SearchOptions) -> Vec<Range<usize>> {
    if options.query.is_empty() {
        return Vec::new();
    }
    let pattern = if options.regular_expression {
        options.query.clone()
    } else {
        regex::escape(&options.query)
    };
    let Ok(regex) = RegexBuilder::new(&pattern)
        .case_insensitive(!options.case_sensitive)
        .build()
    else {
        return Vec::new();
    };
    regex
        .find_iter(text)
        .take(MAX_MATCHES)
        .map(|m| m.range())
        .collect()
}

pub(super) fn apply(job: LayoutJob, ranges: &[Range<usize>], selected: usize) -> LayoutJob {
    if ranges.is_empty() {
        return job;
    }
    let mut highlighted = LayoutJob {
        wrap: job.wrap,
        ..Default::default()
    };
    let mut match_index = 0;
    for section in &job.sections {
        let mut cursor = section.byte_range.start.0;
        let end = section.byte_range.end.0;
        while match_index < ranges.len() && ranges[match_index].end <= cursor {
            match_index += 1;
        }
        while cursor < end && match_index < ranges.len() {
            let found = &ranges[match_index];
            if found.start >= end {
                break;
            }
            let start = found.start.max(cursor);
            if cursor < start {
                highlighted.append(
                    &job.text[cursor..start],
                    section.leading_space,
                    section.format.clone(),
                );
            }
            let stop = found.end.min(end);
            if start < stop {
                let mut format: TextFormat = section.format.clone();
                format.background = if match_index == selected {
                    Color32::from_rgb(151, 88, 29)
                } else {
                    Color32::from_rgb(83, 69, 32)
                };
                highlighted.append(&job.text[start..stop], 0.0, format);
            }
            cursor = stop;
            if found.end <= end {
                match_index += 1;
            } else {
                break;
            }
        }
        if cursor < end {
            highlighted.append(
                &job.text[cursor..end],
                if cursor == section.byte_range.start.0 {
                    section.leading_space
                } else {
                    0.0
                },
                section.format.clone(),
            );
        }
    }
    highlighted
}

pub(super) fn reveal(
    ui: &egui::Ui,
    document: u64,
    text: &str,
    ranges: &[Range<usize>],
    selected: usize,
    output: &egui::text_edit::TextEditOutput,
) {
    let id = egui::Id::unique(("response-find-reveal", document));
    let target = ranges.get(selected).map(|range| range.start);
    let previous = ui.ctx().data_mut(|data| {
        let previous = data.get_temp::<Option<usize>>(id).flatten();
        data.insert_temp(id, target);
        previous
    });
    if target != previous
        && let Some(start) = target
    {
        let cursor = egui::text::CCursor::new(text[..start].chars().count());
        let rect = output
            .galley
            .pos_from_cursor(cursor)
            .translate(output.galley_pos.to_vec2());
        ui.scroll_to_rect(rect, Some(egui::Align::Center));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(query: &str, regex: bool) -> SearchOptions {
        SearchOptions {
            query: query.into(),
            case_sensitive: false,
            regular_expression: regex,
        }
    }

    #[test]
    fn matches_utf8_and_literal_metacharacters() {
        assert_eq!(
            find_ranges("狐 a.b A.B axb", &options("a.b", false)),
            vec![4..7, 8..11]
        );
        assert_eq!(find_ranges("狐 fox", &options("狐", false)), vec![0..3]);
        assert!(find_ranges("text", &options("[", true)).is_empty());
    }

    #[test]
    fn highlight_preserves_text_and_syntax_across_sections() {
        let mut job = LayoutJob::default();
        job.append("ab", 0.0, TextFormat::default());
        job.append(
            "cd",
            0.0,
            TextFormat {
                color: Color32::RED,
                ..Default::default()
            },
        );
        let result = apply(job, std::slice::from_ref(&(1..3)), 0);
        assert_eq!(result.text, "abcd");
        assert_eq!(
            result
                .sections
                .iter()
                .filter(|s| s.format.background != Color32::TRANSPARENT)
                .count(),
            2
        );
        assert_eq!(result.sections.last().unwrap().format.color, Color32::RED);
    }
}
