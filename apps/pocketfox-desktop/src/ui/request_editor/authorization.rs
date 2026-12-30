use eframe::egui::{self, Color32, RichText};

use super::super::{
    state::{AuthScheme, RequestDocument},
    theme::{BORDER, MUTED, PANEL, text_edit},
};
use pocketfox_core::AuthorizationDraft;

pub(super) fn render(ui: &mut egui::Ui, state: &mut RequestDocument) {
    let available_width = ui.available_width();
    if available_width < 620.0 {
        ui.vertical(|ui| render_selector(ui, state, available_width.min(300.0)));
        ui.add_space(12.0);
        render_details(ui, state);
        render_credential_note(ui, state);
    } else {
        let selector_width = (available_width * 0.28).clamp(200.0, 300.0);
        let divider_x = ui.cursor().left() + selector_width + 10.0;
        let top = ui.cursor().top();
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(selector_width, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    render_selector(ui, state, selector_width);
                    render_credential_note(ui, state);
                },
            );
            ui.add_space(16.0);
            ui.vertical(|ui| render_details(ui, state));
        });
        ui.painter().line_segment(
            [
                egui::pos2(divider_x, top),
                egui::pos2(divider_x, ui.clip_rect().bottom()),
            ],
            egui::Stroke::new(1.0, BORDER),
        );
    }
    let has_manual_authorization = state
        .headers
        .iter()
        .any(|header| header.enabled && header.name.eq_ignore_ascii_case("authorization"));
    if state.auth_scheme != AuthScheme::None && has_manual_authorization {
        ui.colored_label(
            Color32::from_rgb(242, 174, 82),
            "Remove the manually entered Authorization header to use this scheme.",
        );
    }
}

fn render_credential_note(ui: &mut egui::Ui, state: &RequestDocument) {
    if state.auth_scheme != AuthScheme::None {
        ui.add_space(12.0);
        ui.label(RichText::new(
            "Use {{variable}} for credentials to save this request. Literal credentials remain in this draft only.",
        ).small().color(MUTED));
    }
}

fn auth_field(ui: &mut egui::Ui, label: &str, field: impl FnOnce(&mut egui::Ui)) {
    let width = ui.available_width();
    if width < 420.0 {
        ui.label(label);
        ui.vertical(field);
    } else {
        let label_width = (width * 0.38).clamp(90.0, 280.0);
        ui.horizontal_top(|ui| {
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(label_width, 24.0), egui::Sense::hover());
            ui.painter().text(
                rect.left_center(),
                egui::Align2::LEFT_CENTER,
                label,
                egui::TextStyle::Body.resolve(ui.style()),
                ui.visuals().text_color(),
            );
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, label));
            ui.allocate_ui_with_layout(
                egui::vec2(280.0_f32.min((width - label_width - 12.0).max(40.0)), 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(280.0_f32.min((width - label_width - 12.0).max(40.0)));
                    field(ui);
                },
            );
        });
    }
}

fn render_selector(ui: &mut egui::Ui, state: &mut RequestDocument, selector_width: f32) {
    ui.set_min_width(selector_width);
    ui.set_max_width(selector_width);
    ui.label(RichText::new("Auth Type").strong());
    egui::ComboBox::from_id_salt("authorization-scheme")
        .selected_text(auth_scheme_label(state.auth_scheme))
        .width(selector_width - 8.0)
        .show_ui(ui, |ui| {
            for scheme in [
                AuthScheme::None,
                AuthScheme::Bearer,
                AuthScheme::Basic,
                AuthScheme::ApiKey,
                AuthScheme::Custom,
            ] {
                if ui
                    .selectable_value(&mut state.auth_scheme, scheme, auth_scheme_label(scheme))
                    .clicked()
                {
                    state.unsupported_authorization = None;
                    clear_secret_reveals(ui.ctx(), state.id);
                    ui.close();
                }
            }
        });
}

fn render_details(ui: &mut egui::Ui, state: &mut RequestDocument) {
    match state.auth_scheme {
        AuthScheme::None => {
            ui.add_space(12.0);
            ui.vertical_centered(|ui| {
                let (icon, _) =
                    ui.allocate_exact_size(egui::vec2(48.0, 48.0), egui::Sense::hover());
                ui.painter().rect_filled(icon, 16, PANEL);
                ui.painter().text(
                    icon.center(),
                    egui::Align2::CENTER_CENTER,
                    "–",
                    egui::TextStyle::Body.resolve(ui.style()),
                    MUTED,
                );
                ui.add_space(6.0);
                ui.label(RichText::new("No Auth").strong().size(15.0));
                ui.label(
                    RichText::new("This request does not use authorization.")
                        .small()
                        .color(MUTED),
                );
            });
        }
        AuthScheme::Bearer => {
            auth_field(ui, "Token", |ui| {
                secret_field(
                    ui,
                    &mut state.auth_value,
                    secret_id(state.id, "token"),
                    "Token",
                );
            });
        }
        AuthScheme::Basic => {
            auth_field(ui, "Username", |ui| {
                text_edit(
                    ui,
                    egui::TextEdit::singleline(&mut state.auth_username)
                        .desired_width(ui.available_width())
                        .hint_text("Username"),
                    true,
                );
            });
            ui.add_space(8.0);
            auth_field(ui, "Password", |ui| {
                secret_field(
                    ui,
                    &mut state.auth_password,
                    secret_id(state.id, "password"),
                    "Password",
                );
            });
        }
        AuthScheme::ApiKey | AuthScheme::Custom => {
            let label = if state.auth_scheme == AuthScheme::ApiKey {
                "Key"
            } else {
                "Name"
            };
            auth_field(ui, label, |ui| {
                text_edit(
                    ui,
                    egui::TextEdit::singleline(&mut state.auth_name)
                        .desired_width(ui.available_width())
                        .hint_text(label),
                    true,
                );
            });
            ui.add_space(8.0);
            auth_field(ui, "Value", |ui| {
                secret_field(
                    ui,
                    &mut state.auth_value,
                    secret_id(state.id, "value"),
                    "Value",
                );
            });
            ui.add_space(8.0);
            auth_field(ui, "Add to", |ui| {
                egui::ComboBox::from_id_salt("authorization-placement")
                    .width(ui.available_width())
                    .selected_text(match state.auth_placement {
                        pocketfox_core::AuthPlacement::Header => "Header",
                        pocketfox_core::AuthPlacement::Query => "Query Params",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut state.auth_placement,
                            pocketfox_core::AuthPlacement::Header,
                            "Header",
                        );
                        ui.selectable_value(
                            &mut state.auth_placement,
                            pocketfox_core::AuthPlacement::Query,
                            "Query Params",
                        );
                    });
            });
        }
        AuthScheme::Unsupported => {
            let kind = state
                .unsupported_authorization
                .as_ref()
                .and_then(|authorization| match authorization {
                    AuthorizationDraft::Unsupported { kind, .. } => Some(kind.as_str()),
                    _ => None,
                })
                .unwrap_or("unknown");
            ui.colored_label(
                Color32::from_rgb(242, 174, 82),
                format!("Unsupported authorization `{kind}` is preserved but cannot be sent. Choose a supported scheme to continue."),
            );
        }
    }
}

