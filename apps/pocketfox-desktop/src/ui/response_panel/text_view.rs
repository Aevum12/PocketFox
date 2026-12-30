use eframe::egui::{self, Color32, RichText};

const MAX_DISPLAYED_LINES: usize = 5_000;

pub(super) fn render(ui: &mut egui::Ui, text: &str) {
    let total_lines = text.split('\n').count();
    let lines = displayed_lines(text);
    let displayed = lines.len();
    egui::ScrollArea::both().show_rows(ui, 18.0, displayed, |ui, rows| {
        for index in rows {
            let line = lines[index].strip_suffix('\r').unwrap_or(lines[index]);
            ui.horizontal_top(|ui| {
                ui.add_sized(
                    [48.0, 18.0],
                    egui::Label::new(
                        RichText::new(format!("{:>4}", index + 1))
                            .monospace()
                            .color(Color32::from_gray(125)),
                    ),
                );
                ui.add(egui::Label::new(RichText::new(line).monospace()).extend());
            });
        }
    });
    if total_lines > displayed {
        ui.colored_label(
            Color32::from_gray(150),
            format!("Showing first {displayed} of {total_lines} lines"),
        );
    }
}

fn displayed_lines(text: &str) -> Vec<&str> {
    text.split('\n').take(MAX_DISPLAYED_LINES).collect()
}

#[cfg(test)]
mod tests {
    use eframe::egui::{self, Pos2, Rect, Vec2};

    #[test]
    fn text_view_counts_empty_and_trailing_lines() {
        assert_eq!(super::displayed_lines("").len(), 1);
        assert_eq!(super::displayed_lines("one\ntwo\n").len(), 3);
    }

    #[test]
    fn text_view_caps_rows_and_keeps_the_visible_prefix() {
        let text = (0..super::MAX_DISPLAYED_LINES + 17)
            .map(|index| format!("line-{index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let lines = super::displayed_lines(&text);

        assert_eq!(lines.len(), super::MAX_DISPLAYED_LINES);
        assert_eq!(lines[0], "line-0");
        assert_eq!(lines[super::MAX_DISPLAYED_LINES - 1], "line-4999");
    }

    #[test]
    fn text_view_lays_out_only_visible_rows_from_a_large_preview() {
        let context = egui::Context::default();
        let text = (0..super::MAX_DISPLAYED_LINES)
            .map(|index| format!("line-{index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 600.0))),
            ..Default::default()
        };

        let output = context.run_ui(input, |ui| super::render(ui, &text));
        let shape_count = output.shapes.len();
        output.drop_without_applying_deltas();
        assert!(
            shape_count < super::MAX_DISPLAYED_LINES,
            "rendered {} shapes for {} lines",
            shape_count,
            super::MAX_DISPLAYED_LINES
        );
    }
}
