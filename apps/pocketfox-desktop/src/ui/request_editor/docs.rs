use eframe::egui::{self, RichText};

use super::super::{
    state::RequestDocument,
    theme::{self, MUTED},
};

pub(super) fn render(ui: &mut egui::Ui, state: &mut RequestDocument) {
    ui.heading("Request documentation");
    ui.label(
        RichText::new(
            "Describe what this request does. Markdown is stored locally with the request.",
        )
        .small()
        .color(MUTED),
    );
    ui.separator();

    ui.label(RichText::new("Description").strong());
    let description_rows =
        ((ui.ctx().content_rect().height() - 300.0) / 22.0).clamp(3.0, 8.0) as usize;
    theme::text_edit(
        ui,
        egui::TextEdit::multiline(&mut state.description)
            .desired_width(f32::INFINITY)
            .desired_rows(description_rows)
            .hint_text("Purpose, parameters, expected result, or examples…"),
        true,
    );

    ui.add_space(8.0);
    ui.label(RichText::new("Tags").strong());
    let tags_rows = if ui.ctx().content_rect().height() < 500.0 {
        2
    } else {
        4
    };
    theme::text_edit(
        ui,
        egui::TextEdit::multiline(&mut state.tags_text)
            .desired_width(f32::INFINITY)
            .desired_rows(tags_rows)
            .hint_text("One tag per line"),
        true,
    );
}
