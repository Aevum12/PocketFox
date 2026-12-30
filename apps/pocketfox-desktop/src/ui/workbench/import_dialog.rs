use eframe::egui;

pub(super) fn show(
    context: &egui::Context,
    id: &'static str,
    width: f32,
    content: impl FnOnce(&mut egui::Ui),
) -> (egui::Vec2, egui::Rect) {
    let modal = egui::Modal::new(egui::Id::unique(id))
        .frame(super::workspace_dialogs::dialog_frame())
        .show(context, |ui| {
            ui.set_width((context.content_rect().width() - 64.0).clamp(220.0, width));
            ui.spacing_mut().scroll.floating = false;
            let height = (context.content_rect().height() - 80.0).clamp(80.0, 700.0);
            egui::ScrollArea::vertical()
                .id_salt(id)
                .max_height(height)
                .min_scrolled_height(height.min(500.0))
                .show(ui, content)
        });
    (modal.inner.content_size, modal.inner.inner_rect)
}

pub(super) fn cancel(ui: &mut egui::Ui, pending: bool) -> bool {
    ui.add_enabled(!pending, egui::Button::new("Cancel"))
        .clicked()
        || (!pending
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)))
}

#[cfg(test)]
mod tests {
    use super::show;
    use eframe::egui;

    #[test]
    fn long_import_content_is_bounded_in_a_short_window() {
        let context = egui::Context::default();
        let mut geometry = None;
        for _ in 0..10 {
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(480.0, 360.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    geometry = Some(show(ui.ctx(), "test-import", 600.0, |ui| {
                        for index in 0..30 {
                            ui.label(format!("Import note {index}"));
                        }
                        let _ = ui.button("Cancel");
                    }));
                },
            );
            output.drop_without_applying_deltas();
        }
        let (content, viewport) = geometry.unwrap();
        assert!(content.y > viewport.height());
        assert!(
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(480.0, 360.0))
                .contains_rect(viewport)
        );
    }
}