fn secret_id(document: u64, field: &str) -> egui::Id {
    egui::Id::unique(("authorization-secret-reveal", document, field))
}

fn clear_secret_reveals(ctx: &egui::Context, document: u64) {
    ctx.data_mut(|data| {
        for field in ["token", "password", "value"] {
            data.remove::<bool>(secret_id(document, field));
        }
    });
}

fn secret_field(ui: &mut egui::Ui, value: &mut String, id: egui::Id, hint: &str) {
    let revealed = ui
        .ctx()
        .data(|data| data.get_temp::<bool>(id))
        .unwrap_or(false);
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 60.0).max(40.0);
        text_edit(
            ui,
            egui::TextEdit::singleline(value)
                .id(id.with("input"))
                .password(!revealed)
                .hint_text(hint)
                .desired_width(width),
            true,
        );
        if ui.button(if revealed { "Hide" } else { "Show" }).clicked() {
            ui.ctx().data_mut(|data| data.insert_temp(id, !revealed));
        }
    });
}

fn auth_scheme_label(scheme: AuthScheme) -> &'static str {
    match scheme {
        AuthScheme::None => "No Auth",
        AuthScheme::Bearer => "Bearer Token",
        AuthScheme::Basic => "Basic Auth",
        AuthScheme::ApiKey => "API Key",
        AuthScheme::Custom => "Custom",
        AuthScheme::Unsupported => "Unsupported",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pocketfox_core::Application;
    use std::sync::Arc;

    #[test]
    fn secret_visibility_is_scoped_and_cleared_on_scheme_change() {
        let context = egui::Context::default();
        let token = secret_id(1, "token");
        let other = secret_id(2, "token");
        let mut value = "test-token".to_owned();
        let mut show = egui::Pos2::ZERO;
        let mut frame = |events| {
            let output = context.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .show(ui, |ui| secret_field(ui, &mut value, token, "Token"));
                },
            );
            if let Some(rect) = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Show" => {
                    Some(text.visual_bounding_rect())
                }
                _ => None,
            }) {
                show = rect.center();
            }
            output.drop_without_applying_deltas();
            show
        };
        let pos = frame(vec![]);
        assert_ne!(pos, egui::Pos2::ZERO);
        frame(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        frame(vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert_eq!(
            context.data(|data| data.get_temp::<bool>(token)),
            Some(true)
        );
        assert_eq!(context.data(|data| data.get_temp::<bool>(other)), None);
        clear_secret_reveals(&context, 1);
        assert_eq!(context.data(|data| data.get_temp::<bool>(token)), None);
    }

    #[test]
    fn auth_fields_align_inputs_after_the_label_column() {
        let context = egui::Context::default();
        let mut positions = Vec::new();
        let output = context.run_ui(egui::RawInput::default(), |ui| {
            ui.set_width(700.0);
            for label in ["Key", "Username"] {
                auth_field(ui, label, |ui| {
                    positions.push(ui.cursor().left());
                    ui.allocate_exact_size(egui::vec2(120.0, 24.0), egui::Sense::hover());
                });
            }
        });
        output.drop_without_applying_deltas();
        assert!((positions[0] - positions[1]).abs() < 1.0);
        assert!(positions[0] > 200.0);
    }

    #[test]
    fn basic_auth_stacks_in_narrow_panels() {
        for (width, stacked) in [(480.0, true), (1000.0, false)] {
            let context = egui::Context::default();
            let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
            document.auth_scheme = AuthScheme::Basic;
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 600.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| render(ui, &mut document));
                },
            );
            let bounds = |name: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == name => {
                            Some(text.visual_bounding_rect())
                        }
                        _ => None,
                    })
                    .expect("visible auth label")
            };
            let selector = bounds("Auth Type");
            let username = bounds("Username");
            let password = bounds("Password");
            output.drop_without_applying_deltas();
            if stacked {
                assert!(username.top() > selector.bottom());
            } else {
                assert!(username.left() > selector.right());
                assert!(username.left() - selector.left() < width * 0.5);
            }
            assert!(password.top() > username.bottom());
        }
    }
}
