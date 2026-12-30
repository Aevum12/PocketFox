use eframe::egui::{self, RichText, Vec2};

use super::super::{
    state::RequestDocument,
    theme::{MUTED, focus_outline, switch, text_edit},
};

pub(super) fn render(ui: &mut egui::Ui, state: &mut RequestDocument) {
    setting_row(
        ui,
        "TLS certificate verification",
        "Reject servers with invalid or untrusted certificates.",
        |ui| {
            switch(
                ui,
                &mut state.verify_tls_certificates,
                "Verify certificates",
            );
        },
    );
    if !state.verify_tls_certificates {
        ui.colored_label(
            eframe::egui::Color32::from_rgb(255, 185, 85),
            "Warning: this request accepts invalid TLS certificates.",
        );
    }

    setting_row(
        ui,
        "Redirects",
        "Follow HTTP 3xx responses automatically.",
        |ui| {
            switch(ui, &mut state.follow_redirects, "Follow redirects");
            ui.add_enabled_ui(state.follow_redirects, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Maximum redirects").small().color(MUTED));
                    number_control(
                        ui,
                        egui::DragValue::new(&mut state.max_redirects).range(0..=usize::MAX),
                    );
                });
            });
        },
    );

    setting_row(
        ui,
        "Cross-origin redirects",
        "Remove credentials when a redirect changes the request origin.",
        |ui| {
            ui.add_enabled_ui(state.follow_redirects, |ui| {
                switch(
                    ui,
                    &mut state.strip_sensitive_headers_on_cross_origin,
                    "Remove auth and cookies",
                );
                ui.add_enabled_ui(state.strip_sensitive_headers_on_cross_origin, |ui| {
                    ui.label(
                        RichText::new("Additional sensitive headers")
                            .small()
                            .color(MUTED),
                    );
                    text_edit(
                        ui,
                        egui::TextEdit::singleline(&mut state.sensitive_headers_text)
                            .desired_width(ui.available_width().min(300.0))
                            .hint_text("Comma-separated names"),
                        true,
                    );
                });
            });
        },
    );

    setting_row(
        ui,
        "Request timeout",
        "Stop waiting after this duration.",
        |ui| {
            number_control(
                ui,
                egui::DragValue::new(&mut state.request_timeout_ms)
                    .range(1..=u64::MAX)
                    .speed(250)
                    .suffix(" ms"),
            );
        },
    );
    setting_row(
        ui,
        "Execution history",
        "Keep or omit history for this request.",
        |ui| {
            switch(ui, &mut state.record_history, "Save request history");
        },
    );
}

fn number_control(ui: &mut egui::Ui, value: egui::DragValue<'_>) -> egui::Response {
    let response = ui.add_sized([112.0, 26.0], value);
    focus_outline(ui, &response, response.rect, 4);
    response
}

fn setting_row(
    ui: &mut egui::Ui,
    title: &str,
    description: &str,
    control: impl FnOnce(&mut egui::Ui),
) {
    let width = ui.available_width();
    let label = |ui: &mut egui::Ui| {
        ui.label(RichText::new(title).strong());
        ui.label(RichText::new(description).small().color(MUTED));
    };
    if width < 620.0 {
        ui.vertical(|ui| {
            label(ui);
            control(ui);
        });
    } else {
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(width * 0.69, 40.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_min_width(width * 0.69);
                    label(ui);
                },
            );
            ui.vertical(control);
        });
    }
    ui.add_space(12.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use pocketfox_core::Application;
    use std::sync::Arc;

    #[test]
    fn numeric_settings_share_field_size_and_focus_outline() {
        let context = egui::Context::default();
        let mut value = 30_000_u64;
        let mut first = egui::Rect::NOTHING;
        context
            .run_ui(egui::RawInput::default(), |ui| {
                let response =
                    number_control(ui, egui::DragValue::new(&mut value).range(1..=u64::MAX));
                first = response.rect;
                response.request_focus();
            })
            .drop_without_applying_deltas();
        let output = context.run_ui(egui::RawInput::default(), |ui| {
            let response = number_control(ui, egui::DragValue::new(&mut value).range(1..=u64::MAX));
            assert_eq!(response.rect.size(), first.size());
        });
        assert!(output.shapes.iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Rect(rect) if rect.stroke.color == crate::ui::theme::BLUE
        )));
        output.drop_without_applying_deltas();
    }

    #[test]
    fn wide_settings_align_controls_and_narrow_settings_stack_them() {
        for width in [480.0, 1000.0] {
            let context = egui::Context::default();
            let mut positions = Vec::new();
            context
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            Vec2::new(width, 600.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        for title in ["Short", "A much longer setting title"] {
                            setting_row(ui, title, "Description", |ui| {
                                positions.push(ui.label("Control").rect.left());
                            });
                        }
                    },
                )
                .drop_without_applying_deltas();
            assert_eq!(positions.len(), 2);
            assert!(
                (positions[0] - positions[1]).abs() < 1.0,
                "{width}: {positions:?}"
            );
        }
    }

    #[test]
    fn cross_origin_controls_are_disabled_when_redirects_are_off() {
        let context = egui::Context::default();
        let mut state = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        state.follow_redirects = false;
        state.strip_sensitive_headers_on_cross_origin = true;
        let mut frame = |events| {
            let mut output = context.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |context| {
                    egui::CentralPanel::default().show(context, |ui| render(ui, &mut state));
                },
            );
            let position = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "ON" => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .next_back();
            output.textures_delta.clear();
            position
        };
        let pos = frame(vec![]).expect("cross-origin checkbox");
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        assert!(state.strip_sensitive_headers_on_cross_origin);
    }
}
